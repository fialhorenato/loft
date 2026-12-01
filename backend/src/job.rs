//! Each agent's processes on Windows: a Job Object per agent, which stands in for the Unix process session (see
//! processes.rs). A run's claude starts suspended, joins the agent's job and only then runs, so every process it
//! starts, and theirs, are in the job too: Windows puts a child in its parent's job, and nothing in an agent's job may
//! leave it. A detached server (`nohup … &`) or a daemon stays in it, whatever its parent. Stopping an agent ends its
//! whole job at once: Windows has no SIGTERM to let its processes clean up.
//!
//! The job has no name, so no other process can make it first or open it: Loft reaches it only through the handle it
//! keeps for as long as it runs. A Loft that restarted can't reach the jobs of the one before, so the agent's
//! `<id>.job` file in the agents' files records the job's processes (PID and start time) when a run starts and ends
//! and every minute: after a restart those still running are the agent's too, and stopping it ends them. What they
//! start after the restart, and what started in the minute before it, isn't known: those are nobody's. The agent's
//! next run gets a new job.
//!
//! A PID is reused once its process has ended and its last handle is closed, so Loft ends a process only through a
//! handle it opened and then checked (its start time, or that it started after its parent): while Loft holds that
//! handle the PID stays that process's.
//!
//! These calls block (I/O, and the system's process table in some): async code runs them on tokio's blocking threads.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows_sys::Win32::Foundation::{CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, NTSTATUS, UNICODE_STRING, WAIT_TIMEOUT};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOBOBJECT_BASIC_PROCESS_ID_LIST, JobObjectBasicProcessIdList, QueryInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_SUSPENDED, GetCurrentProcess, GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, ResumeThread, THREAD_SUSPEND_RESUME,
    TerminateProcess, WaitForSingleObject,
};

/// How a run's claude is created: suspended until it is in the agent's job, and with no console window (Loft may run
/// with no console of its own, and each console program would open one).
pub const CREATION_FLAGS: u32 = CREATE_SUSPENDED | CREATE_NO_WINDOW;

/// The exit code of a process Loft ended.
const STOPPED: u32 = 1;

#[link(name = "ntdll", kind = "raw-dylib")]
unsafe extern "system" {
    /// Opens the thread of `process` after `thread` (the first one when `thread` is null), with `access`. Windows has
    /// had it since Vista, though windows-sys doesn't declare it.
    fn NtGetNextThread(process: HANDLE, thread: HANDLE, access: u32, attributes: u32, flags: u32, next: *mut HANDLE) -> NTSTATUS;
}

/// What [`NtGetNextThread`] says after the last thread.
const STATUS_NO_MORE_ENTRIES: NTSTATUS = 0x8000_001A_u32 as NTSTATUS;

/// A handle, closed when dropped.
struct Handle(HANDLE);

impl Handle {
    fn new(h: HANDLE) -> Option<Self> {
        (!h.is_null() && h != INVALID_HANDLE_VALUE).then_some(Handle(h))
    }
}

// SAFETY: a kernel handle may be used and closed from any thread.
unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is open (`new` refuses the invalid ones) and only this owner closes it.
        unsafe { CloseHandle(self.0) };
    }
}

fn marker(storage: &Path, agent_id: &str) -> PathBuf {
    storage.join(crate::agents::AGENT_FILES).join(format!("{agent_id}.job"))
}

/// Loft's handle on each agent's job, by storage folder (a test instance's agents have jobs of their own) and agent.
static JOBS: Mutex<Vec<(PathBuf, String, Handle)>> = Mutex::new(Vec::new());

/// Runs `f` on the agent's job: the one Loft holds, else with `create` a new one (which Loft then holds).
fn with_job<R>(storage: &Path, agent_id: &str, create: bool, f: impl FnOnce(&Handle) -> R) -> std::io::Result<Option<R>> {
    let mut jobs = JOBS.lock().unwrap();
    if let Some((_, _, job)) = jobs.iter().find(|(s, a, _)| s == storage && a == agent_id) {
        return Ok(Some(f(job)));
    }
    if !create {
        return Ok(None);
    }
    // SAFETY: no security attributes and no name, both of which may be null.
    let job = Handle::new(unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) }).ok_or_else(std::io::Error::last_os_error)?;
    let r = f(&job);
    jobs.push((storage.to_path_buf(), agent_id.to_string(), job));
    Ok(Some(r))
}

