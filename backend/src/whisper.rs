//! Voice on Windows and Linux: whisper.cpp (through `whisper-rs`) transcribes on this machine. The Mac keeps
//! `loft-transcribe` (voice.rs). The model is downloaded on demand into `<root>/.loft/voice`, loaded once and kept in
//! memory, and a voice session keeps the text of its finished segments so each chunk only transcribes new audio.
//! Everything but the engine itself builds on every platform, so it is tested on the Mac too.

#![cfg_attr(target_os = "macos", allow(dead_code))]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::api::{ApiError, bad};
use crate::state::AppState;

pub struct Model {
    pub id: &'static str,
    pub file: &'static str,
    pub sha256: &'static str,
    pub bytes: u64,
    pub recommended: bool,
}

/// Multilingual ggml models from the whisper.cpp repository: language is detected, nothing is translated.
pub const MODELS: [Model; 2] = [
    Model {
        id: "large-v3-turbo",
        file: "ggml-large-v3-turbo-q5_0.bin",
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        bytes: 574_041_195,
        recommended: true,
    },
    Model {
        id: "small",
        file: "ggml-small-q5_1.bin",
        sha256: "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
        bytes: 190_085_487,
        recommended: false,
    },
];

const MODEL_BASE: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

fn find(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

/// Where the models and the choice live.
pub fn dir(state: &AppState) -> PathBuf {
    state.cfg.root.join(".loft").join("voice")
}

/// The model the user chose, or the recommended one.
fn chosen(dir: &Path) -> &'static Model {
    let id = std::fs::read_to_string(dir.join("model")).unwrap_or_default();
    find(id.trim()).unwrap_or(&MODELS[0])
}

fn save_choice(dir: &Path, m: &Model) -> Result<(), ApiError> {
    std::fs::create_dir_all(dir).map_err(anyhow::Error::from)?;
    std::fs::write(dir.join("model"), m.id).map_err(anyhow::Error::from)?;
    Ok(())
}

fn installed(dir: &Path, m: &Model) -> bool {
    // A finished download is renamed from `.part` only after its checksum matched.
    dir.join(m.file).is_file()
}

// ---- download -------------------------------------------------------------------------------------------------

