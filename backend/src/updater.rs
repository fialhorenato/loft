//! Self-update: with auto-update on in Settings, poll the checkout's upstream branch and,
//! once no agent is running, pull, rebuild and restart into the new binary.
//!
//! On Windows, Loft restarts by exiting with `RESTART_CODE` (it can't replace a running process with `exec`): whatever
//! runs it starts it again, the logon task's scripts/run-service.sh or start.sh's scripts/run-backend.sh, both running
//! the build on disk without building it again (an update builds before it restarts). Both export
//! `LOFT_RESTART_BY_EXIT=1`, and under them Loft exits that way on every system (but a Mac's signed copy, which
//! starts without the variable: see signing.rs and ADR 0005). Elsewhere it `exec`s the build on
//! disk, as before: an older start.sh ran `exec cargo run`, with no loop to start Loft again, and launchd's service
//! keeps its process. If that `exec` fails, Loft stays up on the running build, says why, and tries again later.
//!
//! Windows can't write over a running binary either, but it can rename one: before building, an update sets the
//! running build aside as `loft.old.exe` (always that name, replaced by the next update), so cargo can write the new
//! one. The new Loft removes it once it's up, and the daily sweep tries again if it was still in use.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{Result, bail};
use serde::Serialize;

use crate::state::{AppState, Event};

const CHECK_EVERY: Duration = Duration::from_secs(60);
const IDLE_POLL: Duration = Duration::from_secs(5);
const RESTART_BACKOFF: Duration = Duration::from_secs(30);
const RESTART_BACKOFF_MAX: Duration = Duration::from_secs(600);
/// The exit code asking whatever runs Loft to start it again. Keep in step with scripts/run-backend.sh.
pub const RESTART_CODE: i32 = 75;
/// How soon turning auto-update on in Settings takes effect.
const OFF_POLL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Disabled,
    UpToDate,
    /// A newer commit exists; waiting for running agents to finish.
    Waiting,
    Updating,
    /// A newer build is on disk than the one running; a restart starts it.
    Restart,
    Error,
    /// The checkout can't be fast-forwarded (detached, no upstream, local commits, failed fetch); `why` says so.
    Blocked,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct UpdateStatus {
    pub phase: Phase,
    /// Short sha of the running checkout.
    pub current: String,
    /// Short sha of the upstream commit, when it is ahead.
    pub latest: Option<String>,
    pub running_agents: usize,
    pub error: Option<String>,
    /// Why a restart hasn't happened, e.g. "2 agents are running", or why the checkout can't update.
    pub why: Option<String>,
    /// A voice rebuild: when the build, then the restart, began (RFC 3339), so a dialog opened later shows the true time.
    pub since: Option<String>,
}

/// The commit this binary was built from (empty when it was built outside a git checkout).
pub const BUILT_FROM: &str = env!("LOFT_COMMIT");

/// Whether the build on disk was made after this process started, so it isn't the one running.
pub fn newer_build_on_disk(started: SystemTime) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    std::fs::metadata(crate::signing::build_of(&exe)).and_then(|m| m.modified()).is_ok_and(|t| t > started)
}

/// True while an update is queued, being installed or about to be restarted into; the scheduler holds
/// autonomous wake-ups then. Not after a failed exec: that would hold them for as long as the retries fail.
pub fn pending(state: &AppState) -> bool {
    let s = state.update.lock().unwrap();
    match s.phase {
        Phase::Waiting | Phase::Updating => true,
        Phase::Restart => !s.why.as_deref().is_some_and(|w| w.starts_with("restart failed")),
        _ => false,
    }
}

fn set(state: &AppState, f: impl FnOnce(&mut UpdateStatus)) {
    let snapshot = {
        let mut s = state.update.lock().unwrap();
        let before = s.clone();
        f(&mut s);
        if *s == before {
            return;
        }
        s.clone()
    };
    state.emit(Event::Update { status: serde_json::to_value(snapshot).unwrap_or_default() });
}

/// The `why` of a status that a voice rebuild owns (Updating, Restart, Error): the loop below leaves it alone.
const VOICE_WHY: &str = "Rebuilding with the new voice setting";

/// Takes the build, in one lock: Updating, unless one is on already (then `None`). `voice` is a voice rebuild, whose
/// status the loop then keeps; else it is the loop's own update. Returns the status before, for `release`.
pub fn claim(state: &AppState, voice: bool) -> Option<UpdateStatus> {
    let (before, now) = {
        let mut s = state.update.lock().unwrap();
        // Restart: a build is done and waits for agents, then the process execs it. Another build would replace it.
        if matches!(s.phase, Phase::Updating | Phase::Restart) {
            return None;
        }
        let before = s.clone();
        if voice {
            *s = UpdateStatus { phase: Phase::Updating, current: short(BUILT_FROM), why: Some(VOICE_WHY.into()), since: Some(now_rfc3339()), ..Default::default() };
        } else {
            // Not a failed voice build's error or reason any more.
            s.phase = Phase::Updating;
            s.error = None;
            s.why = None;
        }
        (before, s.clone())
    };
    state.emit(Event::Update { status: serde_json::to_value(now).unwrap_or_default() });
    Some(before)
}

fn now_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// Gives a claimed build back: the status as it was.
pub fn release(state: &AppState, before: UpdateStatus) {
    set(state, |s| *s = before);
}

/// A claimed build that is given back when this is dropped, also when a request is dropped half-way (the client
/// went away), unless `keep`: the build goes on.
pub struct Claimed {
    state: AppState,
    before: Option<UpdateStatus>,
}

impl Claimed {
    pub fn keep(mut self) {
        self.before = None;
    }
}

impl Drop for Claimed {
    fn drop(&mut self) {
        if let Some(before) = self.before.take() {
            release(&self.state, before);
        }
    }
}

/// `claim` for a voice rebuild, given back unless kept.
pub fn claim_voice(state: &AppState) -> Option<Claimed> {
    claim(state, true).map(|before| Claimed { state: state.clone(), before: Some(before) })
}

/// A voice rebuild is building or waits to restart: nothing else touches the status or the build.
fn voice_busy(state: &AppState) -> bool {
    voice_owns(state) && state.update.lock().unwrap().phase != Phase::Error
}

/// A voice rebuild owns the status. While it builds or waits to restart, the loop does nothing; a failed one's
/// error also survives the loop's resets.
fn voice_owns(state: &AppState) -> bool {
    let s = state.update.lock().unwrap();
    s.why.as_deref() == Some(VOICE_WHY) && matches!(s.phase, Phase::Updating | Phase::Restart | Phase::Error)
}

fn running_agents(state: &AppState) -> usize {
    state.rt.lock().unwrap().running.len()
}

/// `path` with the folders winget installs CMake and LLVM into: it changes PATH only for new processes, so a Loft
/// started before the install wouldn't find them for the voice build.
fn with_voice_tools(path: std::ffi::OsString) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = ["CMake", "LLVM"].iter().map(|d| Path::new(r"C:\Program Files").join(d).join("bin")).collect();
    dirs.extend(std::env::split_paths(&path));
    std::env::join_paths(dirs).unwrap_or(path)
}

/// The program the updater runs for `bin`: on Windows the file Loft finds for it (see `sys::find_tool`), since pnpm,
/// corepack and npm are `.cmd` files there, which `Command` doesn't find by their bare name. Elsewhere `bin` itself.
fn tool(bin: &str) -> PathBuf {
    if cfg!(windows) { crate::sys::program(bin) } else { PathBuf::from(bin) }
}

async fn run(dir: &Path, program: &str, args: &[&str]) -> Result<String> {
    run_file(dir, program, &tool(program), args).await
}