/// Puts the suspended `child` (started with [`CREATION_FLAGS`]) in the agent's job, creating the job if Loft holds
/// none for it, then lets it run, on a blocking thread. On an error the child has been ended (the caller still waits
/// on it): suspended, it would never exit.
pub async fn join(storage: &Path, agent_id: &str, child: &tokio::process::Child) -> std::io::Result<()> {
    join_with(storage, agent_id, child, resume).await
}

/// [`join`], resuming the child with `resume`.
async fn join_with(storage: &Path, agent_id: &str, child: &tokio::process::Child, resume: impl FnOnce(&Handle) -> std::io::Result<()> + Send + 'static) -> std::io::Result<()> {
    // A handle of Loft's own on the child: tokio's closes when the child is dropped, which may come first.
    let process = child.raw_handle().and_then(|h| duplicate(h.cast())).ok_or_else(|| std::io::Error::other("claude exited before it started"))?;
    let (storage, agent_id) = (storage.to_path_buf(), agent_id.to_string());
    tokio::task::spawn_blocking(move || join_blocking(&storage, &agent_id, &process, resume)).await.map_err(std::io::Error::other)?
}

/// A handle on the process `h` refers to, of Loft's own and with the same access.
fn duplicate(h: HANDLE) -> Option<Handle> {
    let mut copy: HANDLE = std::ptr::null_mut();
    // SAFETY: `h` is open (the caller holds the child), the current process's pseudo handle needs no closing, and an
    // out pointer.
    let ok = unsafe { DuplicateHandle(GetCurrentProcess(), h, GetCurrentProcess(), &mut copy, 0, 0, DUPLICATE_SAME_ACCESS) } != 0;
    if ok { Handle::new(copy) } else { None }
}

fn join_blocking(storage: &Path, agent_id: &str, process: &Handle, resume: impl FnOnce(&Handle) -> std::io::Result<()>) -> std::io::Result<()> {
    let joined = (|| {
        if let Some(dir) = marker(storage, agent_id).parent() {
            std::fs::create_dir_all(dir)?;
        }
        let assign = |job: &Handle| {
            // SAFETY: both handles are Loft's own and open.
            if unsafe { AssignProcessToJobObject(job.0, process.0) } != 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
        };
        with_job(storage, agent_id, true, assign)?.unwrap_or_else(|| Err(std::io::Error::other("no job")))?;
        resume(process).map_err(|e| std::io::Error::new(e.kind(), format!("could not resume it: {e}")))
    })();
    if let Err(e) = joined {
        // SAFETY: Loft's own open handle on the child, with the access tokio's has (all of it).
        unsafe { TerminateProcess(process.0, STOPPED) };
        return Err(e);
    }
    remember(storage, agent_id);
    Ok(())
}

/// Resumes the threads of `process` (a handle with query access), which was created suspended: only its own, with no
/// snapshot of the system's. An error if one of them can't be resumed, or it has none.
fn resume(process: &Handle) -> std::io::Result<()> {
    let mut thread: Option<Handle> = None;
    let mut resumed = 0;
    loop {
        let mut next: HANDLE = std::ptr::null_mut();
        let after = thread.as_ref().map_or(std::ptr::null_mut(), |t| t.0);
        // SAFETY: an open process handle, the open thread it lists after (or null for its first) and an out pointer.
        let status = unsafe { NtGetNextThread(process.0, after, THREAD_SUSPEND_RESUME, 0, 0, &mut next) };
        if status == STATUS_NO_MORE_ENTRIES {
            break;
        }
        if status < 0 {
            return Err(std::io::Error::other(format!("could not list its threads (NTSTATUS {status:#x})")));
        }
        let t = Handle::new(next).ok_or_else(|| std::io::Error::other("no handle on its thread"))?;
        // SAFETY: a thread handle opened with THREAD_SUSPEND_RESUME.
        if unsafe { ResumeThread(t.0) } == u32::MAX {
            return Err(std::io::Error::last_os_error());
        }
        resumed += 1;
        thread = Some(t);
    }
    if resumed == 0 {
        return Err(std::io::Error::other("the process has no thread"));
    }
    Ok(())
}