struct Download {
    model: &'static str,
    done: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct Voice {
    download: Option<Download>,
    /// Why the last download or model load failed, until the next try.
    failed: Option<(&'static str, String)>,
}

static VOICE: LazyLock<Mutex<HashMap<PathBuf, Voice>>> = LazyLock::new(Default::default);

fn with_voice<T>(dir: &Path, f: impl FnOnce(&mut Voice) -> T) -> T {
    f(VOICE.lock().unwrap().entry(dir.to_path_buf()).or_default())
}

/// A download that receives nothing for this long has stalled.
const STALLED: Duration = Duration::from_secs(60);

/// Waits for `f`, but gives up (None) within a quarter of a second of `cancel` being set: a stalled server can't hold a cancel.
async fn or_cancel<T>(cancel: &AtomicBool, f: impl std::future::Future<Output = T>) -> Option<T> {
    tokio::pin!(f);
    loop {
        tokio::select! {
            r = &mut f => return Some(r),
            _ = tokio::time::sleep(Duration::from_millis(250)) => if cancel.load(Ordering::Relaxed) { return None },
        }
    }
}

/// Downloads `url` to `dir/file`, through `file.part`: it resumes a part that is there, checks the SHA-256 and only
/// then renames it. A wrong checksum deletes the part. `done` counts the bytes of the file so far.
async fn fetch(url: &str, dir: &Path, file: &str, sha256: &str, max_bytes: u64, done: &AtomicU64, cancel: &AtomicBool) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let part = dir.join(format!("{file}.part"));
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(15)).build().map_err(|e| e.to_string())?;
    let mut req = client.get(url);
    if have > 0 {
        req = req.header("Range", format!("bytes={have}-"));
    }
    let unreachable = || "Couldn't reach the download server. Check the internet connection, then try again.".to_string();
    let mut resp = match or_cancel(cancel, tokio::time::timeout(STALLED, req.send())).await {
        None => return Err("cancelled".into()),
        Some(Err(_)) => return Err(unreachable()),
        Some(Ok(r)) => r.map_err(|e| {
            eprintln!("voice model download: {e:?}");
            unreachable()
        })?,
    };
    let resumed = resp.status() == StatusCode::PARTIAL_CONTENT;
    if resp.status() == StatusCode::RANGE_NOT_SATISFIABLE {
        // The part is already whole (or longer than the file): check it as it is.
    } else if !resp.status().is_success() {
        return Err(format!("the model server answered {}", resp.status()));
    }
    let mut out = if resumed || resp.status() == StatusCode::RANGE_NOT_SATISFIABLE {
        std::fs::OpenOptions::new().append(true).open(&part)
    } else {
        std::fs::File::create(&part)
    }
    .map_err(|e| e.to_string())?;
    done.store(if resumed || resp.status() == StatusCode::RANGE_NOT_SATISFIABLE { have } else { 0 }, Ordering::Relaxed);
    if resp.status() != StatusCode::RANGE_NOT_SATISFIABLE {
        // A stalled connection fails after a minute instead of holding the download slot for good.
        while let Some(chunk) = or_cancel(cancel, tokio::time::timeout(STALLED, resp.chunk())).await.ok_or("cancelled")?.map_err(|_| "the download stalled".to_string())?.map_err(|e| {
            eprintln!("voice model download: {e:?}");
            "The download was interrupted. Check the internet connection, then try again.".to_string()
        })? {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            out.write_all(&chunk).map_err(|e| e.to_string())?;
            if done.fetch_add(chunk.len() as u64, Ordering::Relaxed) + chunk.len() as u64 > max_bytes {
                drop(out);
                let _ = std::fs::remove_file(&part);
                return Err("the server sent more than the model's size, so it was thrown away".into());
            }
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    if sha256_of(&part).map_err(|e| e.to_string())? != sha256 {
        let _ = std::fs::remove_file(&part);
        return Err("the downloaded file's checksum doesn't match, so it was thrown away".into());
    }
    std::fs::rename(&part, dir.join(file)).map_err(|e| e.to_string())
}

fn sha256_of(path: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(path)?;
    let (mut h, mut buf) = (Sha256::new(), vec![0u8; 1 << 20]);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Starts downloading `m` in the background; one download at a time.
fn start(dir: PathBuf, m: &'static Model, base: String) -> Result<(), ApiError> {
    let (done, cancel) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
    let busy = with_voice(&dir, |v| {
        if v.download.is_some() {
            return true;
        }
        v.failed = None;
        v.download = Some(Download { model: m.id, done: done.clone(), cancel: cancel.clone() });
        false
    });
    if busy {
        return Err(ApiError(StatusCode::CONFLICT, "A voice model is already downloading.".into()));
    }
    tokio::spawn(async move {
        let r = fetch(&format!("{base}/{}", m.file), &dir, m.file, m.sha256, m.bytes, &done, &cancel).await;
        settle(&dir, m, r);
    });
    Ok(())
}

/// A download ended: an installed model is chosen; a failure is shown; a cancel leaves the part to resume, and
/// nothing to show.
fn settle(dir: &Path, m: &'static Model, r: Result<(), String>) {
    with_voice(dir, |v| {
        v.download = None;
        match r {
            Ok(()) => {
                let _ = save_choice(dir, m);
            }
            Err(e) if e != "cancelled" => v.failed = Some((m.id, e)),
            Err(_) => {}
        }
    });
}

// ---- status ---------------------------------------------------------------------------------------------------

/// Why there is no voice here: the build has no whisper.cpp, which the user chooses (and which needs CMake and libclang).
pub const UNAVAILABLE: &str = "voice isn't installed in this build. It needs CMake and LLVM: answer yes to Install voice in ./setup.sh, or use Set up voice in Settings";

/// Whether this machine would transcribe with whisper.cpp but this build has none (a Mac never does).
const ENGINE_OFF: bool = cfg!(not(any(target_os = "macos", whisper_engine)));

/// `unavailable`: the same shape as any status, with the reason and no way to download a model that couldn't run.
fn off_status(dir: &Path) -> Value {
    let models: Vec<Value> = MODELS.iter().map(|m| json!({ "id": m.id, "bytes": m.bytes, "recommended": m.recommended, "installed": installed(dir, m) })).collect();
    json!({ "state": "unavailable", "model": chosen(dir).id, "reason": UNAVAILABLE, "models": models })
}

pub fn status(dir: &Path) -> Value {
    if ENGINE_OFF { off_status(dir) } else { model_status(dir) }
}

/// `{ state: "not_installed" | "downloading" | "ready" | "failed" | "unavailable", model, progress?, reason?, models }`.
pub fn model_status(dir: &Path) -> Value {
    let m = chosen(dir);
    let here = installed(dir, m);
    let (state, extra) = with_voice(dir, |v| {
        let downloading = v.download.as_ref().map(|d| {
            let dm = find(d.model).unwrap_or(m);
            let done = d.done.load(Ordering::Relaxed);
            (dm, done, json!({ "model": dm.id, "progress": (done as f64 / dm.bytes as f64).min(1.0), "downloaded_bytes": done }))
        });
        // The chosen model works: another one downloading or failing is only `switching`, and Talk goes on.
        if here && v.failed.as_ref().is_none_or(|(id, _)| *id != m.id) {
            let switching = match (&downloading, &v.failed) {
                (Some((_, _, d)), _) => d.clone(),
                (None, Some((id, reason))) => json!({ "model": id, "reason": reason }),
                _ => Value::Null,
            };
            return ("ready", json!({ "model": m.id, "switching": switching }));
        }
        if let Some((_, _, d)) = downloading {
            return ("downloading", d);
        }
        if let Some((id, reason)) = &v.failed {
            return ("failed", json!({ "model": id, "reason": reason }));
        }
        if here { ("ready", json!({ "model": m.id })) } else { ("not_installed", json!({ "model": m.id })) }
    });
    let models: Vec<Value> = MODELS.iter().map(|m| json!({ "id": m.id, "bytes": m.bytes, "recommended": m.recommended, "installed": installed(dir, m) })).collect();
    let mut v = json!({ "state": state, "models": models });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    v
}

/// The status as a line for Settings, and whether voice can transcribe.
pub fn summary(s: &Value) -> (bool, String) {
    let model = s["model"].as_str().unwrap_or("");
    match s["state"].as_str().unwrap_or("") {
        "ready" => (true, format!("Ready ({model}, on this machine)")),
        "downloading" => (false, format!("Downloading the {model} voice model: {}%", (s["progress"].as_f64().unwrap_or(0.0) * 100.0).round() as u32)),
        "failed" => (false, format!("The voice model failed: {}", s["reason"].as_str().unwrap_or("unknown"))),
        "unavailable" => (false, format!("Voice is off: {}", s["reason"].as_str().unwrap_or("unknown"))),
        _ => (false, "Not installed: set up voice to download a model".into()),
    }
}

// ---- sessions -------------------------------------------------------------------------------------------------

/// A stretch of speech the engine heard, ending `end` samples into the audio it was given.
pub struct Segment {
    pub end: usize,
    pub text: String,
}

pub trait Engine: Send + Sync {
    /// Transcribes 16 kHz mono audio.
    fn transcribe(&self, pcm: &[f32]) -> Result<Vec<Segment>, String>;
}

/// One voice session: the text of its finished segments, and the audio after them.
/// Ten minutes of 16 kHz audio, as on a Mac (voice.rs): a session stops there.
const MAX_SAMPLES: usize = 10 * 60 * 16_000;
/// Whisper hears 30 seconds at a time: an open segment is closed once the audio after the last finished one passes it.
const WINDOW: usize = 30 * 16_000;

#[derive(Default)]
pub struct Session {
    done: String,
    audio: Vec<f32>,
    /// All the audio the session has had, finished or not.
    total: usize,
    touched: Option<Instant>,
}

/// A segment's words without Whisper's marks for what isn't speech (`[BLANK_AUDIO]`, `[MUSIC]`): nobody says brackets.
fn speech(text: &str) -> String {
    let mut out = String::new();
    let mut in_mark = false;
    for c in text.chars() {
        match c {
            '[' => in_mark = true,
            ']' if in_mark => in_mark = false,
            _ if !in_mark => out.push(c),
            _ => {}
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    // A segment that is only "(music)" or "*sigh*" is a sound too.
    if (out.starts_with('(') && out.ends_with(')') && !out[1..].contains('(')) || (out.len() > 1 && out.starts_with('*') && out.ends_with('*') && !out[1..out.len() - 1].contains('*')) {
        return String::new();
    }
    out
}

/// Whether any tenth of a second of `pcm` is louder than a quiet room (RMS 0.01, about -40 dBFS).
fn has_sound(pcm: &[f32]) -> bool {
    pcm.chunks(1600).any(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt() >= 0.01)
}

fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a} {b}"),
    }
}

impl Session {
    /// Adds `pcm` (16-bit little-endian) and returns the text so far. Only the audio after the last finished segment
    /// is transcribed. The last segment stays open (the next audio may continue it) until `last`.
    pub fn push(&mut self, engine: &dyn Engine, pcm: &[u8], last: bool) -> Result<String, String> {
        self.touched = Some(Instant::now());
        self.total += pcm.len() / 2;
        self.audio.extend(pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0));
        if self.audio.is_empty() {
            return Ok(self.done.clone());
        }
        // The last segment stays open for the next chunk, unless this is the end or it has had a whole window: then
        // everything is finished and the audio is dropped, so silence or one long run of speech can't pile up.
        let close = last || self.audio.len() > WINDOW;
        // Whisper invents words for silence ("Thank you."): without a sound that loud, the engine isn't asked.
        if !has_sound(&self.audio) {
            if close {
                self.audio.clear();
            }
            return Ok(self.done.clone());
        }
        let segs = engine.transcribe(&self.audio)?;
        let keep = if close { segs.len() } else { segs.len().saturating_sub(1) };
        for s in &segs[..keep] {
            self.done = join(&self.done, &speech(&s.text));
        }
        if close {
            self.audio.clear();
        } else if keep > 0 {
            self.audio.drain(..segs[keep - 1].end.min(self.audio.len()));
        }
        let open: Vec<String> = segs[keep..].iter().map(|s| speech(&s.text)).collect();
        Ok(join(&self.done, &open.join(" ").trim()))
    }
}

/// A session nobody finished (the page closed mid-talk) is forgotten after this long.
const ABANDONED: Duration = Duration::from_secs(3600);

static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Default::default);

