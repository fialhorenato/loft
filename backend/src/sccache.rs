//! sccache shares compiled Rust dependencies between agents, so a second agent building the same crates reuses
//! what the first built. Loft uses it only for a project that turned it on (Project settings, off by default: agents
//! share one cache) and only when it's installed (`brew install sccache`); it never installs it.
//! One cache lives in Loft's data folder, capped at [`LIMIT_BYTES`], and only agent runs get `RUSTC_WRAPPER`: the
//! user's shell is left alone.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// The cache's cap: `SCCACHE_CACHE_SIZE`, and what Settings shows.
pub const LIMIT_BYTES: u64 = 10 * 1024 * 1024 * 1024;

/// The port of Loft's own sccache server, off sccache's default (4226), so Loft only ever stops its own.
const PORT: &str = "4227";

/// Where Loft may be started with a PATH that lacks Homebrew's folders (a launch agent).
const BREW: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

/// The cache folder, in Loft's data folder `data_dir`.
pub fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("sccache")
}

/// The installed `sccache`, found on `path` (a PATH value) or in Homebrew's folders.
fn find(path: Option<OsString>) -> Option<PathBuf> {
    let path = path.unwrap_or_default();
    std::env::split_paths(&path).chain(BREW.iter().map(PathBuf::from)).map(|d| d.join("sccache")).find(|p| p.is_file())
}

pub fn installed() -> Option<PathBuf> {
    find(std::env::var_os("PATH"))
}

/// Points a command at the shared cache when sccache is installed; otherwise leaves it as it is.
pub fn apply(cmd: &mut tokio::process::Command, data_dir: &Path) {
    apply_with(cmd, installed(), data_dir)
}

/// Keeps a command off sccache, also when Loft's own environment points Rust builds at it: no Rust wrapper at all.
pub fn remove(cmd: &mut tokio::process::Command) {
    for var in WRAPPERS {
        cmd.env_remove(var);
    }
    cmd.env_remove("SCCACHE_DIR").env_remove("SCCACHE_CACHE_SIZE").env_remove("SCCACHE_SERVER_PORT").env_remove("SCCACHE_SERVER_UDS");
}

/// Every variable that puts a wrapper in front of rustc.
const WRAPPERS: [&str; 4] = ["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER"];

/// Stops Loft's sccache server and empties the shared cache, so nothing built before is trusted (#757). The next
/// build starts a new server. Whether the cache is gone. Tests never stop the machine's real server.
pub async fn reset(data_dir: &Path) -> bool {
    reset_with(if cfg!(test) { None } else { installed() }, data_dir).await
}

/// [`reset`], the first time this version of Loft runs: the cache filled while sccache was on by default (#749).
/// Until the cache is gone, it's tried again at the next start.
pub async fn reset_once(data_dir: &Path) {
    reset_once_with(if cfg!(test) { None } else { installed() }, data_dir).await
}

async fn reset_once_with(bin: Option<PathBuf>, data_dir: &Path) {
    let mark = data_dir.join("sccache-reset-757");
    if !mark.exists() && reset_with(bin, data_dir).await {
        if let Err(e) = tokio::fs::write(&mark, "").await {
            tracing::warn!("sccache reset mark: {e}");
        }
    }
}

async fn reset_with(bin: Option<PathBuf>, data_dir: &Path) -> bool {
    let dir = cache_dir(data_dir);
    if let Some(bin) = bin {
        let mut stop = crate::sys::async_command(bin);
        stop.arg("--stop-server").env("SCCACHE_DIR", &dir).env("SCCACHE_SERVER_PORT", PORT).env_remove("SCCACHE_SERVER_UDS");
        stop.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        // No server running is fine; one that doesn't answer isn't waited on forever.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), stop.status()).await;
    }
    match tokio::fs::remove_dir_all(&dir).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!("emptying the sccache cache: {e}");
            false
        }
        _ => true,
    }
}

