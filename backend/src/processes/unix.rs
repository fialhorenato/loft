//! Agent processes on macOS and Linux: owned by process session (see processes.rs), read from `ps`, stopped by
//! signal, and found by name with the system's own `pgrep` and `killall`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{Output, Plan, cost, is_test_browser, sessions_dir};
use crate::sys::Canonical;

/// The tools Loft scopes, and the real command each stands for.
pub(super) const TOOLS: &[(&str, &str)] = &[("kill", "/bin/kill"), ("pkill", "/usr/bin/pkill"), ("killall", "/usr/bin/killall")];

/// The agents' shell is the system's own, not Git Bash.
pub(super) const GIT_BASH: bool = false;

/// How long a stopped agent's processes get to exit after SIGTERM, before SIGKILL.
#[cfg(not(test))]
const STOP_GRACE: Duration = Duration::from_secs(5);
#[cfg(test)]
const STOP_GRACE: Duration = Duration::from_millis(300);

// ---- ownership --------------------------------------------------------

/// Records process session `sid` as the agent's.
pub fn record(storage: &Path, agent_id: &str, sid: u32) -> anyhow::Result<()> {
    let dir = sessions_dir(storage, agent_id);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(sid.to_string()), "")?;
    Ok(())
}

/// The process sessions the agent's runs used.
pub(super) fn sessions(storage: &Path, agent_id: &str) -> HashSet<i32> {
    let Ok(dir) = std::fs::read_dir(sessions_dir(storage, agent_id)) else { return HashSet::new() };
    dir.flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect()
}

/// Every recorded session, and the agent it belongs to.
fn session_owners(storage: &Path) -> HashMap<i32, String> {
    let mut owners = HashMap::new();
    let Ok(dir) = std::fs::read_dir(storage.join(crate::agents::AGENT_FILES)) else { return owners };
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if let Some(id) = name.strip_suffix(".sessions") {
            owners.extend(sessions(storage, id).into_iter().map(|sid| (sid, id.to_string())));
        }
    }
    owners
}

/// Who owns a process: the agent whose session it runs in, else the agent of the nearest process it runs under that
/// is in an agent's session, else the agent whose workspace holds its working folder.
pub(super) struct Owners {
    pub(super) sessions: HashMap<i32, String>,
    /// Each agent's workspace, resolved (a process's working folder comes resolved), and its id.
    pub(super) workspaces: Vec<(PathBuf, String)>,
    pub(super) uid: u32,
}

impl Owners {
    /// The recorded sessions, and the workspaces of `agents`: every agent's, or only the one whose processes count.
    pub(super) fn load(storage: &Path, agents: &[String]) -> Self {
        let workspaces = agents.iter().filter_map(|id| Some((storage.join(id).canonical().ok()?, id.clone()))).collect();
        Owners { sessions: session_owners(storage), workspaces, uid: unsafe { libc::getuid() } }
    }

    /// The agent `p` is: the one of its session, else the one of the nearest session above it before Loft or a GUI
    /// app (a child that left its parent's session, like node's `detached` or Python's `start_new_session`, while
    /// that parent runs), else, for a process of the user's with no terminal that runs under neither Loft nor a GUI
    /// app, the one whose workspace holds its working folder.
    pub(super) fn of(&self, p: &Proc) -> Option<&String> {
        let sid = session_of(p.pid)?;
        if let Some(id) = std::iter::once(&sid).chain(&p.sessions_above).find_map(|s| self.sessions.get(s)) {
            return Some(id);
        }
        if self.workspaces.is_empty() || p.uid != self.uid || p.tty || p.under_app {
            return None;
        }
        let cwd = cwd_of(p.pid)?;
        self.workspaces.iter().find(|(w, _)| cwd.starts_with(w)).map(|(_, id)| id)
    }

    /// The agent a kill's caller runs for: the one whose session it is in.
    pub(super) fn caller(&self, caller: i32) -> Option<&String> {
        session_of(caller).and_then(|sid| self.sessions.get(&sid))
    }