// ---- the engine -----------------------------------------------------------------------------------------------

#[cfg(whisper_engine)]
mod engine {
    use super::{Engine, Segment};
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

    pub struct Whisper(WhisperContext);

    impl Whisper {
        pub fn load(path: &std::path::Path) -> Result<Self, String> {
            let path = path.to_str().ok_or("the model's path isn't text")?;
            WhisperContext::new_with_params(path, WhisperContextParameters::default()).map(Self).map_err(|e| e.to_string())
        }
    }

    impl Engine for Whisper {
        fn transcribe(&self, pcm: &[f32]) -> Result<Vec<Segment>, String> {
            let mut state = self.0.create_state().map_err(|e| e.to_string())?;
            let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            p.set_language(Some("auto"));
            p.set_translate(false);
            p.set_no_context(true);
            p.set_print_progress(false);
            p.set_print_realtime(false);
            p.set_print_special(false);
            p.set_print_timestamps(false);
            // The threads stay at whisper.cpp's default, four at most: more are slower, not faster, on a shared CPU.
            // whisper.cpp refuses less than a second of audio: pad it with silence.
            let mut padded;
            let pcm = if pcm.len() < 16_000 {
                padded = pcm.to_vec();
                padded.resize(16_000, 0.0);
                &padded[..]
            } else {
                pcm
            };
            state.full(p, pcm).map_err(|e| e.to_string())?;
            (0..state.full_n_segments())
                .map(|i| {
                    let segment = state.get_segment(i).ok_or("no such segment")?;
                    let text = segment.to_str().map_err(|e| e.to_string())?.to_string();
                    // Timestamps are in centiseconds: 100 per 16000 samples.
                    let end = segment.end_timestamp().max(0) as usize * 160;
                    Ok(Segment { end, text })
                })
                .collect()
        }
    }
}

/// The loaded engine and the model it was loaded from; reloaded when the chosen model changes.
#[cfg(not(target_os = "macos"))]
static LOADED: LazyLock<Mutex<Option<(PathBuf, Arc<dyn Engine>)>>> = LazyLock::new(Default::default);

#[cfg(not(target_os = "macos"))]
fn engine_for(dir: &Path, m: &'static Model) -> Result<Arc<dyn Engine>, String> {
    #[cfg(not(whisper_engine))]
    {
        let _ = (dir, m);
        Err(UNAVAILABLE.into())
    }
    #[cfg(whisper_engine)]
    {
        let path = dir.join(m.file);
        let mut loaded = LOADED.lock().unwrap();
        if let Some((p, e)) = loaded.as_ref()
            && *p == path
        {
            return Ok(e.clone());
        }
        let e: Arc<dyn Engine> = Arc::new(engine::Whisper::load(&path)?);
        *loaded = Some((path, e.clone()));
        Ok(e)
    }
}

/// `voice::transcribe` on Windows and Linux: the session's text so far, or a 503 with the reason.
#[cfg(not(target_os = "macos"))]
pub async fn transcribe(state: &AppState, session: String, audio: axum::body::Bytes, last: bool) -> Result<Json<Value>, ApiError> {
    let dir = dir(state);
    let m = chosen(&dir);
    let (ready, text) = summary(&status(&dir));
    if !ready {
        return Err(ApiError(StatusCode::SERVICE_UNAVAILABLE, format!("Voice isn't ready on this machine. {text}")));
    }
    let text = exclusive(ONE.clone(), BUSY_AFTER, move || -> Result<String, ApiError> {
        let engine = engine_for(&dir, m).map_err(|e| {
            // The checksum passed when it was installed, so the file is a bad install or too big for this machine's
            // memory: it goes, and Try again downloads it afresh instead of failing the same way for good.
            let _ = std::fs::remove_file(dir.join(m.file));
            with_voice(&dir, |v| v.failed = Some((m.id, format!("couldn't load the voice model, so it was thrown away: {e}"))));
            ApiError(StatusCode::SERVICE_UNAVAILABLE, format!("Couldn't load the voice model: {e}"))
        })?;
        run(&session, engine.as_ref(), &audio, last)
    })
    .await??;
    Ok(Json(json!({ "text": text, "final": last })))
}

/// One transcription at a time, and no model removal during one.
#[cfg(not(target_os = "macos"))]
static ONE: LazyLock<Arc<tokio::sync::Semaphore>> = LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(1)));

/// A turn that doesn't come this soon (a run is hung) is a 503, not a Talk that waits for good.
#[cfg(not(target_os = "macos"))]
const BUSY_AFTER: Duration = Duration::from_secs(60);

/// Runs `work` on a blocking thread, one at a time (each transcription holds a model state and several threads). The
/// permit moves into the thread: a client that disconnects drops this future, but the run goes on and keeps its turn.
#[cfg(any(not(target_os = "macos"), test))]
async fn exclusive<T: Send + 'static>(one: Arc<tokio::sync::Semaphore>, wait: Duration, work: impl FnOnce() -> T + Send + 'static) -> Result<T, ApiError> {
    let permit = tokio::time::timeout(wait, one.acquire_owned())
        .await
        .map_err(|_| ApiError(StatusCode::SERVICE_UNAVAILABLE, "Voice is busy with another transcription. Try again in a moment.".into()))?
        .map_err(anyhow::Error::from)?;
    Ok(tokio::task::spawn_blocking(move || {
        let _turn = permit;
        work()
    })
    .await
    .map_err(anyhow::Error::from)?)
}

/// One chunk of `session` through `engine`; the final one ends the session.
pub fn run(session: &str, engine: &dyn Engine, audio: &[u8], last: bool) -> Result<String, ApiError> {
    let mut all = SESSIONS.lock().unwrap();
    all.retain(|_, s| s.touched.is_some_and(|t| t.elapsed() < ABANDONED));
    let mut s = all.remove(session).unwrap_or_default();
    // The session is dropped when it passes ten minutes, as on a Mac.
    if s.total + audio.len() / 2 > MAX_SAMPLES {
        return Err(ApiError(StatusCode::PAYLOAD_TOO_LARGE, "Voice sessions stop at ten minutes.".into()));
    }
    // Transcribing takes a while: not under the lock that every session shares.
    drop(all);
    let text = s.push(engine, audio, last);
    // A failed chunk keeps the session, so the next one carries on with all the earlier text.
    if text.is_err() || !last {
        SESSIONS.lock().unwrap().insert(session.to_string(), s);
    }
    text.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("Transcribing failed: {e}")))
}