/// Runs `file`, the program `program` names.
async fn run_file(dir: &Path, program: &str, file: &Path, args: &[&str]) -> Result<String> {
    let mut cmd = crate::sys::async_command(file);
    cmd.args(args).current_dir(dir).env("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0");
    if cfg!(windows) {
        cmd.env("PATH", with_voice_tools(std::env::var_os("PATH").unwrap_or_default()));
    }
    let out = cmd.output().await?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let lines: Vec<&str> = err.lines().collect();
        // Lead with the first error (cargo ends with hints); else show the tail.
        let start = lines.iter().position(|l| l.starts_with("error")).unwrap_or(lines.len().saturating_sub(6));
        bail!("`{program} {}` failed: {}", args.join(" "), lines[start..].iter().take(6).copied().collect::<Vec<_>>().join("\n"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Upstream commit when it is strictly ahead of the running build and fast-forwardable.
/// Compares against `running` rather than HEAD: a failed build leaves HEAD pulled but the old binary live.
/// `Err` is why the checkout can't be updated, worded for the Update status.
async fn check(root: &Path, running: &str) -> Result<Option<String>, String> {
    let Ok(branch) = run(root, "git", &["symbolic-ref", "--quiet", "--short", "HEAD"]).await else {
        let at = run(root, "git", &["rev-parse", "--short=8", "HEAD"]).await.unwrap_or_default();
        let main = run(root, "git", &["rev-parse", "--abbrev-ref", "origin/HEAD"]).await;
        let main = main.as_deref().ok().and_then(|m| m.strip_prefix("origin/")).unwrap_or("main");
        return Err(format!("Loft's checkout is on commit {at}, not on {main}. Switch it back to {main} to get updates."));
    };
    let Ok(upstream_name) = run(root, "git", &["rev-parse", "--abbrev-ref", "@{u}"]).await else {
        return Err(format!("Loft's checkout is on branch {branch}, which has no upstream. Set one (git branch -u origin/{branch}) or switch back to main to get updates."));
    };
    if let Err(e) = run(root, "git", &["fetch", "--quiet"]).await {
        return Err(format!("Couldn't fetch updates: {e}"));
    }
    let upstream = run(root, "git", &["rev-parse", "@{u}"]).await.map_err(|e| e.to_string())?;
    let local = run(root, "git", &["rev-list", "--count", "@{u}..HEAD"]).await.map_err(|e| e.to_string())?;
    if local != "0" {
        let s = if local == "1" { "" } else { "s" };
        return Err(format!("Loft's checkout has {local} commit{s} on {branch} that aren't on {upstream_name}. Push or drop them to get updates."));
    }
    if upstream == running {
        return Ok(None);
    }
    if run(root, "git", &["merge-base", "--is-ancestor", running, &upstream]).await.is_err() {
        // The running build isn't on the upstream: nothing to fast-forward to.
        return Ok(None);
    }
    Ok(Some(upstream))
}

/// The status while the checkout can't be updated. It clears on the first check that passes.
fn blocked(state: &AppState, head: &str, why: String) {
    set(state, |s| *s = UpdateStatus { phase: Phase::Blocked, current: short(head), why: Some(why), ..Default::default() });
}

/// The pinned pnpm (`packageManager` in frontend/package.json): an installed pnpm, else corepack's, else fetched
/// through `npm exec`. Never plain `npm install`: that would resolve the dependencies fresh, with no lockfile.
/// Keep in step with scripts/frontend-pm.sh. `tool` is where each program is ([`tool`], in tests a folder's).
async fn pnpm(dir: &Path, tool: &(dyn Fn(&str) -> PathBuf + Sync)) -> Result<(&'static str, PathBuf, Vec<String>)> {
    for (program, pre) in [("pnpm", &[][..]), ("corepack", &["pnpm"][..])] {
        let file = tool(program);
        if run_file(dir, program, &file, &[pre, &["--version"]].concat()).await.is_ok() {
            return Ok((program, file, pre.iter().map(|s| s.to_string()).collect()));
        }
    }
    let pkg: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("package.json"))?)?;
    let version = pkg["packageManager"].as_str().and_then(|p| p.strip_prefix("pnpm@")).and_then(|p| p.split('+').next());
    let Some(version) = version.filter(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.')) else {
        bail!("frontend/package.json has no pinned pnpm in `packageManager`");
    };
    Ok(("npm", tool("npm"), ["exec", "--yes", &format!("pnpm@{version}"), "--"].map(String::from).to_vec()))
}

/// Installs the frontend's dependencies from the lockfile and builds it, in `frontend`.
async fn build_frontend(frontend: &Path, tool: &(dyn Fn(&str) -> PathBuf + Sync)) -> Result<()> {
    let (pm, file, pre) = pnpm(frontend, tool).await?;
    let pre: Vec<&str> = pre.iter().map(String::as_str).collect();
    let modules = frontend.join("node_modules");
    if modules.is_dir() && stale_modules(modules.join(".modules.yaml").is_file()) {
        std::fs::remove_dir_all(&modules)?;
    }
    run_file(frontend, pm, &file, &[&pre[..], &["install", "--frozen-lockfile", "--ignore-workspace"]].concat()).await?;
    run_file(frontend, pm, &file, &[&pre[..], &["run", "build"]].concat()).await?;
    Ok(())
}

/// node_modules made by npm: pnpm leaves a `.modules.yaml` there, npm doesn't. pnpm won't reuse npm's without a
/// terminal, and the updater has none, so it starts over.
fn stale_modules(has_modules_yaml: bool) -> bool {
    !has_modules_yaml
}

/// `cargo build` of the backend, with voice (whisper.cpp) when the voice setting is on and CMake and libclang are there
/// (scripts/voice-feature.sh prints the feature flag, or nothing): an update never fails for lack of them.
/// `strict` (a voice rebuild): when the script can't run (no bash, say), the build fails with why, instead of
/// quietly building without the voice the user asked for.
async fn build_backend(root: &Path, strict: bool) -> Result<()> {
    let mut cargo = vec!["build"];
    if !cfg!(debug_assertions) {
        cargo.push("--release");
    }
    let voice = voice_flags(root, strict).await?;
    cargo.extend(voice.split_whitespace());
    let aside = match running_build() {
        Some(exe) if cfg!(windows) => set_aside(&exe).map_err(|e| anyhow::anyhow!("Couldn't set the running build aside: {e}"))?,
        _ => SetAside::default(),
    };
    let built = run(&root.join("backend"), "cargo", &cargo).await;
    // A failed build leaves the running build where a restart finds it.
    aside.restore();
    built.map(drop)
}

async fn voice_flags(root: &Path, strict: bool) -> Result<String> {
    match run(root, "bash", &["scripts/voice-feature.sh"]).await {
        Ok(flags) => Ok(flags),
        Err(e) if strict => Err(e),
        Err(_) => Ok(String::new()),
    }
}

/// Rebuild the backend as it is now (no pull) and restart into it: the voice setting changed, which changes what the
/// build includes. It goes through the update status, so Settings shows it like an update: the caller has `claim`ed
/// it, so the answer to the request already says a build is on. `undo` runs if the build fails, to put the setting
/// back to what the running build has.
pub fn rebuild(state: AppState, root: PathBuf, undo: impl FnOnce(&AppState) + Send + 'static) {
    let head = short(BUILT_FROM);
    tokio::spawn(async move {
        match build_backend(&root, true).await {
            Ok(()) => {
                // Built: the restart waits for running agents, and the status says so.
                let n = running_agents(&state);
                set(&state, |s| *s = UpdateStatus { phase: Phase::Restart, running_agents: n, why: Some(VOICE_WHY.into()), since: Some(now_rfc3339()), ..restart_status(&head, n, None) });
                before_restart(&state, false).await;
                restart(&state);
            }
            Err(e) => {
                tracing::error!("voice rebuild failed: {e:#}");
                undo(&state);
                set(&state, |s| *s = UpdateStatus { phase: Phase::Error, current: head, error: Some(e.to_string()), why: Some(VOICE_WHY.into()), ..Default::default() });
            }
        }
    });
}

async fn install(root: &Path) -> Result<()> {
    run(root, "git", &["pull", "--ff-only", "--quiet"]).await?;
    // Backend first: if it fails, the live frontend bundle stays in step with the running binary.
    build_backend(root, false).await?;
    build_frontend(&root.join("frontend"), &tool).await?;
    // The Herdr UI client, once it was set up: rebuilt so new chat tabs run the new version.
    let herdr = root.join("herdr");
    if herdr.join("target").join("release").join("loft-herdr").is_file()
        && let Err(e) = run(&herdr, "cargo", &["build", "--release", "--quiet"]).await
    {
        tracing::warn!("herdr ui client: {e}");
    }
    // The voice transcriber (spec #493), so `POST /api/voice/transcribe` runs the new version.
    if cfg!(target_os = "macos")
        && let Err(e) = run(&root.join("ios/LoftKit"), "swift", &["build", "-c", "release", "--product", "loft-transcribe"]).await
    {
        tracing::warn!("voice transcriber: {e}");
    }
    Ok(())
}

/// The build this process runs (the signed copy's build on the Mac): what an update replaces.
fn running_build() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|exe| crate::signing::build_of(&exe))
}

