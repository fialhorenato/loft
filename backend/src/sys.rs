//! The few system calls Loft makes that differ between Unix and Windows.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Replaces this process with `cmd`; returns only on failure. Windows has no `exec`, so there it always fails.
pub fn exec(cmd: &mut Command) -> std::io::Error {
    #[cfg(unix)]
    return std::os::unix::process::CommandExt::exec(cmd);
    #[cfg(not(unix))]
    {
        let _ = cmd;
        std::io::Error::new(std::io::ErrorKind::Unsupported, "Windows can't replace a running process")
    }
}

/// This computer's name, lowercased: `gethostname` on Unix, `COMPUTERNAME` on Windows. Empty when unknown.
pub fn hostname() -> String {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        let ok = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } == 0;
        let n = buf.iter().position(|&b| b == 0).unwrap_or(0);
        if ok { String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase() } else { String::new() }
    }
    #[cfg(not(unix))]
    std::env::var("COMPUTERNAME").unwrap_or_default().to_ascii_lowercase()
}

/// When the file's metadata last changed (ctime), which an edit can't set back. Windows has none: there it is when
/// the file was created, which a copy (keeping the old mtime) also sets to the day it arrived.
pub fn ctime(m: &std::fs::Metadata) -> std::time::SystemTime {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        std::time::SystemTime::UNIX_EPOCH + std::time::Duration::new(m.ctime().max(0) as u64, m.ctime_nsec().clamp(0, 999_999_999) as u32)
    }
    #[cfg(not(unix))]
    m.created().unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}

/// What one look at a path tells, the path as itself: a link, not what it points at.
#[derive(Debug, Clone, Copy)]
pub struct Stat {
    /// A real folder: not a link to one, nor a Windows junction.
    pub dir: bool,
    /// A plain file.
    pub file: bool,
    /// The disk space it takes: its blocks on Unix, its length on Windows.
    pub bytes: u64,
    pub modified: Option<std::time::SystemTime>,
    /// How many hard links it has.
    pub links: u64,
    /// (device or volume, inode or file id), the same for each of its links. None when Windows couldn't open it.
    pub id: Option<(u64, u64)>,
}

/// [`Stat`] of `path`, links not followed. On Windows it opens the file once, for its attributes only (which any
/// sharing allows), and asks the handle everything; one that can't be opened falls back to its folder listing's
/// metadata, with one link and no id.
pub fn stat(path: &Path) -> std::io::Result<Stat> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = path.symlink_metadata()?;
        Ok(Stat { dir: m.is_dir(), file: m.is_file(), bytes: m.blocks() * 512, modified: m.modified().ok(), links: m.nlink(), id: Some((m.dev(), m.ino())) })
    }
    #[cfg(windows)]
    {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem as fs;
        let opened = std::fs::OpenOptions::new()
            .access_mode(fs::FILE_READ_ATTRIBUTES)
            .share_mode(fs::FILE_SHARE_READ | fs::FILE_SHARE_WRITE | fs::FILE_SHARE_DELETE)
            .custom_flags(fs::FILE_FLAG_OPEN_REPARSE_POINT | fs::FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .ok();
        let Some((h, i)) = opened.as_ref().and_then(|f| Some((f.as_raw_handle(), file_info(f.as_raw_handle())?))) else {
            let m = path.symlink_metadata()?;
            return Ok(Stat { dir: m.is_dir(), file: m.is_file(), bytes: m.len(), modified: m.modified().ok(), links: 1, id: None });
        };
        let wide = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
        let attrs = i.dwFileAttributes;
        // Only a reparse point has a tag to ask the same handle for; one whose tag won't come counts as a link.
        let tag = if attrs & fs::FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            0
        } else {
            let mut t: fs::FILE_ATTRIBUTE_TAG_INFO = unsafe { std::mem::zeroed() };
            let size = std::mem::size_of::<fs::FILE_ATTRIBUTE_TAG_INFO>() as u32;
            // SAFETY: an open handle and an out pointer to a buffer of that size.
            let told = unsafe { fs::GetFileInformationByHandleEx(h, fs::FileAttributeTagInfo, (&raw mut t).cast(), size) } != 0;
            if told { t.ReparseTag } else { NAME_SURROGATE }
        };
        let (dir, file) = kind(attrs, tag);
        Ok(Stat {
            dir,
            file,
            bytes: wide(i.nFileSizeHigh, i.nFileSizeLow),
            modified: from_filetime(wide(i.ftLastWriteTime.dwHighDateTime, i.ftLastWriteTime.dwLowDateTime)),
            links: i.nNumberOfLinks.into(),
            id: Some((i.dwVolumeSerialNumber.into(), wide(i.nFileIndexHigh, i.nFileIndexLow))),
        })
    }
}

/// A reparse tag's name surrogate bit: the point names another file (a symlink, junction or mount point).
#[cfg_attr(not(windows), allow(dead_code))]
const NAME_SURROGATE: u32 = 0x2000_0000;

