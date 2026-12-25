//! The `PreToolUse` hook on Bash that Loft gives every agent. Kills an agent runs by name (`kill`, `pkill`,
//! `killall`) go through Loft, which lets them stop only the agent's own processes and asks the user about any
//! other (processes.rs). This hook spots the kills that would skip it, because they don't run Loft's `kill`
//! function or the commands it puts first on PATH:
//! - the real command by path (`/bin/kill`, `/usr/bin/pkill`), or on Windows by another spelling (`taskkill.exe`,
//!   `TASKKILL`, `C:\Windows\System32\taskkill.exe`) that skips the function;
//! - through `sudo` or `doas`, which reset PATH, or `command` or `builtin`, which skip functions;
//! - a `kill` in another shell's script (`sh -c 'kill 123'`, `bash.exe <<EOF`, `watch 'kill 1'`), where that shell's
//!   own builtin runs, and on Windows any kill `cmd` runs (`cmd //c taskkill //PID 123`, `cmd /d/c "taskkill/pid 1"`,
//!   `start "" taskkill ...`), which finds the real taskkill;
//! - with PATH emptied, changed or unset (`env -i kill 1`, `PATH=/bin; xargs kill`), which finds the real command.
//!
//! On Windows Loft's functions include `taskkill`. It refuses those, telling the agent to run the kill by name, where Loft asks the user about any process that
//! isn't the agent's. (A hook's "ask" doesn't reach the user: in auto mode Claude Code's classifier answers it.)
//! A command that runs PowerShell (`powershell`, `pwsh`), `wmic` or `tskill`, which can stop any process in ways it
//! can't read, goes to Loft instead (`POST /guard/<agent id>`), which asks the user. Everything else runs.
//!
//! Claude runs it before every Bash call, so it is a plain scan of the command's shell text, in this binary
//! (`loft kill-guard`) and before any runtime starts. It looks through wrappers (`xargs`, `find -exec`, `watch`,
//! `env -S`, ...), `sh -c`, `eval`, and shells that read their script from a heredoc or a piped `echo`.
//!
//! It also asks the user before a command changes one of the user's own project checkouts, which agents must leave
//! alone: they work in their own clones under `agent-local-storage`. Every git command but the ones that only read
//! (`status`, `log`, `diff`, `fetch`, `branch` listing, ...) and a build or install (`cargo build`, `pnpm install`,
//! `xcodebuild`) in a folder outside `agent-local-storage` goes to Loft (`POST /guard/<agent id>`), which asks the
//! user about each such folder under the projects folder. The folder is the command's working directory, as `cd`,
//! `cd -`, `pushd` and `popd` leave it (a subshell's stays in it), or the one a folder option names (`git -C`,
//! `--work-tree`, `--git-dir`, `GIT_DIR`, `GIT_WORK_TREE`, `--manifest-path`, `pnpm --dir`, `npm --prefix`).
//! Left out on purpose: `make`, `pnpm run <script>` and other scripts, which may do anything.
//!
//! Its limits, which the prompt rule covers: it guards against honest mistakes, not an agent set on evading it. It
//! reads shell text, so it doesn't see a script file the agent writes and runs, a command name built at run time
//! (`k=/bin/kill; $k 123`), Loft's functions unset or redefined (`unset -f kill`, `alias kill=...`), or other
//! languages sending a signal (osascript, python, node). Shell text nested too deep for it to read asks the user, and
//! so does a command Loft should ask about when Loft doesn't answer.

use std::io::Read;
use std::path::PathBuf;

use serde_json::{Value, json};

mod checkout;
mod kill_scan;
mod lexer;
#[cfg(test)]
mod tests;

use checkout::*;
#[cfg(test)]
pub(crate) use checkout::checkout_changes;
use kill_scan::*;
use lexer::*;

/// The argument that makes this binary run as the hook.
pub const ARG: &str = "kill-guard";
/// Where the hook asks Loft about a change to a user's checkout: `http://127.0.0.1:<port>/guard/<agent id>`, in
/// claude's environment.
pub const URL_VAR: &str = "LOFT_GUARD_URL";

const REFUSAL: &str = "Loft refused this command: it runs kill, pkill, killall or taskkill by path or another \
spelling (`taskkill.exe`), through sudo, `command` or `builtin`, as another shell's `kill` or inside `cmd`, with PATH \
changed, where Loft can't tell whose processes it stops. Run kill, \
pkill or killall (or taskkill on Windows) by name, right in your command: Loft lets them stop your own processes, and \
asks the user before stopping any other.";