// ---- endpoints ------------------------------------------------------------------------------------------------

#[derive(Deserialize)]
pub struct Pick {
    model: Option<String>,
}

fn pick(p: &Pick, dir: &Path) -> Result<&'static Model, ApiError> {
    match p.model.as_deref() {
        None => Ok(chosen(dir)),
        Some(id) => find(id).ok_or_else(|| bad(&format!("model must be one of: {}", MODELS.map(|m| m.id).join(", ")))),
    }
}

/// The endpoints have nothing to do on a Mac, or where this build has no voice engine.
fn unsupported() -> Option<ApiError> {
    if cfg!(target_os = "macos") {
        Some(ApiError(StatusCode::SERVICE_UNAVAILABLE, "A Mac transcribes with Apple's on-device model: there is no model to download.".into()))
    } else if ENGINE_OFF {
        Some(ApiError(StatusCode::SERVICE_UNAVAILABLE, format!("Voice is off: {UNAVAILABLE}.")))
    } else {
        None
    }
}

/// `POST /api/voice/model/download { model? }`: starts downloading a model (the chosen one by default); it is chosen once installed.
pub async fn download(State(state): State<AppState>, p: Option<Json<Pick>>) -> Result<Json<Value>, ApiError> {
    let p = p.map(|Json(p)| p).unwrap_or(Pick { model: None });
    if let Some(e) = unsupported() {
        return Err(e);
    }
    let dir = dir(&state);
    let m = pick(&p, &dir)?;
    // A model already here is chosen at once. One still to come is chosen when it is installed (`start`), so
    // the one that works keeps transcribing meanwhile.
    if installed(&dir, m) {
        save_choice(&dir, m)?;
        with_voice(&dir, |v| v.failed = None);
    } else {
        start(dir.clone(), m, MODEL_BASE.to_string())?;
    }
    Ok(Json(status(&dir)))
}

/// `DELETE /api/voice/model`: removes every model and part. Not while it downloads.
pub async fn remove(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    if let Some(e) = unsupported() {
        return Err(e);
    }
    let dir = dir(&state);
    remove_models(&dir)?;
    Ok(Json(status(&dir)))
}

/// Deletes every model and part in `dir`, so voice is as before its first setup. Not while one downloads.
fn remove_models(dir: &Path) -> Result<(), ApiError> {
    if with_voice(dir, |v| v.download.is_some()) {
        return Err(ApiError(StatusCode::CONFLICT, "A voice model is downloading: cancel it first.".into()));
    }
    // Not while a transcription runs on the loaded model; then the engine's memory goes too.
    #[cfg(not(target_os = "macos"))]
    let _turn = ONE.try_acquire().map_err(|_| ApiError(StatusCode::CONFLICT, "Voice is transcribing: try again in a moment.".into()))?;
    #[cfg(not(target_os = "macos"))]
    {
        *LOADED.lock().unwrap() = None;
    }
    for m in &MODELS {
        for f in [m.file.to_string(), format!("{}.part", m.file)] {
            match std::fs::remove_file(dir.join(f)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(anyhow::Error::from(e).into()),
                _ => {}
            }
        }
    }
    with_voice(dir, |v| v.failed = None);
    Ok(())
}

/// `POST /api/voice/model/cancel`: stops the download; what was downloaded stays, to resume.
pub async fn cancel(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    if let Some(e) = unsupported() {
        return Err(e);
    }
    let dir = dir(&state);
    with_voice(&dir, |v| {
        if let Some(d) = &v.download {
            d.cancel.store(true, Ordering::Relaxed);
        }
    });
    // The download notices within a moment: answer once its slot is free, so the next click isn't a 409.
    for _ in 0..40 {
        if with_voice(&dir, |v| v.download.is_none()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(Json(status(&dir)))
}

/// `PUT /api/voice/model { model }`: chooses the model that transcribes.
pub async fn choose(State(state): State<AppState>, Json(p): Json<Pick>) -> Result<Json<Value>, ApiError> {
    if let Some(e) = unsupported() {
        return Err(e);
    }
    let dir = dir(&state);
    let m = pick(&p, &dir)?;
    save_choice(&dir, m)?;
    with_voice(&dir, |v| v.failed = None);
    Ok(Json(status(&dir)))
}

// ---- the engine's build: the user's choice ----------------------------------------------------------------------

/// The command that installs what voice needs (CMake, a C++ compiler, libclang) here. Loft never runs it: it is shown to
/// the user to copy (and `setup.sh` runs it, asking first). `has` says whether a program is on this machine.
pub fn install_command(windows: bool, has: impl Fn(&str) -> bool) -> String {
    if windows {
        return "winget install -e --id Kitware.CMake; winget install -e --id LLVM.LLVM".into();
    }
    if has("apt-get") {
        "sudo apt-get install -y cmake build-essential libclang-dev".into()
    } else if has("dnf") {
        "sudo dnf install -y cmake gcc-c++ clang-devel".into()
    } else if has("pacman") {
        "sudo pacman -S cmake base-devel clang".into()
    } else {
        "install CMake, a C++ compiler and libclang with your package manager".into()
    }
}

/// What the tools weigh on this OS (measured, the numbers setup.sh shows): the size the dialog quotes.
pub fn install_size(windows: bool, has: impl Fn(&str) -> bool) -> &'static str {
    if windows {
        "about 900 MB to download"
    } else if has("apt-get") {
        "about 850 MB"
    } else if has("dnf") {
        "about 290 MB to download"
    } else {
        "a few hundred MB"
    }
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file() || d.join(format!("{program}.exe")).is_file()))
}

/// What scripts/voice-feature.sh says about the tools (`cmake=1`, `libclang=0`): the one place that knows how to look.
async fn tools(root: &Path) -> (bool, bool) {
    let out = tokio::process::Command::new("bash").args(["scripts/voice-feature.sh", "tools"]).current_dir(root).output().await;
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    (text.contains("cmake=1"), text.contains("libclang=1"))
}

/// `GET /api/voice/engine`: `{ on, built, cmake, libclang, compiler, command, size }`: the voice setting, whether the
/// running build has the engine, which of the tools are here, the command that installs them and what they weigh.
pub async fn engine_status(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    if cfg!(target_os = "macos") {
        return Err(unsupported().unwrap());
    }
    let (cmake, libclang) = tools(&state.cfg.root).await;
    // Windows has the C++ compiler already (Rust's MSVC tools).
    let compiler = cfg!(windows) || ["c++", "g++", "clang++"].into_iter().any(on_path);
    Ok(Json(json!({
        "on": state.settings.get().voice, "built": !ENGINE_OFF, "cmake": cmake, "libclang": libclang, "compiler": compiler,
        "command": install_command(cfg!(windows), on_path), "size": install_size(cfg!(windows), on_path),
    })))
}