    /// Whether the agent may own any process: any agent may (by working folder), so the table is read.
    pub(super) fn may_own(&self, _agent_id: &str) -> bool {
        true
    }
}

/// The working folder of `pid`, if Loft may read it (a process of the user's).
#[cfg(target_os = "macos")]
fn cwd_of(pid: i32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
    let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size) };
    if got != size {
        return None;
    }
    let path = unsafe { std::ffi::CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast()) };
    (!path.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(path.to_bytes())))
}

#[cfg(not(target_os = "macos"))]
fn cwd_of(pid: i32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// The process session of `pid`, if it is alive.
pub(super) fn session_of(pid: i32) -> Option<i32> {
    let sid = unsafe { libc::getsid(pid) };
    (sid > 0).then_some(sid)
}

/// The process group of `pid`, if it is alive.
fn group_of(pid: i32) -> Option<i32> {
    let pgid = unsafe { libc::getpgid(pid) };
    (pgid >= 0).then_some(pgid)
}

/// Whether no process has the PID.
pub(super) fn gone(pid: i32, _table: &HashMap<i32, &Proc>) -> bool {
    session_of(pid).is_none()
}

/// The sessions some process still runs in, for pruning the records (one process table read).
pub(super) fn live_sessions(storage: &Path) -> HashSet<i32> {
    cost(storage, "table");
    super::table().iter().filter_map(|p| session_of(p.pid)).collect()
}

/// Unix has no jobs to remember (see job.rs).
pub(super) fn remember_jobs(_storage: &Path) {}

/// Stops every process the agent owns, when it is deleted: SIGTERM, then SIGKILL (see [`super::stop`]).
pub(super) async fn stop_all(storage: &Path, agent_id: &str) {
    super::stop(storage, agent_id, || true, false).await;
}

/// What tells a process being stopped is still the same one after the grace period: its session.
pub(super) type Mark = i32;

/// The mark of a process about to be stopped. None when it's gone already.
pub(super) fn mark(pid: i32) -> Option<Mark> {
    session_of(pid)
}

/// After SIGTERM, SIGKILL for any of the processes still there once the grace period is over.
pub(super) fn grace(storage: &Path, targets: Vec<(i32, Mark)>) {
    if targets.is_empty() {
        return;
    }
    cost(storage, "grace");
    tokio::spawn(async move {
        tokio::time::sleep(STOP_GRACE).await;
        // Only a process still in the session: the PID may belong to another one by now.
        for (pid, sid) in targets {
            if session_of(pid) == Some(sid) {
                let _ = signal(pid, SIGKILL);
            }
        }
    });
}

// ---- the process table ------------------------------------------------

/// Xcode's helper daemons, which `xcrun` and `xcodebuild` start and which never exit. They run in the agent's
/// session but aren't its processes: Clean doesn't list them, and the idle stop and Stop them leave them alone.
const HELPERS: [&str; 4] = ["DTServiceHub", "DTDeviceKit", "XCBBuildService", "SWBBuildService"];

/// Whether `comm`, a process's executable path with no arguments (`ps -o comm=`), is one of the helpers inside an
/// app bundle: decided from the executable, not from the arguments. `comm` is argv[0] on macOS, so an agent can
/// still spoof the name (`exec -a`, a symlink) and hide a process from Clean; that low risk is accepted.
pub(super) fn is_helper(comm: &str) -> bool {
    comm.contains(".app/") && HELPERS.contains(&comm.rsplit('/').next().unwrap_or_default())
}

pub(super) struct Proc {
    pub(super) pid: i32,
    pub(super) ppid: i32,
    pub(super) uid: u32,
    /// Seconds since it started.
    pub(super) age_secs: u64,
    pub(super) command: String,
    /// One of Xcode's helpers, by its executable.
    pub(super) helper: bool,
    /// A test browser, by its executable (see [`is_test_browser`]).
    pub(super) browser: bool,
    /// It has a terminal: the user's shell, or something run in it.
    pub(super) tty: bool,
    /// It, or a process it runs under, is Loft or a GUI app: never an agent's by its working folder.
    pub(super) under_app: bool,
    /// The sessions of the processes it runs under, nearest first, up to Loft or a GUI app (or launchd).
    pub(super) sessions_above: Vec<i32>,
}

impl Proc {
    /// One no agent owns though it runs in an agent's session: an Xcode helper.
    pub(super) fn left_alone(&self) -> bool {
        self.helper
    }
}

/// `ps`'s elapsed time, `[[dd-]hh:]mm:ss`, in seconds.
pub(super) fn etime(s: &str) -> Option<u64> {
    let (days, rest) = s.split_once('-').map_or((0, s), |(d, r)| (d.parse().unwrap_or(0), r));
    let parts: Vec<u64> = rest.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    Some(days * 86400 + parts.iter().fold(0, |t, x| t * 60 + x))
}

/// Every process, from `ps`.
pub(super) fn table() -> Vec<Proc> {
    let Ok(out) = crate::sys::command("/bin/ps").args(["-axww", "-o", "pid=,ppid=,uid=,etime=,tty=,command="]).output() else {
        return vec![];
    };
    // The executable on its own: `command` mixes it with arguments the agent chooses.
    let (mut helpers, mut apps, mut browsers) = (HashSet::new(), HashSet::new(), HashSet::new());
    if let Ok(o) = crate::sys::command("/bin/ps").args(["-axww", "-o", "pid=,comm="]).output() {
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            let (pid, comm) = field(l);
            let Ok(pid) = pid.parse::<i32>() else { continue };
            if is_helper(comm) {
                helpers.insert(pid);
            }
            if is_gui_app(comm) {
                apps.insert(pid);
            }
            if is_test_browser(comm) {
                browsers.insert(pid);
            }
        }
    }
    apps.insert(std::process::id() as i32);
    let mut procs: Vec<Proc> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let (pid, rest) = field(line);
            let (ppid, rest) = field(rest);
            let (uid, rest) = field(rest);
            let (age, rest) = field(rest);
            let (tty, command) = field(rest);
            let pid: i32 = pid.parse().ok()?;
            let tty = !matches!(tty, "??" | "?" | "-");
            Some(Proc { pid, ppid: ppid.parse().ok()?, uid: uid.parse().ok()?, age_secs: etime(age).unwrap_or(0), command: command.to_string(), helper: helpers.contains(&pid), browser: browsers.contains(&pid), tty, under_app: false, sessions_above: vec![] })
        })
        .collect();
    mark_under_app(&mut procs, &apps, session_of);
    procs
}