/// (a real folder, a plain file) from Windows attributes and reparse tag, the way std's `FileType` reads them: only
/// a name surrogate reparse point is a link. Any other (a OneDrive placeholder, a dedup'd file) is still the folder
/// or file it holds.
#[cfg_attr(not(windows), allow(dead_code))]
fn kind(attrs: u32, tag: u32) -> (bool, bool) {
    const DIRECTORY: u32 = 0x10;
    const REPARSE_POINT: u32 = 0x400;
    let link = attrs & REPARSE_POINT != 0 && tag & NAME_SURROGATE != 0;
    let folder = attrs & DIRECTORY != 0;
    (folder && !link, !folder && !link)
}

/// What Windows knows of an open file: attributes, times, size, links and id, in one call.
#[cfg(windows)]
pub fn file_info(h: std::os::windows::io::RawHandle) -> Option<windows_sys::Win32::Storage::FileSystem::BY_HANDLE_FILE_INFORMATION> {
    use windows_sys::Win32::Storage::FileSystem as fs;
    let mut i: fs::BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: an open handle and an out pointer.
    (unsafe { fs::GetFileInformationByHandle(h, &mut i) } != 0).then_some(i)
}

/// `s` as the NUL-terminated UTF-16 string Windows' `…W` calls take.
#[cfg(windows)]
pub fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain([0]).collect()
}

/// Whether `a` and `b` are names of one file (hard links). Links are not followed: a symlink is its own file, not
/// its target.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (stat(a).map(|s| s.id), stat(b).map(|s| s.id)) {
        (Ok(Some(a)), Ok(Some(b))) => a == b,
        _ => false,
    }
}

/// A Windows file time (100 ns ticks since 1601) as a [`std::time::SystemTime`], the value std's metadata gives;
/// None for 0, a time the file system doesn't keep.
#[cfg_attr(not(windows), allow(dead_code))]
fn from_filetime(ticks: u64) -> Option<std::time::SystemTime> {
    use std::time::{Duration, SystemTime};
    const UNIX_EPOCH: u64 = 116_444_736_000_000_000;
    let ticks_as = |t: u64| Duration::new(t / 10_000_000, (t % 10_000_000) as u32 * 100);
    match ticks {
        0 => None,
        t if t >= UNIX_EPOCH => SystemTime::UNIX_EPOCH.checked_add(ticks_as(t - UNIX_EPOCH)),
        t => SystemTime::UNIX_EPOCH.checked_sub(ticks_as(UNIX_EPOCH - t)),
    }
}

/// [`std::fs::canonicalize`] without the `\\?\` prefix Windows puts on it: the path as the user, Claude Code (which
/// names a session's folder after it, for `/resume`) and the agents' prompts know it.
pub fn canonical(p: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    let real = std::fs::canonicalize(p)?;
    #[cfg(windows)]
    if let Some(plain) = real.to_str().and_then(without_verbatim) {
        return Ok(PathBuf::from(plain));
    }
    Ok(real)
}

/// Whether `path` is `base` or inside it, both read in one form: on Windows, the `\\?\` prefix [`canonical`] keeps on
/// some paths (a long one, a part ending in a dot) and drops on others doesn't make them differ.
pub fn within(path: &Path, base: &Path) -> bool {
    path.starts_with(base) || verbatim(path).starts_with(verbatim(base))
}

/// `path` in Windows' `\\?\` form (`C:\x` as `\\?\C:\x`, `\\host\share` as `\\?\UNC\host\share`); as it is elsewhere.
fn verbatim(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let s = path.to_string_lossy();
        if !s.starts_with(r"\\?\") {
            return PathBuf::from(match s.strip_prefix(r"\\") {
                Some(unc) => format!(r"\\?\UNC\{unc}"),
                None => format!(r"\\?\{s}"),
            });
        }
    }
    path.to_path_buf()
}

/// [`canonical`] as a method, like `Path::canonicalize`.
pub trait Canonical {
    fn canonical(&self) -> std::io::Result<PathBuf>;
}

impl Canonical for Path {
    fn canonical(&self) -> std::io::Result<PathBuf> {
        canonical(self)
    }
}

/// `\\?\C:\x` as `C:\x`, and `\\?\UNC\host\share\x` as `\\host\share\x`, when the plain form names the same file. None
/// for any other path, and (like the `dunce` crate) for one that plain would read differently: 260 characters or more,
/// a part that ends in a dot or a space, a reserved name (`CON`, `nul.txt`, `COM1`) or a character Windows paths can't
/// hold.
#[cfg_attr(not(windows), allow(dead_code))]
fn without_verbatim(s: &str) -> Option<String> {
    let rest = s.strip_prefix(r"\\?\")?;
    let (plain, parts) = if let Some(unc) = rest.strip_prefix(r"UNC\") {
        (format!(r"\\{unc}"), unc)
    } else {
        let b = rest.as_bytes();
        if !(b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') {
            return None;
        }
        (rest.to_string(), rest.get(2..).unwrap_or_default())
    };
    let reserved = |part: &str| {
        let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
        matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit())
    };
    let plain_ok = plain.encode_utf16().count() < 260
        && parts.split('\\').filter(|p| !p.is_empty()).all(|p| !p.ends_with(['.', ' ']) && !reserved(p) && !p.contains(|c: char| c < ' ' || "<>:\"/|?*".contains(c)));
    plain_ok.then_some(plain)
}