/// Where an update sets `exe` aside: `loft.old.exe` beside `loft.exe`.
pub(crate) fn old_of(exe: &Path) -> PathBuf {
    let mut name = exe.file_stem().unwrap_or_default().to_os_string();
    name.push(".old");
    if let Some(ext) = exe.extension() {
        name.push(".");
        name.push(ext);
    }
    exe.with_file_name(name)
}

/// Cargo's other name for `exe`: the file in `deps/` it was hard-linked from (`deps/loft-<hash>.exe`), which the
/// linker writes. Each moves to its own `loft.old.exe`, both names of the one set-aside file.
fn names_of(exe: &Path) -> Vec<PathBuf> {
    let mut names = vec![exe.to_path_buf()];
    let (Some(dir), Some(stem)) = (exe.parent(), exe.file_stem()) else { return names };
    let prefix = format!("{}-", stem.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(dir.join("deps")) else { return names };
    names.extend(
        entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension() == exe.extension() && p.file_stem().is_some_and(|s| s.to_string_lossy().starts_with(&prefix)))
            .filter(|p| crate::sys::same_file(p, exe)),
    );
    names
}

/// The names an update moved aside, as (name, set-aside name).
#[derive(Debug, Default)]
struct SetAside(Vec<(PathBuf, PathBuf)>);

impl SetAside {
    /// Moves back each name the build didn't write again, so a failed build leaves the running build in place.
    fn restore(self) {
        for (name, old) in self.0.into_iter().rev() {
            if !name.exists()
                && let Err(e) = std::fs::rename(&old, &name)
            {
                tracing::warn!("couldn't put {} back: {e}", name.display());
            }
        }
    }
}

/// Renames the running build `exe`, under each of its names, to `loft.old.exe`, replacing what an earlier update
/// left there, so cargo can write the new build. Windows refuses to write or delete a running binary, not to
/// rename it. On an error, what moved is moved back.
fn set_aside(exe: &Path) -> std::io::Result<SetAside> {
    let (mut moved, old_name) = (SetAside::default(), old_of(exe).file_name().unwrap_or_default().to_os_string());
    for name in names_of(exe) {
        let old = name.with_file_name(&old_name);
        if let Err(e) = std::fs::rename(&name, &old) {
            moved.restore();
            return Err(e);
        }
        moved.0.push((name, old));
    }
    Ok(moved)
}