/// The agents that have had a job.
pub fn agents(storage: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(storage.join(crate::agents::AGENT_FILES)) else { return vec![] };
    dir.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".job").map(String::from)).collect()
}

/// The processes in the job Loft holds for the agent.
fn in_job(storage: &Path, agent_id: &str) -> Vec<u32> {
    with_job(storage, agent_id, false, |job| process_ids(job)).ok().flatten().unwrap_or_default()
}

/// The processes in `job`: the list's two counts, then the IDs, in a buffer grown until every process fits.
fn process_ids(job: &Handle) -> Vec<u32> {
    let first = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList) / std::mem::size_of::<usize>();
    let mut room = 256usize;
    loop {
        let mut buf = vec![0usize; first + room];
        let size = (buf.len() * std::mem::size_of::<usize>()) as u32;
        // SAFETY: an open job handle and a buffer of `size` bytes, aligned for the list (its IDs are usize).
        let ok = unsafe { QueryInformationJobObject(job.0, JobObjectBasicProcessIdList, buf.as_mut_ptr().cast(), size, std::ptr::null_mut()) } != 0;
        // SAFETY: the buffer is aligned and big enough for the list's header, zeroed if the call wrote nothing.
        let list: &JOBOBJECT_BASIC_PROCESS_ID_LIST = unsafe { &*buf.as_ptr().cast() };
        let (assigned, listed) = (list.NumberOfAssignedProcesses as usize, (list.NumberOfProcessIdsInList as usize).min(room));
        if (ok && listed >= assigned) || room >= 1 << 16 {
            return buf[first..first + listed].iter().map(|&p| p as u32).collect();
        }
        room = (assigned + 64).max(room * 2);
    }
}

/// `pid`, opened with `access` (and for limited queries and waiting), while it runs.
fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Handle> {
    let p = open_any(pid, access)?;
    // SAFETY: a process handle opened with PROCESS_SYNCHRONIZE.
    (unsafe { WaitForSingleObject(p.0, 0) } == WAIT_TIMEOUT).then_some(p)
}

/// `pid`, opened as [`open`] does, even if it has ended: a process whose handle someone still holds keeps its place.
fn open_any(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Handle> {
    // SAFETY: no pointers; the handle is closed when dropped.
    Handle::new(unsafe { OpenProcess(access | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, 0, pid) })
}

/// When the process `p` (opened by [`open`]) started, in FILETIME's 100 ns steps since 1601.
fn created(p: &Handle) -> Option<u64> {
    let (mut created, mut exited, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: a handle opened for limited queries and four out pointers.
    (unsafe { GetProcessTimes(p.0, &mut created, &mut exited, &mut kernel, &mut user) } != 0).then(|| ((created.dwHighDateTime as u64) << 32) | created.dwLowDateTime as u64)
}

/// When `pid` started, while it runs.
fn started(pid: u32) -> Option<u64> {
    created(&open(pid, 0)?)
}

/// The processes the agent's file records that still run (the same PID, started at the same time), opened with
/// `access`: what Loft does through these handles reaches them, even if they end meanwhile and their PID is reused.
fn recorded(storage: &Path, agent_id: &str, access: PROCESS_ACCESS_RIGHTS) -> Vec<(u32, Handle)> {
    let text = std::fs::read_to_string(marker(storage, agent_id)).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let (pid, at) = l.split_once(' ')?;
            let (pid, at) = (pid.parse().ok()?, at.parse::<u64>().ok()?);
            let p = open(pid, access)?;
            (created(&p) == Some(at)).then_some((pid, p))
        })
        .collect()
}

