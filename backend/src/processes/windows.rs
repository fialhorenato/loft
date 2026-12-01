//! Agent processes on Windows: owned by Job Object (job.rs), read from the system's snapshot, ended at once (no
//! signals), and found by name by Loft itself (by_name.rs). No sessions, terminals or user ids.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{Output, Plan, by_name, is_test_browser};

/// On Windows only taskkill is a real command (in System32): Git Bash's kill is its builtin, and it has no pkill or
/// killall, which Loft emulates.
pub(super) const TOOLS: &[(&str, &str)] = &[("kill", ""), ("pkill", ""), ("killall", ""), ("taskkill", "taskkill.exe")];

/// The agents' shell is Git Bash.
pub(super) const GIT_BASH: bool = true;

// ---- ownership --------------------------------------------------------

/// Who owns a process: the agent whose job it is in (see job.rs).
pub(super) struct Owners {
    /// The processes in each agent's job, and the agent.
    jobs: HashMap<i32, String>,
}

impl Owners {
    /// Every agent's job, whichever agents' processes count.
    pub(super) fn load(storage: &Path, _agents: &[String]) -> Self {
        let jobs = crate::job::agents(storage).into_iter().flat_map(|id| crate::job::pids(storage, &id).into_iter().map(move |pid| (pid as i32, id.clone()))).collect();
        Owners { jobs }
    }

    pub(super) fn of(&self, p: &Proc) -> Option<&String> {
        self.jobs.get(&p.pid)
    }

    /// The agent a kill's caller runs for: the one whose job it is in.
    pub(super) fn caller(&self, caller: i32) -> Option<&String> {
        self.jobs.get(&caller)
    }

    /// Whether the agent may own any process: only one with a process in its job, so the table isn't read for none.
    pub(super) fn may_own(&self, agent_id: &str) -> bool {
        self.jobs.values().any(|a| a == agent_id)
    }
}

/// Whether no process has the PID: one that isn't in the table taken and isn't running either (it may have started
/// since).
pub(super) fn gone(pid: i32, table: &HashMap<i32, &Proc>) -> bool {
    !table.contains_key(&pid) && signal(pid, 0).is_err()
}

/// Windows has no sessions (see job.rs): none is alive, and the table isn't read for nothing.
pub(super) fn live_sessions(_storage: &Path) -> HashSet<i32> {
    HashSet::new()
}

/// What a Loft that restarts knows of each agent's job (see job.rs).
pub(super) fn remember_jobs(storage: &Path) {
    crate::job::remember_all(storage);
}

/// Stops every process the agent owns, when it is deleted: its whole job ends, with no process table to read.
pub(super) async fn stop_all(storage: &Path, agent_id: &str) {
    let (storage, id) = (storage.to_path_buf(), agent_id.to_string());
    let _ = tokio::task::spawn_blocking(move || {
        crate::job::terminate(&storage, &id);
        crate::job::forget(&storage, &id);
    })
    .await;
}

/// The first stop ends a process: nothing to check before a second.
pub(super) type Mark = ();

pub(super) fn mark(_pid: i32) -> Option<Mark> {
    Some(())
}

/// No grace period: the first stop ended them.
pub(super) fn grace(_storage: &Path, _targets: Vec<(i32, Mark)>) {}

// ---- the process table ------------------------------------------------

pub(super) struct Proc {
    pub(super) pid: i32,
    pub(super) ppid: i32,
    /// Seconds since it started.
    pub(super) age_secs: u64,
    /// Its command line, or its executable when Loft may not read that.
    pub(super) command: String,
    /// A test browser, by its executable (see [`is_test_browser`]).
    pub(super) browser: bool,
    /// Its executable's path.
    exe: String,
}

impl Proc {
    /// Windows has no Xcode helpers: no process is left alone.
    pub(super) fn left_alone(&self) -> bool {
        false
    }
}