/// Removes what an update set aside beside `exe`. False while a name is still there (in use: Windows won't delete
/// a running binary).
fn remove_set_aside(exe: &Path) -> bool {
    let deps = exe.parent().map(|d| d.join("deps").join(old_of(exe).file_name().unwrap_or_default()));
    let mut gone = true;
    for old in std::iter::once(old_of(exe)).chain(deps) {
        match std::fs::remove_file(&old) {
            Ok(()) => tracing::info!("removed {}", old.display()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => {
                tracing::warn!("couldn't remove {}: {e}", old.display());
                gone = false;
            }
        }
    }
    gone
}

/// Removes the build the last update set aside. Run as Loft starts: the old process has exited by then, but a
/// virus scanner may still hold the file, so it tries for a minute; the daily sweep tries again after that.
pub async fn clear_set_aside() {
    let Some(exe) = running_build() else { return };
    for _ in 0..12 {
        if remove_set_aside(&exe) {
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// The daily sweep's try at a set-aside build that was still in use when Loft started.
pub fn sweep_set_aside() {
    if let Some(exe) = running_build() {
        remove_set_aside(&exe);
    }
}

/// Wait until no agent runs. False if auto-update was turned off meanwhile.
async fn wait_for_idle(state: &AppState) -> bool {
    loop {
        if !state.settings.get().auto_update {
            return false;
        }
        let n = running_agents(state);
        set(state, |s| s.running_agents = n);
        if n == 0 {
            return true;
        }
        tokio::time::sleep(IDLE_POLL).await;
    }
}

/// Once the update is built: waits for agents started by hand during the build (the new build is on disk, so
/// Loft restarts into it even if auto-update was turned off meanwhile), then sweeps unless `retry`: a retry after a
/// failed exec already swept before its first attempt, and sweeping again would walk every workspace and ask GitHub
/// for tickets on each attempt for as long as exec keeps failing.
async fn before_restart(state: &AppState, retry: bool) {
    while running_agents(state) > 0 {
        tokio::time::sleep(IDLE_POLL).await;
    }
    if !retry {
        crate::sweep::run(state, Some("Sweep before update"), None, crate::sweep::IDLE).await;
    }
}

/// One restart attempt with the build on disk: `before_restart`, then `restart`, which only returns when exec
/// failed; the next attempt then waits out the backoff, which doubles.
async fn attempt_restart(state: &AppState, retry_at: &mut Option<std::time::Instant>, backoff: &mut Duration, restart: impl FnOnce(&AppState)) {
    before_restart(state, retry_at.is_some()).await;
    restart(state);
    *retry_at = Some(std::time::Instant::now() + *backoff);
    *backoff = next_backoff(*backoff);
}

fn short(sha: &str) -> String {
    sha.chars().take(7).collect()
}

pub async fn updater(state: AppState, root: PathBuf) {
    let started = SystemTime::now();
    // The commit this process was built from, not the checkout's HEAD: a pull or a build the restart never
    // followed leaves HEAD ahead of the running binary.
    let built = if BUILT_FROM.is_empty() { run(&root, "git", &["rev-parse", "HEAD"]).await.map_err(|e| e.to_string()) } else { Ok(BUILT_FROM.to_string()) };
    // A commit whose build failed, and why; skipped until upstream moves on.
    let mut failed: Option<(String, String)> = None;
    // After a failed exec: when to try again, and how long to wait after the next failure.
    let mut retry_at: Option<std::time::Instant> = None;
    let mut backoff = RESTART_BACKOFF;
    loop {
        // A voice rebuild builds, waits for agents and restarts on its own: not the loop's to touch.
        let owned = voice_owns(&state);
        if voice_busy(&state) {
            tokio::time::sleep(IDLE_POLL).await;
            continue;
        }
        if !state.settings.get().auto_update {
            if !owned {
                set(&state, |s| *s = UpdateStatus::default());
            }
            tokio::time::sleep(OFF_POLL).await;
            continue;
        }
        let head = match &built {
            Ok(h) => h.clone(),
            Err(e) => {
                set(&state, |s| {
                    s.phase = Phase::Error;
                    s.error = Some(e.clone());
                });
                tokio::time::sleep(CHECK_EVERY).await;
                continue;
            }
        };
        if newer_build_on_disk(started) {
            let n = running_agents(&state);
            set(&state, |s| *s = restart_status(&head, n, s.why.take()));
            // Restart by itself once agents are idle, as an update does; `restart` only returns when exec failed.
            if should_restart(n, std::time::Instant::now(), retry_at) {
                attempt_restart(&state, &mut retry_at, &mut backoff, restart).await;
            }
            tokio::time::sleep(IDLE_POLL).await;
            continue;
        }
        let result = check(&root, &head).await;
        // A failed voice build's error stays until a check actually starts an update (which replaces it).
        if voice_owns(&state) && !would_update(&result, failed.as_ref()) {
            tokio::time::sleep(CHECK_EVERY).await;
            continue;
        }
        if let Some(up) = checked(&state, &head, result, failed.as_ref()) {
            if !wait_for_idle(&state).await {
                continue;
            }
            // Not while a voice rebuild took the build meanwhile.
            if claim(&state, false).is_none() {
                continue;
            }
            tracing::info!("updating {} -> {}", short(&head), short(&up));
            match install(&root).await {
                // Only returns when exec failed: the build is on disk now, so the branch above retries it.
                Ok(()) => attempt_restart(&state, &mut retry_at, &mut backoff, restart).await,
                Err(e) => {
                    tracing::error!("update failed: {e:#}");
                    set(&state, |s| {
                        s.phase = Phase::Error;
                        s.error = Some(e.to_string());
                    });
                    failed = Some((up, e.to_string()));
                }
            }
        }
        tokio::time::sleep(CHECK_EVERY).await;
    }
}

/// Whether this check's result starts an update: a commit ahead that hasn't failed to build already.
fn would_update(result: &Result<Option<String>, String>, failed: Option<&(String, String)>) -> bool {
    matches!(result, Ok(Some(up)) if failed.is_none_or(|(f, _)| f != up))
}

/// Sets the status for one check's result, and returns the commit to install. A commit whose build failed isn't
/// installed again: its error shows again, also after the checkout was blocked meanwhile.
fn checked(state: &AppState, head: &str, result: Result<Option<String>, String>, failed: Option<&(String, String)>) -> Option<String> {
    // A voice rebuild claimed the build while the check ran (a fetch takes a while): its status stays.
    if voice_busy(state) {
        return None;
    }
    match result {
        Err(why) => blocked(state, head, why),
        Ok(None) => set(state, |s| *s = UpdateStatus { phase: Phase::UpToDate, current: short(head), ..Default::default() }),
        Ok(Some(up)) => match failed.filter(|(f, _)| *f == up) {
            Some((_, error)) => set(state, |s| {
                *s = UpdateStatus { phase: Phase::Error, current: short(head), latest: Some(short(&up)), error: Some(error.clone()), ..Default::default() }
            }),
            None => {
                set(state, |s| *s = UpdateStatus { phase: Phase::Waiting, current: short(head), latest: Some(short(&up)), ..Default::default() });
                return Some(up);
            }
        },
    }
    None
}

fn next_backoff(b: Duration) -> Duration {
    (b * 2).min(RESTART_BACKOFF_MAX)
}

/// Restart now: no agent runs, and a failed exec's backoff is over.
fn should_restart(running_agents: usize, now: std::time::Instant, retry_at: Option<std::time::Instant>) -> bool {
    running_agents == 0 && retry_at.is_none_or(|t| now >= t)
}

/// The status while a newer build waits on disk. A failed exec's reason stays until a restart works. The loop
/// doesn't check upstream in this phase (the commit it would compare is the old one, so it would rebuild what's
/// already on disk): it restarts when idle, and the new process checks.
fn restart_status(head: &str, running_agents: usize, prev_why: Option<String>) -> UpdateStatus {
    let why = prev_why.filter(|w| w.starts_with("restart failed")).or_else(|| {
        (running_agents > 0).then(|| format!("{running_agents} agent{} running; restarts when they finish", if running_agents == 1 { " is" } else { "s are" }))
    });
    UpdateStatus { phase: Phase::Restart, current: short(head), running_agents, why, ..Default::default() }
}

/// Start the build on disk in this process's place: after an update, the new build, which signs its own copy again
/// (a stale signed copy runs the build first, see signing.rs). Exits with `RESTART_CODE` for a script that runs Loft
/// again, and otherwise `exec`s the build with the same arguments. Returns only when that exec failed: the running
/// build stays up and the status says why.
pub fn restart(state: &AppState) {
    restart_with(state, restarts_by_exit(cfg!(windows), RESTART_BY_EXIT.get().and_then(|v| v.as_deref())), || {
        let exe = std::env::current_exe()?;
        Err(crate::sys::exec(crate::sys::command(crate::signing::build_of(&exe)).args(std::env::args_os().skip(1))))
    });
}

/// `restart`, with how it runs the build (`exec`, which returns only its error) given, so a test can fail it.
fn restart_with(state: &AppState, by_exit: bool, exec: impl FnOnce() -> std::io::Result<std::convert::Infallible>) {
    if by_exit {
        tracing::info!("restarting: exiting with code {RESTART_CODE}");
        std::process::exit(RESTART_CODE)
    }
    tracing::info!("restarting: replacing this process with the build on disk");
    let Err(err) = exec();
    tracing::error!("restart failed: {err}");
    // Stay up on the running build and say why it didn't switch.
    set(state, |s| {
        s.phase = Phase::Restart;
        s.why = Some(format!("restart failed: {err}"));
    });
}

/// The `LOFT_RESTART_BY_EXIT` Loft started with.
static RESTART_BY_EXIT: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();

/// Reads `LOFT_RESTART_BY_EXIT` and takes it out of Loft's environment, so the agents, their shells and their dev
/// servers don't inherit it: a Loft an agent starts from its clone has no script to start it again, and must `exec`.
/// Called first thing in `main`, while Loft has one thread.
pub fn take_restart_by_exit() {
    let _ = RESTART_BY_EXIT.set(std::env::var_os("LOFT_RESTART_BY_EXIT"));
    // SAFETY: no other thread runs yet to read the environment meanwhile.
    unsafe { std::env::remove_var("LOFT_RESTART_BY_EXIT") };
}

/// Whether a restart exits with `RESTART_CODE` rather than `exec`ing: always on Windows, and wherever
/// scripts/run-backend.sh or scripts/run-service.sh run Loft (they set `LOFT_RESTART_BY_EXIT=1`).
fn restarts_by_exit(windows: bool, var: Option<&std::ffi::OsStr>) -> bool {
    windows || var.is_some_and(|v| v == "1")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn the_running_commit_is_the_one_built_in() {
        if super::BUILT_FROM.is_empty() {
            return;
        }
        // Built from a checkout, so the embedded commit is a full sha; it's what `current` shows (7 chars).
        assert_eq!(super::BUILT_FROM.len(), 40, "{:?}", super::BUILT_FROM);
        assert_eq!(super::short(super::BUILT_FROM).len(), 7);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn wake_ups_are_held_until_the_restart_unless_it_failed() {
        let st = crate::tasks::tests::state();
        let phase = |p: super::Phase, why: Option<&str>| {
            *st.update.lock().unwrap() = super::UpdateStatus { phase: p, why: why.map(Into::into), ..Default::default() };
            super::pending(&st)
        };
        assert!(phase(super::Phase::Restart, None));
        assert!(phase(super::Phase::Restart, Some("1 agent is running; restarts when they finish")));
        assert!(!phase(super::Phase::Restart, Some("restart failed: boom")));
        assert!(!phase(super::Phase::UpToDate, None));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_one_build_is_claimed_and_a_release_gives_the_status_back() {
        let st = crate::tasks::tests::state();
        st.update.lock().unwrap().phase = super::Phase::UpToDate;
        let before = super::claim(&st, true).expect("the first claim gets the build");
        assert!(super::claim(&st, true).is_none(), "a second voice request");
        assert!(super::claim(&st, false).is_none(), "the update loop");
        assert_eq!(st.update.lock().unwrap().phase, super::Phase::Updating);
        assert!(st.update.lock().unwrap().since.is_some(), "the build's start is stamped");
        super::release(&st, before);
        assert_eq!(st.update.lock().unwrap().phase, super::Phase::UpToDate);
        assert!(super::claim(&st, false).is_some(), "free again");
        // A build is done and waits for agents to finish: nothing builds over it.
        st.update.lock().unwrap().phase = super::Phase::Restart;
        assert!(super::claim(&st, true).is_none(), "a voice request during the restart wait");
        assert!(super::claim(&st, false).is_none());
        // An update after a failed voice build doesn't wear its error.
        *st.update.lock().unwrap() = super::UpdateStatus { phase: super::Phase::Error, error: Some("boom".into()), why: Some(super::VOICE_WHY.into()), ..Default::default() };
        assert!(super::claim(&st, false).is_some());
        let s = st.update.lock().unwrap().clone();
        assert_eq!((s.error, s.why), (None, None));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_request_gives_its_claim_back_unless_the_build_goes_on() {
        let st = crate::tasks::tests::state();
        st.update.lock().unwrap().phase = super::Phase::UpToDate;
        drop(super::claim_voice(&st).unwrap());
        assert_eq!(st.update.lock().unwrap().phase, super::Phase::UpToDate, "dropped: released");
        super::claim_voice(&st).unwrap().keep();
        assert_eq!(st.update.lock().unwrap().phase, super::Phase::Updating, "kept: the build goes on");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_check_that_ran_while_a_voice_build_was_claimed_leaves_its_status() {
        let st = crate::tasks::tests::state();
        let _claim = super::claim(&st, true).unwrap();
        // A commit is ahead, and the check finishes after the claim.
        assert_eq!(super::checked(&st, "abc1234", Ok(Some("def5678".into())), None), None);
        let s = st.update.lock().unwrap().clone();
        assert_eq!((s.phase, s.why.as_deref()), (super::Phase::Updating, Some(super::VOICE_WHY)));
    }

    #[test]
    fn only_a_commit_to_build_replaces_a_failed_voice_builds_error() {
        let failed = ("bbb".to_string(), "boom".to_string());
        assert!(super::would_update(&Ok(Some("aaa".into())), Some(&failed)));
        assert!(super::would_update(&Ok(Some("bbb".into())), None));
        assert!(!super::would_update(&Ok(Some("bbb".into())), Some(&failed)), "that commit failed already");
        assert!(!super::would_update(&Ok(None), None), "up to date");
        assert!(!super::would_update(&Err("no upstream".into()), None), "blocked");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_loop_leaves_a_voice_rebuilds_status_alone() {
        let st = crate::tasks::tests::state();
        assert!(!super::voice_owns(&st));
        let _ = super::claim(&st, true).unwrap();
        assert!(super::voice_owns(&st), "building");
        st.update.lock().unwrap().phase = super::Phase::Error;
        assert!(super::voice_owns(&st), "failed: the error stays");
        // An update's own error isn't a voice rebuild's.
        *st.update.lock().unwrap() = super::UpdateStatus { phase: super::Phase::Error, ..Default::default() };
        assert!(!super::voice_owns(&st));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_voice_rebuild_fails_when_the_script_cant_run_but_an_update_builds_on() {
        let root = crate::testdir::TempDir::new("voice-flags");
        // No scripts/voice-feature.sh here: bash exits with an error.
        let err = super::voice_flags(&root, true).await.unwrap_err().to_string();
        assert!(err.contains("voice-feature.sh"), "{err}");
        assert_eq!(super::voice_flags(&root, false).await.unwrap(), "");
    }

    /// The script reads the voice setting from `.loft/settings.json` under the checkout; the backend writes it where
    /// its Store says. They must be the same file, or turning voice on in Settings builds nothing.
    #[cfg(unix)]
    #[test]
    fn the_script_reads_the_setting_where_the_backend_writes_it() {
        let root = crate::testdir::TempDir::new("voice-path");
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::create_dir_all(root.join("fakebin")).unwrap();
        std::fs::copy(Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts/voice-feature.sh"), root.join("scripts/voice-feature.sh")).unwrap();
        // The script never builds voice on a Mac; pretend this is Linux.
        std::fs::write(root.join("fakebin/uname"), "#!/bin/sh\necho Linux\n").unwrap();
        std::fs::set_permissions(root.join("fakebin/uname"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        // main.rs: the data folder is `<root>/.loft`.
        let data = root.join(".loft");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(root.join("projects")).unwrap();
        std::fs::write(data.join("settings.json"), serde_json::json!({ "projects_dir": root.join("projects") }).to_string()).unwrap();
        let store = crate::settings::Store::load(&data).unwrap();
        let mut s = store.get();
        s.voice = true;
        store.save(s).unwrap();
        let out = crate::sys::command("bash")
            .arg("scripts/voice-feature.sh")
            .current_dir(&*root)
            .env("PATH", format!("{}:/usr/bin:/bin", root.join("fakebin").display()))
            .output()
            .unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        // On: either the flag (tools here) or the line that says the tools aren't. Off would print nothing.
        assert!(text.contains("--features whisper") || text.contains("Voice is on"), "the script didn't see the setting: {text:?}");
    }

    #[test]
    fn the_restart_status_says_what_it_waits_for() {
        assert_eq!(super::restart_status("abcdef012", 0, None).why, None);
        assert_eq!(super::restart_status("abcdef012", 1, None).why.unwrap(), "1 agent is running; restarts when they finish");
        assert!(super::restart_status("abcdef012", 2, None).why.unwrap().starts_with("2 agents are"));
    }

    #[test]
    fn a_failed_restart_keeps_its_reason_across_loop_ticks() {
        let failed = Some("restart failed: boom".to_string());
        assert_eq!(super::restart_status("abcdef012", 2, failed.clone()).why, failed);
        assert_eq!(super::restart_status("abcdef012", 0, None).why, None);
        assert!(super::restart_status("abcdef012", 1, Some("1 agent is running".into())).why.unwrap().starts_with("1 agent is"));
    }

    #[test]
    fn a_restart_waits_for_idle_and_for_its_backoff() {
        use std::time::Instant;
        let now = Instant::now();
        assert!(!super::should_restart(1, now, None));
        assert!(super::should_restart(0, now, None));
        assert!(!super::should_restart(0, now, Some(now + std::time::Duration::from_secs(5))));
        assert!(super::should_restart(0, now, Some(now)));
        assert!(!super::should_restart(2, now, Some(now)));
    }

    #[test]
    fn the_restart_backoff_doubles_up_to_its_cap() {
        let mut b = super::RESTART_BACKOFF;
        let mut seen = vec![b.as_secs()];
        for _ in 0..6 {
            b = super::next_backoff(b);
            seen.push(b.as_secs());
        }
        assert_eq!(seen, [30, 60, 120, 240, 480, 600, 600]);
    }

    /// Outside a script that starts Loft again, a failed exec leaves Loft up: `restart` returns, and the status says
    /// why, without holding wake-ups.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_exec_keeps_loft_up_and_says_why() {
        let st = crate::tasks::tests::state();
        *st.update.lock().unwrap() = super::UpdateStatus { phase: super::Phase::Restart, ..Default::default() };
        super::restart_with(&st, false, || Err(std::io::Error::other("boom")));
        let s = st.update.lock().unwrap().clone();
        assert_eq!((s.phase, s.why.as_deref()), (super::Phase::Restart, Some("restart failed: boom")));
        assert!(!super::pending(&st));
    }

    #[test]
    fn a_restart_execs_unless_windows_or_a_script_starts_loft_again() {
        use std::ffi::OsStr;
        assert!(!super::restarts_by_exit(false, None));
        assert!(!super::restarts_by_exit(false, Some(OsStr::new("0"))));
        assert!(super::restarts_by_exit(false, Some(OsStr::new("1"))));
        assert!(super::restarts_by_exit(true, None));
        assert!(super::restarts_by_exit(true, Some(OsStr::new("1"))));
    }

    /// Runs `restart` in a copy of this test binary, since it ends the process: started as run-backend.sh starts
    /// Loft, it takes the variable out of its environment (exit 1 if not) and exits with the restart code.
    #[test]
    fn a_restart_exits_with_the_restart_code() {
        if std::env::var_os("LOFT_TEST_RESTART").is_some() {
            super::take_restart_by_exit();
            if std::env::var_os("LOFT_RESTART_BY_EXIT").is_some() {
                std::process::exit(1);
            }
            super::restart(&crate::tasks::tests::state());
        }
        let status = crate::sys::command(std::env::current_exe().unwrap())
            .args(["--exact", "updater::tests::a_restart_exits_with_the_restart_code", "--test-threads=1"])
            .env("LOFT_TEST_RESTART", "1")
            .env("LOFT_RESTART_BY_EXIT", "1")
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(super::RESTART_CODE));
    }

    /// The scripts that start Loft again keep their own copy of the code, and tell Loft they do.
    #[test]
    fn the_restart_scripts_use_the_restart_code_and_say_so() {
        for script in ["run-backend.sh", "run-service.sh"] {
            let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../scripts").join(script)).unwrap();
            assert!(text.contains(&format!("\nRESTART_CODE={}\n", super::RESTART_CODE)), "{script}");
            assert!(text.contains("\nexport LOFT_RESTART_BY_EXIT=1\n"), "{script}");
        }
    }

    /// Fakes in `dir` for the scripts that run Loft: a `cargo` that logs its args to `built` and exits with `build`,
    /// Loft's builds at `release/loft` and `debug/loft` (CARGO_TARGET_DIR points at `dir`) that log
    /// `LOFT_RESTART_BY_EXIT` and their args to `runs` and then run `loft`, a `pnpm` whose `run dev` writes its pid to
    /// `vite` and sleeps, and a `node`. Returns the PATH that finds them first.
    #[cfg(unix)]
    fn fakes(dir: &std::path::Path, build: i32, loft: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let d = dir.display();
        let run = format!("echo \"$LOFT_RESTART_BY_EXIT $*\" >> '{d}/runs'\n{loft}");
        for (file, body) in [
            ("cargo", format!("echo \"$*\" >> '{d}/built'\nexit {build}")),
            ("release/loft", run.clone()),
            ("debug/loft", run),
            ("pnpm", format!("[ \"$1\" != --version ] || echo 10.0.0\n[ \"$*\" != 'run dev' ] || {{ echo $$ > '{d}/vite'; exec sleep 30; }}")),
            ("node", String::new()),
        ] {
            std::fs::create_dir_all(dir.join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.join(file), format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(dir.join(file), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        format!("{d}:{}", std::env::var("PATH").unwrap_or_default())
    }

    /// The repo's `script`, run with the fakes in `dir` and the given args.
    #[cfg(unix)]
    fn script(dir: &std::path::Path, path: &str, script: &str, args: &[&str]) -> std::process::Command {
        use std::os::unix::process::CommandExt;
        let mut cmd = crate::sys::command("bash");
        cmd.arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(script)).args(args);
        cmd.env("PATH", path).env("CARGO_TARGET_DIR", dir).env_remove("LOFT_RESTART_BY_EXIT");
        cmd.stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        // dev.sh stops its whole process group on the way out: its own, not this test's.
        cmd.process_group(0);
        cmd
    }

    /// start.sh's loop with a cargo that exits with `build` and a Loft that exits with the given codes in turn: the
    /// args cargo got, how many times Loft ran, the `LOFT_RESTART_BY_EXIT` and args it got, and the script's own exit
    /// code.
    #[cfg(unix)]
    fn run_backend(build: i32, codes: &[i32]) -> (String, usize, String, Option<i32>) {
        let dir = crate::testdir::TempDir::new("run-backend");
        let codes = codes.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
        let path = fakes(&dir, build, &format!("n=$(wc -l < '{}/runs')\nset -- {codes}\nshift $((n - 1))\nexit \"$1\"", dir.display()));
        let status = script(&dir, &path, "scripts/run-backend.sh", &["--release"]).status().unwrap();
        let (cargo, runs) = (read(dir.join("built")), read(dir.join("runs")));
        (cargo, runs.lines().count(), runs.lines().next().unwrap_or_default().to_string(), status.code())
    }

    #[cfg(unix)]
    #[test]
    fn start_sh_runs_loft_again_after_a_restart_and_ends_on_any_other_exit() {
        let code = super::RESTART_CODE;
        let built = "build --release\n".to_string();
        assert_eq!(run_backend(0, &[code, code, 0]), (built.clone(), 3, "1 ".into(), Some(0)), "built once, then run as built");
        assert_eq!(run_backend(0, &[1]), (built.clone(), 1, "1 ".into(), Some(1)), "an error ends it instead of restarting");
        assert_eq!(run_backend(0, &[code, 101, 0, 0]), (built.clone(), 2, "1 ".into(), Some(101)));
        assert_eq!(run_backend(101, &[0]), (built, 1, "1 ".into(), Some(0)), "a build that fails runs the build on disk");
    }

    /// A release build that fails with no build on disk, and dev.sh's debug build that fails, end the script.
    #[cfg(unix)]
    #[test]
    fn a_build_that_fails_ends_start_sh_without_a_build_on_disk_and_always_ends_dev_builds() {
        for (args, remove) in [(&["--release"][..], "release/loft"), (&[][..], "")] {
            let dir = crate::testdir::TempDir::new("run-backend");
            let path = fakes(&dir, 101, "exit 0");
            if !remove.is_empty() {
                std::fs::remove_file(dir.join(remove)).unwrap();
            }
            let status = script(&dir, &path, "scripts/run-backend.sh", args).status().unwrap();
            assert_eq!((status.code(), read(dir.join("runs"))), (Some(101), String::new()), "{args:?}");
        }
    }

    #[cfg(unix)]
    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// Whether `f` holds within 20 seconds.
    #[cfg(unix)]
    fn soon(mut f: impl FnMut() -> bool) -> bool {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !f() {
            if std::time::Instant::now() > until {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        true
    }

    /// Starts the repo's `name` (start.sh or dev.sh) with a Loft that keeps running, sends the script (only its own
    /// process, as `kill <pid>` does) `signal` once Loft is up, and returns its exit code. Fails unless Loft, and
    /// dev.sh's Vite, are gone by then.
    #[cfg(unix)]
    fn stopped(name: &str, signal: i32) -> Option<i32> {
        let dir = crate::testdir::TempDir::new("stopped");
        let path = fakes(&dir, 0, &format!("echo $$ > '{}/loft-pid'\nexec sleep 30", dir.display()));
        let mut child = script(&dir, &path, name, &[]).spawn().unwrap();
        let pid = |file: &str| read(dir.join(file)).trim().parse::<i32>().unwrap_or(0);
        let started = soon(|| pid("loft-pid") > 0 && (name != "dev.sh" || pid("vite") > 0));
        unsafe { libc::kill(child.id() as i32, signal) };
        let mut status = None;
        let ended = soon(|| {
            status = child.try_wait().unwrap();
            status.is_some()
        });
        if !ended {
            let _ = child.kill();
        }
        for file in ["loft-pid", "vite"] {
            if pid(file) > 0 && !soon(|| !alive(pid(file))) {
                unsafe { libc::kill(pid(file), libc::SIGKILL) };
                panic!("{name}: {file} still runs after signal {signal}");
            }
        }
        assert!(started && ended, "{name}: started {started}, ended {ended}");
        status.unwrap().code()
    }

    #[cfg(unix)]
    #[test]
    fn sigterm_or_sigint_stop_loft_and_end_start_sh_and_dev_sh() {
        assert_eq!(stopped("start.sh", libc::SIGTERM), Some(143));
        assert_eq!(stopped("start.sh", libc::SIGINT), Some(130));
        assert_eq!(stopped("dev.sh", libc::SIGTERM), Some(143));
        assert_eq!(stopped("dev.sh", libc::SIGINT), Some(130));
    }

    /// A cargo output folder: `release/loft.exe`, hard-linked from `release/deps/loft-abc.exe` as cargo leaves it, and
    /// another build's `deps/loft-def.exe`.
    fn cargo_output(tmp: &std::path::Path) -> std::path::PathBuf {
        let release = tmp.join("release");
        std::fs::create_dir_all(release.join("deps")).unwrap();
        std::fs::write(release.join("deps/loft-abc.exe"), "running").unwrap();
        std::fs::hard_link(release.join("deps/loft-abc.exe"), release.join("loft.exe")).unwrap();
        std::fs::write(release.join("deps/loft-def.exe"), "other build").unwrap();
        std::fs::write(release.join("deps/libloft-abc.rlib"), "lib").unwrap();
        release.join("loft.exe")
    }

    fn read(p: std::path::PathBuf) -> String {
        std::fs::read_to_string(p).unwrap_or_default()
    }

    #[test]
    fn an_update_sets_the_running_build_aside_as_loft_old_under_both_its_names() {
        let tmp = crate::testdir::TempDir::new("set-aside");
        let exe = cargo_output(&tmp);
        let release = exe.parent().unwrap().to_path_buf();
        // What the last update set aside, if it was never removed: replaced, so there's only ever one.
        std::fs::write(release.join("loft.old.exe"), "older").unwrap();
        let aside = super::set_aside(&exe).unwrap();
        assert!(!exe.exists() && !release.join("deps/loft-abc.exe").exists(), "cargo can write both names");
        assert_eq!(read(release.join("loft.old.exe")), "running");
        assert_eq!(read(release.join("deps/loft.old.exe")), "running");
        assert_eq!(read(release.join("deps/loft-def.exe")), "other build", "another build's binary stays");
        assert_eq!(read(release.join("deps/libloft-abc.rlib")), "lib");
        // A build that worked wrote both names again: nothing goes back.
        std::fs::write(release.join("deps/loft-abc.exe"), "new").unwrap();
        std::fs::write(&exe, "new").unwrap();
        aside.restore();
        assert_eq!(read(exe.clone()), "new");
        assert_eq!(read(release.join("loft.old.exe")), "running");
        let olds = std::fs::read_dir(&release).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".old")).count();
        assert_eq!(olds, 1);
    }

    #[test]
    fn a_failed_build_puts_the_running_build_back() {
        let tmp = crate::testdir::TempDir::new("set-aside");
        let exe = cargo_output(&tmp);
        let release = exe.parent().unwrap().to_path_buf();
        super::set_aside(&exe).unwrap().restore();
        assert_eq!(read(exe.clone()), "running", "a restart runs the build that was running");
        assert_eq!(read(release.join("deps/loft-abc.exe")), "running");
        assert!(crate::sys::same_file(&exe, &release.join("deps/loft-abc.exe")));
        assert!(!release.join("loft.old.exe").exists() && !release.join("deps/loft.old.exe").exists());
    }

    #[test]
    fn the_new_loft_removes_the_set_aside_build() {
        let tmp = crate::testdir::TempDir::new("set-aside");
        let exe = cargo_output(&tmp);
        let release = exe.parent().unwrap().to_path_buf();
        super::set_aside(&exe).unwrap();
        std::fs::write(&exe, "new").unwrap();
        assert!(super::remove_set_aside(&exe));
        assert!(!release.join("loft.old.exe").exists() && !release.join("deps/loft.old.exe").exists());
        assert_eq!(read(exe.clone()), "new");
        assert!(super::remove_set_aside(&exe), "nothing left to remove");
    }

    /// Stands in for a running Loft in the Windows test below.
    #[test]
    fn a_running_build() {
        if std::env::var_os("LOFT_TEST_RUNNING_BUILD").is_some() {
            std::thread::sleep(std::time::Duration::from_secs(120));
        }
    }

    /// Windows itself: a running binary can't be written over or deleted, but set aside it can, and it's removed
    /// once it has exited.
    #[cfg(windows)]
    #[test]
    fn on_windows_a_running_build_is_set_aside_written_over_and_removed_once_it_exits() {
        let tmp = crate::testdir::TempDir::new("set-aside-running");
        let exe = cargo_output(&tmp);
        let release = exe.parent().unwrap().to_path_buf();
        std::fs::remove_file(&exe).unwrap();
        std::fs::remove_file(release.join("deps/loft-abc.exe")).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), release.join("deps/loft-abc.exe")).unwrap();
        std::fs::hard_link(release.join("deps/loft-abc.exe"), &exe).unwrap();
        let mut child = crate::sys::command(&exe)
            .args(["--exact", "updater::tests::a_running_build", "--test-threads=1"])
            .env("LOFT_TEST_RUNNING_BUILD", "1")
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_secs(1));
        assert!(std::fs::write(release.join("deps/loft-abc.exe"), "new").is_err(), "Windows refuses to write a running binary");
        super::set_aside(&exe).unwrap();
        std::fs::write(release.join("deps/loft-abc.exe"), "new").unwrap();
        std::fs::write(&exe, "new").unwrap();
        assert!(!super::remove_set_aside(&exe), "still running: left for the sweep");
        // Windows may let one name of the running file go, never both.
        assert!(release.join("loft.old.exe").exists() || release.join("deps/loft.old.exe").exists());
        child.kill().unwrap();
        child.wait().unwrap();
        // The process can take a moment to let go of its file.
        let gone = (0..20).any(|_| super::remove_set_aside(&exe) || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            false
        });
        assert!(gone);
        assert!(!release.join("loft.old.exe").exists() && !release.join("deps/loft.old.exe").exists());
        assert_eq!(read(exe), "new");
    }

    #[test]
    fn a_build_made_after_start_is_a_newer_build() {
        use std::time::{Duration, SystemTime};
        assert!(!super::newer_build_on_disk(SystemTime::now() + Duration::from_secs(3600)));
        assert!(super::newer_build_on_disk(SystemTime::UNIX_EPOCH));
    }

    #[test]
    fn node_modules_made_by_npm_is_stale() {
        assert!(super::stale_modules(false));
        assert!(!super::stale_modules(true));
    }

    /// The frontend step finds pnpm, else corepack, else npm the way Loft finds tools, and runs it: on Windows each is
    /// a `.cmd` file (as npm installs them), elsewhere a script. The fakes log what they're run with.
    #[tokio::test]
    async fn the_frontend_builds_with_pnpm_corepack_or_npm_installed_as_cmd_files() {
        let dir = crate::testdir::for_this_test("updater-frontend-tools");
        let (bin, frontend) = (dir.join("bin"), dir.join("frontend"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&frontend).unwrap();
        std::fs::write(frontend.join("package.json"), r#"{"packageManager":"pnpm@9.1.0+sha512.abc"}"#).unwrap();
        let fake = |name: &str| {
            if cfg!(windows) {
                std::fs::write(bin.join(format!("{name}.cmd")), format!("@echo off\r\n>>\"%~dp0log.txt\" echo {name} %*\r\n")).unwrap();
            } else {
                std::fs::write(bin.join(name), format!("#!/bin/sh\necho \"{name} $*\" >> \"$(dirname \"$0\")/log.txt\"\n")).unwrap();
                crate::owner_only::executable(&bin.join(name)).unwrap();
            }
        };
        let remove = |name: &str| std::fs::remove_file(bin.join(if cfg!(windows) { format!("{name}.cmd") } else { name.to_string() })).unwrap();
        // Only the test's folder, so a pnpm on this machine isn't found instead.
        let path = std::env::join_paths([&bin]).unwrap();
        let tool = |b: &str| crate::sys::find_tool_on(b, Some(path.clone())).unwrap_or_else(|| dir.join("missing").join(b));
        let log = || {
            let text = std::fs::read_to_string(bin.join("log.txt")).unwrap_or_default();
            std::fs::remove_file(bin.join("log.txt")).ok();
            text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n")
        };
        for name in ["pnpm", "corepack", "npm"] {
            fake(name);
        }
        super::build_frontend(&frontend, &tool).await.unwrap();
        assert_eq!(log(), "pnpm --version\npnpm install --frozen-lockfile --ignore-workspace\npnpm run build");
        remove("pnpm");
        super::build_frontend(&frontend, &tool).await.unwrap();
        assert_eq!(log(), "corepack pnpm --version\ncorepack pnpm install --frozen-lockfile --ignore-workspace\ncorepack pnpm run build");
        remove("corepack");
        super::build_frontend(&frontend, &tool).await.unwrap();
        assert_eq!(log(), "npm exec --yes pnpm@9.1.0 -- install --frozen-lockfile --ignore-workspace\nnpm exec --yes pnpm@9.1.0 -- run build");
    }

    use std::time::{Duration, SystemTime};

    #[tokio::test(flavor = "multi_thread")]
    async fn an_update_sweeps_before_restarting() {
        let st = crate::tasks::tests::state();
        let a = crate::tasks::tests::agent(&st, "Worker");
        let ws = crate::agents::workspace(&st, &a.id);
        // A real clone: the sweep asks git whether it tracks the folder.
        std::fs::create_dir_all(ws.join("loft")).unwrap();
        assert!(crate::sys::command("git").arg("-C").arg(ws.join("loft")).args(["init", "-q"]).env("GIT_CONFIG_GLOBAL", "/dev/null").status().unwrap().success());
        std::fs::write(ws.join("loft/Cargo.toml"), "").unwrap();
        std::fs::create_dir_all(ws.join("loft/target/debug")).unwrap();
        std::fs::write(ws.join("loft/target/debug/app"), "x").unwrap();
        // Untouched for 4 days.
        let then = SystemTime::now() - Duration::from_secs(4 * 24 * 60 * 60);
        for p in ["loft/Cargo.toml", "loft/target/debug/app", "loft/target", "loft/.git", "loft"] {
            crate::testdir::set_modified(&ws.join(p), then);
        }
        super::before_restart(&st, false).await;
        assert!(!ws.join("loft/target").exists(), "the update restarted with its build output");
        assert!(st.rt.lock().unwrap().clean.at.is_some());
    }

    /// Only the first attempt sweeps: retries after a failed exec restart without walking the workspaces again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_retry_after_a_failed_exec_doesnt_sweep_again() {
        let st = crate::tasks::tests::state();
        let (mut retry_at, mut backoff) = (None, super::RESTART_BACKOFF);
        let fail = |st: &crate::state::AppState| super::restart_with(st, false, || Err(std::io::Error::other("boom")));
        let mut sweeps = 0;
        for _ in 0..3 {
            st.rt.lock().unwrap().clean.at = None;
            super::attempt_restart(&st, &mut retry_at, &mut backoff, fail).await;
            sweeps += st.rt.lock().unwrap().clean.at.is_some() as usize;
        }
        assert_eq!(sweeps, 1);
        assert_eq!(backoff, super::RESTART_BACKOFF * 8);
        assert!(retry_at.is_some());
        assert_eq!(st.update.lock().unwrap().why.as_deref(), Some("restart failed: boom"));
    }

    /// Runs git in `dir` without the user's config; returns stdout.
    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let out = crate::sys::command("git").arg("-C").arg(dir).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"]).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A bare origin with one commit on main and a clone of it; returns (tempdir, clone, head sha).
    fn checkout() -> (crate::testdir::TempDir, std::path::PathBuf, String) {
        let tmp = crate::testdir::TempDir::new("updater");
        let (origin, clone) = (tmp.join("origin.git"), tmp.join("loft"));
        git(&tmp, &["init", "-q", "--bare", origin.to_str().unwrap()]);
        git(&tmp, &["clone", "-q", origin.to_str().unwrap(), clone.to_str().unwrap()]);
        git(&clone, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&clone, &["push", "-q", "-u", "origin", "main"]);
        git(&clone, &["remote", "set-head", "origin", "main"]);
        let head = git(&clone, &["rev-parse", "HEAD"]);
        (tmp, clone, head)
    }

    /// One check of `clone`, applied as the loop applies it, read back through GET /api/update.
    async fn status(clone: &std::path::Path, head: &str) -> serde_json::Value {
        let st = crate::tasks::tests::state();
        status_in(&st, clone, head, None).await
    }

    async fn status_in(st: &crate::state::AppState, clone: &std::path::Path, head: &str, failed: Option<&(String, String)>) -> serde_json::Value {
        super::checked(st, head, super::check(clone, head).await, failed);
        crate::api::update_status(axum::extract::State(st.clone())).await.0
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_build_shows_its_error_again_once_the_checkout_is_back_on_main() {
        let (tmp, clone, head) = checkout();
        let other = tmp.join("other");
        git(&tmp, &["clone", "-q", tmp.join("origin.git").to_str().unwrap(), other.to_str().unwrap()]);
        git(&other, &["commit", "-q", "--allow-empty", "-m", "two"]);
        git(&other, &["push", "-q"]);
        // The build of the upstream commit failed; then the checkout went detached, then back on main.
        let failed = (git(&other, &["rev-parse", "HEAD"]), "`cargo build` failed: error[E0425]".to_string());
        let st = crate::tasks::tests::state();
        git(&clone, &["checkout", "-q", "--detach", &head]);
        assert_eq!(status_in(&st, &clone, &head, Some(&failed)).await["phase"], "blocked");
        git(&clone, &["switch", "-q", "main"]);
        let s = status_in(&st, &clone, &head, Some(&failed)).await;
        assert_eq!(s["phase"], "error", "{s}");
        assert_eq!(s["error"], failed.1);
        assert_eq!(s["why"], serde_json::Value::Null);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_detached_checkout_says_which_commit_its_on_and_to_switch_back_to_main() {
        let (_tmp, clone, head) = checkout();
        git(&clone, &["checkout", "-q", "--detach", &head]);
        let s = status(&clone, &head).await;
        assert_eq!(s["phase"], "blocked");
        assert_eq!(s["why"], format!("Loft's checkout is on commit {}, not on main. Switch it back to main to get updates.", &head[..8]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_with_no_upstream_says_so() {
        let (_tmp, clone, head) = checkout();
        git(&clone, &["switch", "-q", "-c", "scratch"]);
        let s = status(&clone, &head).await;
        assert_eq!(s["phase"], "blocked");
        assert!(s["why"].as_str().unwrap().starts_with("Loft's checkout is on branch scratch, which has no upstream."), "{s}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn local_commits_not_on_the_upstream_say_how_many() {
        let (_tmp, clone, head) = checkout();
        git(&clone, &["commit", "-q", "--allow-empty", "-m", "local"]);
        git(&clone, &["commit", "-q", "--allow-empty", "-m", "local 2"]);
        let s = status(&clone, &head).await;
        assert_eq!(s["phase"], "blocked");
        assert_eq!(s["why"], "Loft's checkout has 2 commits on main that aren't on origin/main. Push or drop them to get updates.");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_fetch_says_it_couldnt_fetch() {
        let (tmp, clone, head) = checkout();
        std::fs::rename(tmp.join("origin.git"), tmp.join("gone.git")).unwrap();
        let s = status(&clone, &head).await;
        assert_eq!(s["phase"], "blocked");
        assert!(s["why"].as_str().unwrap().starts_with("Couldn't fetch updates:"), "{s}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn updates_resume_once_the_checkout_is_back_on_main() {
        let (tmp, clone, head) = checkout();
        git(&clone, &["checkout", "-q", "--detach", &head]);
        assert_eq!(status(&clone, &head).await["phase"], "blocked");
        git(&clone, &["switch", "-q", "main"]);
        assert_eq!(status(&clone, &head).await["phase"], "up_to_date");
        // A newer commit on origin is picked up again.
        let other = tmp.join("other");
        git(&tmp, &["clone", "-q", tmp.join("origin.git").to_str().unwrap(), other.to_str().unwrap()]);
        git(&other, &["commit", "-q", "--allow-empty", "-m", "two"]);
        git(&other, &["push", "-q"]);
        let s = status(&clone, &head).await;
        assert_eq!(s["phase"], "waiting");
        assert_eq!(s["latest"], git(&other, &["rev-parse", "--short=7", "HEAD"]));
    }
}