/// Whether `comm`, a process's executable path, is a GUI app's (the app's own or a helper app's, like VS Code's
/// `Code Helper (Plugin)`), installed in /Applications or ~/Applications (where JetBrains Toolbox puts its IDEs).
/// Postgres.app's `postgres` isn't: it's in `bin`, not `MacOS`.
pub(super) fn is_gui_app(comm: &str) -> bool {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty()).map(|h| format!("{}/Applications/", h.trim_end_matches('/')));
    (comm.starts_with("/Applications/") || home.is_some_and(|h| comm.starts_with(&h))) && comm.contains(".app/Contents/MacOS/")
}

/// Marks the processes that are, or run under, one of `apps` (Loft and the GUI apps), and lists the sessions
/// (`sid_of`) of the processes each one runs under, up to the first app.
pub(super) fn mark_under_app(procs: &mut [Proc], apps: &HashSet<i32>, sid_of: impl Fn(i32) -> Option<i32>) {
    let parents: HashMap<i32, i32> = procs.iter().map(|p| (p.pid, p.ppid)).collect();
    let mut sids: HashMap<i32, Option<i32>> = HashMap::new();
    for p in procs.iter_mut() {
        let (mut pid, mut seen) = (p.pid, HashSet::new());
        while pid > 1 && seen.insert(pid) {
            if apps.contains(&pid) {
                p.under_app = true;
                break;
            }
            if pid != p.pid {
                let sid = *sids.entry(pid).or_insert_with(|| sid_of(pid));
                if let Some(sid) = sid.filter(|s| p.sessions_above.last() != Some(s)) {
                    p.sessions_above.push(sid);
                }
            }
            pid = parents.get(&pid).copied().unwrap_or(0);
        }
    }
}