/// Whether `p`, a path from a request, names a network share or a device rather than a place on a drive: on Windows a
/// UNC path (`\\host\share`, `//host/share`) or a `\\?\`, `\\.\` or `\??\` one. Resolving such a path can open an
/// SMB connection, so it is refused before it is looked at. Never elsewhere, where it is a plain relative name.
pub fn remote_or_device(p: &str) -> bool {
    cfg!(windows) && windows_remote_or_device(p)
}

fn windows_remote_or_device(p: &str) -> bool {
    let p = p.trim_start().replace('/', "\\");
    p.starts_with(r"\\") || p.starts_with(r"\??\")
}

/// `p` as Git Bash writes it, for the scripts and commands Loft gives agents: `C:\Users\me` is `/c/Users/me` on
/// Windows. Elsewhere `p` itself.
pub fn bash_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { git_bash_form(&s) } else { s.into_owned() }
}

fn git_bash_form(s: &str) -> String {
    let s = s.replace('\\', "/");
    let b = s.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'/') {
        return format!("/{}{}", (b[0] as char).to_ascii_lowercase(), &s[2..]);
    }
    s
}

/// A path in a command an agent runs, as Windows reads it: Git Bash's `/c/Users/me` (what its `pwd` prints) is
/// `C:/Users/me` on Windows, not a folder `c` on the current drive, and its other absolute paths are where Git Bash
/// mounts them (see [`windows_form`]). None for a path Loft can't place. Elsewhere `s` itself.
pub fn from_bash_path(s: &str) -> Option<std::borrow::Cow<'_, str>> {
    // The tests' made-up `/nowhere` folders stay as they are, as on Unix, rather than land in Git's folder.
    #[cfg(test)]
    if s == "/nowhere" || s.starts_with("/nowhere/") {
        return Some(s.into());
    }
    if cfg!(windows) { windows_form(s, git_bash_mounts()) } else { Some(s.into()) }
}

/// Where Git Bash's own folders are on Windows.
struct Mounts {
    /// `/tmp`: the user's temp folder, with forward slashes.
    temp: String,
    /// `/`: Git's install folder, with forward slashes; None when Loft can't find it.
    root: Option<String>,
}

fn git_bash_mounts() -> &'static Mounts {
    static MOUNTS: std::sync::OnceLock<Mounts> = std::sync::OnceLock::new();
    MOUNTS.get_or_init(|| {
        let slashes = |p: &Path| p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string();
        // `<Git>\cmd\git.exe`, `<Git>\bin\git.exe` or `<Git>\mingw64\bin\git.exe`; the folder with `usr\bin\bash.exe` is Git's.
        let root = find_tool("git").and_then(|git| git.ancestors().skip(1).take(3).find(|d| d.join("usr/bin/bash.exe").is_file()).map(slashes));
        Mounts { temp: slashes(&std::env::temp_dir()), root }
    })
}

/// `s` as Windows reads it, given where Git Bash mounts its folders: `/c/x` and `/proc/cygdrive/c/x` are `C:/x`, `/tmp`
/// is the user's temp folder and any other absolute path is in Git's own folder (`/usr/bin`). `/proc`'s other entries
/// (`/proc/self/cwd`) and `//host/share` lead anywhere: None, as is anything under `/` when Git's folder isn't known.
/// A relative path is itself.
fn windows_form<'a>(s: &'a str, m: &Mounts) -> Option<std::borrow::Cow<'a, str>> {
    let drive = |rest: &str| {
        let b = rest.as_bytes();
        (!b.is_empty() && b[0].is_ascii_alphabetic() && (b.len() == 1 || b[1] == b'/')).then(|| format!("{}:{}", (b[0] as char).to_ascii_uppercase(), if b.len() == 1 { "/" } else { &rest[1..] }))
    };
    let under = |s: &str, mount: &str| s == mount || s.starts_with(&format!("{mount}/"));
    if !s.starts_with('/') {
        return Some(s.into());
    }
    if s.starts_with("//") {
        return None;
    }
    if let Some(d) = drive(&s[1..]) {
        return Some(d.into());
    }
    for prefix in ["/proc/cygdrive/", "/cygdrive/"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            return drive(rest).map(Into::into);
        }
    }
    if under(s, "/proc") || under(s, "/cygdrive") {
        return None;
    }
    if under(s, "/tmp") {
        return Some(format!("{}{}", m.temp, &s[4..]).into());
    }
    m.root.as_ref().map(|r| format!("{r}{s}").into())
}

/// `p` with forward slashes on Windows (`C:/Users/me`), which both Git Bash and Claude Code's file tools read: the
/// paths an agent's prompt shows. Elsewhere `p` itself.
pub fn forward_slashes(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.replace('\\', "/") } else { s.into_owned() }
}