/// Runs as the hook: reads Claude Code's hook input on stdin and exits 2, which blocks the call and shows stderr to
/// the agent, for a kill that skips Loft's or a change to a user's checkout the user didn't allow. Input it can't
/// read passes. When Loft doesn't answer, it has Claude Code ask instead.
pub fn hook() -> ! {
    let mut input = String::new();
    let _ = std::io::stdin().read_to_string(&mut input);
    if let Err(why) = check(&input) {
        eprintln!("{why}");
        std::process::exit(2);
    }
    // Loft gives every run a GIT_CEILING_DIRECTORIES (agents.rs), which claude passes on to this hook and the command.
    let ceiling: Vec<PathBuf> = std::env::var_os("GIT_CEILING_DIRECTORIES").map(|v| std::env::split_paths(&v).collect()).unwrap_or_default();
    let changes = outside_changes(&input, &ceiling);
    let unwatched = unwatched_in(&input);
    if let (false, Ok(url)) = (changes.is_empty() && unwatched.is_none(), std::env::var(URL_VAR)) {
        let body = json!({ "changes": changes, "unwatched": unwatched });
        match crate::processes::post(&url, &body.to_string()) {
            Ok(v) if v["allow"] == false => {
                eprintln!("{}", v["message"].as_str().unwrap_or_default());
                std::process::exit(2);
            }
            Ok(_) => {}
            Err(_) => println!("{}", ask(LOFT_DOWN)),
        }
    }
    std::process::exit(0)
}

const LOFT_DOWN: &str = "Loft didn't answer, so it can't tell whether this command stops other processes or changes the user's own checkouts.";

/// The hook's answer that has Claude Code ask before the command runs.
fn ask(reason: &str) -> Value {
    json!({ "hookSpecificOutput": { "hookEventName": "PreToolUse", "permissionDecision": "ask", "permissionDecisionReason": reason } })
}

/// The `hooks` of a settings file that installs the hook, run as `exe kill-guard` (by its Git Bash path on Windows, where
/// Claude Code runs hooks in Git Bash, and by the build an update set aside while it builds the next one, see
/// `processes::pick_loft`). It may wait for the user that long.
pub fn hooks(exe: &std::path::Path) -> Value {
    hooks_on(exe, cfg!(windows))
}

fn hooks_on(exe: &std::path::Path, windows: bool) -> Value {
    let command = if windows {
        format!("{}\"$l\" {ARG}", crate::processes::pick_loft(exe))
    } else {
        format!("'{}' {ARG}", crate::sys::bash_path(exe).replace('\'', r"'\''"))
    };
    let timeout = crate::agents::TOOL_WAIT.as_secs();
    json!({ "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": command, "timeout": timeout }] }] })
}

/// The changes a hook input's command makes to checkouts outside `agent-local-storage`, run under the git `ceiling`.
fn outside_changes(input: &str, ceiling: &[PathBuf]) -> Vec<Change> {
    let Ok(v) = serde_json::from_str::<Value>(input) else { return vec![] };
    let Some(command) = v["tool_input"]["command"].as_str() else { return vec![] };
    // On Windows the folder may come in Git Bash's form (`/c/Users/me`).
    let cwd = match v["cwd"].as_str() {
        Some(c) => crate::sys::from_bash_path(c).map(|c| PathBuf::from(&*c)),
        None => std::env::current_dir().ok(),
    };
    let Some(cwd) = cwd else { return vec![] };
    // Loft's ceiling is the storage folder.
    let storage = ceiling.first().map(|c| real(c.clone())).unwrap_or_default();
    let mut changes = checkout_changes(command, &cwd, ceiling);
    // A kill nested too deep to look for asks too, once.
    if scan(command, 0, false).deep && !changes.iter().any(Change::unchecked) {
        changes.push(Change { folder: outermost_checkout(&cwd), command: TOO_COMPLEX.into() });
    }
    // A command too deep for Loft to check asks wherever it runs, even from an agent's own workspace.
    changes.into_iter().filter(|c| c.unchecked() || !crate::storage::holds_in(&c.folder, &storage)).collect()
}

fn check(input: &str) -> Result<(), &'static str> {
    let v: Value = serde_json::from_str(input).unwrap_or_default();
    match v["tool_input"]["command"].as_str() {
        Some(command) if unscoped(command) => Err(REFUSAL),
        _ => Ok(()),
    }
}

/// Whether `command` runs a kill that skips Loft's (see the module docs).
pub fn unscoped(command: &str) -> bool {
    let f = scan(command, 0, false);
    f.unscoped || (f.kill && f.path)
}

/// The program from `UNWATCHED` that `command` runs (`powershell -Command "Stop-Process ..."`, `cmd //c tskill 12`),
/// through the same wrappers, shells and cmd lines as a kill: Loft asks the user before it runs.
pub fn unwatched(command: &str) -> Option<&'static str> {
    scan(command, 0, false).asks
}

/// A command that runs a program from `UNWATCHED`, which Loft asks the user about.
#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Unwatched {
    pub program: String,
    pub command: String,
}

/// The `Unwatched` of a hook input's command, if it runs one.
fn unwatched_in(input: &str) -> Option<Unwatched> {
    let v: Value = serde_json::from_str(input).ok()?;
    let command = v["tool_input"]["command"].as_str()?;
    unwatched(command).map(|p| Unwatched { program: p.into(), command: command.into() })
}

