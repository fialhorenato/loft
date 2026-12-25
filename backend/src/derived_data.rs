//! Xcode's DerivedData entries of the agents' builds, for the Sweep and Clean ([`crate::sweep`]).
//!
//! An agent's `xcodebuild` writes into Xcode's global DerivedData folder (`~/Library/Developer/Xcode/DerivedData`, or
//! where Xcode's settings move it), one `<Name>-<hash>` entry per project path, so one per clone. Each entry's
//! `info.plist` names that project (`WorkspacePath`): an entry whose project is inside the agents' storage belongs
//! to the agent whose workspace holds it. Every other entry, the user's own projects' included, is never touched, nor
//! a symlink, nor a folder not named like Xcode names entries, nor an entry whose `info.plist` can't be read (Xcode's
//! shared `ModuleCache.noindex` and the like have none). The folder itself is used only when it is a real folder away
//! from the user's files ([`root`]): an agent can write both Xcode's setting and a symlink in its place. Mac only:
//! elsewhere there is no folder.

use std::path::{Component, Path, PathBuf};

use crate::sys::Canonical;

/// An entry an agent's build made.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub agent: String,
    /// Its project inside the agent's workspace, like `loft/ios/Loft.xcodeproj`.
    pub project: String,
}

impl Entry {
    /// What Clean and the log call it, like `DerivedData/Loft-abc…`.
    pub fn rel(&self) -> String {
        format!("DerivedData/{}", self.name)
    }

    /// The top-level clone (or folder) of the workspace its project is in, like `loft`.
    pub fn clone_name(&self) -> &str {
        self.project.split('/').next().unwrap_or_default()
    }
}

/// Where Xcode keeps DerivedData on this Mac: an absolute folder set in Xcode's settings, or the default one.
/// None off the Mac.
pub fn dir() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let custom = crate::sys::command("defaults").args(["read", "com.apple.dt.Xcode", "IDECustomDerivedDataLocation"]).output().ok().filter(|o| o.status.success());
    // A relative setting puts it inside each project, where the Sweep's `DerivedData` rule already finds it.
    let custom = custom.map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim())).filter(|p| p.is_absolute());
    custom.or_else(|| dirs::home_dir().map(|h| h.join("Library/Developer/Xcode/DerivedData")))
}

/// `dir`, Xcode's DerivedData folder, when its entries may be removed: a real folder, neither a symlink nor under one,
/// that is neither the home folder `home` nor above it, and is neither inside nor around any of `kept` (the projects
/// folder, Loft's checkout, the agents' storage). An agent could point Xcode's setting, or a symlink in the folder's
/// place, at the user's files and plant an `info.plist` naming a workspace there; None then, and nothing goes.
pub fn root(dir: &Path, home: Option<&Path>, kept: &[&Path]) -> Option<PathBuf> {
    let refuse = |why: String| {
        tracing::warn!("Xcode's DerivedData at {} is left alone: {why}", dir.display());
        None
    };
    if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return None;
    }
    let real = dir.canonical().ok()?;
    if real != dir {
        return refuse(format!("its real path is {}", real.display()));
    }
    let real_of = |p: &Path| p.canonical().unwrap_or_else(|_| p.to_path_buf());
    if let Some(home) = home.map(real_of).filter(|h| crate::sys::within(h, &real)) {
        return refuse(format!("it holds the home folder {}", home.display()));
    }
    for k in kept.iter().map(|k| real_of(k)) {
        if crate::sys::within(&real, &k) || crate::sys::within(&k, &real) {
            return refuse(format!("it is inside or around {}", k.display()));
        }
    }
    Some(real)
}

/// Whether `name` has the form of Xcode's entries: the project's name, `-` and 28 lowercase letters (a hash of its path).
fn xcode_named(name: &str) -> bool {
    name.rsplit_once('-').is_some_and(|(n, hash)| !n.is_empty() && hash.len() == 28 && hash.bytes().all(|b| b.is_ascii_lowercase()))
}