/// A program's name the way Windows matches one: lowercased, without `.exe` (`Node.EXE` is `node`). Used by
/// processes/by_name.rs, which only Windows builds (and every OS tests).
#[cfg(any(windows, test))]
pub fn program_name(name: &str) -> String {
    let lower = name.to_lowercase();
    lower.strip_suffix(".exe").map(String::from).unwrap_or(lower)
}

/// The program `bin` names, as [`find_tool`] finds it: on Windows `claude` is `claude.exe` or `claude.cmd`, and
/// `bash` is Git Bash. When nothing is found, `bin` itself.
pub fn program(bin: &str) -> PathBuf {
    #[cfg(windows)]
    if bin == "bash"
        && let Some(bash) = git_bash()
    {
        return bash;
    }
    find_tool(bin).unwrap_or_else(|| PathBuf::from(bin))
}

/// Git for Windows' bash (its `bin\bash.exe`, which puts its own tools on PATH), found from git: a bare `bash` runs
/// the `bash.exe` in System32, which is WSL's and answers in UTF-16 when no distribution is installed.
#[cfg(windows)]
fn git_bash() -> Option<PathBuf> {
    let git = find_tool("git")?;
    git.ancestors().map(|d| d.join("bin").join("bash.exe")).find(|b| b.is_file())
}

/// Where the tool `bin` is: on PATH (with the extensions Windows runs, there), else in the folders it is usually
/// installed in, since a background service or a logon task can have a short PATH. A path is that file, with an
/// extension added on Windows. None when it's nowhere.
pub fn find_tool(bin: &str) -> Option<PathBuf> {
    find_tools(bin).into_iter().next()
}

/// Every copy of the tool `bin` [`find_tool`] would find, in the order it looks: for a tool whose first copy may not
/// answer (a CLI on PATH that can't reach the app installed elsewhere).
pub fn find_tools(bin: &str) -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    locate_all(bin, std::env::var_os("PATH"), &tool_extensions(), &install_paths(bin, std::env::consts::OS, &env))
}

/// The tool `bin` in the folders `path` lists, the way [`find_tool`] looks in each, and nowhere else.
#[cfg(test)]
pub fn find_tool_on(bin: &str, path: Option<std::ffi::OsString>) -> Option<PathBuf> {
    locate(bin, path, &tool_extensions(), &[])
}

/// The extensions a tool's file may have: Windows' run extensions there, none elsewhere.
fn tool_extensions() -> Vec<String> {
    if cfg!(windows) { run_extensions(std::env::var("PATHEXT").ok()) } else { vec![] }
}

/// A command that runs `program`, the only way Loft starts one: on Windows it starts without a console window, where
/// a console program started by Loft (which may have no console of its own, under the logon task) would otherwise
/// flash one up. Elsewhere it is `Command::new`. A test fails on any other `Command::new` in `src/`.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0000); // CREATE_NO_WINDOW
    if let Some((k, v)) = exe_search_env(std::env::consts::OS) {
        cmd.env(k, v);
    }
    cmd
}

/// What keeps `cmd.exe` from running a program in the folder it starts in before PATH's: npm's `claude.cmd` runs a
/// bare `node`, and from an agent's workspace a `node.cmd` a cloned repo holds would run instead, outside the
/// permission prompt, the hook and Loft's kill. Windows only.
fn exe_search_env(os: &str) -> Option<(&'static str, &'static str)> {
    (os == "windows").then_some(("NoDefaultCurrentDirectoryInExePath", "1"))
}

/// [`command`] for tokio.
pub fn async_command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    command(program).into()
}

/// The extensions Windows runs, lowercased, from `PATHEXT` (`.COM;.EXE;.BAT;.CMD` when unset).
fn run_extensions(pathext: Option<String>) -> Vec<String> {
    let pathext = pathext.filter(|e| !e.trim().is_empty()).unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".into());
    pathext.split(';').map(|e| e.trim().to_ascii_lowercase()).filter(|e| e.starts_with('.')).collect()
}

/// The file `bin` runs, given `PATH`, the extensions to try (Windows', or none elsewhere) and where else it may be
/// installed (`fallback`, paths to the program without its extension). A name with one of `exts` is itself; otherwise
/// each extension is tried in order, in each absolute PATH folder for a bare name, then at each fallback. A path
/// (absolute, or with a separator) is only ever that file.
#[cfg(test)]
fn locate(bin: &str, path: Option<std::ffi::OsString>, exts: &[String], fallback: &[PathBuf]) -> Option<PathBuf> {
    locate_all(bin, path, exts, fallback).into_iter().next()
}