// ---- Loft's side: `POST /guard/<agent id>` ------------------------------

#[derive(serde::Deserialize)]
pub struct GuardRequest {
    changes: Vec<Change>,
    #[serde(default)]
    unwatched: Option<Unwatched>,
}

/// Asks the user about a command that runs a program from `UNWATCHED`, then about each change to a checkout under the
/// projects folder (that isn't an agent's workspace), one after the other within one `ASK_TIMEOUT` (the hook's own
/// timeout covers one), and answers the hook with whether the command may run. It is Allow once or Deny only: there
/// is no rule to save.
pub async fn handle(
    axum::extract::State(state): axum::extract::State<crate::state::AppState>,
    axum::extract::Path(agent_id): axum::extract::Path<String>,
    axum::Json(req): axum::Json<GuardRequest>,
) -> axum::Json<Value> {
    let projects = state.settings.get().projects_dir;
    let projects = crate::sys::canonical(&projects).unwrap_or(projects);
    let storage = crate::sys::canonical(&state.cfg.storage_dir).unwrap_or_else(|_| state.cfg.storage_dir.clone());
    let deadline = tokio::time::Instant::now() + ASK_TIMEOUT;
    if let Some(u) = req.unwatched
        && let Ok(Some(a)) = state.db.get_agent(&agent_id)
    {
        // The command shows in its own box (the input), so the sentence leaves it out.
        let reason = format!("{} runs {}, which can stop any process, and Loft can't tell whose.", a.name, u.program);
        let input = json!({ "command": u.command });
        // A Kill with no rule: Allow once or Deny.
        let d = crate::agents::ask_permission_for(&state, &a.id, "prompt", "Kill", input, &reason, "", String::new(), deadline.saturating_duration_since(tokio::time::Instant::now())).await;
        if !d.allow {
            let why = d.message.unwrap_or_else(|| "The user denied it.".into());
            let message = format!(
                "Loft didn't run this: it runs {}, which can stop processes that aren't yours, so it asked the user. {why} Stop processes with kill, pkill or killall (or taskkill on Windows) by name, right in your command: Loft lets them stop your own.",
                u.program
            );
            return axum::Json(json!({ "allow": false, "message": message }));
        }
    }
    for change in req.changes {
        // Read again each time: an "Always allow" for one folder may cover the next.
        let Ok(Some(a)) = state.db.get_agent(&agent_id) else { break };
        let at = change.folder.clone();
        let unchecked = change.unchecked();
        // A folder that holds the projects folder (`cd ~/$X`, `cd /Users/*/dev/loft` land somewhere in `~` or `/Users`)
        // may be any checkout in it: that asks too.
        let above = at.is_absolute() && crate::sys::within(&projects, &at) && at != projects;
        if !unchecked && !above && (!crate::sys::within(&at, &projects) || crate::storage::holds_in(&at, &storage)) {
            continue;
        }
        let folder = at.display().to_string();
        // The command shows in its own box (the input), so the sentence leaves it out.
        let reason = if change.command.strip_prefix(TOO_COMPLEX).is_some_and(|c| c.starts_with(": ")) {
            format!("{} runs a command from {folder} after a cd Loft can't follow: what follows may change any of your checkouts", a.name)
        } else if unchecked {
            format!("{} runs a command too complex for Loft to check, from {folder}: it may stop other processes or change your checkouts", a.name)
        } else if above {
            format!("{} wants to run a command somewhere in {folder}, which holds your projects, and Loft can't tell which checkout it changes.", a.name)
        } else {
            format!("{} wants to change your checkout at {folder}, not its own clone.", a.name)
        };
        let input = json!({ "command": change.command, "folder": folder });
        let wait = deadline.saturating_duration_since(tokio::time::Instant::now());
        let d = crate::agents::ask_permission_for(&state, &a.id, "prompt", "Checkout", input, &reason, "", String::new(), wait).await;
        if d.allow {
            continue;
        }
        let why = d.message.unwrap_or_else(|| "The user denied it.".into());
        let ws = crate::agents::workspace(&state, &a.id);
        let what = if unchecked { "is too complex for Loft to check and could stop processes that aren't yours or change the user's own checkouts".to_string() } else { format!("changes {folder}, the user's own checkout") };
        let message = format!(
            "Loft didn't run this: it {what}, so it asked the user. {why} Work in your own clone in your workspace ({}): clone the project there if it isn't yet.",
            ws.display()
        );
        return axum::Json(json!({ "allow": false, "message": message }));
    }
    axum::Json(json!({ "allow": true }))
}

/// How long a change to a user's checkout waits for the user.
#[cfg(not(test))]
const ASK_TIMEOUT: std::time::Duration = crate::agents::PERMISSION_TIMEOUT;
#[cfg(test)]
const ASK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