/// A hosted machine has voice built in and no checkout to rebuild.
fn refuse_when_hosted(hosted: bool) -> Result<(), ApiError> {
    if hosted {
        return Err(ApiError(StatusCode::CONFLICT, "Voice is built into hosted machines: there is nothing to rebuild.".into()));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct EngineSet {
    on: bool,
}

/// `PUT /api/voice/engine { on }`: turns voice on or off, then rebuilds and restarts Loft (as an update does) when the
/// running build doesn't match. On needs the tools; it never installs them.
pub async fn engine_set(State(state): State<AppState>, Json(p): Json<EngineSet>) -> Result<Json<Value>, ApiError> {
    if cfg!(target_os = "macos") {
        return Err(unsupported().unwrap());
    }
    refuse_when_hosted(crate::hosted::on())?;
    // Claimed in one step, so a second request can't pass the same check while the tools are looked at.
    let Some(before) = crate::updater::claim(&state, true) else {
        return Err(ApiError(StatusCode::CONFLICT, "Loft is already rebuilding.".into()));
    };
    if p.on {
        let (cmake, libclang) = tools(&state.cfg.root).await;
        if !(cmake && libclang) {
            crate::updater::release(&state, before);
            return Err(ApiError(StatusCode::CONFLICT, "Voice needs CMake and LLVM first: install them, then try again.".into()));
        }
    }
    let was = state.settings.get().voice;
    let mut s = state.settings.get();
    s.voice = p.on;
    if let Err(e) = state.settings.save(s) {
        crate::updater::release(&state, before);
        return Err(bad(e.to_string()));
    }
    // The running build has the engine already (or lacks it already, for off): the setting is all there is to change.
    if p.on == !ENGINE_OFF {
        crate::updater::release(&state, before);
    } else {
        crate::updater::rebuild(state.clone(), state.cfg.root.clone(), move |st: &AppState| {
            let mut s = st.settings.get();
            s.voice = was;
            let _ = st.settings.save(s);
        });
    }
    engine_status(State(state)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::Router;
    use axum::extract::State as St;
    use axum::http::{HeaderMap, header};
    use axum::response::IntoResponse;
    use axum::routing::get;

    /// A model server: `data` for `/file`, honouring `Range`, and remembering the Range it was asked for.
    async fn server(data: Vec<u8>) -> (String, Arc<Mutex<Vec<String>>>) {
        type S = (Arc<Vec<u8>>, Arc<Mutex<Vec<String>>>);
        async fn file(St((data, seen)): St<S>, h: HeaderMap) -> impl IntoResponse {
            let range = h.get(header::RANGE).and_then(|v| v.to_str().ok()).map(str::to_string);
            seen.lock().unwrap().push(range.clone().unwrap_or_default());
            match range.and_then(|r| r.strip_prefix("bytes=")?.strip_suffix('-')?.parse::<usize>().ok()) {
                Some(from) => (StatusCode::PARTIAL_CONTENT, data[from..].to_vec()).into_response(),
                None => (StatusCode::OK, data.to_vec()).into_response(),
            }
        }
        let seen = Arc::new(Mutex::new(vec![]));
        let app = Router::new().route("/file", get(file)).with_state((Arc::new(data), seen.clone()));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (url, seen)
    }

    fn sha(data: &[u8]) -> String {
        Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
    }

    fn tmp(name: &str) -> PathBuf {
        let d = crate::testdir::for_this_test(name);
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn a_hosted_machine_refuses_to_rebuild_for_voice() {
        assert_eq!(refuse_when_hosted(true).unwrap_err().0, StatusCode::CONFLICT);
        assert!(refuse_when_hosted(false).is_ok());
    }

    #[tokio::test]
    async fn a_download_counts_its_bytes_checks_the_checksum_and_installs() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let (url, _) = server(data.clone()).await;
        let dir = tmp("whisper-dl");
        let done = AtomicU64::new(0);
        fetch(&url, &dir, "m.bin", &sha(&data), u64::MAX, &done, &AtomicBool::new(false)).await.unwrap();
        assert_eq!(std::fs::read(dir.join("m.bin")).unwrap(), data);
        assert_eq!(done.load(Ordering::Relaxed), data.len() as u64);
        assert!(!dir.join("m.bin.part").exists());
    }

    #[tokio::test]
    async fn a_bad_checksum_is_rejected_and_nothing_is_installed() {
        let data = vec![7u8; 5000];
        let (url, _) = server(data).await;
        let dir = tmp("whisper-bad");
        let err = fetch(&url, &dir, "m.bin", &sha(b"something else"), u64::MAX, &AtomicU64::new(0), &AtomicBool::new(false)).await.unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert!(!dir.join("m.bin").exists() && !dir.join("m.bin.part").exists());
    }

    #[tokio::test]
    async fn an_interrupted_download_resumes_from_the_part_it_has() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 253) as u8).collect();
        let (url, seen) = server(data.clone()).await;
        let dir = tmp("whisper-resume");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.bin.part"), &data[..40_000]).unwrap();
        let done = AtomicU64::new(0);
        fetch(&url, &dir, "m.bin", &sha(&data), u64::MAX, &done, &AtomicBool::new(false)).await.unwrap();
        assert_eq!(seen.lock().unwrap().as_slice(), ["bytes=40000-"], "asked only for the rest");
        assert_eq!(std::fs::read(dir.join("m.bin")).unwrap(), data);
        assert_eq!(done.load(Ordering::Relaxed), data.len() as u64);
    }

    #[test]
    fn the_chosen_model_is_remembered_before_anything_is_downloaded() {
        let dir = tmp("whisper-choice");
        assert_eq!(chosen(&dir).id, "large-v3-turbo", "the recommended one until the user chooses");
        save_choice(&dir, &MODELS[1]).unwrap();
        assert_eq!(chosen(&dir).id, "small");
    }

    #[tokio::test]
    async fn a_cancelled_download_keeps_its_part_to_resume() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i % 249) as u8).collect();
        let (url, seen) = server(data.clone()).await;
        let dir = tmp("whisper-cancel");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.bin.part"), &data[..30_000]).unwrap();
        let err = fetch(&url, &dir, "m.bin", &sha(&data), u64::MAX, &AtomicU64::new(0), &AtomicBool::new(true)).await.unwrap_err();
        assert_eq!(err, "cancelled");
        assert!(!dir.join("m.bin").exists());
        assert_eq!(std::fs::read(dir.join("m.bin.part")).unwrap(), &data[..30_000], "the bytes it had are kept");
        fetch(&url, &dir, "m.bin", &sha(&data), u64::MAX, &AtomicU64::new(0), &AtomicBool::new(false)).await.unwrap();
        assert_eq!(seen.lock().unwrap().last().unwrap(), "bytes=30000-", "the next try resumes from them");
        assert_eq!(std::fs::read(dir.join("m.bin")).unwrap(), data);
    }

    #[tokio::test]
    async fn a_cancel_gets_through_a_server_that_never_answers() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", l.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = vec![];
            while let Ok(c) = l.accept().await {
                held.push(c);
            }
        });
        let dir = tmp("whisper-hang");
        let cancel = Arc::new(AtomicBool::new(false));
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            c.store(true, Ordering::Relaxed);
        });
        let r = tokio::time::timeout(Duration::from_secs(5), fetch(&url, &dir, "m.bin", "x", u64::MAX, &AtomicU64::new(0), &cancel)).await.expect("the cancel is noticed");
        assert_eq!(r.unwrap_err(), "cancelled");
    }

    /// A server that answers every request with `status` and `data`, whatever Range it was asked for.
    async fn fixed_server(status: StatusCode, data: Vec<u8>) -> String {
        let app = Router::new().route("/file", get(move || {
            let d = data.clone();
            async move { (status, d) }
        }));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn a_server_that_ignores_range_restarts_the_file_and_a_416_checks_the_part_as_it_is() {
        let data: Vec<u8> = (0..50_000u32).map(|i| (i % 247) as u8).collect();
        // 200 to a Range request: the whole file comes again, so the part starts over (no doubled bytes).
        let url = fixed_server(StatusCode::OK, data.clone()).await;
        let dir = tmp("whisper-norange");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.bin.part"), &data[..20_000]).unwrap();
        let done = AtomicU64::new(0);
        fetch(&url, &dir, "m.bin", &sha(&data), u64::MAX, &done, &AtomicBool::new(false)).await.unwrap();
        assert_eq!(std::fs::read(dir.join("m.bin")).unwrap(), data);
        assert_eq!(done.load(Ordering::Relaxed), data.len() as u64);
        // 416: the part is already whole, so it is checked and installed without a byte more.
        let url = fixed_server(StatusCode::RANGE_NOT_SATISFIABLE, vec![]).await;
        let dir = tmp("whisper-416");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.bin.part"), &data).unwrap();
        fetch(&url, &dir, "m.bin", &sha(&data), u64::MAX, &AtomicU64::new(0), &AtomicBool::new(false)).await.unwrap();
        assert_eq!(std::fs::read(dir.join("m.bin")).unwrap(), data);
        // 416 on a part that isn't the file: the checksum throws it away.
        let dir = tmp("whisper-416-bad");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("m.bin.part"), b"too long to be it").unwrap();
        let err = fetch(&url, &dir, "m.bin", &sha(&data), u64::MAX, &AtomicU64::new(0), &AtomicBool::new(false)).await.unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert!(!dir.join("m.bin.part").exists());
    }

    #[tokio::test]
    async fn a_run_that_never_ends_makes_the_next_one_busy_instead_of_waiting_for_good() {
        let one = Arc::new(tokio::sync::Semaphore::new(1));
        let _held = one.clone().acquire_owned().await.unwrap();
        let err = exclusive(one, Duration::from_millis(50), || ()).await.unwrap_err();
        assert_eq!(err.0, StatusCode::SERVICE_UNAVAILABLE);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn removing_the_models_frees_the_loaded_engine_but_not_under_a_transcription() {
        struct Nothing;
        impl Engine for Nothing {
            fn transcribe(&self, _: &[f32]) -> Result<Vec<Segment>, String> {
                Ok(vec![])
            }
        }
        let dir = tmp("whisper-free");
        std::fs::create_dir_all(&dir).unwrap();
        *LOADED.lock().unwrap() = Some((dir.join("x"), Arc::new(Nothing)));
        let turn = ONE.try_acquire().unwrap();
        assert_eq!(remove_models(&dir).unwrap_err().0, StatusCode::CONFLICT);
        drop(turn);
        remove_models(&dir).unwrap();
        assert!(LOADED.lock().unwrap().is_none());
    }

    #[test]
    fn a_build_without_the_engine_says_unavailable_with_the_reason_and_the_fix() {
        let dir = tmp("whisper-off");
        let s = off_status(&dir);
        assert_eq!((s["state"].as_str(), s["model"].as_str()), (Some("unavailable"), Some("large-v3-turbo")));
        assert!(s["reason"].as_str().unwrap().contains("CMake and LLVM") && s["reason"].as_str().unwrap().contains("./setup.sh"));
        let (ready, text) = summary(&s);
        assert!(!ready && text.starts_with("Voice is off: "), "{text}");
        // The status route of a build with the engine, or a Mac, is the model's.
        assert_eq!(status(&dir)["state"], if ENGINE_OFF { "unavailable" } else { "not_installed" });
    }

    #[tokio::test]
    async fn the_endpoints_refuse_what_they_should_and_choose_an_installed_model_at_once() {
        let st = crate::tasks::tests::state();
        let dir = dir(&st);
        if cfg!(target_os = "macos") || ENGINE_OFF {
            assert_eq!(download(St(st.clone()), None).await.unwrap_err().0, StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(cancel(St(st.clone())).await.unwrap_err().0, StatusCode::SERVICE_UNAVAILABLE);
            return;
        }
        let unknown = download(St(st.clone()), Some(Json(Pick { model: Some("huge".into()) }))).await.unwrap_err();
        assert_eq!(unknown.0, StatusCode::BAD_REQUEST);
        // Installed: chosen at once, no download.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MODELS[1].file), b"x").unwrap();
        let s = download(St(st.clone()), Some(Json(Pick { model: Some("small".into()) }))).await.unwrap().0;
        assert_eq!((s["state"].as_str(), s["model"].as_str()), (Some("ready"), Some("small")));
        // Another download running: 409.
        with_voice(&dir, |v| v.download = Some(Download { model: MODELS[0].id, done: Arc::default(), cancel: Arc::default() }));
        let busy = download(St(st.clone()), Some(Json(Pick { model: Some("large-v3-turbo".into()) }))).await.unwrap_err();
        assert_eq!(busy.0, StatusCode::CONFLICT);
        with_voice(&dir, |v| v.download = None);
    }

    #[tokio::test]
    async fn status_goes_from_not_installed_through_downloading_to_ready_or_failed() {
        let dir = tmp("whisper-status");
        assert_eq!(model_status(&dir)["state"], "not_installed");
        assert_eq!(summary(&model_status(&dir)), (false, "Not installed: set up voice to download a model".into()));
        let m = &MODELS[1];
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model"), "small").unwrap();
        // Downloading, with progress.
        let done = Arc::new(AtomicU64::new(m.bytes / 4));
        with_voice(&dir, |v| v.download = Some(Download { model: m.id, done, cancel: Arc::default() }));
        let s = model_status(&dir);
        assert_eq!((s["state"].as_str(), s["model"].as_str()), (Some("downloading"), Some("small")));
        assert!((s["progress"].as_f64().unwrap() - 0.25).abs() < 0.001);
        assert!(summary(&s).1.contains("25%"));
        // Failed, with a reason.
        with_voice(&dir, |v| {
            v.download = None;
            v.failed = Some((m.id, "disk full".into()));
        });
        assert_eq!((model_status(&dir)["state"].as_str(), model_status(&dir)["reason"].as_str()), (Some("failed"), Some("disk full")));
        // Ready.
        with_voice(&dir, |v| v.failed = None);
        std::fs::write(dir.join(m.file), b"x").unwrap();
        assert_eq!(model_status(&dir)["state"], "ready");
        assert!(summary(&model_status(&dir)).0);
    }

    #[tokio::test]
    async fn a_run_keeps_its_turn_when_the_client_disconnects() {
        let one = Arc::new(tokio::sync::Semaphore::new(1));
        let (started, wait_started) = std::sync::mpsc::channel();
        let (release, released) = std::sync::mpsc::channel::<()>();
        let call = tokio::spawn(exclusive(one.clone(), Duration::from_secs(5), move || {
            started.send(()).unwrap();
            released.recv().unwrap();
        }));
        tokio::task::spawn_blocking(move || wait_started.recv().unwrap()).await.unwrap();
        // The client goes away: the request's future is dropped, the run is still going.
        call.abort();
        let _ = call.await;
        assert_eq!(one.available_permits(), 0, "the next run must wait for this one");
        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), one.acquire()).await.expect("the turn is freed when the run ends").unwrap();
    }

    #[test]
    fn marks_for_silence_and_music_are_not_speech() {
        assert_eq!(speech(" [BLANK_AUDIO] "), "");
        assert_eq!(speech("Hello [MUSIC] there"), "Hello there");
        assert_eq!(speech("  plain "), "plain");
        assert_eq!(speech(" (upbeat music) "), "");
        assert_eq!(speech("*sigh*"), "");
        assert_eq!(speech("Yes (really) so"), "Yes (really) so");
    }

    #[test]
    fn a_model_that_works_stays_ready_while_another_downloads_or_fails() {
        let dir = tmp("whisper-switch");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model"), "small").unwrap();
        std::fs::write(dir.join(MODELS[1].file), b"x").unwrap();
        let done = Arc::new(AtomicU64::new(MODELS[0].bytes / 2));
        with_voice(&dir, |v| v.download = Some(Download { model: MODELS[0].id, done, cancel: Arc::default() }));
        let s = model_status(&dir);
        assert_eq!((s["state"].as_str(), s["model"].as_str()), (Some("ready"), Some("small")));
        assert_eq!(s["switching"]["model"], "large-v3-turbo");
        assert!((s["switching"]["progress"].as_f64().unwrap() - 0.5).abs() < 0.001);
        assert!(summary(&s).0, "Talk keeps working");
        settle(&dir, &MODELS[0], Err("disk full".into()));
        let s = model_status(&dir);
        assert_eq!((s["state"].as_str(), s["switching"]["reason"].as_str()), (Some("ready"), Some("disk full")));
        // The failure of the working model itself still stops voice.
        with_voice(&dir, |v| v.failed = Some(("small", "won't load".into())));
        assert_eq!(model_status(&dir)["state"], "failed");
    }

    #[test]
    fn a_model_is_chosen_once_it_is_installed_and_a_cancel_changes_nothing() {
        let dir = tmp("whisper-settle");
        std::fs::create_dir_all(&dir).unwrap();
        settle(&dir, &MODELS[1], Err("cancelled".into()));
        assert_eq!(chosen(&dir).id, "large-v3-turbo");
        assert!(with_voice(&dir, |v| v.failed.is_none()));
        settle(&dir, &MODELS[1], Ok(()));
        assert_eq!(chosen(&dir).id, "small");
    }

    #[test]
    fn remove_deletes_every_model_and_part_but_not_while_downloading() {
        let dir = tmp("whisper-remove");
        std::fs::create_dir_all(&dir).unwrap();
        for m in &MODELS {
            std::fs::write(dir.join(m.file), b"x").unwrap();
        }
        std::fs::write(dir.join(format!("{}.part", MODELS[0].file)), b"x").unwrap();
        with_voice(&dir, |v| v.download = Some(Download { model: MODELS[0].id, done: Arc::default(), cancel: Arc::default() }));
        assert_eq!(remove_models(&dir).unwrap_err().0, StatusCode::CONFLICT);
        with_voice(&dir, |v| v.download = None);
        remove_models(&dir).unwrap();
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(left.is_empty(), "{left:?}");
        assert_eq!(model_status(&dir)["state"], "not_installed");
    }

    /// An engine that hears one word per 1000 samples (a segment of 3 words ends 3000 samples in, for each 3),
    /// and counts the audio it was given.
    const LOUD: usize = 3000;
    struct Fake(Mutex<Vec<usize>>);
    impl Engine for Fake {
        fn transcribe(&self, pcm: &[f32]) -> Result<Vec<Segment>, String> {
            self.0.lock().unwrap().push(pcm.len());
            // Each sample's value is its word number plus LOUD (speech, not silence): a word is 1000 samples of one value.
            let words: Vec<usize> = pcm.chunks(1000).map(|c| (c[0] * 32768.0).round() as usize - LOUD).collect();
            Ok(words.chunks(3).enumerate().map(|(i, w)| Segment { end: (i * 3 + w.len()) * 1000, text: w.iter().map(|n| format!("w{n}")).collect::<Vec<_>>().join(" ") }).collect())
        }
    }

    fn pcm(words: std::ops::Range<usize>) -> Vec<u8> {
        words.flat_map(|n| (0..1000).flat_map(move |_| ((n + LOUD) as i16).to_le_bytes())).collect()
    }

    #[test]
    fn silence_is_not_given_to_the_engine() {
        let eng = Fake(Mutex::new(vec![]));
        let mut s = Session::default();
        let quiet = vec![0u8; 32_000];
        assert_eq!(s.push(&eng, &quiet, false).unwrap(), "");
        assert_eq!(s.push(&eng, &quiet, true).unwrap(), "");
        assert!(eng.0.lock().unwrap().is_empty(), "never asked to transcribe silence");
        assert!(s.audio.is_empty());
        assert!(has_sound(&[0.2; 1600]) && !has_sound(&[0.001; 48_000]));
    }

    #[test]
    fn a_session_in_chunks_gives_the_text_of_one_pass_and_only_hears_new_audio() {
        let one = Fake(Mutex::new(vec![]));
        let all = Session::default().push(&one, &pcm(1..13), true).unwrap();

        let eng = Fake(Mutex::new(vec![]));
        let mut s = Session::default();
        let mut text = String::new();
        for w in (1..13).step_by(2) {
            text = s.push(&eng, &pcm(w..w + 2), w + 2 >= 13).unwrap();
        }
        assert_eq!(text, all);
        assert_eq!(all, "w1 w2 w3 w4 w5 w6 w7 w8 w9 w10 w11 w12");
        // No chunk re-heard the finished segments: the audio given stays small instead of growing to 12000.
        let heard = eng.0.lock().unwrap().clone();
        assert!(heard.iter().all(|n| *n <= 6000), "{heard:?}");
    }

    /// An engine that hears nothing, and counts the audio it was given.
    struct Deaf(Mutex<Vec<usize>>);
    impl Engine for Deaf {
        fn transcribe(&self, pcm: &[f32]) -> Result<Vec<Segment>, String> {
            self.0.lock().unwrap().push(pcm.len());
            Ok(vec![])
        }
    }

    #[test]
    fn a_silent_session_stays_small_and_stops_at_ten_minutes() {
        let eng = Deaf(Mutex::new(vec![]));
        let second = vec![0u8; 32_000];
        let mut s = Session::default();
        for _ in 0..120 {
            assert_eq!(s.push(&eng, &second, false).unwrap(), "");
        }
        assert!(s.audio.len() <= WINDOW + 16_000, "{}", s.audio.len());
        assert!(eng.0.lock().unwrap().iter().all(|n| *n <= WINDOW + 16_000), "no chunk hears more than a window and a second");
        // Past ten minutes the session is refused and gone.
        let err = run("s-big", &eng, &vec![0u8; 2 * MAX_SAMPLES + 2], false).unwrap_err();
        assert_eq!(err.0, StatusCode::PAYLOAD_TOO_LARGE);
        assert!(!SESSIONS.lock().unwrap().contains_key("s-big"));
    }

    #[tokio::test]
    async fn a_download_bigger_than_the_model_is_thrown_away() {
        let data = vec![3u8; 10_000];
        let (url, _) = server(data.clone()).await;
        let dir = tmp("whisper-big");
        let err = fetch(&url, &dir, "m.bin", &sha(&data), 9_000, &AtomicU64::new(0), &AtomicBool::new(false)).await.unwrap_err();
        assert!(err.contains("more than"), "{err}");
        assert!(!dir.join("m.bin").exists() && !dir.join("m.bin.part").exists());
    }

    /// An engine that fails on its first call.
    struct Flaky(Mutex<usize>, Fake);
    impl Engine for Flaky {
        fn transcribe(&self, pcm: &[f32]) -> Result<Vec<Segment>, String> {
            let mut n = self.0.lock().unwrap();
            *n += 1;
            if *n == 2 { Err("out of memory".into()) } else { self.1.transcribe(pcm) }
        }
    }

    #[test]
    fn a_failed_chunk_keeps_the_session() {
        let eng = Flaky(Mutex::new(0), Fake(Mutex::new(vec![])));
        assert_eq!(run("s-flaky", &eng, &pcm(1..5), false).unwrap(), "w1 w2 w3 w4");
        assert_eq!(run("s-flaky", &eng, &pcm(5..6), false).unwrap_err().0, StatusCode::BAD_GATEWAY);
        // The next chunk still has w1..w4 and the audio of the failed one.
        assert_eq!(run("s-flaky", &eng, &pcm(6..7), true).unwrap(), "w1 w2 w3 w4 w5 w6");
    }

    #[test]
    fn a_session_answers_with_the_text_so_far_and_ends_on_the_final_chunk() {
        let eng = Fake(Mutex::new(vec![]));
        assert_eq!(run("s-1", &eng, &pcm(1..3), false).unwrap(), "w1 w2");
        assert_eq!(run("s-1", &eng, &pcm(3..5), false).unwrap(), "w1 w2 w3 w4");
        assert_eq!(run("s-1", &eng, &[], true).unwrap(), "w1 w2 w3 w4");
        assert!(!SESSIONS.lock().unwrap().contains_key("s-1"));
        // The same id starts over.
        assert_eq!(run("s-1", &eng, &pcm(9..10), true).unwrap(), "w9");
    }

    /// With a real model (`LOFT_WHISPER_TEST_MODEL=/path/to/ggml-small-q5_1.bin`, on Windows or Linux): an English
    /// and a Portuguese clip come back in their own language, and a session in chunks ends with the one-pass text.
    #[cfg(whisper_engine)]
    #[test]
    fn a_real_model_hears_english_and_portuguese_as_spoken() {
        let Some(path) = std::env::var_os("LOFT_WHISPER_TEST_MODEL") else {
            eprintln!("LOFT_WHISPER_TEST_MODEL is not set: skipped");
            return;
        };
        let engine = engine::Whisper::load(Path::new(&path)).unwrap();
        let clip = |name: &str| std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/voice").join(name)).unwrap();
        for (file, words) in [("en.pcm", ["login", "bug", "tests"]), ("pt.pcm", ["erro", "loja", "testes"])] {
            let pcm = clip(file);
            let started = Instant::now();
            let one = Session::default().push(&engine, &pcm, true).unwrap();
            eprintln!("{file}: {one} ({:.1}s for {:.1}s of audio)", started.elapsed().as_secs_f32(), pcm.len() as f32 / 32000.0);
            let lower = one.to_lowercase();
            assert!(words.iter().filter(|w| lower.contains(**w)).count() >= 2, "{file}: {one}");
            // Half a second per chunk.
            let mut s = Session::default();
            let chunks: Vec<&[u8]> = pcm.chunks(16_000).collect();
            let mut text = String::new();
            for (i, c) in chunks.iter().enumerate() {
                text = s.push(&engine, c, i + 1 == chunks.len()).unwrap();
            }
            eprintln!("{file} in chunks: {text}");
            assert!(words.iter().filter(|w| text.to_lowercase().contains(**w)).count() >= 2, "{file} in chunks: {text}");
        }
    }

    #[test]
    fn the_install_command_is_the_one_for_this_machine() {
        assert!(install_command(true, |_| false).contains("winget install -e --id Kitware.CMake") && install_command(true, |_| false).contains("LLVM.LLVM"));
        assert_eq!(install_command(false, |p| p == "apt-get"), "sudo apt-get install -y cmake build-essential libclang-dev");
        assert!(install_command(false, |p| p == "dnf").starts_with("sudo dnf install"));
        assert!(install_command(false, |p| p == "pacman").starts_with("sudo pacman"));
        assert!(install_command(false, |_| false).starts_with("install CMake"));
        assert_eq!(install_size(true, |_| false), "about 900 MB to download");
        assert_eq!(install_size(false, |p| p == "apt-get"), "about 850 MB");
        assert_eq!(install_size(false, |p| p == "dnf"), "about 290 MB to download");
        assert_eq!(install_size(false, |_| false), "a few hundred MB");
    }
}