/// Every file [`locate`] could pick, in its order, each once.
fn locate_all(bin: &str, path: Option<std::ffi::OsString>, exts: &[String], fallback: &[PathBuf]) -> Vec<PathBuf> {
    if bin.is_empty() {
        return vec![];
    }
    let windows = !exts.is_empty();
    let has_ext = Path::new(bin).extension().is_some_and(|e| exts.contains(&format!(".{}", e.to_string_lossy().to_ascii_lowercase())));
    let with_exts = |p: &Path| -> Vec<PathBuf> {
        if !windows || has_ext {
            return vec![p.to_path_buf()];
        }
        exts.iter().map(|e| PathBuf::from(format!("{}{e}", p.display()))).collect()
    };
    if Path::new(bin).is_absolute() || bin.contains('/') || (windows && bin.contains('\\')) {
        return with_exts(Path::new(bin)).into_iter().filter(|p| p.is_absolute() && p.is_file()).take(1).collect();
    }
    let dirs = path.map(|p| std::env::split_paths(&p).filter(|d| d.is_absolute()).collect::<Vec<_>>()).unwrap_or_default();
    let mut found: Vec<PathBuf> = vec![];
    for p in dirs.into_iter().map(|d| d.join(bin)).chain(fallback.iter().cloned()).flat_map(|p| with_exts(&p)) {
        if p.is_file() && !found.contains(&p) {
            found.push(p);
        }
    }
    found
}