/// Every process, from the system's snapshot.
pub(super) fn table() -> Vec<Proc> {
    crate::job::table()
        .into_iter()
        .map(|e| {
            let browser = is_test_browser(&e.exe.replace('\\', "/"));
            let command = e.command.filter(|c| !c.trim().is_empty()).unwrap_or_else(|| e.exe.clone());
            Proc { pid: e.pid as i32, ppid: e.ppid as i32, age_secs: e.age_secs, command, browser, exe: e.exe }
        })
        .collect()
}

// ---- signals ----------------------------------------------------------

pub(super) const SIGTERM: i32 = 15;
pub(super) const SIGKILL: i32 = 9;

/// Windows has no signals: the names kill takes, with the usual numbers.
pub(super) const SIGNALS: &[(&str, i32)] = &[("HUP", 1), ("INT", 2), ("QUIT", 3), ("KILL", SIGKILL), ("TERM", SIGTERM)];

/// Windows has no signals: signal 0 checks the process is alive, and any other ends it.
pub(super) fn signal(pid: i32, signal: i32) -> std::io::Result<()> {
    let pid = u32::try_from(pid).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    if signal != 0 {
        return crate::job::kill(pid);
    }
    if crate::job::alive(pid) { Ok(()) } else { Err(std::io::Error::from(std::io::ErrorKind::NotFound)) }
}

/// Why a process wasn't ended, the way kill says it.
pub(super) fn reason(e: &std::io::Error) -> Option<&'static str> {
    match e.raw_os_error() {
        // ERROR_INVALID_PARAMETER: OpenProcess has no such process.
        Some(87) => Some("No such process"),
        // ERROR_ACCESS_DENIED.
        Some(5) => Some("Operation not permitted"),
        _ => None,
    }
}

// ---- the agent's side ---------------------------------------------------

/// Runs the real command, outside an agent: Windows' taskkill, from System32 (not the shim of that name on PATH). There
/// is none for the others.
pub(super) fn real_command(tool: &str, real: &str, args: &[String]) -> ! {
    if real.is_empty() {
        eprintln!("{tool}: Loft's {tool} works only in an agent's command.");
        std::process::exit(126);
    }
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    match crate::sys::command(root.join("System32").join(real)).args(args).status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("{tool}: {e}");
            std::process::exit(126);
        }
    }
}

// ---- Kill rules -------------------------------------------------------

/// A kill rule names a Unix path: no executable makes one here.
pub(super) fn exe_of(_pid: i32) -> Option<String> {
    None
}

// ---- what a kill command comes to ---------------------------------------

/// `kill -l`: Windows has no /bin/kill to list its signals, so Loft's few.
pub(super) fn list_signals(_args: &[String]) -> Output {
    Output { stdout: format!("{}\n", super::names()), ..Default::default() }
}

/// A PID of 0 or less: Windows has no process groups, and every process there would count as the user's.
pub(super) fn group(_n: i32, _caller: i32, _procs: &[Proc]) -> Result<Vec<i32>, String> {
    Err("Windows has no process groups: name each process by its PID".into())
}

/// `pkill`, `killall` and `taskkill`, which Loft finds itself (by_name.rs). None for another tool.
pub(super) fn plan_by_name(tool: &str, args: &[String], procs: &[Proc], caller_side: &HashSet<i32>, _cwd: Option<&Path>) -> Option<Plan> {
    let named: Vec<by_name::Named> = procs
        .iter()
        .map(|p| by_name::Named { pid: p.pid, ppid: p.ppid, age_secs: p.age_secs, name: p.exe.rsplit(['\\', '/']).next().unwrap_or_default(), command: &p.command })
        .collect();
    match tool {
        "pkill" => Some(by_name::pkill(args, &named, caller_side)),
        "killall" => Some(by_name::killall(args, &named, caller_side)),
        "taskkill" => Some(by_name::taskkill(args, &named, caller_side)),
        _ => None,
    }
}