/// The first whitespace-separated field of `s`, and the rest.
fn field(s: &str) -> (&str, &str) {
    let s = s.trim_start();
    let end = s.find(char::is_whitespace).unwrap_or(s.len());
    (&s[..end], s[end..].trim_start())
}

// ---- signals ----------------------------------------------------------

pub(super) const SIGTERM: i32 = libc::SIGTERM;
pub(super) const SIGKILL: i32 = libc::SIGKILL;

pub(super) const SIGNALS: &[(&str, i32)] = &[
    ("HUP", libc::SIGHUP),
    ("INT", libc::SIGINT),
    ("QUIT", libc::SIGQUIT),
    ("ILL", libc::SIGILL),
    ("TRAP", libc::SIGTRAP),
    ("ABRT", libc::SIGABRT),
    ("FPE", libc::SIGFPE),
    ("KILL", libc::SIGKILL),
    ("BUS", libc::SIGBUS),
    ("SEGV", libc::SIGSEGV),
    ("SYS", libc::SIGSYS),
    ("PIPE", libc::SIGPIPE),
    ("ALRM", libc::SIGALRM),
    ("TERM", libc::SIGTERM),
    ("URG", libc::SIGURG),
    ("STOP", libc::SIGSTOP),
    ("TSTP", libc::SIGTSTP),
    ("CONT", libc::SIGCONT),
    ("CHLD", libc::SIGCHLD),
    ("TTIN", libc::SIGTTIN),
    ("TTOU", libc::SIGTTOU),
    ("IO", libc::SIGIO),
    ("XCPU", libc::SIGXCPU),
    ("XFSZ", libc::SIGXFSZ),
    ("VTALRM", libc::SIGVTALRM),
    ("PROF", libc::SIGPROF),
    ("WINCH", libc::SIGWINCH),
    ("USR1", libc::SIGUSR1),
    ("USR2", libc::SIGUSR2),
];

/// Sends `signal` to `pid`.
pub(super) fn signal(pid: i32, signal: i32) -> std::io::Result<()> {
    if unsafe { libc::kill(pid, signal) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
}

/// Why a signal wasn't sent, the way kill says it.
pub(super) fn reason(e: &std::io::Error) -> Option<&'static str> {
    match e.raw_os_error() {
        Some(libc::ESRCH) => Some("No such process"),
        Some(libc::EPERM) => Some("Operation not permitted"),
        _ => None,
    }
}

// ---- the agent's side ---------------------------------------------------

/// Runs the real command, outside an agent.
pub(super) fn real_command(tool: &str, real: &str, args: &[String]) -> ! {
    let e = crate::sys::exec(crate::sys::command(real).args(args));
    eprintln!("{tool}: {e}");
    std::process::exit(126);
}

// ---- Kill rules -------------------------------------------------------

/// The real executable path of `pid` from the kernel, not `ps`'s argv[0], which a process can set to anything.
#[cfg(target_os = "macos")]
pub(super) fn exe_of(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; 4096];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

#[cfg(not(target_os = "macos"))]
pub(super) fn exe_of(_pid: i32) -> Option<String> {
    None
}

// ---- what a kill command comes to ---------------------------------------

/// `kill -l`: /bin/kill's own list.
pub(super) fn list_signals(args: &[String]) -> Output {
    run("/bin/kill", args, None)
}