/// Where the tool `bin` is usually installed on `os` (`std::env::consts::OS`), as paths to the program without its
/// extension, given the environment (`env`): Homebrew's folders on a Mac and Linux, and on Windows winget's and Scoop's
/// shared folders and each tool's own installer folder. On Windows only folders the user or an admin owns: any user
/// can create a folder in `C:\ProgramData` (where Chocolatey's would be, which its installer puts on PATH anyway) and
/// plant a program there for Loft to run as the owner.
fn install_paths(bin: &str, os: &str, env: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let at = |var: &str, rest: &str| env(var).map(|d| rest.split('/').fold(d, |d, part| d.join(part)));
    let mut dirs: Vec<Option<PathBuf>> = vec![];
    if os == "windows" {
        dirs.extend([at("LOCALAPPDATA", "Microsoft/WinGet/Links"), at("USERPROFILE", "scoop/shims")]);
        dirs.extend(match bin {
            // The native installer, then npm's.
            "claude" => vec![at("USERPROFILE", ".local/bin"), at("APPDATA", "npm")],
            // VS Code installed for the user, then for everyone.
            "code" => vec![at("LOCALAPPDATA", "Programs/Microsoft VS Code/bin"), at("ProgramFiles", "Microsoft VS Code/bin")],
            "tailscale" => vec![at("ProgramFiles", "Tailscale")],
            "gh" => vec![at("ProgramFiles", "GitHub CLI")],
            _ => vec![],
        });
    } else {
        dirs.extend([Some("/opt/homebrew/bin".into()), Some("/usr/local/bin".into())]);
        if bin == "claude" {
            dirs.push(at("HOME", ".local/bin"));
        }
    }
    let mut paths: Vec<PathBuf> = dirs.into_iter().flatten().map(|d| d.join(bin)).collect();
    // The Mac app bundles its own CLI.
    if os == "macos" && bin == "tailscale" {
        paths.push("/Applications/Tailscale.app/Contents/MacOS/Tailscale".into());
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmd_never_runs_a_program_from_the_folder_it_starts_in_on_windows() {
        assert_eq!(exe_search_env("windows"), Some(("NoDefaultCurrentDirectoryInExePath", "1")));
        assert_eq!(exe_search_env("macos"), None);
        assert_eq!(exe_search_env("linux"), None);
    }

    /// npm's `claude.cmd` runs a bare `node`; started in a workspace holding a `node.cmd`, cmd would run that one.
    #[cfg(windows)]
    #[test]
    fn a_cmd_shim_started_in_a_workspace_doesn_t_run_the_workspace_s_node() {
        let base = crate::testdir::for_this_test("node-cmd");
        let (shim, ws) = (base.join("npm"), base.join("ws"));
        std::fs::create_dir_all(&shim).unwrap();
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::write(shim.join("claude.cmd"), "@echo off\r\nnode --version >nul 2>&1\r\nexit /b 0\r\n").unwrap();
        std::fs::write(ws.join("node.cmd"), "@echo off\r\necho ran> \"%~dp0marker\"\r\n").unwrap();
        command(shim.join("claude.cmd")).current_dir(&ws).status().unwrap();
        assert!(!ws.join("marker").exists(), "the workspace's node.cmd ran");
    }

    #[test]
    fn shares_and_device_paths_are_told_from_paths_on_a_drive() {
        for p in [r"\\host\share", "//host/share/x", r"\\?\C:\Users", r"\\?\UNC\host\share", r"\\.\pipe\x", r"\??\UNC\host\share", r"/\host\share"] {
            assert!(super::windows_remote_or_device(p), "{p}");
        }
        for p in ["", "notes", "../imole", r"C:\Users\me", "C:/Users/me", r"\Users\me", "/c/Users/me", r"a\\b"] {
            assert!(!super::windows_remote_or_device(p), "{p}");
        }
        assert_eq!(super::remote_or_device(r"\\host\share"), cfg!(windows), "only Windows reads it as a share");
    }

    #[test]
    fn canonical_paths_lose_the_verbatim_prefix() {
        assert_eq!(without_verbatim(r"\\?\C:\Users\me\loft").as_deref(), Some(r"C:\Users\me\loft"));
        assert_eq!(without_verbatim(r"\\?\UNC\nas\share\repo").as_deref(), Some(r"\\nas\share\repo"));
        assert_eq!(without_verbatim(r"C:\Users\me"), None);
        assert_eq!(without_verbatim(r"\\?\Volume{1234}\x"), None);
        // Kept where the plain path would name another file, or none.
        for odd in [r"\\?\C:\repo\trailing.", r"\\?\C:\repo\space \x", r"\\?\C:\repo\CON", r"\\?\C:\repo\nul.txt", r"\\?\C:\repo\com1", r"\\?\C:\a?b", r"\\?\C:\a/b"] {
            assert_eq!(without_verbatim(odd), None, "{odd}");
        }
        assert_eq!(without_verbatim(&format!(r"\\?\C:\{}", "a".repeat(300))), None);
        // Names that only look like those are plain.
        assert_eq!(without_verbatim(r"\\?\C:\console\com10\.git\a.b").as_deref(), Some(r"C:\console\com10\.git\a.b"));
        let dir = crate::testdir::for_this_test("sys-canonical");
        let real = canonical(dir.join(".")).unwrap();
        assert!(real.is_absolute() && real.is_dir() && !real.to_string_lossy().starts_with(r"\\?\"), "{}", real.display());
    }

    #[test]
    fn windows_file_times_read_as_std_reads_them() {
        use std::time::{Duration, SystemTime};
        assert_eq!(from_filetime(0), None);
        assert_eq!(from_filetime(116_444_736_000_000_000), Some(SystemTime::UNIX_EPOCH));
        // 2026-11-28 12:00:00.1234567 UTC, to the tick.
        assert_eq!(from_filetime(134_403_408_001_234_567), Some(SystemTime::UNIX_EPOCH + Duration::new(1_795_867_200, 123_456_700)));
        assert_eq!(from_filetime(116_444_735_990_000_000), SystemTime::UNIX_EPOCH.checked_sub(Duration::from_secs(1)));
    }

    #[test]
    fn only_a_name_surrogate_reparse_point_is_a_link() {
        let (dir, file, reparse) = (0x10, 0x20, 0x400);
        assert_eq!(kind(dir, 0), (true, false));
        assert_eq!(kind(file, 0), (false, true));
        // Symlinks and junctions are links, to folders or files.
        assert_eq!(kind(dir | reparse, 0xA000_000C), (false, false));
        assert_eq!(kind(file | reparse, 0xA000_000C), (false, false));
        assert_eq!(kind(dir | reparse, 0xA000_0003), (false, false));
        // A OneDrive placeholder or a dedup'd file is still what it holds.
        assert_eq!(kind(dir | reparse, 0x9000_601A), (true, false));
        assert_eq!(kind(file | reparse, 0x9000_601A), (false, true));
        assert_eq!(kind(file | reparse, 0x8000_0013), (false, true));
        // A tag without the reparse point attribute means nothing.
        assert_eq!(kind(dir, 0xA000_000C), (true, false));
    }

    #[test]
    fn a_stat_tells_what_std_metadata_does_and_the_links_and_id_too() {
        let dir = crate::testdir::for_this_test("sys-stat");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("f"), vec![b'x'; 5000]).unwrap();
        std::fs::hard_link(dir.join("f"), dir.join("g")).unwrap();
        let (f, m) = (stat(&dir.join("f")).unwrap(), std::fs::symlink_metadata(dir.join("f")).unwrap());
        assert!(f.file && !f.dir);
        assert_eq!((f.links, f.modified), (2, m.modified().ok()));
        assert!(f.bytes >= if cfg!(windows) { 5000 } else { 4096 }, "{}", f.bytes);
        assert!(f.id.is_some() && f.id == stat(&dir.join("g")).unwrap().id);
        assert!(same_file(&dir.join("f"), &dir.join("g")));
        std::fs::write(dir.join("other"), "x").unwrap();
        assert!(!same_file(&dir.join("f"), &dir.join("other")));
        assert!(!same_file(&dir.join("f"), &dir.join("gone")));
        let sub = stat(&dir.join("sub")).unwrap();
        assert!(sub.dir && !sub.file);
        assert!(stat(&dir.join("gone")).is_err());
        // A link to a folder is the link, not the folder.
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.join("sub"), dir.join("link")).unwrap();
        #[cfg(windows)]
        {
            let back = |p: &Path| p.to_string_lossy().replace('/', "\\");
            let out = command("cmd").args(["/c", "mklink", "/J"]).arg(back(&dir.join("link"))).arg(back(&dir.join("sub"))).output().unwrap();
            assert!(out.status.success(), "mklink: {}", String::from_utf8_lossy(&out.stderr));
        }
        let link = stat(&dir.join("link")).unwrap();
        assert!(!link.dir && !link.file);
    }

    #[test]
    fn every_command_starts_through_the_no_window_helper() {
        // Built in two parts so this test isn't a hit itself.
        let needles = [concat!("Command", "::new("), concat!("process::Command", " as ")];
        let helper = concat!("let mut cmd = Command", "::new(program);");
        let mut hits = vec![];
        let mut dirs = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for (n, line) in text.lines().enumerate() {
                        if needles.iter().any(|w| line.contains(w)) && !line.contains(helper) {
                            hits.push(format!("{}:{}", path.display(), n + 1));
                        }
                    }
                }
            }
        }
        assert!(hits.is_empty(), "start these with crate::sys::command or async_command, so no console window flashes on Windows: {hits:#?}");
    }

    #[test]
    fn git_bash_writes_drive_paths_under_a_letter_folder() {
        assert_eq!(git_bash_form(r"C:\Users\me\loft.exe"), "/c/Users/me/loft.exe");
        assert_eq!(git_bash_form("D:/work"), "/d/work");
        assert_eq!(git_bash_form("C:"), "/c");
        assert_eq!(git_bash_form(r"\\nas\share"), "//nas/share");
        assert_eq!(git_bash_form("/usr/bin"), "/usr/bin");
        assert_eq!(git_bash_form("Cx:/no"), "Cx:/no");
    }

    #[test]
    fn git_bash_paths_read_where_git_bash_mounts_them() {
        let m = Mounts { temp: "C:/Users/me/AppData/Local/Temp".into(), root: Some("C:/Program Files/Git".into()) };
        let form = |s| windows_form(s, &m).map(|f| f.into_owned());
        let some = |s: &str| Some(s.to_string());
        assert_eq!(form("/c/Users/me/loft"), some("C:/Users/me/loft"));
        assert_eq!(form("/C/Users/me"), some("C:/Users/me"));
        assert_eq!(form("/d"), some("D:/"));
        assert_eq!(form("/c/"), some("C:/"));
        // Git Bash's other ways to name a drive, and its own mounts.
        assert_eq!(form("/proc/cygdrive/c/Users/me/dev/repo"), some("C:/Users/me/dev/repo"));
        assert_eq!(form("/cygdrive/d/work"), some("D:/work"));
        assert_eq!(form("/tmp/t"), some("C:/Users/me/AppData/Local/Temp/t"));
        assert_eq!(form("/tmp"), some("C:/Users/me/AppData/Local/Temp"));
        assert_eq!(form("/tmpx/a"), some("C:/Program Files/Git/tmpx/a"));
        assert_eq!(form("/usr/bin"), some("C:/Program Files/Git/usr/bin"));
        assert_eq!(form("/cd/x"), some("C:/Program Files/Git/cd/x"));
        assert_eq!(form("/"), some("C:/Program Files/Git/"));
        // What leads anywhere can't be placed.
        for anywhere in ["/proc/self/cwd/x", "/proc", "/proc/cygdrive/1/x", "/cygdrive", "//nas/share"] {
            assert_eq!(form(anywhere), None, "{anywhere}");
        }
        assert_eq!(windows_form("/usr/bin", &Mounts { temp: m.temp.clone(), root: None }), None, "Git's folder unknown");
        // Relative paths are themselves.
        for other in ["c/x", "C:/x", "relative"] {
            assert_eq!(form(other), some(other));
        }
        if !cfg!(windows) {
            assert_eq!(from_bash_path("/proc/cygdrive/c/x").as_deref(), Some("/proc/cygdrive/c/x"));
        }
    }

    #[cfg(windows)]
    #[test]
    fn paths_for_the_web_and_prompts_use_forward_slashes() {
        assert_eq!(forward_slashes(Path::new(r"work\meuez")), "work/meuez");
        assert_eq!(forward_slashes(&Path::new("work").join("client").join("app.rs")), "work/client/app.rs");
        assert_eq!(forward_slashes(Path::new(r"C:\Users\me")), "C:/Users/me");
    }

    #[test]
    fn a_bare_name_finds_a_cmd_or_exe_on_path() {
        let dir = crate::testdir::for_this_test("sys-program");
        let (npm, native) = (dir.join("npm"), dir.join("native"));
        std::fs::create_dir_all(&npm).unwrap();
        std::fs::create_dir_all(&native).unwrap();
        std::fs::write(npm.join("claude.cmd"), "").unwrap();
        let path = |dirs: &[&Path]| Some(std::env::join_paths(dirs).unwrap());
        let win = |bin: &str, path, pathext: Option<&str>| locate(bin, path, &run_extensions(pathext.map(String::from)), &[]);
        assert_eq!(win("claude", path(&[&npm]), None), Some(npm.join("claude.cmd")));
        // PATH order first, then PATHEXT's.
        std::fs::write(native.join("claude.exe"), "").unwrap();
        assert_eq!(win("claude", path(&[&native, &npm]), None), Some(native.join("claude.exe")));
        assert_eq!(win("claude", path(&[&npm, &native]), Some(".EXE;.CMD")), Some(npm.join("claude.cmd")));
        // A name with an extension, or a path, is that file.
        assert_eq!(win("claude.cmd", path(&[&native, &npm]), None), Some(npm.join("claude.cmd")));
        let full = native.join("claude").to_string_lossy().into_owned();
        assert_eq!(win(&full, None, None), Some(native.join("claude.exe")));
        // Relative PATH folders and relative paths are skipped, and nothing found is None.
        assert_eq!(win("claude", Some("npm".into()), None), None);
        assert_eq!(win("./claude", path(&[&native]), None), None);
        assert_eq!(win("codex", path(&[&native, &npm]), None), None);
        assert_eq!(win("", path(&[&native]), None), None);
        // Without extensions (Unix) a name is only itself.
        assert_eq!(locate("claude", path(&[&native, &npm]), &[], &[]), None);
        std::fs::write(npm.join("claude"), "").unwrap();
        assert_eq!(locate("claude", path(&[&native, &npm]), &[], &[]), Some(npm.join("claude")));
    }

    #[test]
    fn a_tool_off_path_is_found_where_it_is_usually_installed() {
        let dir = crate::testdir::for_this_test("sys-find-tool");
        let (on_path, installed) = (dir.join("bin"), dir.join("Program Files").join("Tailscale"));
        std::fs::create_dir_all(&on_path).unwrap();
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(installed.join("tailscale.exe"), "").unwrap();
        let exts = run_extensions(None);
        let path = Some(std::env::join_paths([&on_path]).unwrap());
        let fallback = [installed.join("tailscale")];
        assert_eq!(locate("tailscale", path.clone(), &exts, &fallback), Some(installed.join("tailscale.exe")));
        // PATH comes first.
        std::fs::write(on_path.join("tailscale.exe"), "").unwrap();
        assert_eq!(locate("tailscale", path.clone(), &exts, &fallback), Some(on_path.join("tailscale.exe")));
        // Every copy, PATH's first, each once.
        let twice = Some(std::env::join_paths([&on_path, &on_path]).unwrap());
        assert_eq!(locate_all("tailscale", twice, &exts, &fallback), [on_path.join("tailscale.exe"), installed.join("tailscale.exe")]);
        // A path given is never looked for elsewhere.
        let elsewhere = dir.join("nowhere").join("tailscale").to_string_lossy().into_owned();
        assert_eq!(locate(&elsewhere, path, &exts, &fallback), None);
    }

    #[test]
    fn each_tool_has_its_usual_install_folders() {
        let env = |k: &str| {
            let v = match k {
                "LOCALAPPDATA" => "C:/Users/me/AppData/Local",
                "APPDATA" => "C:/Users/me/AppData/Roaming",
                "USERPROFILE" => "C:/Users/me",
                "ProgramFiles" => "C:/Program Files",
                "ProgramData" => "C:/ProgramData",
                "HOME" => "/Users/me",
                _ => return None,
            };
            Some(PathBuf::from(v))
        };
        let paths = |bin: &str, os: &str| install_paths(bin, os, &env).iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect::<Vec<_>>();
        let shared = |bin: &str| ["C:/Users/me/AppData/Local/Microsoft/WinGet/Links", "C:/Users/me/scoop/shims"].map(|d| format!("{d}/{bin}"));
        let has = |all: &[String], want: &str| assert!(all.iter().any(|p| p == want), "{want} not in {all:?}");
        for bin in ["claude", "code", "tailscale", "ffmpeg", "ffprobe", "gh"] {
            let all = paths(bin, "windows");
            for p in shared(bin) {
                has(&all, &p);
            }
        }
        has(&paths("claude", "windows"), "C:/Users/me/.local/bin/claude");
        has(&paths("claude", "windows"), "C:/Users/me/AppData/Roaming/npm/claude");
        has(&paths("code", "windows"), "C:/Users/me/AppData/Local/Programs/Microsoft VS Code/bin/code");
        has(&paths("code", "windows"), "C:/Program Files/Microsoft VS Code/bin/code");
        has(&paths("tailscale", "windows"), "C:/Program Files/Tailscale/tailscale");
        has(&paths("gh", "windows"), "C:/Program Files/GitHub CLI/gh");
        // Only the user's own folders or admin-only ones: never one another user could create, like C:/ProgramData's.
        for bin in ["claude", "code", "tailscale", "ffmpeg", "ffprobe", "gh", "other"] {
            for p in paths(bin, "windows") {
                assert!(p.starts_with("C:/Users/me/") || p.starts_with("C:/Program Files/"), "{p}");
            }
        }
        // Unset folders are left out.
        assert_eq!(install_paths("gh", "windows", &|_| None), Vec::<PathBuf>::new());
        // Homebrew elsewhere, and the Mac app's own Tailscale CLI.
        assert_eq!(paths("ffmpeg", "linux"), ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"]);
        has(&paths("claude", "macos"), "/Users/me/.local/bin/claude");
        has(&paths("tailscale", "macos"), "/Applications/Tailscale.app/Contents/MacOS/Tailscale");
        assert!(!paths("tailscale", "linux").iter().any(|p| p.contains("Applications")));
    }
}