/// The agent's processes: those in its job, and those recorded before Loft restarted that still run.
pub fn pids(storage: &Path, agent_id: &str) -> Vec<u32> {
    let mut pids = in_job(storage, agent_id);
    for (pid, _) in recorded(storage, agent_id, 0) {
        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    pids
}

/// Held while an agent's file is written: a run's start or end and the pruner may record the same agent at once, and
/// the last to write must be the last to look.
static RECORDING: Mutex<()> = Mutex::new(());

/// Numbers each write's temporary file, so no two writes share one.
static WRITES: AtomicU64 = AtomicU64::new(0);

/// Records the agent's processes in its file (see the module docs), when they changed. A file Loft can't write is
/// logged: after a restart, the processes it should have recorded are nobody's.
pub fn remember(storage: &Path, agent_id: &str) {
    let _recording = RECORDING.lock().unwrap_or_else(|e| e.into_inner());
    let text: String = pids(storage, agent_id).into_iter().filter_map(|pid| Some(format!("{pid} {}\n", started(pid)?))).collect();
    let path = marker(storage, agent_id);
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return;
    }
    let tmp = path.with_extension(format!("job.{}.tmp", WRITES.fetch_add(1, Ordering::Relaxed)));
    if let Err(e) = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path)) {
        let _ = std::fs::remove_file(&tmp);
        tracing::warn!("agent {agent_id}: could not record its job's processes in {}: {e}", path.display());
    }
}

/// Records every agent's processes.
pub fn remember_all(storage: &Path) {
    for id in agents(storage) {
        remember(storage, &id);
    }
}

/// Ends every process of the agent: its whole job, and those recorded before Loft restarted, opened before the job
/// ends so that a PID reused once it has ended is never theirs. Whether it had any.
pub fn terminate(storage: &Path, agent_id: &str) -> bool {
    let left = recorded(storage, agent_id, PROCESS_TERMINATE);
    // SAFETY: Loft's open handle on the job.
    let ended = with_job(storage, agent_id, false, |job| unsafe { TerminateJobObject(job.0, STOPPED) } != 0).ok().flatten() == Some(true);
    for (_, p) in &left {
        // SAFETY: a process handle opened with PROCESS_TERMINATE. One the job's end ended already refuses, which is fine.
        unsafe { TerminateProcess(p.0, STOPPED) };
    }
    ended || !left.is_empty()
}

/// Forgets the agent's job, when the agent is deleted (after [`terminate`]).
pub fn forget(storage: &Path, agent_id: &str) {
    JOBS.lock().unwrap().retain(|(s, a, _)| !(s == storage && a == agent_id));
    let _ = std::fs::remove_file(marker(storage, agent_id));
}

/// Ends `root` and the processes under it that are in the agent's job, leaving the job's others (a detached server
/// whose shell has exited) running: Windows' stand-in for the SIGTERM after which claude ends its own background
/// shells.
pub fn kill_tree(storage: &Path, agent_id: &str, root: u32) {
    let in_job: std::collections::HashSet<u32> = pids(storage, agent_id).into_iter().collect();
    // claude may have exited already: the handle the caller holds on it keeps its PID, and the start time, its own.
    let Some(root_process) = open_any(root, PROCESS_TERMINATE) else { return };
    let Some(root_at) = created(&root_process) else { return };
    // The job's processes, opened now and held until they are ended.
    let opened: Vec<(u32, u32, u64, Handle)> = parents()
        .into_iter()
        .filter(|&(pid, _)| pid != root && in_job.contains(&pid))
        .filter_map(|(pid, ppid)| {
            let p = open(pid, PROCESS_TERMINATE)?;
            Some((pid, ppid, created(&p)?, p))
        })
        .collect();
    let procs: Vec<(u32, u32, u64)> = opened.iter().map(|&(pid, ppid, at, _)| (pid, ppid, at)).collect();
    let tree = tree(root, root_at, &procs);
    // SAFETY: a process handle opened with PROCESS_TERMINATE.
    unsafe { TerminateProcess(root_process.0, STOPPED) };
    for (pid, _, _, p) in &opened {
        if tree.contains(pid) {
            // SAFETY: as for the root.
            unsafe { TerminateProcess(p.0, STOPPED) };
        }
    }
}