/// What a PID of 0 or less reaches: `0` the caller's process group, `-1` every process the user owns but the caller,
/// `-<pgid>` a process group.
pub(super) fn group(n: i32, caller: i32, procs: &[Proc]) -> Result<Vec<i32>, String> {
    let in_group = |pgid: Option<i32>| -> Vec<i32> { procs.iter().map(|p| p.pid).filter(|&p| pgid.is_some() && group_of(p) == pgid).collect() };
    let uid = unsafe { libc::getuid() };
    Ok(match n {
        0 => in_group(group_of(caller)),
        -1 => procs.iter().filter(|p| p.uid == uid && p.pid != caller && p.pid > 1).map(|p| p.pid).collect(),
        n => in_group(Some(-n)),
    })
}

/// `pkill` and `killall`, found by the system's own `pgrep` and `killall -s`. None for another tool.
pub(super) fn plan_by_name(tool: &str, args: &[String], _procs: &[Proc], caller_side: &HashSet<i32>, cwd: Option<&Path>) -> Option<Plan> {
    match tool {
        "pkill" => Some(plan_pkill(args, caller_side, cwd)),
        "killall" => Some(plan_killall(args, caller_side, cwd)),
        _ => None,
    }
}

/// `pkill [-signal] <pgrep options> pattern`: the processes `pgrep` finds with the same options, but the caller and
/// what it runs under, which pkill leaves out too.
fn plan_pkill(args: &[String], caller_side: &HashSet<i32>, cwd: Option<&Path>) -> Plan {
    let (signal, rest) = match args.first().and_then(|a| super::signal_of(a.strip_prefix('-')?)) {
        Some(sig) => (sig, &args[1..]),
        None => (SIGTERM, args),
    };
    // `-I` asks before each kill, which no one can answer here.
    let rest: Vec<String> = rest.iter().filter(|a| *a != "-I").cloned().collect();
    let found = run("/usr/bin/pgrep", &rest, cwd);
    if found.code != 0 {
        return Plan::Done(Output { stdout: String::new(), stderr: found.stderr.replace("pgrep", "pkill"), code: found.code });
    }
    let pids = found.stdout.lines().filter_map(|l| field(l).0.parse().ok()).filter(|p| !caller_side.contains(p)).collect();
    Plan::Signal { signal, pids, out: Output::default() }
}

/// `killall [-signal] [options] name...`: what `killall -s` (show only) lists with the same options, but the caller
/// and what it runs under. `-s` and `-l` themselves only print.
fn plan_killall(args: &[String], caller_side: &HashSet<i32>, cwd: Option<&Path>) -> Plan {
    if args.iter().any(|a| a == "-s" || a == "-l") {
        return Plan::Done(run("/usr/bin/killall", args, cwd));
    }
    let shown = run("/usr/bin/killall", &[&["-s".to_string()], args].concat(), cwd);
    if shown.code != 0 {
        return Plan::Done(shown);
    }
    // One `kill -<signal> <pid>` line a process.
    let mut signal = SIGTERM;
    let mut pids = vec![];
    for line in shown.stdout.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let ["kill", sig, pid] = words[..]
            && let (Some(s), Ok(p)) = (super::signal_of(sig.trim_start_matches('-')), pid.parse::<i32>()) {
                signal = s;
                if !caller_side.contains(&p) {
                    pids.push(p);
                }
            }
    }
    Plan::Signal { signal, pids, out: Output::default() }
}

/// Runs a command that only looks processes up or prints (`pgrep`, `killall -s`, `kill -l`), in `cwd` if given.
fn run(bin: &str, args: &[String], cwd: Option<&Path>) -> Output {
    let mut cmd = crate::sys::command(bin);
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    match cmd.args(args).output() {
        Ok(o) => Output {
            code: o.status.code().unwrap_or(1),
            stdout: String::from_utf8_lossy(&o.stdout).into(),
            stderr: String::from_utf8_lossy(&o.stderr).into(),
        },
        Err(e) => Output::error(1, format!("{bin}: {e}\n")),
    }
}