/// The entries of `dir` an agent's build made: those whose project is inside `storage`, each with its agent. Symlinks,
/// folders not named like Xcode's entries, entries with no readable project and every other entry are left out.
pub fn entries(dir: &Path, storage: &Path) -> Vec<Entry> {
    let roots: Vec<PathBuf> = [Some(storage.to_path_buf()), storage.canonical().ok()].into_iter().flatten().collect();
    let mut out: Vec<Entry> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name().to_str().is_some_and(xcode_named))
        .filter_map(|e| {
            let plist = std::fs::read_to_string(e.path().join("info.plist")).ok()?;
            let (agent, project) = owner(&roots, Path::new(&workspace_path(&plist)?))?;
            Some(Entry { path: e.path(), name: e.file_name().to_str()?.to_string(), agent, project })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Whether `path` is named as an entry of `dir`, for Clean to tell it from a workspace item. [`entries`], read again
/// before it goes, decides whether it is an agent's.
pub fn is_entry(dir: Option<&Path>, path: &Path) -> bool {
    dir.is_some_and(|d| path.parent() == Some(d))
}

/// The project an `info.plist` (XML) names under `WorkspacePath`.
fn workspace_path(plist: &str) -> Option<String> {
    let after = &plist[plist.find("<key>WorkspacePath</key>")? + "<key>WorkspacePath</key>".len()..];
    let value = after.trim_start().strip_prefix("<string>")?;
    let value = &value[..value.find("</string>")?];
    unescape(value).filter(|v| !v.is_empty())
}

/// XML text with its entities read; None for one it doesn't know.
fn unescape(s: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let end = rest[i..].find(';')? + i;
        let c = match &rest[i + 1..end] {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            n if n.starts_with("#x") => char::from_u32(u32::from_str_radix(&n[2..], 16).ok()?)?,
            n if n.starts_with('#') => char::from_u32(n[1..].parse().ok()?)?,
            _ => return None,
        };
        out.push(c);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// The agent whose workspace in one of `roots` (the storage folder, as configured and as on disk) holds `project`,
/// and the project inside that workspace. None for a project anywhere else, or named with `..`.
fn owner(roots: &[PathBuf], project: &Path) -> Option<(String, String)> {
    let rest = roots.iter().find_map(|r| project.strip_prefix(r).ok())?;
    let parts = rest
        .components()
        .map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let (agent, inside) = parts.split_first()?;
    if inside.is_empty() || !crate::api::is_plain_id(agent) {
        return None;
    }
    Some((agent.to_string(), inside.join("/")))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An entry `name` in `dir` as Xcode writes it, for the project at `project`.
    pub(crate) fn entry(dir: &Path, name: &str, project: &Path) -> PathBuf {
        let e = dir.join(name);
        std::fs::create_dir_all(e.join("Build/Products/Debug-iphonesimulator")).unwrap();
        std::fs::write(e.join("Build/Products/Debug-iphonesimulator/App"), vec![0u8; 4096]).unwrap();
        let p = project.to_string_lossy().replace('&', "&amp;");
        let plist = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>LastAccessedDate</key>\n\t<date>2026-12-02T16:44:12Z</date>\n\t<key>WorkspacePath</key>\n\t<string>{p}</string>\n</dict>\n</plist>\n");
        std::fs::write(e.join("info.plist"), plist).unwrap();
        e
    }

    #[test]
    fn an_entry_belongs_to_the_agent_whose_workspace_holds_its_project() {
        let t = crate::testdir::for_this_test("derived");
        let (dir, storage) = (t.join("DerivedData"), t.join("storage"));
        std::fs::create_dir_all(storage.join("a1/loft")).unwrap();
        entry(&dir, "Loft-aaaaaaaaaaaaaaaaaaaaaaaaaaaa", &storage.join("a1/loft/ios/Loft.xcodeproj"));
        entry(&dir, "R&D-bbbbbbbbbbbbbbbbbbbbbbbbbbbb", &storage.join("a1/r&d/App.xcworkspace"));
        // The user's own project, one named with `..` out of the storage, one at the storage's top.
        entry(&dir, "Mine-cccccccccccccccccccccccccccc", &t.join("projects/mine/Mine.xcodeproj"));
        entry(&dir, "Out-dddddddddddddddddddddddddddd", &storage.join("a1/../../projects/mine/Mine.xcodeproj"));
        entry(&dir, "Top-eeeeeeeeeeeeeeeeeeeeeeeeeeee", &storage.join("Top.xcodeproj"));
        // Xcode's shared caches have no info.plist; a binary one can't be read.
        std::fs::create_dir_all(dir.join("ModuleCache.noindex")).unwrap();
        std::fs::create_dir_all(dir.join("Bin-ffffffffffffffffffffffffffff")).unwrap();
        std::fs::write(dir.join("Bin-ffffffffffffffffffffffffffff/info.plist"), b"bplist00\xd1\x01\x02").unwrap();
        let got: Vec<(String, String, String)> = entries(&dir, &storage).into_iter().map(|e| (e.name.clone(), e.agent.clone(), e.project.clone())).collect();
        assert_eq!(got, [("Loft-aaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(), "a1".into(), "loft/ios/Loft.xcodeproj".into()), ("R&D-bbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(), "a1".into(), "r&d/App.xcworkspace".into())]);
        assert_eq!(entries(&dir, &storage)[0].clone_name(), "loft");
        assert_eq!(entries(&dir, &storage)[0].rel(), "DerivedData/Loft-aaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert!(entries(&t.join("none"), &storage).is_empty());
    }

    #[test]
    fn only_folders_named_like_xcode_s_entries_count() {
        let t = crate::testdir::for_this_test("derived-names");
        let (dir, storage) = (t.join("DerivedData"), t.join("storage"));
        let project = storage.join("a1/gone/G.xcodeproj");
        // A folder an agent planted, named like the user's (or one Xcode's hash can't make), with a fitting info.plist.
        for name in ["Documents", "projects", "G-abc", "Up-ABCDEFGHIJKLMNOPQRSTUVWXYZAB", "-abcdefghijklmnopqrstuvwxyzab", "G-abcdefghijklmnopqrstuvwxyzabc"] {
            entry(&dir, name, &project);
        }
        entry(&dir, "G-abcdefghijklmnopqrstuvwxyzab", &project);
        let names: Vec<String> = entries(&dir, &storage).into_iter().map(|e| e.name).collect();
        assert_eq!(names, ["G-abcdefghijklmnopqrstuvwxyzab"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_counts_only_when_real_and_away_from_the_user_s_files() {
        let t = crate::testdir::for_this_test("derived-root").canonical().unwrap();
        let (home, projects, checkout, storage) = (t.join("home"), t.join("home/projects"), t.join("home/projects/loft"), t.join("home/.local/share/loft"));
        let dd = home.join("Library/Developer/Xcode/DerivedData");
        for d in [&dd, &checkout, &storage, &t.join("elsewhere/DerivedData")] {
            std::fs::create_dir_all(d).unwrap();
        }
        let kept = [projects.as_path(), checkout.as_path(), storage.as_path()];
        let root = |d: &Path| super::root(d, Some(&home), &kept);
        assert_eq!(root(&dd), Some(dd.clone()));
        assert_eq!(root(&t.join("elsewhere/DerivedData")), Some(t.join("elsewhere/DerivedData")));
        // Missing, or the home folder or above it (Xcode's setting pointed there).
        assert_eq!(root(&t.join("none")), None);
        assert_eq!(root(&home), None);
        assert_eq!(root(&t), None);
        // Around or inside the projects folder, Loft's checkout or the agents' storage.
        assert_eq!(root(&projects), None);
        assert_eq!(root(&checkout.join("build")), None);
        std::fs::create_dir_all(checkout.join("build")).unwrap();
        assert_eq!(root(&checkout.join("build")), None);
        assert_eq!(root(&home.join(".local")), None);
        // A symlink in its place, or above it, even to a harmless folder.
        let link = t.join("link");
        std::os::unix::fs::symlink(&home, &link).unwrap();
        assert_eq!(root(&link), None);
        assert_eq!(root(&link.join("Library/Developer/Xcode/DerivedData")), None);
        std::os::unix::fs::symlink(t.join("elsewhere/DerivedData"), t.join("dd-link")).unwrap();
        assert_eq!(root(&t.join("dd-link")), None);
    }
}