/// The processes under `root` (which started at `root_at`) among `procs` (PID, parent PID, start), `root` first. A
/// child must have started after its parent: one that started before has a parent that ended and whose PID was reused,
/// so it isn't under it. Windows gives start times in steps of the system clock, so a child may share its parent's.
fn tree(root: u32, root_at: u64, procs: &[(u32, u32, u64)]) -> Vec<u32> {
    let mut tree = vec![(root, root_at)];
    let mut i = 0;
    while i < tree.len() {
        let (parent, parent_at) = tree[i];
        let children: Vec<(u32, u64)> =
            procs.iter().filter(|&&(pid, ppid, at)| ppid == parent && at >= parent_at && !tree.iter().any(|&(p, _)| p == pid)).map(|&(pid, _, at)| (pid, at)).collect();
        tree.extend(children);
        i += 1;
    }
    tree.into_iter().map(|(pid, _)| pid).collect()
}

/// Every process's PID and its parent's.
fn parents() -> Vec<(u32, u32)> {
    snapshot().into_iter().map(|e| (e.th32ProcessID, e.th32ParentProcessID)).collect()
}

/// The system's process table, as ToolHelp lists it.
fn snapshot() -> Vec<PROCESSENTRY32W> {
    // SAFETY: no pointers; the snapshot is closed when `snap` is dropped.
    let Some(snap) = Handle::new(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return vec![] };
    let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut list = vec![];
    // SAFETY: an open snapshot and an entry whose `dwSize` is set, as Process32FirstW/NextW ask.
    let mut more = unsafe { Process32FirstW(snap.0, &mut e) } != 0;
    while more {
        list.push(e);
        // SAFETY: as Process32FirstW above.
        more = unsafe { Process32NextW(snap.0, &mut e) } != 0;
    }
    list
}

/// Ends `pid`. A process that has already ended, which a handle someone holds keeps in the table's place, is no
/// process (ERROR_INVALID_PARAMETER, as OpenProcess says), not a refusal: TerminateProcess says access denied.
pub fn kill(pid: u32) -> std::io::Result<()> {
    // SAFETY: no pointers; the handle is closed when dropped.
    let p = Handle::new(unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid) }).ok_or_else(std::io::Error::last_os_error)?;
    // SAFETY: a process handle opened with PROCESS_TERMINATE.
    if unsafe { TerminateProcess(p.0, STOPPED) } == 0 {
        let e = std::io::Error::last_os_error();
        // SAFETY: a process handle opened with PROCESS_SYNCHRONIZE.
        if unsafe { WaitForSingleObject(p.0, 0) } != WAIT_TIMEOUT {
            return Err(std::io::Error::from_raw_os_error(87));
        }
        return Err(e);
    }
    Ok(())
}

/// Whether `pid` is a running process.
pub fn alive(pid: u32) -> bool {
    // SAFETY: no pointers; the handle is closed when dropped.
    let Some(p) = Handle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) }) else { return false };
    // SAFETY: a process handle opened with PROCESS_SYNCHRONIZE.
    unsafe { WaitForSingleObject(p.0, 0) == WAIT_TIMEOUT }
}

/// A process in the system's table.
pub struct Entry {
    pub pid: u32,
    pub ppid: u32,
    /// Its executable's full path, or only its file name when Loft may not open the process.
    pub exe: String,
    /// Its command line, when Loft may read it.
    pub command: Option<String>,
    pub age_secs: u64,
}

/// Every process.
pub fn table() -> Vec<Entry> {
    snapshot()
        .into_iter()
        .map(|e| {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let file = String::from_utf16_lossy(&e.szExeFile[..len]);
            let (exe, command, age_secs) = details(e.th32ProcessID);
            Entry { pid: e.th32ProcessID, ppid: e.th32ParentProcessID, exe: exe.unwrap_or(file), command, age_secs }
        })
        .collect()
}

