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
/// How long a switch's fetch may take before it's given up on.
const FETCH_TIMEOUT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 30 });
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
    /// A newer commit on a branch other than origin's default (Update from): it installs only on the user's click,
    /// "Update to <latest>" (`POST /api/update/install`).
    Available,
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
    /// The branch Loft follows: Update from in Settings, else the one the checkout is on (none when detached).
    pub branch: Option<String>,
    /// Short sha of the upstream commit, when it is ahead.
    pub latest: Option<String>,
    /// For "available": its full sha, which the Update click sends back.
    pub latest_sha: Option<String>,
    /// For "available": the subject line of the commit it offers.
    pub subject: Option<String>,
    /// Whether each new commit on `branch` waits for the user's click ([`asks`]), for Settings' note.
    pub asks: bool,
    /// origin's default branch, which updates by itself, for Settings' note.
    pub default_branch: Option<String>,
    pub running_agents: usize,
    pub error: Option<String>,
    /// Why a restart hasn't happened, e.g. "2 agents are running", or why the checkout can't update.
    pub why: Option<String>,
    /// A voice rebuild: when the build, then the restart, began (RFC 3339), so a dialog opened later shows the true time.
    pub since: Option<String>,
    /// What the restart waits for once its build is on disk, while it sweeps or waits for a sweep or clean.
    pub before_restart: Option<Held>,
    /// New runs held while the built update waits for the running ones to end: they start after the restart (#1131).
    pub held_runs: usize,
    /// For "updating": the step the update is on ("Pulling develop", "Building backend"), and since when (RFC 3339).
    pub step: Option<String>,
    pub step_since: Option<String>,
}

/// A restart held by a sweep, a clean or runs: which, and since when (RFC 3339).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Held {
    pub what: HeldBy,
    pub since: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HeldBy {
    /// The update's own sweep, "Sweep before update".
    Sweeping,
    /// A sweep that was already running.
    Sweep,
    /// A clean the user started.
    Clean,
    /// Agent runs; `running_agents` says how many.
    Runs,
}

/// How long a full sweep (daily or before an update) spares the next update its own.
const SWEPT_RECENTLY: Duration = Duration::from_secs(24 * 60 * 60);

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
            *s = UpdateStatus { phase: Phase::Updating, current: short(BUILT_FROM), why: Some(VOICE_WHY.into()), since: Some(now_rfc3339()), ..followed(&s) };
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

/// No step: the update's install ended (built, failed, or its task panicked).
fn clear_step(s: &mut UpdateStatus) {
    s.step = None;
    s.step_since = None;
}

/// Clears the step when dropped: after install returns, and also when it panics, so no step is left ticking.
struct ClearStep(AppState);