fn apply_with(cmd: &mut tokio::process::Command, bin: Option<PathBuf>, data_dir: &Path) {
    if let Some(bin) = bin {
        cmd.env("RUSTC_WRAPPER", bin).env("SCCACHE_DIR", cache_dir(data_dir)).env("SCCACHE_CACHE_SIZE", format!("{}G", LIMIT_BYTES >> 30)).env("SCCACHE_SERVER_PORT", PORT).env_remove("SCCACHE_SERVER_UDS");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `cmd` sets, but for what every command Loft starts sets (Windows' program search, in sys::command).
    fn envs(cmd: &tokio::process::Command) -> Vec<(String, String)> {
        let set = |c: &tokio::process::Command| -> Vec<(String, String)> { c.as_std().get_envs().filter_map(|(k, v)| Some((k.to_string_lossy().into(), v?.to_string_lossy().into()))).collect() };
        let every = set(&crate::sys::async_command("true"));
        set(cmd).into_iter().filter(|e| !every.contains(e)).collect()
    }

    /// What a command has set when it starts: `sys::command` sets a variable of its own on Windows.
    fn started() -> Vec<(String, String)> {
        envs(&crate::sys::async_command("true"))
    }

    #[test]
    fn an_installed_sccache_is_the_wrapper_with_one_capped_cache_in_the_data_folder() {
        let mut cmd = crate::sys::async_command("true");
        apply_with(&mut cmd, Some("/bin/sccache".into()), Path::new("/data"));
        let e = envs(&cmd);
        assert!(e.contains(&("RUSTC_WRAPPER".into(), "/bin/sccache".into())), "{e:?}");
        assert!(e.contains(&("SCCACHE_DIR".into(), Path::new("/data").join("sccache").to_string_lossy().into_owned())), "{e:?}");
        assert!(e.contains(&("SCCACHE_CACHE_SIZE".into(), "10G".into())), "{e:?}");
        assert!(e.contains(&("SCCACHE_SERVER_PORT".into(), "4227".into())), "Loft's own server: {e:?}");
        assert!(cmd.as_std().get_envs().any(|(k, v)| k == "SCCACHE_SERVER_UDS" && v.is_none()), "never another server's socket");
    }

    #[test]
    fn without_sccache_the_command_is_untouched() {
        let mut cmd = crate::sys::async_command("true");
        apply_with(&mut cmd, None, Path::new("/data"));
        assert_eq!(envs(&cmd), started());
    }

    #[test]
    fn off_clears_every_rust_wrapper() {
        let mut cmd = crate::sys::async_command("true");
        cmd.env("RUSTC_WRAPPER", "x").env("CARGO_BUILD_RUSTC_WRAPPER", "x").env("RUSTC_WORKSPACE_WRAPPER", "x");
        remove(&mut cmd);
        let gone: Vec<String> = cmd.as_std().get_envs().filter(|(_, v)| v.is_none()).map(|(k, _)| k.to_string_lossy().into()).collect();
        for var in ["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", "SCCACHE_DIR", "SCCACHE_SERVER_UDS"] {
            assert!(gone.iter().any(|g| g == var), "{var} not cleared: {gone:?}");
        }
        assert_eq!(envs(&cmd), started(), "nothing set");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_reset_stops_the_server_and_empties_the_cache() {
        let d = std::env::temp_dir().join(format!("sccache-reset-{}", std::process::id()));
        let cache = cache_dir(&d);
        std::fs::create_dir_all(cache.join("a")).unwrap();
        std::fs::write(cache.join("a/entry"), "old").unwrap();
        // A fake sccache that writes down how it was called.
        let bin = d.join("bin/sccache");
        std::fs::create_dir_all(d.join("bin")).unwrap();
        std::fs::write(&bin, format!("#!/bin/sh\necho \"$@ $SCCACHE_DIR $SCCACHE_SERVER_PORT uds=$SCCACHE_SERVER_UDS\" > {}/called\n", d.display())).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        // SAFETY: only this test sets it.
        unsafe { std::env::set_var("SCCACHE_SERVER_UDS", "/tmp/other.sock") };
        reset_with(Some(bin), &d).await;
        unsafe { std::env::remove_var("SCCACHE_SERVER_UDS") };
        assert!(!cache.exists(), "cache emptied");
        assert_eq!(std::fs::read_to_string(d.join("called")).unwrap().trim(), format!("--stop-server {} 4227 uds=", cache.display()), "only Loft's own server");
        // Without sccache, or with no cache yet, there's nothing to do and nothing fails.
        assert!(reset_with(None, &d).await);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[tokio::test]
    async fn the_update_resets_once() {
        let d = std::env::temp_dir().join(format!("sccache-once-{}", std::process::id()));
        std::fs::create_dir_all(cache_dir(&d)).unwrap();
        std::fs::write(cache_dir(&d).join("entry"), "from before the update").unwrap();
        reset_once(&d).await;
        assert!(!cache_dir(&d).exists(), "emptied on the first start");
        // A project turned on later fills it again: the next start leaves it.
        std::fs::create_dir_all(cache_dir(&d)).unwrap();
        std::fs::write(cache_dir(&d).join("entry"), "new").unwrap();
        reset_once(&d).await;
        assert!(cache_dir(&d).join("entry").exists(), "not emptied again");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_update_reset_is_tried_again_until_the_cache_is_gone() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("sccache-retry-{}", std::process::id()));
        let cache = cache_dir(&d);
        std::fs::create_dir_all(cache.join("locked")).unwrap();
        std::fs::write(cache.join("locked/entry"), "x").unwrap();
        // A folder whose entries can't be deleted: the delete fails, so no mark.
        std::fs::set_permissions(cache.join("locked"), std::fs::Permissions::from_mode(0o555)).unwrap();
        reset_once_with(None, &d).await;
        assert!(!d.join("sccache-reset-757").exists(), "no mark while the cache is there");
        std::fs::set_permissions(cache.join("locked"), std::fs::Permissions::from_mode(0o755)).unwrap();
        reset_once_with(None, &d).await;
        assert!(!cache.exists() && d.join("sccache-reset-757").exists(), "emptied and marked at the next start");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn it_is_found_on_the_path() {
        let d = std::env::temp_dir().join(format!("sccache-find-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_ne!(find(Some(d.clone().into())), Some(d.join("sccache")));
        std::fs::write(d.join("sccache"), "").unwrap();
        assert_eq!(find(Some(d.clone().into())), Some(d.join("sccache")));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