/// The full path of `pid`'s executable, its command line and how long it has run, when Loft may open it.
fn details(pid: u32) -> (Option<String>, Option<String>, u64) {
    // SAFETY: no pointers; the handle is closed when dropped.
    let Some(p) = Handle::new(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) }) else { return (None, None, 0) };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: a handle opened for limited queries, a buffer of `len` UTF-16 units and its length in and out.
    let exe = (unsafe { QueryFullProcessImageNameW(p.0, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len) } != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]));
    // From 1601 to 1970, in FILETIME's steps.
    let age = created(&p).map_or(0, |ticks| {
        let at = SystemTime::UNIX_EPOCH + Duration::from_nanos(ticks.saturating_sub(116_444_736_000_000_000).saturating_mul(100));
        at.elapsed().map_or(0, |d| d.as_secs())
    });
    (exe, command_line(&p), age)
}

/// The command line of the process `p` (opened for limited queries): a UNICODE_STRING whose text follows it in the
/// buffer, which grows once to the size the first call asks for.
fn command_line(p: &Handle) -> Option<String> {
    let mut room = 1024usize;
    for _ in 0..2 {
        let mut buf = vec![0usize; room.div_ceil(std::mem::size_of::<usize>())];
        let size = (buf.len() * std::mem::size_of::<usize>()) as u32;
        let mut needed = 0u32;
        // SAFETY: a handle opened for limited queries, a buffer of `size` bytes aligned for a UNICODE_STRING, and an out
        // pointer.
        let status = unsafe { NtQueryInformationProcess(p.0, ProcessCommandLineInformation, buf.as_mut_ptr().cast(), size, &mut needed) };
        if status >= 0 {
            // SAFETY: on success the buffer starts with the UNICODE_STRING.
            let text: &UNICODE_STRING = unsafe { &*buf.as_ptr().cast() };
            if text.Buffer.is_null() {
                return None;
            }
            // SAFETY: its text, `Length` bytes, is in `buf`, which outlives the copy made here.
            let chars = unsafe { std::slice::from_raw_parts(text.Buffer, text.Length as usize / 2) };
            return Some(String::from_utf16_lossy(chars));
        }
        if needed as usize <= room {
            return None;
        }
        room = needed as usize;
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A suspended `cmd` that starts a `ping` (which waits 30 s) in the background and waits on another: a tree two
    /// processes deep, with a child its parent doesn't wait for. `ping` by its full path: under `cargo test` the PATH
    /// starts with every folder of whisper.cpp's build (whisper-rs-sys's link paths), too long for cmd to search.
    pub(crate) async fn spawn_tree(storage: &Path, agent_id: &str) -> tokio::process::Child {
        let mut cmd = crate::sys::async_command("cmd");
        cmd.args(["/d", "/c", r"start /b %SystemRoot%\System32\PING.EXE -n 30 127.0.0.1 >nul & %SystemRoot%\System32\PING.EXE -n 30 127.0.0.1 >nul"]).creation_flags(CREATION_FLAGS).kill_on_drop(true);
        let child = cmd.spawn().unwrap();
        join(storage, agent_id, &child).await.unwrap();
        child
    }

    /// The processes in the job, once its tree has started (`want` of them).
    pub(crate) fn wait_for(storage: &Path, agent_id: &str, want: usize) -> Vec<u32> {
        for _ in 0..100 {
            let pids = pids(storage, agent_id);
            if pids.len() >= want {
                return pids;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        pids(storage, agent_id)
    }

    /// Waits until the job's processes stop changing (the same in two looks 200 ms apart): its tree may still be
    /// starting once [`wait_for`] has seen enough of them (cmd's console host, the second ping).
    fn settle(storage: &Path, agent_id: &str) {
        let mut last = pids(storage, agent_id);
        for _ in 0..25 {
            std::thread::sleep(Duration::from_millis(200));
            let now = pids(storage, agent_id);
            if now == last {
                return;
            }
            last = now;
        }
    }

    #[tokio::test]
    async fn the_tree_a_run_starts_is_in_the_agents_job_and_stopping_ends_it() {
        let storage = crate::testdir::for_this_test("job-tree");
        let child = spawn_tree(&storage, "a1").await;
        let root = child.id().unwrap();
        let pids = wait_for(&storage, "a1", 3);
        assert!(pids.len() >= 3 && pids.contains(&root), "{pids:?}");
        assert_eq!(agents(&storage), vec!["a1".to_string()]);
        // Another agent's job holds none of them, and has none.
        assert!(super::pids(&storage, "b2").is_empty());
        assert!(terminate(&storage, "a1"));
        for _ in 0..100 {
            if pids.iter().all(|&p| !alive(p)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(pids.iter().all(|&p| !alive(p)), "{pids:?}");
        forget(&storage, "a1");
        assert!(agents(&storage).is_empty());
    }

    #[tokio::test]
    async fn killing_a_tree_leaves_the_jobs_other_processes() {
        let storage = crate::testdir::for_this_test("job-kill-tree");
        let first = spawn_tree(&storage, "a1").await;
        let second = spawn_tree(&storage, "a1").await;
        let (one, two) = (first.id().unwrap(), second.id().unwrap());
        let pids = wait_for(&storage, "a1", 6);
        kill_tree(&storage, "a1", one);
        std::thread::sleep(Duration::from_millis(300));
        let left = super::pids(&storage, "a1");
        assert!(!alive(one) && !left.contains(&one) && left.contains(&two), "{pids:?} -> {left:?}");
        assert!(left.len() >= 3, "{left:?}");
        terminate(&storage, "a1");
    }

    #[tokio::test]
    async fn after_a_restart_the_processes_recorded_are_still_the_agents() {
        let storage = crate::testdir::for_this_test("job-restart");
        let _child = spawn_tree(&storage, "a1").await;
        let pids = wait_for(&storage, "a1", 3);
        remember(&storage, "a1");
        // A Loft that restarted holds no handle on the job, so it can't reach it.
        JOBS.lock().unwrap().retain(|(s, a, _)| !(*s == storage && a == "a1"));
        assert!(in_job(&storage, "a1").is_empty());
        let known = super::pids(&storage, "a1");
        assert!(pids.iter().all(|p| known.contains(p)), "{pids:?} vs {known:?}");
        assert!(terminate(&storage, "a1"));
        for _ in 0..100 {
            if pids.iter().all(|&p| !alive(p)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(pids.iter().all(|&p| !alive(p)), "{pids:?}");
        // Once they have ended, none is the agent's, even with the same PID again.
        assert!(super::pids(&storage, "a1").is_empty());
    }

    #[tokio::test]
    async fn the_agents_file_is_written_only_when_its_processes_change() {
        let storage = crate::testdir::for_this_test("job-remember");
        let _child = spawn_tree(&storage, "a1").await;
        wait_for(&storage, "a1", 3);
        settle(&storage, "a1");
        remember(&storage, "a1");
        let path = marker(&storage, "a1");
        let (text, at) = (std::fs::read_to_string(&path).unwrap(), std::fs::metadata(&path).unwrap().modified().unwrap());
        assert!(text.lines().count() >= 3, "{text:?}");
        std::thread::sleep(Duration::from_millis(50));
        remember(&storage, "a1");
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), at, "the same processes were written again");
        // Once they have ended, the file says so; no temporary file is left behind.
        terminate(&storage, "a1");
        // Ended, not only out of the job: the file's processes count until they have exited.
        crate::agents::tests::until("the job's processes to end", 10, || super::pids(&storage, "a1").is_empty()).await;
        remember(&storage, "a1");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
        let files: Vec<String> = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(files, vec!["a1.job".to_string()]);
    }

    #[test]
    fn the_table_knows_this_process_and_its_executable() {
        let me = std::process::id();
        let t = table();
        let p = t.iter().find(|p| p.pid == me).unwrap();
        assert!(p.exe.ends_with(".exe"), "{}", p.exe);
        // The test binary runs with arguments of its own (the test filter, `--test-threads`) or at least its path.
        let command = p.command.as_deref().unwrap_or_default();
        let file = p.exe.rsplit('\\').next().unwrap();
        assert!(command.contains(file.trim_end_matches(".exe")), "{command:?} vs {}", p.exe);
        assert!(alive(me));
    }

    #[tokio::test]
    async fn each_storage_folder_has_its_own_job_for_an_agent() {
        let (one, two) = (crate::testdir::for_this_test("job-storage-one"), crate::testdir::for_this_test("job-storage-two"));
        let _child = spawn_tree(&one, "a1").await;
        let pids = wait_for(&one, "a1", 3);
        assert!(pids.len() >= 3, "{pids:?}");
        // A test instance's agent of the same id has no job yet, and gets one of its own.
        assert!(super::pids(&two, "a1").is_empty());
        assert!(!terminate(&two, "a1"));
        assert!(pids.iter().all(|&p| alive(p)));
        terminate(&one, "a1");
    }

    /// A process outside any agent's job: a `ping` that waits 30 s.
    fn stranger() -> tokio::process::Child {
        let mut cmd = crate::sys::async_command("ping");
        cmd.args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).creation_flags(CREATE_NO_WINDOW).kill_on_drop(true);
        cmd.spawn().unwrap()
    }

    #[tokio::test]
    async fn a_recorded_pid_that_another_process_reused_is_not_the_agents_and_stopping_leaves_it() {
        let storage = crate::testdir::for_this_test("job-reused-pid");
        let other = stranger();
        let pid = other.id().unwrap();
        let at = started(pid).unwrap();
        // The file records a process of the agent's that ended, whose PID this process now has: it started later.
        std::fs::create_dir_all(marker(&storage, "a1").parent().unwrap()).unwrap();
        std::fs::write(marker(&storage, "a1"), format!("{pid} {}\n", at - 1)).unwrap();
        assert!(pids(&storage, "a1").is_empty());
        assert!(!terminate(&storage, "a1"));
        std::thread::sleep(Duration::from_millis(200));
        assert!(alive(pid));
        // The same PID started at the time recorded is the agent's, and stopping it ends it.
        std::fs::write(marker(&storage, "a1"), format!("{pid} {at}\n")).unwrap();
        assert_eq!(pids(&storage, "a1"), vec![pid]);
        assert!(terminate(&storage, "a1"));
        crate::agents::tests::until("the recorded process to end", 10, || !alive(pid)).await;
    }

    #[test]
    fn a_tree_leaves_out_children_that_started_before_their_parent() {
        // 10 started at 100; 11 and 12 after it, 13 under 11 after it. 20 claims 10 as its parent but started before
        // it: its parent ended and 10 was reused. 21 under 20 is no more under 10.
        let procs = [(11, 10, 150), (12, 10, 100), (13, 11, 160), (20, 10, 50), (21, 20, 170), (30, 1, 10)];
        assert_eq!(tree(10, 100, &procs), vec![10, 11, 12, 13]);
        // A grandchild older than its own parent is left out too.
        assert_eq!(tree(10, 100, &[(11, 10, 150), (13, 11, 120)]), vec![10, 11]);
    }

    #[tokio::test]
    async fn a_run_whose_claude_cannot_resume_fails_and_its_claude_is_ended() {
        let storage = crate::testdir::for_this_test("job-resume-fails");
        let mut cmd = crate::sys::async_command("cmd");
        cmd.args(["/d", "/c", "ping -n 30 127.0.0.1 >nul"]).creation_flags(CREATION_FLAGS).kill_on_drop(true);
        let mut child = cmd.spawn().unwrap();
        let e = join_with(&storage, "a1", &child, |_| Err(std::io::Error::other("refused"))).await.unwrap_err();
        assert!(e.to_string().contains("could not resume it: refused"), "{e}");
        let status = tokio::time::timeout(Duration::from_secs(10), child.wait()).await.expect("claude was left suspended").unwrap();
        assert_eq!(status.code(), Some(STOPPED as i32));
        terminate(&storage, "a1");
    }

    #[tokio::test]
    async fn resuming_a_process_that_has_ended_fails() {
        let mut child = crate::sys::async_command("cmd").args(["/d", "/c", "exit"]).creation_flags(CREATE_NO_WINDOW).spawn().unwrap();
        let process = duplicate(child.raw_handle().unwrap().cast()).unwrap();
        child.wait().await.unwrap();
        drop(child);
        assert!(resume(&process).is_err());
        // A running one resumes: its threads weren't suspended, which ResumeThread doesn't mind.
        let other = stranger();
        resume(&duplicate(other.raw_handle().unwrap().cast()).unwrap()).unwrap();
    }
}
