//! sccache shares compiled Rust dependencies between agents, so a second agent building the same crates reuses
//! what the first built. Loft uses it only for a project that turned it on (Project settings, off by default: agents
//! share one cache) and only when it's installed (`brew install sccache`); it never installs it.
//! One cache lives in Loft's data folder, capped at [`LIMIT`], and only agent runs get `RUSTC_WRAPPER`: the
//! user's shell is left alone.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// `SCCACHE_CACHE_SIZE` and the cap Settings shows.
pub const LIMIT: &str = "10G";
pub const LIMIT_BYTES: u64 = 10 * 1024 * 1024 * 1024;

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
    cmd.env_remove("SCCACHE_DIR").env_remove("SCCACHE_CACHE_SIZE");
}

/// Every variable that puts a wrapper in front of rustc.
const WRAPPERS: [&str; 4] = ["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER"];

/// Stops the sccache server and empties the shared cache, so nothing built before is trusted (#757). The next build
/// starts a new server. Tests never stop the machine's real server.
pub async fn reset(data_dir: &Path) {
    reset_with(if cfg!(test) { None } else { installed() }, data_dir).await
}

/// [`reset`], the first time this version of Loft runs: the cache filled while sccache was on by default (#749).
pub async fn reset_once(data_dir: &Path) {
    let mark = data_dir.join("sccache-reset-757");
    if !mark.exists() {
        reset(data_dir).await;
        if let Err(e) = tokio::fs::write(&mark, "").await {
            tracing::warn!("sccache reset mark: {e}");
        }
    }
}

async fn reset_with(bin: Option<PathBuf>, data_dir: &Path) {
    let dir = cache_dir(data_dir);
    if let Some(bin) = bin {
        let mut stop = tokio::process::Command::new(bin);
        stop.arg("--stop-server").env("SCCACHE_DIR", &dir).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        // No server running is fine; one that doesn't answer isn't waited on forever.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), stop.status()).await;
    }
    match tokio::fs::remove_dir_all(&dir).await {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => tracing::warn!("emptying the sccache cache: {e}"),
        _ => {}
    }
}

fn apply_with(cmd: &mut tokio::process::Command, bin: Option<PathBuf>, data_dir: &Path) {
    if let Some(bin) = bin {
        cmd.env("RUSTC_WRAPPER", bin).env("SCCACHE_DIR", cache_dir(data_dir)).env("SCCACHE_CACHE_SIZE", LIMIT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envs(cmd: &tokio::process::Command) -> Vec<(String, String)> {
        cmd.as_std().get_envs().filter_map(|(k, v)| Some((k.to_string_lossy().into(), v?.to_string_lossy().into()))).collect()
    }

    #[test]
    fn an_installed_sccache_is_the_wrapper_with_one_capped_cache_in_the_data_folder() {
        let mut cmd = tokio::process::Command::new("true");
        apply_with(&mut cmd, Some("/bin/sccache".into()), Path::new("/data"));
        let e = envs(&cmd);
        assert!(e.contains(&("RUSTC_WRAPPER".into(), "/bin/sccache".into())), "{e:?}");
        assert!(e.contains(&("SCCACHE_DIR".into(), "/data/sccache".into())), "{e:?}");
        assert!(e.contains(&("SCCACHE_CACHE_SIZE".into(), "10G".into())), "{e:?}");
    }

    #[test]
    fn without_sccache_the_command_is_untouched() {
        let mut cmd = tokio::process::Command::new("true");
        apply_with(&mut cmd, None, Path::new("/data"));
        assert!(envs(&cmd).is_empty());
    }

    #[test]
    fn off_clears_every_rust_wrapper() {
        let mut cmd = tokio::process::Command::new("true");
        cmd.env("RUSTC_WRAPPER", "x").env("CARGO_BUILD_RUSTC_WRAPPER", "x").env("RUSTC_WORKSPACE_WRAPPER", "x");
        remove(&mut cmd);
        let gone: Vec<String> = cmd.as_std().get_envs().filter(|(_, v)| v.is_none()).map(|(k, _)| k.to_string_lossy().into()).collect();
        for var in ["RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER", "SCCACHE_DIR"] {
            assert!(gone.iter().any(|g| g == var), "{var} not cleared: {gone:?}");
        }
        assert!(envs(&cmd).is_empty(), "nothing set");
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
        std::fs::write(&bin, format!("#!/bin/sh\necho \"$@ $SCCACHE_DIR\" > {}/called\n", d.display())).unwrap();
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        reset_with(Some(bin), &d).await;
        assert!(!cache.exists(), "cache emptied");
        assert_eq!(std::fs::read_to_string(d.join("called")).unwrap().trim(), format!("--stop-server {}", cache.display()));
        // Without sccache, or with no cache yet, there's nothing to do and nothing fails.
        reset_with(None, &d).await;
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