impl Drop for ClearStep {
    fn drop(&mut self) {
        set(&self.0, clear_step);
    }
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
    // Killed when its caller gives up on it (a fetch's timeout, a request the client left).
    cmd.args(args).current_dir(dir).env("COREPACK_ENABLE_DOWNLOAD_PROMPT", "0").kill_on_drop(true);
    if cfg!(windows) {
        cmd.env("PATH", with_voice_tools(std::env::var_os("PATH").unwrap_or_default()));
    }
    let out = cmd.output().await?;
    if !out.status.success() {
        // tsc and some others write their errors to stdout: that, when stderr says nothing.
        let err = if out.stderr.trim_ascii().is_empty() { String::from_utf8_lossy(&out.stdout) } else { String::from_utf8_lossy(&out.stderr) };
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
/// `from` is Update from in Settings: while the checkout is on another branch, the update is the switch to it.
async fn check(root: &Path, running: &str, from: &str) -> Result<Option<String>, String> {
    let branch = on_branch(root).await;
    if !from.is_empty() && branch.as_deref() != Some(from) {
        let tip = can_switch(root, from).await?;
        if tip != running {
            return Ok(Some(tip));
        }
        // origin's tip is the running build: only the branch name changes, so the checkout switches now (its files
        // stay the same), with no build or restart.
        switch_to(root, from, &tip).await.map_err(|e| e.to_string())?;
        return Ok(None);
    }
    let Some(branch) = branch else {
        let at = run(root, "git", &["rev-parse", "--short=8", "HEAD"]).await.unwrap_or_default();
        let main = default_branch(root).await;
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
        // The running build isn't on the upstream: nothing to fast-forward to. Unless the user chose this branch: the
        // switch went back to an older build, or its build failed (whose error then shows again).
        return Ok((branch == from).then_some(upstream));
    }
    Ok(Some(upstream))
}

/// origin's default branch ("main" when origin/HEAD isn't set).
async fn default_branch(root: &Path) -> String {
    let main = run(root, "git", &["rev-parse", "--abbrev-ref", "origin/HEAD"]).await;
    main.ok().and_then(|m| m.strip_prefix("origin/").map(String::from)).unwrap_or_else(|| "main".into())
}

/// Whether each new commit on `branch` (the one Loft follows) waits for the user's click: it does on a branch other
/// than origin's default (`default`), whose code wasn't reviewed for it, also when Update from is empty and the
/// checkout stays on such a branch. Not when detached, which can't update.
fn asks(branch: Option<&str>, default: &str) -> bool {
    branch.is_some_and(|b| !b.is_empty() && b != default)
}

/// The subject line of the commit a check found, for Settings, when it waits for the user's click; `None` when it
/// installs by itself.
async fn ask(root: &Path, branch: Option<&str>, default: &str, result: &Result<Option<String>, String>) -> Option<String> {
    let Ok(Some(up)) = result else { return None };
    if !asks(branch, default) {
        return None;
    }
    Some(run(root, "git", &["log", "-1", "--format=%s", up]).await.unwrap_or_default())
}

/// A status with only what the last check found about the branch Loft follows, which a voice rebuild's phases keep
/// (Settings' "Loft stays on" note reads them).
fn followed(s: &UpdateStatus) -> UpdateStatus {
    UpdateStatus { branch: s.branch.clone(), asks: s.asks, default_branch: s.default_branch.clone(), ..Default::default() }
}

/// How many offered commits [`Click`] keeps.
const SEEN: usize = 20;

/// The update an Update click is about: the commit the status offers, and the one the user clicked or chose in
/// Update from (full shas). Only the approved commit of a branch other than the default is installed.
#[derive(Debug, Default)]
pub struct Click {
    offered: Option<String>,
    approved: Option<String>,
    /// The last [`SEEN`] commits the status offered, so a click on an older one says the branch moved on.
    seen: Vec<String>,
}

/// The user chose `sha` (Update from saved, whose switch counts as the click for the branch's commit then).
pub fn approve(state: &AppState, sha: &str) {
    state.rt.lock().unwrap().update_click.approved = Some(sha.to_string());
}

/// The user's click on "Update to <sha>": installs the commit the status offers if `sha` (its full sha, in any case)
/// is still that one, and wakes the loop to install it. `Err` says why not, for a 409: the branch moved on since it
/// offered `sha`, it never offered `sha`, or nothing waits.
pub fn click(state: &AppState, sha: &str) -> Result<(), String> {
    let sha = sha.trim().to_ascii_lowercase();
    let status = state.update.lock().unwrap().clone();
    let (offered, seen) = {
        let rt = state.rt.lock().unwrap();
        (rt.update_click.offered.clone(), rt.update_click.seen.iter().any(|s| *s == sha))
    };
    match offered {
        Some(full) if status.phase == Phase::Available && full == sha => {
            approve(state, &full);
            wake();
            Ok(())
        }
        _ if status.phase == Phase::Available && seen => {
            let branch = status.branch.as_deref().unwrap_or("the branch");
            Err(format!("Not installed: {branch} moved on. Loft now offers {}.", status.latest.unwrap_or_default()))
        }
        _ if status.phase == Phase::Available => Err("That isn't the update Loft offers.".into()),
        _ => Err("No update waits for a click.".into()),
    }
}

/// The branch the checkout is on; none when detached.
async fn on_branch(root: &Path) -> Option<String> {
    run(root, "git", &["symbolic-ref", "--quiet", "--short", "HEAD"]).await.ok()
}

/// Whether Loft's checkout can switch to `to`, a branch of origin, and the commit it would then run. `Err` says why
/// not, for Settings and the Update status: a name git doesn't take, a branch origin hasn't got, changes that
/// aren't committed, or commits that aren't on origin (here or on a local `to`, which the switch resets), or a branch
/// from before this setting existed. `to` only
/// ever goes to git as an argument, once git accepts it as a branch name.
pub async fn can_switch(root: &Path, to: &str) -> Result<String, String> {
    let local = format!("refs/heads/{to}");
    if to.starts_with('-') || to == "HEAD" || run(root, "git", &["check-ref-format", &local]).await.is_err() {
        return Err(format!("{to:?} isn't a branch name git accepts."));
    }
    // Bounded: Settings waits on it while saving, and an origin that doesn't answer would hold the save.
    match tokio::time::timeout(FETCH_TIMEOUT, run(root, "git", &["fetch", "--quiet", "--prune", "origin"])).await {
        Ok(Ok(_)) => {}
        Ok(Err(e)) => return Err(format!("Couldn't fetch updates: {e}")),
        Err(_) => return Err(format!("Couldn't fetch updates: origin didn't answer in {} seconds.", FETCH_TIMEOUT.as_secs())),
    }
    // The exact name: on a case-insensitive disk `Develop` would resolve to the ref `develop`, and every pull after
    // the switch would then fail.
    let remote = format!("refs/remotes/origin/{to}");
    let refs = run(root, "git", &["for-each-ref", "--format=%(refname)", &remote]).await.map_err(|e| e.to_string())?;
    if !refs.lines().any(|r| r == remote) {
        return Err(format!("There's no branch {to} on origin."));
    }
    let tip = run(root, "git", &["rev-parse", "--verify", "--quiet", &format!("{remote}^{{commit}}")]).await.map_err(|e| e.to_string())?;
    // A branch from before Update from builds a Loft without it: Settings couldn't switch back.
    if run(root, "git", &["grep", "-q", "update_from", &remote, "--", "backend/src/settings.rs"]).await.is_err() {
        return Err(format!("{to} is older than Update from: Loft couldn't switch back from it."));
    }
    let changes = run(root, "git", &["status", "--porcelain", "--untracked-files=no"]).await.map_err(|e| e.to_string())?;
    if !changes.is_empty() {
        return Err(format!("Loft's checkout has changes that aren't committed. Commit or drop them to switch to {to}."));
    }
    let mut ours = vec!["rev-list", "--count", "HEAD"];
    if run(root, "git", &["rev-parse", "--verify", "--quiet", &local]).await.is_ok() {
        ours.push(&local);
    }
    let n = run(root, "git", &[&ours[..], &["--not", "--remotes=origin"]].concat()).await.map_err(|e| e.to_string())?;
    if n != "0" {
        let (s, are) = if n == "1" { ("", "isn't") } else { ("s", "aren't") };
        return Err(format!("Loft's checkout has {n} commit{s} that {are} on origin. Push or drop them to switch to {to}."));
    }
    Ok(tip)
}

/// Brings the checkout to `at`, the commit the check found (and, on another branch, the one the user approved), never a
/// newer one pushed since: switches to `from` (Update from) when it is on another branch, tracking origin's, else
/// fast-forwards it.
async fn pull(root: &Path, from: &str, at: &str) -> Result<()> {
    if !from.is_empty() && on_branch(root).await.as_deref() != Some(from) {
        // Checked again: the checkout may have changed while the update waited for agents.
        can_switch(root, from).await.map_err(anyhow::Error::msg)?;
        return switch_to(root, from, at).await;
    }
    run(root, "git", &["merge", "--ff-only", "--quiet", at]).await.map(drop)
}

/// Checks out `to` at `at`, a commit of origin's `to`, tracking it; only after `can_switch` passed.
async fn switch_to(root: &Path, to: &str, at: &str) -> Result<()> {
    run(root, "git", &["switch", "--quiet", "-C", to, at]).await?;
    run(root, "git", &["branch", "--quiet", "--set-upstream-to", &format!("origin/{to}"), to]).await.map(drop)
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
async fn build_backend(root: &Path, strict: bool, tool: &(dyn Fn(&str) -> PathBuf + Sync)) -> Result<()> {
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
    let built = run_file(&root.join("backend"), "cargo", &tool("cargo"), &cargo).await;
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
        match build_backend(&root, true, &tool).await {
            Ok(()) => {
                // Built: the restart waits for running agents, and the status says so.
                let n = running_agents(&state);
                set(&state, |s| *s = UpdateStatus { phase: Phase::Restart, running_agents: n, why: Some(VOICE_WHY.into()), since: Some(now_rfc3339()), current: head.clone(), ..followed(s) });
                // The user's own change: auto-update doesn't call it off.
                let Some(_clean) = before_restart(&state, false, &|| false).await else { return };
                restart(&state);
                crate::agents::hold_runs(&state, false);
            }
            Err(e) => {
                tracing::error!("voice rebuild failed: {e:#}");
                undo(&state);
                set(&state, |s| *s = UpdateStatus { phase: Phase::Error, current: head, error: Some(e.to_string()), why: Some(VOICE_WHY.into()), ..followed(s) });
            }
        }
    });
}

/// Pulls `at` and builds it. `step` is told each step as it starts, and a failed step's error names it. `tool` is where
/// each build program is ([`tool`], in tests a folder's).
async fn install(root: &Path, from: &str, at: &str, tool: &(dyn Fn(&str) -> PathBuf + Sync), step: &(dyn Fn(&str) + Sync)) -> Result<()> {
    let failed = |name: &str, e: anyhow::Error| anyhow::anyhow!("{name} failed: {e}");
    let branch = if from.is_empty() { on_branch(root).await.unwrap_or_else(|| short(at)) } else { from.to_string() };
    let pulling = format!("Pulling {branch}");
    step(&pulling);
    pull(root, from, at).await.map_err(|e| failed(&pulling, e))?;
    // Backend first: if it fails, the live frontend bundle stays in step with the running binary.
    step("Building backend");
    build_backend(root, false, tool).await.map_err(|e| failed("Building backend", e))?;
    step("Building web");
    build_frontend(&root.join("frontend"), tool).await.map_err(|e| failed("Building web", e))?;
    // The Herdr UI client, once it was set up: rebuilt so new chat tabs run the new version.
    let herdr = root.join("herdr");
    if herdr.join("target").join("release").join("loft-herdr").is_file() {
        step("Building Herdr client");
        if let Err(e) = run_file(&herdr, "cargo", &tool("cargo"), &["build", "--release", "--quiet"]).await {
            tracing::warn!("herdr ui client: {e}");
        }
    }
    // The voice transcriber (spec #493), so `POST /api/voice/transcribe` runs the new version.
    if cfg!(target_os = "macos") {
        step("Building voice transcriber");
        if let Err(e) = run_file(&root.join("ios/LoftKit"), "swift", &tool("swift"), &["build", "-c", "release", "--product", "loft-transcribe"]).await {
            tracing::warn!("voice transcriber: {e}");
        }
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

/// Wait until no agent runs. False if auto-update was turned off or Update from changed from `from` meanwhile: the
/// loop then checks again, rather than install what it found before. A `wake` (a save in Settings) ends the wait.
async fn wait_for_idle(state: &AppState, from: &str) -> bool {
    loop {
        let settings = state.settings.get();
        if !settings.auto_update || settings.update_from != from {
            return false;
        }
        let n = running_agents(state);
        set(state, |s| s.running_agents = n);
        if n == 0 {
            return true;
        }
        nap(IDLE_POLL).await;
    }
}

/// Once the update is built: waits for agents started by hand during the build, then sweeps unless `retry` or a full sweep
/// finished in the last 24 hours: a retry after a failed exec already swept before its first attempt, and sweeping
/// again would walk every workspace and ask GitHub for tickets on each attempt for as long as exec keeps failing.
/// Then waits for a sweep and for a clean the user started, and answers both locks (RUNNING first, sweep.rs's order),
/// held until the restart, so neither starts in between and is cut off midway. The status says what it waits for.
/// Holding them, it checks for agents again: a run may have started during the sweep or while it waited. If one
/// did, it lets both go, waits for the runs to end and starts over, so the user's clean and the sweeps go on meanwhile.
/// `give_up`: the restart is called off meanwhile (auto-update was turned off), checked while it waits for runs, a sweep
/// or a clean: then it lets the held work go and returns None, and Loft doesn't restart. The build stays on disk,
/// unrestarted, until auto-update is on again, when the loop restarts into it.
async fn before_restart(state: &AppState, retry: bool, give_up: &(dyn Fn() -> bool + Sync)) -> Option<(tokio::sync::MutexGuard<'static, ()>, tokio::sync::MutexGuard<'static, ()>)> {
    // New work waits for the restart, so the runs drain: a busy team would hold it off for good.
    crate::agents::hold_runs(state, true);
    let ready = ready_to_restart(state, retry, give_up).await;
    if ready.is_none() {
        tracing::info!("restart called off: auto-update was turned off");
        set(state, |s| s.before_restart = None);
        crate::agents::hold_runs(state, false);
    }
    ready
}

async fn ready_to_restart(state: &AppState, retry: bool, give_up: &(dyn Fn() -> bool + Sync)) -> Option<(tokio::sync::MutexGuard<'static, ()>, tokio::sync::MutexGuard<'static, ()>)> {
    if !until_idle(state, give_up).await {
        return None;
    }
    let since = now_rfc3339();
    let held = |what| set(state, |s| s.before_restart = Some(Held { what, since: since.clone() }));
    if !retry && !swept_recently(&state.rt.lock().unwrap().sweep, chrono::Local::now()) {
        held(HeldBy::Sweeping);
        crate::sweep::run(state, Some("Sweep before update"), None, false).await;
    }
    loop {
        if give_up() {
            return None;
        }
        let sweep = match crate::sweep::RUNNING.try_lock() {
            Ok(g) => g,
            Err(_) => {
                held(HeldBy::Sweep);
                lock_unless(&crate::sweep::RUNNING, give_up).await?
            }
        };
        let clean = match crate::sweep::CLEANING.try_lock() {
            Ok(g) => g,
            Err(_) => {
                held(HeldBy::Clean);
                lock_unless(&crate::sweep::CLEANING, give_up).await?
            }
        };
        set(state, |s| s.before_restart = None);
        if running_agents(state) == 0 {
            return Some((sweep, clean));
        }
        drop((sweep, clean));
        if !until_idle(state, give_up).await {
            return None;
        }
    }
}

/// Waits for `m`, or None once `give_up` says so (checked every `IDLE_POLL`).
async fn lock_unless(m: &'static tokio::sync::Mutex<()>, give_up: &(dyn Fn() -> bool + Sync)) -> Option<tokio::sync::MutexGuard<'static, ()>> {
    loop {
        if let Ok(g) = tokio::time::timeout(IDLE_POLL, m.lock()).await {
            return Some(g);
        }
        if give_up() {
            return None;
        }
    }
}

/// How many new runs wait for the restart, for the status.
pub fn set_held_runs(state: &AppState, n: usize) {
    set(state, |s| s.held_runs = n);
}

/// Waits until no agent runs, and the status says how many it waits for meanwhile. False once `give_up` says so.
async fn until_idle(state: &AppState, give_up: &(dyn Fn() -> bool + Sync)) -> bool {
    let since = now_rfc3339();
    loop {
        let n = running_agents(state);
        if n == 0 {
            return true;
        }
        if give_up() {
            return false;
        }
        set(state, |s| {
            s.running_agents = n;
            s.before_restart = Some(Held { what: HeldBy::Runs, since: since.clone() });
        });
        tokio::time::sleep(IDLE_POLL).await;
    }
}

/// Whether the last sweep's log is a full sweep that finished less than 24 hours before `now`.
fn swept_recently(log: &crate::sweep::Log, now: chrono::DateTime<chrono::Local>) -> bool {
    matches!(log.what.as_str(), "Daily sweep" | "Sweep before update")
        && !log.running
        && log.ended_at.is_some_and(|t| (now - t).to_std().is_ok_and(|d| d < SWEPT_RECENTLY))
}

/// One restart attempt with the build on disk: `before_restart`, then `restart`, which only returns when exec
/// failed; the next attempt then waits out the backoff, which doubles.
async fn attempt_restart(state: &AppState, retry_at: &mut Option<std::time::Instant>, backoff: &mut Duration, restart: impl FnOnce(&AppState)) {
    // Turning auto-update off calls it off, also while it waits for runs, a sweep or a clean.
    let Some(_clean) = before_restart(state, retry_at.is_some(), &|| !state.settings.get().auto_update).await else { return };
    restart(state);
    // Exec failed: this process runs on, so does the work it held.
    crate::agents::hold_runs(state, false);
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
            nap(IDLE_POLL).await;
            continue;
        }
        if !state.settings.get().auto_update {
            // A build on disk no longer restarts by itself: nothing waits for its restart.
            crate::agents::hold_runs(&state, false);
            if !owned {
                set(&state, |s| *s = UpdateStatus::default());
            }
            nap(OFF_POLL).await;
            continue;
        }
        let head = match &built {
            Ok(h) => h.clone(),
            Err(e) => {
                set(&state, |s| {
                    s.phase = Phase::Error;
                    s.error = Some(e.clone());
                });
                nap(CHECK_EVERY).await;
                continue;
            }
        };
        if newer_build_on_disk(started) {
            let n = running_agents(&state);
            set(&state, |s| *s = UpdateStatus { branch: s.branch.take(), asks: s.asks, default_branch: s.default_branch.take(), held_runs: s.held_runs, ..restart_status(&head, n, s.why.take()) });
            // New work waits for the restart, but not while a failed exec backs off: it may keep failing.
            let now = std::time::Instant::now();
            crate::agents::hold_runs(&state, retry_at.is_none_or(|t| now >= t));
            // Restart by itself once agents are idle, as an update does; `restart` only returns when exec failed.
            if should_restart(n, now, retry_at) {
                attempt_restart(&state, &mut retry_at, &mut backoff, restart).await;
            }
            nap(IDLE_POLL).await;
            continue;
        }
        let from = state.settings.get().update_from;
        let branch = if from.is_empty() { on_branch(&root).await } else { Some(from.clone()) };
        let result = check(&root, &head, &from).await;
        // A failed voice build's error stays until a check actually starts an update (which replaces it).
        if voice_owns(&state) && !would_update(&result, failed.as_ref()) {
            nap(CHECK_EVERY).await;
            continue;
        }
        let default = default_branch(&root).await;
        let ask = ask(&root, branch.as_deref(), &default, &result).await;
        if let Some(up) = checked(&state, &head, branch, &default, result, failed.as_ref(), ask) {
            if !wait_for_idle(&state, &from).await {
                continue;
            }
            // Not while a voice rebuild took the build meanwhile.
            if claim(&state, false).is_none() {
                continue;
            }
            tracing::info!("updating {} -> {}", short(&head), short(&up));
            let step = |name: &str| {
                set(&state, |s| {
                    s.step = Some(name.to_string());
                    s.step_since = Some(now_rfc3339());
                })
            };
            let installed = {
                let _clear = ClearStep(state.clone());
                install(&root, &from, &up, &tool, &step).await
            };
            match installed {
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
        nap(CHECK_EVERY).await;
    }
}

/// Wakes the loop out of any of its waits: Update from changed, so the status says so now, not in a minute.
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();

pub fn wake() {
    WAKE.notify_one();
}

/// Waits `d`, or less once `wake` is called (also when it was called before the wait began).
async fn nap(d: Duration) {
    let _ = tokio::time::timeout(d, WAKE.notified()).await;
}

/// Whether this check's result starts an update: a commit ahead that hasn't failed to build already.
fn would_update(result: &Result<Option<String>, String>, failed: Option<&(String, String)>) -> bool {
    matches!(result, Ok(Some(up)) if failed.is_none_or(|(f, _)| f != up))
}

/// Sets the status for one check's result, and returns the commit to install. A commit whose build failed isn't
/// installed again: its error shows again, also after the checkout was blocked meanwhile. `ask` (the commit's
/// subject, from [`ask`]): it waits for the user's click, "available", until the user approved that very commit.
/// `default` is origin's default branch.
fn checked(state: &AppState, head: &str, branch: Option<String>, default: &str, result: Result<Option<String>, String>, failed: Option<&(String, String)>, ask: Option<String>) -> Option<String> {
    // A voice rebuild claimed the build while the check ran (a fetch takes a while): its status stays.
    if voice_busy(state) {
        return None;
    }
    let base = UpdateStatus { current: short(head), asks: asks(branch.as_deref(), default), default_branch: Some(default.to_string()), branch, ..Default::default() };
    match result {
        Err(why) => set(state, |s| *s = UpdateStatus { phase: Phase::Blocked, why: Some(why), ..base }),
        Ok(None) => set(state, |s| *s = UpdateStatus { phase: Phase::UpToDate, ..base }),
        Ok(Some(up)) => match failed.filter(|(f, _)| *f == up) {
            Some((_, error)) => set(state, |s| *s = UpdateStatus { phase: Phase::Error, latest: Some(short(&up)), error: Some(error.clone()), ..base }),
            None => {
                let subject = ask.filter(|_| state.rt.lock().unwrap().update_click.approved.as_ref() != Some(&up));
                if let Some(subject) = subject {
                    let click = &mut state.rt.lock().unwrap().update_click;
                    if !click.seen.contains(&up) {
                        click.seen.push(up.clone());
                        if click.seen.len() > SEEN {
                            click.seen.remove(0);
                        }
                    }
                    click.offered = Some(up.clone());
                    set(state, |s| *s = UpdateStatus { phase: Phase::Available, latest: Some(short(&up)), latest_sha: Some(up.clone()), subject: Some(subject), ..base });
                    return None;
                }
                set(state, |s| *s = UpdateStatus { phase: Phase::Waiting, latest: Some(short(&up)), ..base });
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
    // The work held for the restart goes to the next process; the lock keeps more from being held meanwhile.
    let held = crate::agents::save_held(state);
    if by_exit {
        tracing::info!("restarting: exiting with code {RESTART_CODE}");
        std::process::exit(RESTART_CODE)
    }
    tracing::info!("restarting: replacing this process with the build on disk");
    let Err(err) = exec();
    crate::agents::unsave_held(state);
    drop(held);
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

/// The `LOFT_BUILD_FAILED` Loft started with: the output of a build that failed (its last 64 KiB), when start.sh ran
/// the build already on disk instead (scripts/run-backend.sh).
static BUILD_FAILED: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();

/// Reads `LOFT_BUILD_FAILED` and takes it out of Loft's environment, so a Loft an agent starts from its clone doesn't
/// say its own build failed. Called first thing in `main`, while Loft has one thread.
pub fn take_build_failed() {
    let _ = BUILD_FAILED.set(std::env::var_os("LOFT_BUILD_FAILED"));
    // SAFETY: no other thread runs yet to read the environment meanwhile.
    unsafe { std::env::remove_var("LOFT_BUILD_FAILED") };
}

/// Loft runs an older build than its checkout because the last build failed: start.sh ran the build on disk. Settings
/// (`/api/info`) and Needs you say so, until a build that works starts.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OlderBuild {
    /// Short shas of the running build and of the checkout's HEAD.
    pub running: String,
    pub head: String,
    /// The build's first error lines.
    pub error: String,
    /// What to do about it.
    pub fix: String,
    /// When this Loft started on it (RFC 3339).
    pub since: String,
}

static OLDER_BUILD: std::sync::OnceLock<OlderBuild> = std::sync::OnceLock::new();

/// How many lines of the build's error Settings and Needs you show, and at most how many characters in all.
const ERROR_LINES: usize = 10;
const ERROR_CHARS: usize = 4000;

/// The older build Loft runs, if it does.
pub fn older_build() -> Option<&'static OlderBuild> {
    OLDER_BUILD.get()
}

/// At start: whether the build failed and the one running is older than `root`'s HEAD, for [`older_build`].
pub async fn find_older_build(root: PathBuf) {
    let Some(Some(output)) = BUILD_FAILED.get() else { return };
    let head = run(&root, "git", &["rev-parse", "HEAD"]).await.unwrap_or_default();
    if let Some(older) = older_than_checkout(BUILT_FROM, head.trim(), &output.to_string_lossy()) {
        tracing::warn!("running build {} is older than the checkout's {}: the last build failed", older.running, older.head);
        let _ = OLDER_BUILD.set(older);
    }
}

/// A build that failed leaves an older build running when it was built from another commit than the checkout's HEAD:
/// its first error lines from cargo's `output`, and the fix. None when they match (the failure changed nothing that
/// runs) or either is unknown.
fn older_than_checkout(built: &str, head: &str, output: &str) -> Option<OlderBuild> {
    if built.is_empty() || head.is_empty() || built == head {
        return None;
    }
    // Each line as the terminal last showed it: after the progress bar it overwrote, without colors.
    let lines: Vec<String> = output.lines().map(|l| plain(l.rsplit('\r').next().unwrap_or(l)).trim_end().to_string()).filter(|l| !l.trim().is_empty()).collect();
    let first = lines.iter().position(|l| l.starts_with("error")).unwrap_or(lines.len().saturating_sub(ERROR_LINES));
    let error = crate::needs_you::redact(&lines[first..].iter().take(ERROR_LINES).cloned().collect::<Vec<_>>().join("\n"));
    // A line can be long: /api/info's answer stays small.
    let error = crate::needs_you::clip(&error, ERROR_CHARS);
    let fix = if output.contains("whisper-rs-sys") {
        "Voice needs CMake and LLVM to build: run ./setup.sh to check, then start Loft again with ./start.sh."
    } else {
        "Fix what the error says, then start Loft again with ./start.sh."
    };
    Some(OlderBuild { running: short(built), head: short(head), error, fix: fix.into(), since: now_rfc3339() })
}

/// `s` without terminal escape sequences (cargo's colors and line clearing, and links, whose text stays).
fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // A CSI sequence ends at its final byte, '@' to '~'.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // An OSC sequence (an OSC 8 link's start or end) ends at BEL or ESC \.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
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
    async fn a_voice_rebuild_keeps_what_the_last_check_found_about_the_branch() {
        let st = crate::tasks::tests::state();
        let followed = |s: &super::UpdateStatus| (s.branch.clone(), s.asks, s.default_branch.clone());
        let want = (Some("develop".to_string()), true, Some("main".to_string()));
        *st.update.lock().unwrap() = super::UpdateStatus { phase: super::Phase::UpToDate, branch: want.0.clone(), asks: true, default_branch: want.2.clone(), ..Default::default() };
        super::claim_voice(&st).unwrap().keep();
        let s = st.update.lock().unwrap().clone();
        assert_eq!((s.phase.clone(), followed(&s)), (super::Phase::Updating, want.clone()), "building: Settings' note stays");
        // No scripts/voice-feature.sh here: the rebuild fails at once.
        let root = crate::testdir::TempDir::new("voice-keeps");
        super::rebuild(st.clone(), root.to_path_buf(), |_| {});
        for _ in 0..100 {
            if st.update.lock().unwrap().phase == super::Phase::Error {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let s = st.update.lock().unwrap().clone();
        assert_eq!((s.phase.clone(), s.why.as_deref(), followed(&s)), (super::Phase::Error, Some(super::VOICE_WHY), want), "failed: still");
    }

    #[test]
    fn a_click_remembers_only_the_last_offered_commits() {
        let st = crate::tasks::tests::state();
        for i in 0..super::SEEN + 5 {
            super::checked(&st, "abc1234", Some("develop".into()), "main", Ok(Some(format!("{i:040x}"))), None, Some("s".into()));
        }
        let seen = st.rt.lock().unwrap().update_click.seen.clone();
        assert_eq!(seen.len(), super::SEEN);
        assert_eq!((seen[0].as_str(), seen[super::SEEN - 1].as_str()), (format!("{:040x}", 5).as_str(), format!("{:040x}", super::SEEN + 4).as_str()));
        assert_eq!(super::click(&st, &format!("{:040x}", 6)).unwrap_err(), format!("Not installed: develop moved on. Loft now offers {}.", &format!("{:040x}", super::SEEN + 4)[..7]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_check_that_ran_while_a_voice_build_was_claimed_leaves_its_status() {
        let st = crate::tasks::tests::state();
        let _claim = super::claim(&st, true).unwrap();
        // A commit is ahead, and the check finishes after the claim.
        assert_eq!(super::checked(&st, "abc1234", None, "main", Ok(Some("def5678".into())), None, None), None);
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
            ("cargo", format!("echo \"$*\" >> '{d}/built'\necho 'error: boom' >&2\nexit {build}")),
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

    /// A release build that fails hands its output to the build on disk it runs instead, for Settings and Needs you;
    /// one that works hands nothing.
    #[cfg(unix)]
    #[test]
    fn a_build_that_fails_hands_its_output_to_the_build_on_disk() {
        for (build, want) in [(101, "error: boom"), (0, "")] {
            let dir = crate::testdir::TempDir::new("run-backend");
            let handed = dir.join("handed");
            let loft = format!("printf %s \"${{LOFT_BUILD_FAILED:-}}\" > '{}'", handed.display());
            let path = fakes(&dir, build, &loft);
            let tmp = dir.join("tmp");
            std::fs::create_dir_all(&tmp).unwrap();
            let status = script(&dir, &path, "scripts/run-backend.sh", &["--release"]).env("TMPDIR", &tmp).status().unwrap();
            // The text itself, never a path a process could rewrite meanwhile.
            assert_eq!((status.code(), read(handed.clone())), (Some(0), want.to_string()), "build exits {build}");
            // The build's log goes with the script: none piles up in TMPDIR.
            assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "build exits {build}: the log is gone");
        }
    }

    /// The build Loft runs is older than the checkout when it was built from another commit than HEAD: its first
    /// error lines as the terminal showed them, and the fix.
    #[test]
    fn an_older_build_is_one_built_from_another_commit_than_head() {
        let (a, b) = ("a".repeat(40), "b".repeat(40));
        let output = "warning: unused import\n\x1b[1m\x1b[96m    Building\x1b[0m [==>   ] 1/2: loft\r\x1b[K\x1b[1m\x1b[91merror\x1b[0m: failed to run custom build command for `whisper-rs-sys v0.14.1`\n\nCaused by:\n  is `cmake` not installed?\n";
        assert_eq!(super::older_than_checkout(&a, &a, output), None, "built from HEAD");
        assert_eq!(super::older_than_checkout("", &a, output), None, "built outside a checkout");
        assert_eq!(super::older_than_checkout(&a, "", output), None, "no HEAD");
        let o = super::older_than_checkout(&a, &b, output).unwrap();
        assert_eq!((o.running.as_str(), o.head.as_str()), ("aaaaaaa", "bbbbbbb"));
        assert_eq!(o.error, "error: failed to run custom build command for `whisper-rs-sys v0.14.1`\nCaused by:\n  is `cmake` not installed?");
        assert!(o.fix.contains("run ./setup.sh"), "{}", o.fix);
        let other = super::older_than_checkout(&a, &b, "error[E0308]: mismatched types\n --> src/main.rs:1:25\n").unwrap();
        assert_eq!(other.error, "error[E0308]: mismatched types\n --> src/main.rs:1:25");
        assert!(!other.fix.contains("setup.sh"), "{}", other.fix);
        // A long line: the error stays small for /api/info.
        let long = super::older_than_checkout(&a, &b, &format!("error: {}", "x".repeat(5_000_000))).unwrap().error;
        assert_eq!(long.chars().count(), super::ERROR_CHARS);
        // An OSC 8 link (cargo's, to a file or the docs) keeps its text, with either terminator.
        let linked = "error[E0308]: \x1b]8;;file:///src/main.rs\x1b\\src/main.rs\x1b]8;;\x1b\\ and \x1b]8;;https://doc.rust-lang.org\x07docs\x1b]8;;\x07\n";
        assert_eq!(super::older_than_checkout(&a, &b, linked).unwrap().error, "error[E0308]: src/main.rs and docs");
        // No line starts with "error": the output's last lines.
        let lines = (1..=20).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let last = super::older_than_checkout(&a, &b, &lines).unwrap().error;
        assert_eq!((last.lines().next(), last.lines().count()), (Some("line 11"), 10));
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
    /// dev.sh's Vite, are gone by then. Loft up means the scripts' traps are set: they set them before starting it.
    /// The signal may still land the moment Loft starts, before the script waits on it, as a real one can.
    /// The script starts with SIGINT and SIGTERM at their defaults, as from a terminal: a test run started as a
    /// background job (`cargo test &`) ignores SIGINT, and bash can't trap a signal it started out ignoring.
    #[cfg(unix)]
    fn stopped(name: &str, signal: i32) -> Option<i32> {
        use std::os::unix::process::CommandExt;
        let dir = crate::testdir::TempDir::new("stopped");
        let path = fakes(&dir, 0, &format!("echo $$ > '{}/loft-pid'\nexec sleep 30", dir.display()));
        let mut cmd = script(&dir, &path, name, &[]);
        // Only async-signal-safe calls between fork and exec.
        unsafe {
            cmd.pre_exec(|| {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                Ok(())
            });
        }
        let mut child = cmd.spawn().unwrap();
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

    /// The step is cleared once install ends, and also when the task running it panics.
    #[tokio::test]
    async fn the_update_step_clears_when_install_ends_or_panics() {
        let st = crate::tasks::tests::state();
        let step = |st: &crate::state::AppState| {
            super::set(st, |s| {
                s.step = Some("Building backend".into());
                s.step_since = Some(super::now_rfc3339());
            })
        };
        let cleared = |st: &crate::state::AppState| {
            let s = st.update.lock().unwrap();
            s.step.is_none() && s.step_since.is_none()
        };
        step(&st);
        drop(super::ClearStep(st.clone()));
        assert!(cleared(&st));

        step(&st);
        let st2 = st.clone();
        let task = tokio::spawn(async move {
            let _clear = super::ClearStep(st2);
            panic!("the build panicked");
        });
        assert!(task.await.unwrap_err().is_panic());
        assert!(cleared(&st), "a panic leaves no step ticking");
    }

    /// A program that fails with nothing on stderr (tsc writes its errors to stdout): the error has its stdout.
    #[tokio::test]
    async fn a_failed_program_with_nothing_on_stderr_shows_its_stdout() {
        let tmp = crate::testdir::TempDir::new("updater-stdout");
        let file = if cfg!(windows) {
            let f = tmp.join("tsc.cmd");
            std::fs::write(&f, "@echo off\r\necho src/App.tsx(3,1): error TS2304: Cannot find name 'x'.\r\nexit /b 2\r\n").unwrap();
            f
        } else {
            let f = tmp.join("tsc");
            std::fs::write(&f, "#!/bin/sh\necho \"src/App.tsx(3,1): error TS2304: Cannot find name 'x'.\"\nexit 2\n").unwrap();
            crate::owner_only::executable(&f).unwrap();
            f
        };
        let err = super::run_file(&tmp, "tsc", &file, &["-b"]).await.unwrap_err().to_string();
        assert_eq!(err.trim_end(), "`tsc -b` failed: src/App.tsx(3,1): error TS2304: Cannot find name 'x'.");
    }

    /// install() tells each step as it starts, in order, and a failed step's error names it; nothing after it runs.
    /// The build programs are fakes that log what they're run with, and cargo fails while `fail` is in its folder.
    #[tokio::test]
    async fn an_update_reports_its_steps_in_order_and_a_failed_step_names_itself() {
        let (tmp, clone, head) = checkout();
        let bin = tmp.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(clone.join("frontend")).unwrap();
        std::fs::write(clone.join("frontend/package.json"), r#"{"packageManager":"pnpm@9.1.0"}"#).unwrap();
        std::fs::create_dir_all(clone.join("ios/LoftKit")).unwrap();
        for name in ["cargo", "pnpm", "swift"] {
            if cfg!(windows) {
                std::fs::write(bin.join(format!("{name}.cmd")), format!("@echo off\r\nif exist \"%~dp0fail\" if \"{name}\"==\"cargo\" exit /b 1\r\n>>\"%~dp0log.txt\" echo {name} %1\r\n")).unwrap();
            } else {
                std::fs::write(bin.join(name), format!("#!/bin/sh\nd=\"$(dirname \"$0\")\"\n[ -e \"$d/fail\" ] && [ {name} = cargo ] && exit 1\necho \"{name} $1\" >> \"$d/log.txt\"\n")).unwrap();
                crate::owner_only::executable(&bin.join(name)).unwrap();
            }
        }
        let path = std::env::join_paths([&bin]).unwrap();
        let tool = |b: &str| crate::sys::find_tool_on(b, Some(path.clone())).unwrap_or_else(|| bin.join("missing").join(b));
        let steps = std::sync::Mutex::new(Vec::<String>::new());
        let step = |name: &str| steps.lock().unwrap().push(name.to_string());
        let log = || std::fs::read_to_string(bin.join("log.txt")).unwrap_or_default().lines().map(|l| l.trim_end().to_string()).collect::<Vec<_>>();

        super::install(&clone, "", &head, &tool, &step).await.unwrap();
        let mut want = vec!["Pulling main", "Building backend", "Building web"];
        if cfg!(target_os = "macos") {
            want.push("Building voice transcriber");
        }
        assert_eq!(*steps.lock().unwrap(), want);
        let mut ran = vec!["cargo build", "pnpm --version", "pnpm install", "pnpm run"];
        if cfg!(target_os = "macos") {
            ran.push("swift build");
        }
        assert_eq!(log(), ran);

        std::fs::write(bin.join("fail"), "").unwrap();
        std::fs::remove_file(bin.join("log.txt")).unwrap();
        steps.lock().unwrap().clear();
        let err = super::install(&clone, "main", &head, &tool, &step).await.unwrap_err().to_string();
        assert!(err.starts_with("Building backend failed: `cargo build"), "{err}");
        assert_eq!(*steps.lock().unwrap(), ["Pulling main", "Building backend"]);
        assert!(log().is_empty(), "nothing builds after the failed step");
    }

    use std::time::{Duration, SystemTime};

    /// One `before_restart` test at a time: one waiting on a lock another test holds, while holding the other lock
    /// itself, would hold that test up for good.
    static RESTARTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test(flavor = "multi_thread")]
    async fn an_update_sweeps_before_restarting() {
        let _one = RESTARTS.lock().await;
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
        let _clean = super::before_restart(&st, false, &|| false).await;
        assert!(!ws.join("loft/target").exists(), "the update restarted with its build output");
        assert!(st.rt.lock().unwrap().sweep.at.is_some());
    }

    /// The restart waits for a clean the user started, and none starts until it has happened.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_update_restart_waits_for_the_user_s_clean() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        let cleaning = crate::sweep::CLEANING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move {
            let _clean = super::before_restart(&st2, true, &|| false).await;
            crate::sweep::CLEANING.try_lock().is_err()
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!restart.is_finished(), "restarted in the middle of a clean");
        drop(cleaning);
        assert!(restart.await.unwrap(), "a clean could start before the restart");
    }

    /// A sweep that started while the restart waited for a clean isn't cut off either: the restart waits for it
    /// too, then holds both locks so neither starts before it.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_update_restart_waits_for_a_sweep_that_started_meanwhile() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        // The sweep that started meanwhile (the test takes no other lock while holding it).
        let sweeping = crate::sweep::RUNNING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move {
            let _both = super::before_restart(&st2, true, &|| false).await;
            crate::sweep::RUNNING.try_lock().is_err() && crate::sweep::CLEANING.try_lock().is_err()
        });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!restart.is_finished(), "restarted in the middle of a sweep");
        drop(sweeping);
        assert!(restart.await.unwrap(), "a sweep or clean could start before the restart");
    }

    /// A run that started during the sweep isn't cut off: holding both locks, the restart waits for it to end.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_update_restart_waits_for_a_run_that_started_during_the_sweep() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        let sweeping = crate::sweep::RUNNING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move { drop(super::before_restart(&st2, true, &|| false).await) });
        assert!(holds(&st, super::HeldBy::Sweep).await);
        st.rt.lock().unwrap().running.insert("a".into(), std::sync::Arc::new(tokio::sync::Notify::new()));
        drop(sweeping);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!restart.is_finished(), "restarted in the middle of a run");
        st.rt.lock().unwrap().running.remove("a");
        restart.await.unwrap();
    }

    /// While the restart waits for runs that started during the sweep, the status says so and how many.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_status_says_the_restart_waits_for_runs() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        let sweeping = crate::sweep::RUNNING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move { drop(super::before_restart(&st2, true, &|| false).await) });
        assert!(holds(&st, super::HeldBy::Sweep).await);
        for id in ["a", "b"] {
            st.rt.lock().unwrap().running.insert(id.into(), std::sync::Arc::new(tokio::sync::Notify::new()));
        }
        drop(sweeping);
        assert!(holds(&st, super::HeldBy::Runs).await);
        assert_eq!(st.update.lock().unwrap().running_agents, 2);
        st.rt.lock().unwrap().running.clear();
        restart.await.unwrap();
        assert_eq!(held(&st), None);
    }

    /// While the restart waits for a run that started during the sweep, it holds neither lock: the user's clean,
    /// sweeps and the logs that wait for a clean (`sweep::record`) go on.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_update_restart_waiting_for_a_run_doesnt_hold_up_a_clean() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        let sweeping = crate::sweep::RUNNING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move { drop(super::before_restart(&st2, true, &|| false).await) });
        assert!(holds(&st, super::HeldBy::Sweep).await);
        st.rt.lock().unwrap().running.insert("a".into(), std::sync::Arc::new(tokio::sync::Notify::new()));
        drop(sweeping);
        // The restart took both locks, found the run and let them go.
        assert!(holds(&st, super::HeldBy::Runs).await);
        let both = tokio::time::timeout(Duration::from_secs(30), async { (crate::sweep::RUNNING.lock().await, crate::sweep::CLEANING.lock().await) }).await;
        assert!(both.is_ok(), "a clean or sweep waits for the restart while it waits for a run");
        drop(both);
        assert!(!restart.is_finished(), "restarted in the middle of a run");
        st.rt.lock().unwrap().running.remove("a");
        restart.await.unwrap();
    }

    /// Only the first attempt sweeps: retries after a failed exec restart without walking the workspaces again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_retry_after_a_failed_exec_doesnt_sweep_again() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        auto_update(&st, true);
        let (mut retry_at, mut backoff) = (None, super::RESTART_BACKOFF);
        let fail = |st: &crate::state::AppState| super::restart_with(st, false, || Err(std::io::Error::other("boom")));
        let mut sweeps = 0;
        for _ in 0..3 {
            st.rt.lock().unwrap().sweep.at = None;
            super::attempt_restart(&st, &mut retry_at, &mut backoff, fail).await;
            sweeps += st.rt.lock().unwrap().sweep.at.is_some() as usize;
        }
        assert_eq!(sweeps, 1);
        assert_eq!(backoff, super::RESTART_BACKOFF * 8);
        assert!(retry_at.is_some());
        assert_eq!(st.update.lock().unwrap().why.as_deref(), Some("restart failed: boom"));
    }

    /// A restart that waits for runs holds new work, so a busy team doesn't put it off for good (#1131): the work
    /// waits in a file for the next process. When exec fails, this process runs it after all.
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_restart_holds_new_work_until_it_happens() {
        let _one = RESTARTS.lock().await;
        let (st, a) = crate::agents::tests::fake_claude_state();
        auto_update(&st, true);
        let busy = crate::tasks::tests::agent(&st, "Busy");
        st.rt.lock().unwrap().running.insert(busy.id.clone(), std::sync::Arc::new(tokio::sync::Notify::new()));
        let restart = tokio::spawn({
            let st = st.clone();
            async move {
                let (mut retry_at, mut backoff) = (Some(std::time::Instant::now()), super::RESTART_BACKOFF);
                let fail = |st: &crate::state::AppState| {
                    let file = st.settings.dir().join("held-runs.json");
                    super::restart_with(st, false, || {
                        let saved = std::fs::read_to_string(file).unwrap_or_default();
                        assert!(saved.contains("held for the restart"), "saved for the next process: {saved}");
                        Err(std::io::Error::other("boom"))
                    })
                };
                super::attempt_restart(&st, &mut retry_at, &mut backoff, fail).await;
            }
        });
        crate::agents::tests::until("the hold", 30, || st.rt.lock().unwrap().update_hold).await;
        crate::agents::enqueue(&st, &a.id, Some("held for the restart".into()), "user");
        assert!(!crate::agents::is_running(&st, &a.id));
        assert_eq!(st.update.lock().unwrap().held_runs, 1);
        st.rt.lock().unwrap().running.remove(&busy.id);
        restart.await.unwrap();
        assert!(!st.rt.lock().unwrap().update_hold);
        assert!(!st.settings.dir().join("held-runs.json").exists());
        let ws = crate::agents::workspace(&st, &a.id);
        crate::agents::tests::until("the held run", 60, || std::fs::read_to_string(ws.join("prompts.log")).unwrap_or_default().contains("held for the restart")).await;
        crate::agents::tests::until("its end", 60, || !crate::agents::is_running(&st, &a.id)).await;
    }

    fn auto_update(st: &crate::state::AppState, on: bool) {
        let mut s = st.settings.get();
        s.auto_update = on;
        st.settings.save(s).unwrap();
    }

    /// Turning auto-update off while the built update waits for runs calls the restart off: the held work runs now,
    /// and Loft doesn't restart when the runs end (Web QA, PR #1134).
    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn turning_auto_update_off_calls_off_a_restart_that_waits_for_runs() {
        let _one = RESTARTS.lock().await;
        let (st, a) = crate::agents::tests::fake_claude_state();
        auto_update(&st, true);
        let busy = crate::tasks::tests::agent(&st, "Busy");
        st.rt.lock().unwrap().running.insert(busy.id.clone(), std::sync::Arc::new(tokio::sync::Notify::new()));
        let restarted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let restart = tokio::spawn({
            let (st, restarted) = (st.clone(), restarted.clone());
            async move {
                let (mut retry_at, mut backoff) = (Some(std::time::Instant::now()), super::RESTART_BACKOFF);
                super::attempt_restart(&st, &mut retry_at, &mut backoff, |_| restarted.store(true, std::sync::atomic::Ordering::SeqCst)).await;
            }
        });
        crate::agents::tests::until("the hold", 30, || st.rt.lock().unwrap().update_hold).await;
        crate::agents::enqueue(&st, &a.id, Some("held until auto-update goes off".into()), "user");
        assert!(!crate::agents::is_running(&st, &a.id));
        auto_update(&st, false);
        tokio::time::timeout(Duration::from_secs(30), restart).await.expect("the wait ends while the run goes on").unwrap();
        assert!(!restarted.load(std::sync::atomic::Ordering::SeqCst), "no restart");
        assert!(st.update.lock().unwrap().before_restart.is_none());
        assert!(!st.rt.lock().unwrap().update_hold);
        let ws = crate::agents::workspace(&st, &a.id);
        crate::agents::tests::until("the held run", 60, || std::fs::read_to_string(ws.join("prompts.log")).unwrap_or_default().contains("held until auto-update goes off")).await;
        crate::agents::tests::until("its end", 60, || !crate::agents::is_running(&st, &a.id)).await;
        st.rt.lock().unwrap().running.remove(&busy.id);
    }

    /// Calling the restart off while it waits for a sweep's or a clean's lock: it ends, holds nothing (no run, no
    /// lock) and says it waits for nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_restart_called_off_while_it_waits_for_a_sweep_or_clean_lets_everything_go() {
        let _one = RESTARTS.lock().await;
        for lock in [&crate::sweep::RUNNING, &crate::sweep::CLEANING] {
            let st = crate::tasks::tests::state();
            let off = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let other = lock.lock().await;
            let (st2, off2) = (st.clone(), off.clone());
            // A retry: no sweep of its own first.
            let restart = tokio::spawn(async move { super::before_restart(&st2, true, &|| off2.load(std::sync::atomic::Ordering::SeqCst)).await.is_none() });
            crate::agents::tests::until("the wait for the lock", 30, || st.update.lock().unwrap().before_restart.is_some()).await;
            assert!(st.rt.lock().unwrap().update_hold, "it holds new runs while it waits");
            off.store(true, std::sync::atomic::Ordering::SeqCst);
            assert!(tokio::time::timeout(Duration::from_secs(30), restart).await.expect("it ends").unwrap(), "called off");
            assert!(!st.rt.lock().unwrap().update_hold);
            assert!(st.update.lock().unwrap().before_restart.is_none());
            drop(other);
            assert!(crate::sweep::RUNNING.try_lock().is_ok() && crate::sweep::CLEANING.try_lock().is_ok(), "no lock left held");
        }
    }

    fn held(st: &crate::state::AppState) -> Option<super::HeldBy> {
        st.update.lock().unwrap().before_restart.as_ref().map(|h| h.what)
    }

    /// Waits up to 30 s for the status to say `what`: other tests take the same sweep locks for a moment.
    async fn holds(st: &crate::state::AppState, what: super::HeldBy) -> bool {
        for _ in 0..300 {
            if held(st) == Some(what) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        false
    }

    /// While the update's own sweep waits or runs, the status says so; once it holds both locks, it says nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_status_says_the_restart_sweeps_until_it_holds_both_locks() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        let other = crate::sweep::RUNNING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move { drop(super::before_restart(&st2, false, &|| false).await) });
        assert!(holds(&st, super::HeldBy::Sweeping).await);
        drop(other);
        restart.await.unwrap();
        assert_eq!(held(&st), None);
    }

    /// Waiting for a clean the user started says so, and a sweep already running is waited for and named too.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_status_names_the_sweep_or_clean_the_restart_waits_for() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        let cleaning = crate::sweep::CLEANING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move { drop(super::before_restart(&st2, true, &|| false).await) });
        assert!(holds(&st, super::HeldBy::Clean).await);
        drop(cleaning);
        restart.await.unwrap();
        assert_eq!(held(&st), None);

        let sweeping = crate::sweep::RUNNING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move { drop(super::before_restart(&st2, true, &|| false).await) });
        assert!(holds(&st, super::HeldBy::Sweep).await);
        drop(sweeping);
        restart.await.unwrap();
        assert_eq!(held(&st), None);
    }

    /// After a normal update the phase is still `updating` when the restart waits: the status says what it waits for.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_normal_update_s_restart_wait_shows_while_updating() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        assert!(super::claim(&st, false).is_some());
        let cleaning = crate::sweep::CLEANING.lock().await;
        let st2 = st.clone();
        let restart = tokio::spawn(async move { drop(super::before_restart(&st2, true, &|| false).await) });
        assert!(holds(&st, super::HeldBy::Clean).await);
        assert_eq!(st.update.lock().unwrap().phase, super::Phase::Updating);
        drop(cleaning);
        restart.await.unwrap();
    }

    fn sweep_log(what: &str, ended_hours_ago: Option<i64>, running: bool) -> crate::sweep::Log {
        let ended_at = ended_hours_ago.map(|h| chrono::Local::now() - chrono::Duration::hours(h));
        crate::sweep::Log { what: what.into(), at: ended_at, ended_at, running, sweep: true, ..Default::default() }
    }

    #[test]
    fn only_a_full_sweep_that_ended_in_the_last_24_hours_counts() {
        let now = chrono::Local::now();
        assert!(super::swept_recently(&sweep_log("Daily sweep", Some(1), false), now));
        assert!(super::swept_recently(&sweep_log("Sweep before update", Some(23), false), now));
        assert!(!super::swept_recently(&sweep_log("Daily sweep", Some(25), false), now), "older than a day");
        assert!(!super::swept_recently(&sweep_log("Daily sweep", None, true), now), "still running");
        assert!(!super::swept_recently(&sweep_log("Daily sweep", None, false), now), "cut off by a restart");
        assert!(!super::swept_recently(&sweep_log("Clean all", Some(1), false), now), "a clean, not a sweep");
        assert!(!super::swept_recently(&crate::sweep::Log::default(), now), "never swept");
    }

    /// With a daily sweep an hour ago, the update restarts without sweeping again; the log stays the daily one.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_update_skips_its_sweep_after_a_recent_daily_sweep() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        let daily = sweep_log("Daily sweep", Some(1), false);
        st.rt.lock().unwrap().sweep = daily.clone();
        let _clean = super::before_restart(&st, false, &|| false).await;
        let log = st.rt.lock().unwrap().sweep.clone();
        assert_eq!((log.what.as_str(), log.ended_at), ("Daily sweep", daily.ended_at));
    }

    /// With the last daily sweep two days ago, the update sweeps as before.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_update_sweeps_when_the_last_sweep_is_older_than_a_day() {
        let _one = RESTARTS.lock().await;
        let st = crate::tasks::tests::state();
        st.rt.lock().unwrap().sweep = sweep_log("Daily sweep", Some(48), false);
        let _clean = super::before_restart(&st, false, &|| false).await;
        assert_eq!(st.rt.lock().unwrap().sweep.what, "Sweep before update");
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
        // Loft's settings with Update from, which a branch must have to be switched to.
        std::fs::create_dir_all(clone.join("backend/src")).unwrap();
        std::fs::write(clone.join("backend/src/settings.rs"), "pub update_from: String,\n").unwrap();
        git(&clone, &["add", "."]);
        git(&clone, &["commit", "-q", "-m", "one"]);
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
        from_in(st, clone, head, "", failed).await
    }

    /// One check with Update from set to `from`, applied as the loop applies it.
    async fn from_in(st: &crate::state::AppState, clone: &std::path::Path, head: &str, from: &str, failed: Option<&(String, String)>) -> serde_json::Value {
        let branch = if from.is_empty() { super::on_branch(clone).await } else { Some(from.to_string()) };
        let result = super::check(clone, head, from).await;
        let default = super::default_branch(clone).await;
        let ask = super::ask(clone, branch.as_deref(), &default, &result).await;
        super::checked(st, head, branch, &default, result, failed, ask);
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

    /// `checkout()` plus a `develop` on origin one commit ahead of main, pushed from another clone; returns
    /// (tempdir, clone, main's sha, the other clone, develop's sha).
    fn two_branches() -> (crate::testdir::TempDir, std::path::PathBuf, String, std::path::PathBuf, String) {
        let (tmp, clone, head) = checkout();
        let other = tmp.join("other");
        git(&tmp, &["clone", "-q", tmp.join("origin.git").to_str().unwrap(), other.to_str().unwrap()]);
        git(&other, &["switch", "-q", "-c", "develop"]);
        git(&other, &["commit", "-q", "--allow-empty", "-m", "dev"]);
        git(&other, &["push", "-q", "-u", "origin", "develop"]);
        let dev = git(&other, &["rev-parse", "HEAD"]);
        (tmp, clone, head, other, dev)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn update_from_switches_the_checkout_to_the_branch_and_then_follows_it() {
        let (_tmp, clone, head, other, dev) = two_branches();
        let st = crate::tasks::tests::state();
        // Choosing develop in Update from is the click for the commit it's at.
        super::approve(&st, &dev);
        let s = from_in(&st, &clone, &head, "develop", None).await;
        assert_eq!((&s["phase"], &s["branch"], &s["current"], &s["latest"]), (&"waiting".into(), &"develop".into(), &head[..7].into(), &dev[..7].into()), "{s}");
        super::pull(&clone, "develop", &dev).await.unwrap();
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD", "@{u}"]), "develop\norigin/develop");
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), dev);
        // Restarted into develop's build: up to date, until develop moves on.
        assert_eq!(from_in(&st, &clone, &dev, "develop", None).await["phase"], "up_to_date");
        git(&other, &["commit", "-q", "--allow-empty", "-m", "dev 2"]);
        git(&other, &["push", "-q"]);
        let next = git(&other, &["rev-parse", "HEAD"]);
        // A push to develop waits for the user's click.
        let s = from_in(&st, &clone, &dev, "develop", None).await;
        assert_eq!((&s["phase"], &s["latest"], &s["latest_sha"], &s["subject"]), (&"available".into(), &next[..7].into(), &next.clone().into(), &"dev 2".into()), "{s}");
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), dev, "nothing pulled");
        super::click(&st, &next).unwrap();
        let s = from_in(&st, &clone, &dev, "develop", None).await;
        assert_eq!((&s["phase"], &s["latest"]), (&"waiting".into(), &next[..7].into()), "{s}");
        super::pull(&clone, "develop", &next).await.unwrap();
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), next);
        // Update from cleared: Loft stays on develop, and a push to it still waits for the click.
        git(&other, &["commit", "-q", "--allow-empty", "-m", "dev 3"]);
        git(&other, &["push", "-q"]);
        let s = from_in(&st, &clone, &next, "", None).await;
        assert_eq!((&s["phase"], &s["branch"], &s["subject"]), (&"available".into(), &"develop".into(), &"dev 3".into()), "{s}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_name_git_refuses_or_origin_hasnt_got_is_refused_and_never_runs_in_a_shell() {
        let (tmp, clone, head, _other, _dev) = two_branches();
        for bad in ["-x", "--help", "HEAD", "a..b", "a b", "x~1", "a@{-1}", "main.lock", "a\nb"] {
            let err = super::can_switch(&clone, bad).await.unwrap_err();
            assert_eq!(err, format!("{bad:?} isn't a branch name git accepts."));
        }
        for missing in ["nope", "$(touch${IFS}pwned)", "`touch${IFS}pwned`", "x;touch${IFS}pwned"] {
            assert_eq!(super::can_switch(&clone, missing).await.unwrap_err(), format!("There's no branch {missing} on origin."));
        }
        assert!(!clone.join("pwned").exists() && !tmp.join("pwned").exists());
        // The loop says so too, and the checkout stays where it was.
        let s = from_in(&crate::tasks::tests::state(), &clone, &head, "nope", None).await;
        assert_eq!((&s["phase"], &s["why"], &s["branch"]), (&"blocked".into(), &"There's no branch nope on origin.".into(), &"nope".into()), "{s}");
        assert!(super::pull(&clone, "nope", &head).await.is_err());
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), "main");
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), head);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn changes_or_commits_not_on_origin_refuse_the_switch() {
        let (_tmp, clone, _head, _other, dev) = two_branches();
        std::fs::write(clone.join("a"), "1").unwrap();
        git(&clone, &["add", "a"]);
        git(&clone, &["commit", "-q", "-m", "a"]);
        git(&clone, &["push", "-q"]);
        let head = git(&clone, &["rev-parse", "HEAD"]);
        std::fs::write(clone.join("a"), "2").unwrap();
        let changes = "Loft's checkout has changes that aren't committed. Commit or drop them to switch to develop.";
        assert_eq!(super::can_switch(&clone, "develop").await.unwrap_err(), changes);
        let s = from_in(&crate::tasks::tests::state(), &clone, &head, "develop", None).await;
        assert_eq!((&s["phase"], &s["why"]), (&"blocked".into(), &changes.into()), "{s}");
        // Untracked files don't count.
        git(&clone, &["checkout", "-q", "--", "a"]);
        std::fs::write(clone.join("untracked"), "").unwrap();
        assert!(super::can_switch(&clone, "develop").await.is_ok());
        git(&clone, &["commit", "-q", "--allow-empty", "-m", "local"]);
        assert_eq!(super::can_switch(&clone, "develop").await.unwrap_err(), "Loft's checkout has 1 commit that isn't on origin. Push or drop them to switch to develop.");
        assert!(super::pull(&clone, "develop", &dev).await.is_err());
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "not switched");
        // A local develop with commits of its own, which the switch would reset, refuses it too.
        git(&clone, &["reset", "-q", "--hard", "origin/main"]);
        git(&clone, &["switch", "-q", "-c", "develop", "origin/develop"]);
        git(&clone, &["commit", "-q", "--allow-empty", "-m", "local dev"]);
        git(&clone, &["switch", "-q", "main"]);
        assert!(super::can_switch(&clone, "develop").await.unwrap_err().starts_with("Loft's checkout has 1 commit that isn't on origin."));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn switching_back_to_an_older_branch_works_and_a_failed_build_shows_its_error() {
        let (_tmp, clone, head, _other, dev) = two_branches();
        super::pull(&clone, "develop", &dev).await.unwrap();
        // Running develop's build, back to main, which is behind it.
        let st = crate::tasks::tests::state();
        let s = from_in(&st, &clone, &dev, "main", None).await;
        assert_eq!((&s["phase"], &s["branch"], &s["latest"]), (&"waiting".into(), &"main".into(), &head[..7].into()), "{s}");
        super::pull(&clone, "main", &head).await.unwrap();
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD", "@{u}"]), "main\norigin/main");
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), head);
        // Its build failed: develop's build still runs, and the error shows until the user picks again.
        let failed = (head.clone(), "`cargo build` failed: error[E0425]".to_string());
        let s = from_in(&st, &clone, &dev, "main", Some(&failed)).await;
        assert_eq!((&s["phase"], &s["error"], &s["branch"], &s["current"]), (&"error".into(), &failed.1.clone().into(), &"main".into(), &dev[..7].into()), "{s}");
        // Restarted into main's build.
        assert_eq!(from_in(&st, &clone, &head, "main", None).await["phase"], "up_to_date");
        // Never set (empty), an older branch the checkout is on isn't built, as before.
        assert_eq!(from_in(&st, &clone, &dev, "", None).await["phase"], "up_to_date");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn settings_refuse_a_branch_loft_cant_switch_to_and_save_one_it_can() {
        use axum::{Json, extract::State};
        let (_tmp, clone, _head, _other, _dev) = two_branches();
        let mut st = crate::tasks::tests::state();
        let c = &st.cfg;
        st.cfg = std::sync::Arc::new(crate::state::Config { port: c.port, root: clone.clone(), storage_dir: c.storage_dir.clone(), xcrun: c.xcrun.clone(), xcode: c.xcode.clone(), derived_data: c.derived_data.clone() });
        let put = |body: serde_json::Value| crate::api::put_settings(State(st.clone()), Json(body));
        let err = put(serde_json::json!({ "update_from": "nope" })).await.unwrap_err();
        assert_eq!((err.0, err.1.as_str()), (axum::http::StatusCode::BAD_REQUEST, "There's no branch nope on origin."));
        assert_eq!(st.settings.get().update_from, "");
        // No wake is pending before the save: one left by another test is used up here, so it can't pass the check below.
        let wait = |ms| tokio::time::timeout(Duration::from_millis(ms), super::nap(Duration::from_secs(60)));
        let _ = wait(0).await;
        assert!(wait(100).await.is_err(), "no wake pending");
        let Json(v) = put(serde_json::json!({ "update_from": " develop " })).await.ok().unwrap();
        assert_eq!(v["settings"]["update_from"], "develop");
        // The update loop's wait ends at once, so the status follows the save.
        assert!(wait(1000).await.is_ok(), "woken");
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "the updater switches, not the save");
        // The save was the click for develop's commit: it installs without another.
        assert_eq!(from_in(&st, &clone, &git(&clone, &["rev-parse", "HEAD"]), "develop", None).await["phase"], "waiting");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_settings_save_that_fails_approves_nothing() {
        use axum::{Json, extract::State};
        let (_tmp, clone, _head, _other, _dev) = two_branches();
        let mut st = crate::tasks::tests::state();
        let c = &st.cfg;
        st.cfg = std::sync::Arc::new(crate::state::Config { port: c.port, root: clone.clone(), storage_dir: c.storage_dir.clone(), xcrun: c.xcrun.clone(), xcode: c.xcode.clone(), derived_data: c.derived_data.clone() });
        // develop can be switched to, but the save fails on another field.
        let err = crate::api::put_settings(State(st.clone()), Json(serde_json::json!({ "update_from": "develop", "idle_timeout_hours": 0 }))).await.unwrap_err();
        assert_eq!(err.1, "Idle timeout must be at least 1 hour");
        assert_eq!(st.settings.get().update_from, "");
        assert_eq!(st.rt.lock().unwrap().update_click.approved, None, "nothing approved");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_at_the_running_commit_switches_without_a_build() {
        let (_tmp, clone, head, _other, _dev) = two_branches();
        git(&clone, &["push", "-q", "origin", "main:refs/heads/same"]);
        let s = from_in(&crate::tasks::tests::state(), &clone, &head, "same", None).await;
        assert_eq!((&s["phase"], &s["branch"], &s["latest"]), (&"up_to_date".into(), &"same".into(), &serde_json::Value::Null), "{s}");
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD", "@{u}"]), "same\norigin/same");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_switch_gives_up_on_an_origin_that_doesnt_answer() {
        let (_tmp, clone, _head, _other, _dev) = two_branches();
        // Takes the connection and never answers.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        git(&clone, &["remote", "set-url", "origin", &format!("git://{}/loft", silent.local_addr().unwrap())]);
        let t = std::time::Instant::now();
        let err = super::can_switch(&clone, "develop").await.unwrap_err();
        assert_eq!(err, "Couldn't fetch updates: origin didn't answer in 2 seconds.");
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "{:?}", t.elapsed());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_name_in_the_wrong_case_isnt_origins_branch() {
        let (_tmp, clone, _head, _other, _dev) = two_branches();
        // On a Mac's disk `Develop` resolves to the ref `develop`; only the exact name is a branch of origin.
        assert_eq!(super::can_switch(&clone, "Develop").await.unwrap_err(), "There's no branch Develop on origin.");
        assert!(super::can_switch(&clone, "develop").await.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_branch_from_before_update_from_is_refused() {
        let (_tmp, clone, head, other, _dev) = two_branches();
        git(&other, &["switch", "-q", "-c", "old", "origin/main"]);
        git(&other, &["rm", "-q", "backend/src/settings.rs"]);
        git(&other, &["commit", "-q", "-m", "before update_from"]);
        git(&other, &["push", "-q", "-u", "origin", "old"]);
        let why = "old is older than Update from: Loft couldn't switch back from it.";
        assert_eq!(super::can_switch(&clone, "old").await.unwrap_err(), why);
        let s = from_in(&crate::tasks::tests::state(), &clone, &head, "old", None).await;
        assert_eq!((&s["phase"], &s["why"]), (&"blocked".into(), &why.into()), "{s}");
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD"]), "main", "not switched");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_default_branch_installs_by_itself() {
        let (tmp, clone, head) = checkout();
        let other = tmp.join("other");
        git(&tmp, &["clone", "-q", tmp.join("origin.git").to_str().unwrap(), other.to_str().unwrap()]);
        git(&other, &["commit", "-q", "--allow-empty", "-m", "two"]);
        git(&other, &["push", "-q"]);
        let two = git(&other, &["rev-parse", "HEAD"]);
        let st = crate::tasks::tests::state();
        for from in ["main", ""] {
            let s = from_in(&st, &clone, &head, from, None).await;
            assert_eq!((&s["phase"], &s["latest"], &s["subject"]), (&"waiting".into(), &two[..7].into(), &serde_json::Value::Null), "{from:?}: {s}");
        }
        assert!(super::click(&st, &two[..7]).is_err(), "nothing to click");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_status_says_whether_the_branch_asks_by_origins_own_default() {
        let (_tmp, clone, head, _other, _dev) = two_branches();
        let st = crate::tasks::tests::state();
        let s = from_in(&st, &clone, &head, "", None).await;
        assert_eq!((&s["phase"], &s["asks"], &s["default_branch"]), (&"up_to_date".into(), &false.into(), &"main".into()), "{s}");
        // origin's default is develop: main, where the checkout stays, asks, also with nothing to update.
        git(&clone, &["fetch", "-q", "origin"]);
        git(&clone, &["remote", "set-head", "origin", "develop"]);
        let s = from_in(&st, &clone, &head, "", None).await;
        assert_eq!((&s["phase"], &s["branch"], &s["asks"], &s["default_branch"]), (&"up_to_date".into(), &"main".into(), &true.into(), &"develop".into()), "{s}");
        let s = from_in(&st, &clone, &head, "develop", None).await;
        assert_eq!((&s["branch"], &s["asks"]), (&"develop".into(), &false.into()), "{s}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_click_installs_the_commit_it_showed_and_a_moved_branch_asks_again() {
        let (_tmp, clone, _head, other, dev) = two_branches();
        super::pull(&clone, "develop", &dev).await.unwrap();
        let st = crate::tasks::tests::state();
        assert_eq!(super::click(&st, &dev[..7]).unwrap_err(), "No update waits for a click.");
        let push = |m: &str| {
            git(&other, &["commit", "-q", "--allow-empty", "-m", m]);
            git(&other, &["push", "-q"]);
            git(&other, &["rev-parse", "HEAD"])
        };
        let a = push("a");
        assert_eq!(from_in(&st, &clone, &dev, "develop", None).await["latest"], a[..7]);
        // The user clicks A, but develop moved on to B before Loft checked again: B asks.
        super::click(&st, &a).unwrap();
        let b = push("b");
        let s = from_in(&st, &clone, &dev, "develop", None).await;
        assert_eq!((&s["phase"], &s["latest"], &s["subject"]), (&"available".into(), &b[..7].into(), &"b".into()), "{s}");
        // A click on what the page showed before is refused, so it never installs a commit the user didn't see.
        assert_eq!(super::click(&st, &a).unwrap_err(), format!("Not installed: develop moved on. Loft now offers {}.", &b[..7]));
        // Only the full sha: another commit sharing its first 7 characters (or its short form) is refused, as a sha
        // Loft never offered.
        let twin = format!("{}{}", &b[..7], if b.ends_with('0') { "1" } else { "0" }.repeat(b.len() - 7));
        for sha in ["", &b[..4], &b[..7], &twin, "deadbeef"] {
            assert_eq!(super::click(&st, sha).unwrap_err(), "That isn't the update Loft offers.", "{sha:?}");
        }
        // The full sha in any case, with spaces around it, is still that sha.
        super::click(&st, &format!(" {}\n", b.to_uppercase())).unwrap();
        assert_eq!(from_in(&st, &clone, &dev, "develop", None).await["phase"], "waiting");
        // C lands while the update waits for agents: the install still takes B, and C asks after the restart.
        push("c");
        super::pull(&clone, "develop", &b).await.unwrap();
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), b);
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "@{u}"]), "origin/develop");
        assert_eq!(from_in(&st, &clone, &b, "develop", None).await["phase"], "available");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_switch_installs_the_commit_the_check_found() {
        let (_tmp, clone, _head, other, dev) = two_branches();
        git(&other, &["commit", "-q", "--allow-empty", "-m", "later"]);
        git(&other, &["push", "-q"]);
        super::pull(&clone, "develop", &dev).await.unwrap();
        assert_eq!(git(&clone, &["rev-parse", "--abbrev-ref", "HEAD", "@{u}"]), "develop\norigin/develop");
        assert_eq!(git(&clone, &["rev-parse", "HEAD"]), dev, "not develop's newer tip");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn changing_update_from_ends_the_wait_for_agents_so_the_loop_checks_again() {
        let st = crate::tasks::tests::state();
        let mut s = st.settings.get();
        (s.auto_update, s.update_from) = (true, "develop".into());
        st.settings.save(s.clone()).unwrap();
        st.rt.lock().unwrap().running.insert("a".into(), std::sync::Arc::new(tokio::sync::Notify::new()));
        let wait = tokio::spawn({
            let st = st.clone();
            async move { super::wait_for_idle(&st, "develop").await }
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!wait.is_finished(), "an agent runs");
        s.update_from = "main".into();
        st.settings.save(s).unwrap();
        super::wake();
        // Well before its 5-second poll: the save's wake reaches it.
        let done = tokio::time::timeout(Duration::from_secs(2), wait).await.expect("woken").unwrap();
        assert!(!done, "not idle: the loop checks main instead of installing develop's commit");
    }

    #[tokio::test]
    async fn only_the_user_clicks_update_not_agents_or_other_sites() {
        let st = crate::tasks::tests::state();
        let app = axum::Router::new().nest("/api", crate::api_routes()).with_state(st.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/api/update/install", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let post = |site: &'static str| reqwest::Client::new().post(&url).header("sec-fetch-site", site).json(&serde_json::json!({ "sha": "abc1234" })).send();
        assert_eq!(post("cross-site").await.unwrap().status(), 403, "a page on another site can't install an update");
        let r = post("same-origin").await.unwrap();
        assert_eq!(r.status(), 409);
        assert_eq!(r.json::<serde_json::Value>().await.unwrap()["error"], "No update waits for a click.");
        // Agents work through their MCP tools, and none of them installs an update.
        let tools = crate::mcp::tools(&st);
        let names: Vec<&str> = tools.as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(!names.is_empty() && !names.iter().any(|n| n.contains("install")), "{names:?}");
    }
}
