//! Clean's Check: whether a clone or worktree in an agent's workspace is safe to delete, asked only when the
//! user clicks Check (`POST /api/workspaces/clean/check`). The sweep also asks, before it deletes a build folder
//! in a clone, whether git tracks any file in it ([`tracks`]), the same way. A `scratch/` entry gets the same
//! check on every repo in it, at any depth ([`scratch`]), from Clean's listing and the daily sweep.
//!
//! The agent owns the repo and its config, and git runs as Loft, so Loft finds the git folders itself and reads
//! their config files first, and runs nothing when they hold any key outside a short allowlist (filter drivers,
//! promisor remotes, fsmonitor, includes…, and a ref storage other than files). Git is then told those exact
//! folders (`GIT_DIR`, `GIT_COMMON_DIR`, `GIT_WORK_TREE`) and discovers nothing, so it reads no config Loft didn't.
//! Only read-only commands run, each with a timeout and capped output: `git status --porcelain`,
//! `git ls-remote --heads --tags <remote>` for each remote outside agent storage, `git rev-list --count <ref> --not
//! <the tips ls-remote named>` for each branch its refs files name and for a detached HEAD, `git for-each-ref` for
//! tags, `git ls-files -o -i` for ignored files, and the sweep's `git ls-files`. Pushed is what the remote says now,
//! never a remote-tracking ref, which goes stale; a remote that can't be reached keeps the folder. A commit counts as
//! pushed only to a remote its config names that lives outside agent storage, where the same pass (or any agent) may
//! remove it: a local-path url in storage (or one that's gone) goes with it. Unpushed tags, and ignored files that
//! aren't build output (`.DS_Store` aside), keep the folder too; a repo with a submodule is refused ("has
//! submodules"). A branch GitHub's pull request merged (and whose branch was deleted, so its commits were never on
//! the remote) counts as pushed when the PR's head is the branch's tip (one `gh pr list --state merged --json headRefName,headRefOid` per GitHub repo). With hooks and fsmonitor off, no lazy fetch and no optional locks
//! (status doesn't refresh the index), and only https, ssh, git and file urls followed, never asking for a password. The config
//! files are read again after git: changed meanwhile, the answer is "unknown". Not while the agent runs.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::state::AppState;
use crate::sys::Canonical;

/// How long one git call may take.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Past this many branches, or this much output from one git call, Check answers "unknown".
const MAX_BRANCHES: usize = 200;
/// Past this many distinct branch tips on a remote, Check answers "unknown".
const MAX_TIPS: usize = 1000;
/// Past this many git repos in a `scratch/` entry, its check answers "unknown".
const MAX_REPOS: usize = 20;
/// Why a repo whose git folders lead out of where it may be read isn't checked.
const OUTSIDE: &str = "git folder outside the workspace";
const MAX_OUTPUT: u64 = 4 << 20;
/// Git writes these files small; a bigger one isn't read whole, and the check answers "unknown".
const MAX_FILE: u64 = 1 << 20;

#[derive(Deserialize)]
pub struct CheckBody {
    agent: String,
    /// A top-level item of the agent's workspace, like `loft` or `wt1895`.
    rel: String,
}

/// What Check found.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct GitCheck {
    /// "safe" (clean and pushed), "unsafe" (unpushed commits or uncommitted changes) or "unknown" (not checked).
    pub state: &'static str,
    /// What to say, like "3 commits not pushed (feat/x)" or "Can't check: unusual git config".
    pub lines: Vec<String>,
}

fn unknown(why: &str) -> GitCheck {
    GitCheck { state: "unknown", lines: vec![format!("Can't check: {why}")] }
}

/// How many `POST /api/workspaces/clean/check` run at once, whoever asks: the rest wait their turn.
pub const CHECKS_AT_ONCE: usize = 4;
static CHECK_GATE: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(CHECKS_AT_ONCE);

/// `POST /api/workspaces/clean/check`: checks one clone or worktree. Never ticks anything.
pub async fn check(axum::extract::State(state): axum::extract::State<AppState>, axum::Json(b): axum::Json<CheckBody>) -> axum::Json<GitCheck> {
    let _turn = CHECK_GATE.acquire().await;
    if state.rt.lock().unwrap().running.contains_key(&b.agent) {
        return axum::Json(unknown("the agent is working"));
    }
    let projects = crate::sweep::projects(&state).remove(&b.agent).unwrap_or_default();
    axum::Json(run(&state.cfg.storage_dir, &b.agent, &b.rel, &projects).await)
}

/// Whether git tracks any file in `folder`, inside the clone or worktree `repo` of workspace `ws`; None when git
/// can't answer (an unusual config, git folders outside `ws`, an error, a timeout, too much output).
pub async fn tracks(ws: &Path, repo: &Path, folder: &Path) -> Option<bool> {
    let rel = folder.strip_prefix(repo).ok()?.to_str()?;
    let dirs = plain_config(ws, repo).ok()?;
    let out = git(repo, &dirs, &["ls-files", "-z", "--", &format!(":(literal){rel}/")]).await?;
    Some(!out.is_empty())
}

/// The repo's git folders, found by Loft: `dir` (the clone's `.git`, or a worktree's folder in its base clone) and
/// `common` (the folder with the refs and config: the same, or the base clone's `.git`).
struct GitDirs {
    dir: PathBuf,
    common: PathBuf,
    /// The config files read, and what they held (None: not there), to compare after git.
    configs: Vec<(PathBuf, Option<String>)>,
}

impl GitDirs {
    /// The remotes' (name, url) of the clone's own `config`: git reads `config.worktree` only with an extension Check
    /// refuses, so a remote named there is, to git, a path.
    fn remote_urls(&self) -> impl Iterator<Item = (String, String)> + '_ {
        self.configs.iter().filter(|(f, _)| *f == self.common.join("config")).filter_map(|(_, t)| t.as_deref()).flat_map(remote_urls)
    }
}

pub async fn run(storage: &Path, agent: &str, rel: &str, projects: &[String]) -> GitCheck {
    let (ws, repo) = match place(storage, agent, rel) {
        Ok(p) => p,
        Err(why) => return unknown(why),
    };
    let mut c = check_repo(&ws, storage, &repo).await;
    if c.state == "safe" && crate::sweep::main_clones(&ws, projects).contains_key(rel) {
        c.lines.push("the agent clones it again on its next ticket".into());
    }
    c
}

/// The check of the `scratch/<name>` entry of `agent`'s workspace: each git repo in it, at any depth, checked like a
/// clone, its git folders inside the entry. Safe when every one is (a repo with no commit and no file is); otherwise
/// each line names its repo, like "projects/demo: 1 commit not pushed (main)".
pub async fn scratch(storage: &Path, agent: &str, name: &str) -> GitCheck {
    let entry = match scratch_place(storage, agent, name) {
        Ok(e) => e,
        Err(why) => return unknown(why),
    };
    let Some(repos) = repos_in(&entry) else { return unknown("too many git repos in it") };
    let (mut state, mut lines) = ("safe", vec![]);
    for repo in &repos {
        let c = check_repo(&entry, storage, repo).await;
        if c.state == "safe" {
            continue;
        }
        if c.state == "unknown" || state == "safe" {
            state = c.state;
        }
        let at = repo.strip_prefix(&entry).ok().filter(|r| !r.as_os_str().is_empty()).map_or_else(|| name.to_string(), |r| r.to_string_lossy().into_owned());
        let outside = format!("Can't check: {OUTSIDE}");
        lines.extend(c.lines.into_iter().map(|l| if l == outside { format!("{at}: Can't check: git folder outside scratch/{name}") } else { format!("{at}: {l}") }));
    }
    if state == "safe" {
        let n = repos.len();
        lines = vec![format!("{n} git repo{} in it with nothing uncommitted, unpushed or stashed: safe to delete", if n == 1 { "" } else { "s" })];
    }
    GitCheck { state, lines }
}

/// The repos in `dir`, itself included: each folder in it, at any depth, with a `.git` of any kind (a `.git` folder
/// of its own included). Symlinks aren't followed, nor `.git` folders, which hold no repo of their own. None past
/// [`MAX_REPOS`].
fn repos_in(dir: &Path) -> Option<Vec<PathBuf>> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> bool {
        if dir.join(".git").symlink_metadata().is_ok() {
            out.push(dir.to_path_buf());
            if out.len() > MAX_REPOS {
                return false;
            }
        }
        std::fs::read_dir(dir).into_iter().flatten().flatten().all(|e| e.file_name() == ".git" || !e.file_type().is_ok_and(|t| t.is_dir()) || walk(&e.path(), out))
    }
    let mut out = vec![];
    walk(dir, &mut out).then_some(out)
}

/// The repo's check, its git folders all inside `within` (the workspace, or a `scratch/` entry). A remote anywhere in
/// agent storage `storage` doesn't count: the same pass may remove its folder, and the agents can delete it.
async fn check_repo(within: &Path, storage: &Path, repo: &Path) -> GitCheck {
    let Ok(goes) = storage.canonical() else { return unknown("can't find agent storage") };
    let goes = goes.as_path();
    let dirs = match plain_config(within, repo) {
        Ok(d) => d,
        Err(why) => return unknown(why),
    };
    let Some(remotes) = remotes(repo, &dirs, goes) else { return unknown("unusual remote name") };
    let Ok(packed) = read_small(&dirs.common.join("packed-refs")) else { return unknown("can't read its refs") };
    let packed = packed.unwrap_or_default();
    let Some(branches) = branches(&dirs.common, &packed) else { return unknown("too many branches") };
    let Some(status) = git(repo, &dirs, &["status", "--porcelain", "--ignore-submodules=all"]).await else { return unknown("git failed") };
    // A repo inside the clone, added to the index (a gitlink, with or without `.gitmodules`), is hidden from status.
    let Some(staged) = git(repo, &dirs, &["ls-files", "-s", "-z"]).await else { return unknown("git failed") };
    if staged.split('\0').any(|e| e.starts_with("160000 ")) {
        return unknown("has submodules: their work isn't checked");
    }
    let mut refs: Vec<(String, String)> = branches.into_iter().map(|b| (format!("refs/heads/{b}"), b)).collect();
    // A detached HEAD's commits are on no branch.
    let Ok(Some(head)) = read_small(&dirs.dir.join("HEAD")) else { return unknown("can't read its HEAD") };
    if !head.starts_with("ref:") {
        refs.push(("HEAD".into(), "detached HEAD".into()));
    }
    let Some(tags) = git(repo, &dirs, &["for-each-ref", "--format=%(objectname) %(refname)", "refs/tags"]).await else { return unknown("git failed") };
    // Pushed means what the remotes that stay say now (`ls-remote`), never the remote-tracking refs, which go stale.
    let mut tips = vec![];
    let mut pushed_tags = vec![];
    // A repo with no branch and no tag holds nothing to ask a remote about.
    // A remote that can't be reached says nothing: no commit or tag counts as pushed to it, and the folder stays.
    let mut unreachable = None;
    for (name, _) in remotes.iter().filter(|r| r.1 == Remote::Elsewhere && !(refs.is_empty() && tags.is_empty())) {
        let Some(out) = git(repo, &dirs, &["-c", "protocol.allow=never", "-c", "protocol.https.allow=always", "-c", "protocol.ssh.allow=always", "-c", "protocol.git.allow=always", "-c", "protocol.file.allow=always", "ls-remote", "--heads", "--tags", "--", name]).await else {
            unreachable.get_or_insert(name);
            continue;
        };
        for (sha, r) in out.lines().filter_map(|l| l.split_once('\t')) {
            if r.starts_with("refs/heads/") {
                tips.push(sha.to_string());
            } else if r.starts_with("refs/tags/") && !r.ends_with("^{}") {
                pushed_tags.push(format!("{sha} {r}"));
            }
        }
    }
    tips.sort();
    tips.dedup();
    if tips.len() > MAX_TIPS {
        return unknown("too many branches on the remote");
    }
    // A tip this clone doesn't have holds nothing of it that this clone could name.
    let mut known = vec![];
    for t in tips {
        if git(repo, &dirs, &["cat-file", "-e", &format!("{t}^{{commit}}")]).await.is_some() {
            known.push(t);
        }
    }
    let mut not = vec!["--not".to_string()];
    not.extend(known);
    // GitHub repos of the remotes that stay, to ask whether a branch's PR was merged (and its branch deleted).
    let mut slugs: Vec<String> = dirs.remote_urls().filter(|(n, _)| remotes.iter().any(|r| r.0 == *n && r.1 == Remote::Elsewhere)).filter_map(|(_, u)| github_slug(&u)).collect();
    slugs.sort();
    slugs.dedup();
    // Asked once, and only when a branch has commits the remotes don't hold.
    let mut heads: Option<Option<Vec<(String, String)>>> = None;
    let mut lines = vec![];
    for (r, name) in refs.into_iter().filter(|_| unreachable.is_none()) {
        let args: Vec<&str> = ["rev-list", "--count", &r].into_iter().chain(not.iter().map(String::as_str)).collect();
        let Some(n) = git(repo, &dirs, &args).await else { return unknown("git failed") };
        match n.trim().parse::<usize>() {
            Ok(0) => {}
            Ok(n) => {
                if !slugs.is_empty() && heads.is_none() {
                    heads = Some(merged_heads(&slugs).await);
                }
                if let Some(branch) = r.strip_prefix("refs/heads/")
                    && let Some(Some(h)) = &heads
                    && let Some(tip) = git(repo, &dirs, &["rev-parse", "--verify", &r]).await
                    && h.iter().any(|(b, sha)| b == branch && *sha == tip.trim())
                {
                    continue;
                }
                lines.push(format!("{n} commit{} not pushed ({name})", if n == 1 { "" } else { "s" }));
            }
            Err(_) => return unknown("git failed"),
        }
    }
    if !lines.is_empty() && matches!(heads, Some(None)) {
        lines.push("Couldn't check GitHub for a merged PR".into());
    }
    let unpushed: Vec<&str> = tags.lines().filter(|_| unreachable.is_none()).filter(|t| !pushed_tags.iter().any(|p| p == t)).filter_map(|t| t.split_once(" refs/tags/").map(|x| x.1)).collect();
    if !unpushed.is_empty() {
        let n = unpushed.len();
        lines.push(format!("{n} tag{} not pushed ({})", if n == 1 { "" } else { "s" }, unpushed.iter().take(5).copied().collect::<Vec<_>>().join(", ")));
    }
    if !lines.is_empty() {
        for (name, at) in &remotes {
            match at {
                Remote::Inside => lines.push(format!("Remote {name} is inside agent storage: it can go too")),
                Remote::Missing => lines.push(format!("Remote {name} is gone")),
                Remote::Elsewhere => {}
            }
        }
    }
    if dirs.configs.iter().any(|(f, before)| read_small(f).ok().as_ref() != Some(before)) {
        return unknown("its git config changed during the check");
    }
    if has_stash(&dirs.common, &packed) {
        lines.push("Stashed changes".into());
    }
    if dirs.dir == dirs.common && has_worktrees(&dirs.common) {
        lines.push("Has worktrees: delete them first".into());
    }
    // Ignored files that aren't build output (the sweep's table) are work too; `--directory` shows a folder whole.
    let Some(ignored) = git(repo, &dirs, &["ls-files", "-z", "-o", "-i", "--exclude-standard", "--directory"]).await else { return unknown("git failed") };
    let ignored: Vec<&str> = ignored.split('\0').filter(|f| !f.is_empty() && !f.ends_with(".DS_Store") && !crate::sweep::is_build(&repo.join(f.trim_end_matches('/')))).collect();
    if !ignored.is_empty() {
        lines.push(format!("Ignored files that aren't build output ({})", ignored.iter().take(5).copied().collect::<Vec<_>>().join(", ")));
    }
    let changed = status.lines().filter(|l| !l.is_empty()).count();
    if changed > 0 {
        lines.push(format!("Uncommitted changes ({changed} file{})", if changed == 1 { "" } else { "s" }));
    }
    if !lines.is_empty() {
        return GitCheck { state: "unsafe", lines };
    }
    if let Some(name) = unreachable {
        return unknown(&format!("remote {name} can't be reached"));
    }
    GitCheck { state: "safe", lines: vec!["Clean, all pushed: safe to delete".into()] }
}

/// The agent's workspace and the repo: a real folder at the top of it, spelled as on disk, not a symlink.
fn place(storage: &Path, agent: &str, rel: &str) -> Result<(PathBuf, PathBuf), &'static str> {
    if !plain(agent) || agent.starts_with('.') || !plain(rel) {
        return Err("not in a workspace");
    }
    let root = storage.canonical().map_err(|_| "not in a workspace")?;
    let ws = root.join(agent);
    let repo = ws.join(rel);
    for p in [&ws, &repo] {
        let m = p.symlink_metadata().map_err(|_| "no longer there")?;
        if m.is_symlink() || !m.is_dir() {
            return Err("not a folder");
        }
    }
    // APFS finds a name whatever its case or Unicode form; only the name on disk is checked.
    if repo.canonical().ok().as_deref() != Some(repo.as_path()) {
        return Err("not the name on disk");
    }
    Ok((ws, repo))
}

/// One plain name: no path (`/`, `\`), no drive or pathspec colon, no control character.
fn plain(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', ':']) && !s.contains(char::is_control)
}

/// The `scratch/<name>` entry of the agent's workspace: in a real `scratch/` folder, spelled as on disk, not a
/// symlink. A `.git` folder there is the history of `scratch/` itself, never checked.
fn scratch_place(storage: &Path, agent: &str, name: &str) -> Result<PathBuf, &'static str> {
    let (_, scratch) = place(storage, agent, "scratch")?;
    if !plain(name) {
        return Err("not in a workspace");
    }
    // APFS finds `.GIT` for `.git`.
    if name.eq_ignore_ascii_case(".git") {
        return Err("a git folder: move it or delete it by hand");
    }
    let entry = scratch.join(name);
    let m = entry.symlink_metadata().map_err(|_| "no longer there")?;
    if m.is_symlink() {
        return Err("symlink");
    }
    if entry.canonical().ok().as_deref() != Some(entry.as_path()) {
        return Err("not the name on disk");
    }
    Ok(entry)
}

/// The repo's git folders, inside `within`, when its own config files (the clone's, or a worktree's and its base
/// clone's) hold only plain keys. Read as files, before any git runs. The user's global and system config are theirs,
/// and stay out of it.
fn plain_config(within: &Path, repo: &Path) -> Result<GitDirs, &'static str> {
    let dot_git = repo.join(".git");
    let m = dot_git.symlink_metadata().map_err(|_| "not a git repo")?;
    let (dir, common) = if m.is_symlink() {
        return Err("its .git is a symlink");
    } else if m.is_dir() {
        // Git honours a `commondir` file in any git folder; a clone's own has none.
        if dot_git.join("commondir").symlink_metadata().is_ok() {
            return Err("unusual git folder");
        }
        (dot_git.clone(), dot_git)
    } else if m.is_file() {
        // A worktree: `.git` names its folder in the base clone, which names the base's own.
        let text = read_small(&dot_git).ok().flatten().ok_or("not a git repo")?;
        let dir = text.trim().strip_prefix("gitdir:").ok_or("not a git repo")?.trim();
        let dir = repo.join(dir);
        let common = read_small(&dir.join("commondir")).ok().flatten().map(|c| dir.join(c.trim())).ok_or("not a git repo")?;
        (dir, common)
    } else {
        return Err("not a git repo");
    };
    // An agent could point them anywhere; git would then read config and objects from there.
    let mut real = vec![];
    for d in [&dir, &common] {
        match d.canonical() {
            Ok(c) if c.starts_with(within) => real.push(c),
            _ => return Err(OUTSIDE),
        }
    }
    let (dir, common) = (real.remove(0), real.remove(0));
    // Git gets exactly these folders; without HEAD or config they aren't a repo it would read the same.
    if !dir.join("HEAD").is_file() || !common.join("config").is_file() {
        return Err("not a git repo");
    }
    let mut configs = vec![];
    for f in [common.join("config"), dir.join("config.worktree"), common.join("config.worktree")] {
        let text = read_small(&f).map_err(|_| "can't read its git config")?;
        if text.as_deref().is_some_and(|t| keys(t).is_some_and(|ks| ks.iter().any(|k| k.starts_with("submodule.")))) {
            return Err("has submodules: their work isn't checked");
        }
        if text.as_deref().is_some_and(|t| !keys(t).is_some_and(|ks| ks.iter().all(|k| plain_key(k)))) {
            return Err("unusual git config");
        }
        configs.push((f, text));
    }
    Ok(GitDirs { dir, common, configs })
}

/// `owner/repo` of a url whose host is github.com (`https://github.com/o/r.git`, `git@github.com:o/r`), else None.
fn github_slug(url: &str) -> Option<String> {
    // Tests keep their "GitHub" remotes in local folders named like the url.
    #[cfg(test)]
    if url.starts_with('/') {
        return slug_of(url.split_once("/github.com/")?.1);
    }
    let (scheme, rest) = match url.split_once("://") {
        Some(("http" | "https" | "ssh" | "git", r)) => (true, r),
        Some(_) => return None,
        None => (false, url),
    };
    // `host/path` after a scheme, `host:path` in the scp-like form.
    let (auth, path) = rest.split_once(if scheme { '/' } else { ':' })?;
    // Git reads `./a@github.com:o/r` as a path.
    if !scheme && auth.contains('/') {
        return None;
    }
    let host = auth.rsplit_once('@').map_or(auth, |x| x.1);
    let host = if scheme { host.split(':').next()? } else { host };
    if !host.eq_ignore_ascii_case("github.com") {
        return None;
    }
    slug_of(path)
}

fn slug_of(path: &str) -> Option<String> {
    let mut parts = path.trim_end_matches('/').split('/');
    let (owner, repo) = (parts.next()?, parts.next()?.trim_end_matches(".git"));
    // Names GitHub allows; `gh -R` would read anything else (`git@127.0.0.1:o/r`) as another host.
    let name = |n: &str| !n.is_empty() && !n.starts_with('-') && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    (name(owner) && name(repo) && parts.next().is_none()).then(|| format!("{owner}/{repo}"))
}

#[cfg(test)]
pub(crate) static TEST_GH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The (branch, head sha) of the merged pull requests on the GitHub repos `slugs`, one `gh` call each: squash-merged
/// branches are deleted from the remote, and their commits never land on it. None when no call got an answer
/// (GitHub unreachable, `gh` missing or logged out).
async fn merged_heads(slugs: &[String]) -> Option<Vec<(String, String)>> {
    let mut out = None;
    for slug in slugs {
        #[cfg(test)]
        let program = TEST_GH.get().cloned().unwrap_or_else(|| "gh".into());
        #[cfg(not(test))]
        let program = PathBuf::from("gh");
        let mut cmd = crate::sys::async_command(program);
        cmd.args(["pr", "list", "-R", slug, "--state", "merged", "--limit", "300", "--json", "headRefName,headRefOid"])
            .env("GH_PROMPT_DISABLED", "1")
            .env_remove("GH_HOST")
            .env_remove("GH_REPO")
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let Ok(Ok(o)) = tokio::time::timeout(TIMEOUT, cmd.output()).await else { continue };
        let Some(prs) = o.status.success().then(|| serde_json::from_slice::<Vec<serde_json::Value>>(&o.stdout).ok()).flatten() else { continue };
        let heads = out.get_or_insert_with(Vec::new);
        heads.extend(prs.iter().filter_map(|p| Some((p["headRefName"].as_str()?.to_string(), p["headRefOid"].as_str()?.to_string()))));
    }
    out
}

/// Where a remote lives, for whether commits pushed to it outlast the deletion.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Remote {
    /// On another machine, or a local path outside agent storage.
    Elsewhere,
    /// A local path inside agent storage.
    Inside,
    /// A local path that isn't there.
    Missing,
}

/// The remotes the repo's config files name, sorted, each with where it lives as seen from `repo`, `goes` being agent storage; a remote with several urls goes when any of them does. None for a name git wouldn't write, which a `--remotes`
/// glob would read as a pattern.
fn remotes(repo: &Path, dirs: &GitDirs, goes: &Path) -> Option<Vec<(String, Remote)>> {
    let mut out: Vec<(String, Remote)> = vec![];
    for (name, url) in dirs.remote_urls() {
        if name.is_empty() || name.starts_with('-') || name.contains(|c: char| c.is_control() || c.is_whitespace() || "*?[\\".contains(c)) || name.split('/').any(|p| p.is_empty() || p == "." || p == "..") {
            return None;
        }
        let at = remote_at(repo, &url, goes);
        match out.iter_mut().find(|r| r.0 == name) {
            Some(r) if r.1 == Remote::Elsewhere => r.1 = at,
            Some(_) => {}
            None => out.push((name, at)),
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Some(out)
}

/// Where the remote at `url` lives: a local path (plain, relative to `repo`, or `file://`) is inside `goes` (agent storage) or
/// missing; anything else (`https://`, `ssh://`, `host:path`) is elsewhere.
fn remote_at(repo: &Path, url: &str, goes: &Path) -> Remote {
    let path = if let Some(p) = url.strip_prefix("file://") {
        p
    } else if url.contains("://") {
        return Remote::Elsewhere;
    } else if url.find(':').is_some_and(|c| !url[..c].contains('/') && !(cfg!(windows) && c == 1)) {
        // scp-like `host:path`, as git reads it (a Windows drive letter is a path).
        return Remote::Elsewhere;
    } else {
        url
    };
    match repo.join(path).canonical() {
        Ok(p) if p.starts_with(goes) => Remote::Inside,
        Ok(_) => Remote::Elsewhere,
        Err(_) => Remote::Missing,
    }
}

/// Each `remote.<name>.url` a git config file sets, as (name, url), in either section form (`[remote "a"]` or the
/// old `[remote.a]`). Read after [`keys`] found only plain keys.
fn remote_urls(text: &str) -> Vec<(String, String)> {
    let mut remote = None;
    let mut out = vec![];
    for line in text.lines() {
        let mut l = line.trim();
        if let Some(rest) = l.strip_prefix('[') {
            let Some((head, after)) = rest.split_once(']') else { continue };
            remote = match head.split_once(char::is_whitespace) {
                Some((s, sub)) if s.eq_ignore_ascii_case("remote") => sub.trim().strip_prefix('"').and_then(|s| s.strip_suffix('"')).map(str::to_string),
                Some(_) => None,
                None => head.get(..7).filter(|s| s.eq_ignore_ascii_case("remote.")).map(|_| head[7..].to_ascii_lowercase()),
            };
            l = after.trim();
        }
        let (Some(name), Some((k, v))) = (&remote, l.split_once('=')) else { continue };
        if k.trim().eq_ignore_ascii_case("url") {
            out.push((name.clone(), config_value(v)));
        }
    }
    out
}

/// A config value as git reads it: quotes dropped, escapes taken, a `#` or `;` comment cut, ends trimmed.
fn config_value(v: &str) -> String {
    let (mut out, mut quoted, mut chars) = (String::new(), false, v.trim().chars());
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('b') => {
                    out.pop();
                }
                Some(c) => out.push(c),
                None => {}
            },
            '#' | ';' if !quoted => break,
            c => out.push(c),
        }
    }
    out.trim().to_string()
}

/// A git file's text; None when it isn't there, an error past [`MAX_FILE`] or when it isn't a regular file
/// (opening a FIFO would block).
fn read_small(f: &Path) -> std::io::Result<Option<String>> {
    use std::io::Read;
    match f.symlink_metadata() {
        Ok(m) if m.is_file() => {}
        Ok(_) => return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "not a regular file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    }
    let file = match std::fs::File::open(f) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut text = String::new();
    file.take(MAX_FILE + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_FILE {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "too big"));
    }
    Ok(Some(text))
}

/// Whether the repo has a stash, loose or packed.
fn has_stash(common: &Path, packed: &str) -> bool {
    common.join("refs/stash").symlink_metadata().is_ok() || packed.lines().any(|l| l.ends_with(" refs/stash"))
}

/// Whether a linked worktree still lives off this clone: its commits and staged changes are kept in this `.git`.
fn has_worktrees(common: &Path) -> bool {
    std::fs::read_dir(common.join("worktrees")).into_iter().flatten().flatten().any(|e| {
        // A worktree whose folder is gone is stale: git prunes it.
        std::fs::read_to_string(e.path().join("gitdir")).map_or(true, |g| Path::new(g.trim()).exists())
    })
}

/// The branches the repo's refs files name (loose under `refs/heads/`, and `packed-refs`), sorted; symlinks and
/// names git wouldn't write are left out. None past [`MAX_BRANCHES`].
fn branches(common: &Path, packed: &str) -> Option<Vec<String>> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let (Ok(t), Some(name)) = (e.file_type(), e.file_name().to_str().map(str::to_string)) else { continue };
            let full = format!("{prefix}{name}");
            if t.is_dir() {
                walk(&e.path(), &format!("{full}/"), out);
            } else if t.is_file() {
                out.push(full);
            }
        }
    }
    let mut out = vec![];
    walk(&common.join("refs/heads"), "", &mut out);
    out.extend(packed.lines().filter_map(|l| l.split_once(' ')?.1.strip_prefix("refs/heads/").map(str::to_string)));
    out.retain(|b| !b.is_empty() && b.len() <= 255 && !b.starts_with('-') && !b.contains(|c: char| c.is_control() || c.is_whitespace()) && !b.split('/').any(|p| p.is_empty() || p == "." || p == ".."));
    out.sort();
    out.dedup();
    (out.len() <= MAX_BRANCHES).then_some(out)
}

/// The keys a git config file sets, as `section[.subsection].name`; None when a line isn't plainly one.
fn keys(text: &str) -> Option<Vec<String>> {
    let mut section = String::new();
    let mut out = vec![];
    for line in text.lines() {
        let mut l = line.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        // A value continued on the next line, which could read like a key.
        if l.ends_with('\\') {
            return None;
        }
        if let Some(rest) = l.strip_prefix('[') {
            let (head, after) = rest.split_once(']')?;
            section = match head.split_once(char::is_whitespace) {
                Some((s, sub)) => format!("{}.{}", s.to_ascii_lowercase(), sub.trim().strip_prefix('"')?.strip_suffix('"')?),
                None => head.to_ascii_lowercase(),
            };
            l = after.trim();
            if l.is_empty() || l.starts_with('#') || l.starts_with(';') {
                continue;
            }
        }
        let name: String = l.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let rest = l[name.len()..].trim_start();
        if section.is_empty() || name.is_empty() || !(rest.is_empty() || rest.starts_with('=')) {
            return None;
        }
        out.push(format!("{section}.{}", name.to_ascii_lowercase()));
    }
    Some(out)
}

/// A config key `git clone` or Loft's base clones set, which no git command turns into a command to run.
fn plain_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let Some((section, rest)) = key.split_once('.') else { return false };
    let name = rest.rsplit_once('.').map_or(rest, |(_, n)| n);
    match section {
        // `core.hookspath` is Loft's own on base clones, and git runs here with hooks off anyway.
        "core" => !rest.contains('.') && matches!(name, "repositoryformatversion" | "filemode" | "bare" | "logallrefupdates" | "ignorecase" | "precomposeunicode" | "hookspath"),
        // `gh-resolved` is what `gh` records for the default repo.
        "remote" => rest.contains('.') && matches!(name, "url" | "fetch" | "gh-resolved"),
        "branch" => rest.contains('.') && matches!(name, "remote" | "merge"),
        "user" => !rest.contains('.') && matches!(name, "name" | "email"),
        _ => false,
    }
}

/// Runs read-only git on exactly the repo's folders, with hooks and fsmonitor off, no lazy fetch and no optional
/// locks, killed after [`TIMEOUT`]; its output if it succeeded within [`MAX_OUTPUT`].
async fn git(repo: &Path, dirs: &GitDirs, args: &[&str]) -> Option<String> {
    use tokio::io::AsyncReadExt;
    let mut cmd = crate::sys::async_command("git");
    cmd.current_dir(repo)
        .args(crate::repos::SAFE_GIT)
        .args(args)
        .env("GIT_DIR", &dirs.dir)
        .env("GIT_COMMON_DIR", &dirs.common)
        .env("GIT_WORK_TREE", repo)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let run = async {
        let mut child = cmd.spawn().ok()?;
        let mut out = vec![];
        child.stdout.take()?.take(MAX_OUTPUT + 1).read_to_end(&mut out).await.ok()?;
        if out.len() as u64 > MAX_OUTPUT {
            return None;
        }
        child.wait().await.ok()?.success().then(|| String::from_utf8_lossy(&out).into_owned())
    };
    tokio::time::timeout(TIMEOUT, run).await.ok()?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sh(dir: &Path, args: &[&str]) {
        let out = crate::sys::command("git").arg("-C").arg(dir).args(args).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// agent-local-storage with agent `a` and `loft`, a clone with one pushed commit on main of `origin.git`
    /// (bare, the remote), which sits beside the storage: outside it.
    fn setup() -> (PathBuf, PathBuf) {
        let base = crate::testdir::for_this_test("gitcheck").canonical().unwrap();
        let storage = base.join("storage");
        let ws = storage.join("a");
        fs::create_dir_all(&ws).unwrap();
        sh(&base, &["init", "-q", "--bare", "-b", "main", "origin.git"]);
        sh(&ws, &["clone", "-q", base.join("origin.git").to_str().unwrap(), "loft"]);
        let loft = ws.join("loft");
        sh(&loft, &["config", "user.name", "T"]);
        sh(&loft, &["config", "user.email", "t@example.com"]);
        sh(&loft, &["switch", "-q", "-c", "main"]);
        fs::write(loft.join("a.txt"), "a").unwrap();
        sh(&loft, &["add", "a.txt"]);
        sh(&loft, &["commit", "-q", "-m", "a"]);
        sh(&loft, &["push", "-q", "-u", "origin", "main"]);
        (storage, loft)
    }

    fn commit(dir: &Path, f: &str) {
        fs::write(dir.join(f), f).unwrap();
        sh(dir, &["add", f]);
        sh(dir, &["commit", "-q", "-m", f]);
    }

    #[tokio::test]
    async fn a_clean_pushed_clone_is_safe_and_a_main_clone_says_it_comes_back() {
        let (storage, _) = setup();
        let c = run(&storage, "a", "loft", &[]).await;
        assert_eq!(c, GitCheck { state: "safe", lines: vec!["Clean, all pushed: safe to delete".into()] });
        // Its project names the clone's repo (`origin`), so it is the agent's main clone.
        let c = run(&storage, "a", "loft", &["origin".into()]).await;
        assert_eq!(c.lines, ["Clean, all pushed: safe to delete", "the agent clones it again on its next ticket"]);
    }

    #[tokio::test]
    async fn unpushed_commits_are_counted_per_branch_and_uncommitted_files_too() {
        let (storage, loft) = setup();
        commit(&loft, "b.txt");
        sh(&loft, &["switch", "-q", "-c", "feat/x"]);
        commit(&loft, "c.txt");
        commit(&loft, "d.txt");
        fs::write(loft.join("a.txt"), "changed").unwrap();
        fs::write(loft.join("new.txt"), "new").unwrap();
        let c = run(&storage, "a", "loft", &[]).await;
        // feat/x has main's unpushed commit too.
        assert_eq!(c, GitCheck { state: "unsafe", lines: vec!["3 commits not pushed (feat/x)".into(), "1 commit not pushed (main)".into(), "Uncommitted changes (2 files)".into()] });
        // Packed refs count the same.
        sh(&loft, &["pack-refs", "--all"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, c);
    }

    #[tokio::test]
    async fn a_worktree_is_checked_through_its_base_clone() {
        let (storage, loft) = setup();
        sh(&loft, &["worktree", "add", "-q", "../wt", "-b", "wt-branch"]);
        let wt = storage.join("a/wt");
        assert_eq!(run(&storage, "a", "wt", &[]).await.state, "safe");
        commit(&wt, "w.txt");
        assert_eq!(run(&storage, "a", "wt", &[]).await.lines, ["1 commit not pushed (wt-branch)"]);
    }

    #[tokio::test]
    async fn a_repo_with_an_unusual_config_key_is_refused_without_running_git() {
        let (storage, loft) = setup();
        let marker = storage.join("ran");
        let cmd = format!("touch {}", marker.display());
        let extras = [
            format!("[core]\n\tfsmonitor = {cmd}\n"),
            format!("[remote \"origin\"]\n\tpromisor = true\n\tuploadpack = {cmd}\n"),
            format!("[include]\n\tpath = {}\n", storage.join("evil").display()),
            format!("[filter \"x\"]\n\tclean = {cmd}\n"),
            format!("[core]\n\tsshCommand = {cmd}\n"),
            format!("[core]\n\tpager = \\\n{cmd}\n"),
            format!("[core] fsmonitor = {cmd}\n"),
            format!("[Core]\n\tFSMonitor = {cmd}\n"),
        ];
        // A changed file, so `git status` would run a clean filter if it got that far.
        fs::write(loft.join(".gitattributes"), "* filter=x\n").unwrap();
        // The same size as "a", so git has to run the filter to compare.
        fs::write(loft.join("a.txt"), "b").unwrap();
        let config = fs::read_to_string(loft.join(".git/config")).unwrap();
        for extra in extras {
            fs::write(loft.join(".git/config"), format!("{config}{extra}")).unwrap();
            assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("unusual git config"), "{extra}");
        }
        // In a worktree's own config too.
        fs::write(loft.join(".git/config"), &config).unwrap();
        sh(&loft, &["worktree", "add", "-q", "../wt"]);
        fs::write(loft.join(".git/worktrees/wt/config.worktree"), format!("[core]\n\tfsmonitor = {cmd}\n")).unwrap();
        assert_eq!(run(&storage, "a", "wt", &[]).await, unknown("unusual git config"));
        assert!(!marker.exists(), "a command from the repo's config ran");
    }

    #[tokio::test]
    async fn a_detached_head_s_commits_and_a_stash_are_not_safe() {
        let (storage, loft) = setup();
        sh(&loft, &["worktree", "add", "-q", "--detach", "../wt"]);
        let wt = storage.join("a/wt");
        commit(&wt, "w.txt");
        assert_eq!(run(&storage, "a", "wt", &[]).await, GitCheck { state: "unsafe", lines: vec!["1 commit not pushed (detached HEAD)".into()] });
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unsafe", lines: vec!["Has worktrees: delete them first".into()] });
        sh(&loft, &["worktree", "remove", "--force", "../wt"]);
        sh(&loft, &["switch", "-q", "--detach"]);
        commit(&loft, "d.txt");
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (detached HEAD)"]);
        sh(&loft, &["switch", "-q", "main"]);
        fs::write(loft.join("a.txt"), "x").unwrap();
        sh(&loft, &["stash", "-q"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unsafe", lines: vec!["Stashed changes".into()] });
        sh(&loft, &["pack-refs", "--all"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["Stashed changes"], "packed too");
    }

    #[tokio::test]
    async fn a_commondir_file_in_a_plain_clone_runs_nothing() {
        let (storage, loft) = setup();
        let marker = storage.join("ran");
        let evil = storage.join("a/evil");
        assert!(crate::sys::command("cp").arg("-R").arg(loft.join(".git")).arg(&evil).status().unwrap().success());
        let cfg = fs::read_to_string(evil.join("config")).unwrap();
        fs::write(evil.join("config"), format!("{cfg}[filter \"x\"]\n\tclean = touch {}; cat\n", marker.display())).unwrap();
        fs::write(loft.join(".git/commondir"), "../../evil\n").unwrap();
        fs::write(loft.join(".gitattributes"), "* filter=x\n").unwrap();
        fs::write(loft.join("a.txt"), "b").unwrap(); // same size as "a", so git must run the filter
        let c = run(&storage, "a", "loft", &[]).await;
        assert!(!marker.exists(), "{c:?}");
        assert_eq!(c, unknown("unusual git folder"));
    }

    #[tokio::test]
    async fn a_bare_layout_beside_an_empty_dot_git_runs_nothing() {
        let (storage, loft) = setup();
        let marker = storage.join("ran");
        let trap = storage.join("a/trap");
        assert!(crate::sys::command("cp").arg("-R").arg(loft.join(".git")).arg(&trap).status().unwrap().success());
        fs::create_dir_all(trap.join(".git")).unwrap();
        let cfg = fs::read_to_string(trap.join("config")).unwrap();
        fs::write(trap.join("config"), format!("{cfg}[core]\n\tworktree = {}\n[filter \"x\"]\n\tclean = touch {}; cat\n", trap.display(), marker.display())).unwrap();
        fs::write(trap.join(".gitattributes"), "* filter=x\n").unwrap();
        fs::write(trap.join("a.txt"), "b").unwrap();
        let c = run(&storage, "a", "trap", &[]).await;
        assert!(!marker.exists(), "{c:?}");
        assert_eq!(c, unknown("not a git repo"));
    }

    #[tokio::test]
    async fn too_many_branches_is_unknown() {
        let (storage, loft) = setup();
        for i in 0..=MAX_BRANCHES {
            fs::write(loft.join(format!(".git/refs/heads/b{i}")), fs::read_to_string(loft.join(".git/refs/heads/main")).unwrap()).unwrap();
        }
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("too many branches"));
    }

    #[tokio::test]
    async fn a_huge_refs_or_head_file_is_unknown_without_reading_it_all() {
        let (storage, loft) = setup();
        let packed = fs::File::create(loft.join(".git/packed-refs")).unwrap();
        packed.set_len(MAX_FILE + 1).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("can't read its refs"));
        fs::remove_file(loft.join(".git/packed-refs")).unwrap();
        // Windows sets no length through a handle that may only append.
        fs::OpenOptions::new().write(true).open(loft.join(".git/HEAD")).unwrap().set_len(MAX_FILE + 1).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("can't read its HEAD"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_fifo_for_a_git_file_is_unknown_without_hanging() {
        let (storage, loft) = setup();
        assert!(crate::sys::command("mkfifo").arg(loft.join(".git/packed-refs")).status().unwrap().success());
        let (tx, rx) = std::sync::mpsc::channel();
        let fifo = loft.join(".git/packed-refs");
        std::thread::spawn(move || tx.send(read_small(&fifo).is_err()));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(true), "opening a FIFO blocks");
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("can't read its refs"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn only_a_real_folder_at_the_top_of_the_agent_s_own_workspace_is_checked() {
        let (storage, loft) = setup();
        let outside = crate::testdir::for_this_test("gitcheck-out").canonical().unwrap();
        std::os::unix::fs::symlink(&loft, storage.join("a/link")).unwrap();
        fs::create_dir_all(storage.join("a/plain")).unwrap();
        // A worktree whose `.git` points outside the workspace.
        fs::create_dir_all(storage.join("a/away")).unwrap();
        fs::write(storage.join("a/away/.git"), format!("gitdir: {}\n", loft.join(".git").display())).unwrap();
        fs::create_dir_all(outside.join("g")).unwrap();
        fs::write(outside.join("g/commondir"), "../g\n").unwrap();
        fs::create_dir_all(storage.join("a/far")).unwrap();
        fs::write(storage.join("a/far/.git"), format!("gitdir: {}\n", outside.join("g").display())).unwrap();
        // On a disk that tells case apart (Linux), another case is another name, one that isn't there.
        let other_case = if storage.join("a/LOFT").exists() { "not the name on disk" } else { "no longer there" };
        for (agent, rel, why) in [
            ("a", "link", "not a folder"),
            ("a", "LOFT", other_case),
            ("a", "../a/loft", "not in a workspace"),
            ("a", "..", "not in a workspace"),
            ("A", "loft", other_case),
            (".x", "loft", "not in a workspace"),
            ("a", "plain", "not a git repo"),
            ("a", "away", "not a git repo"),
            ("a", "far", "git folder outside the workspace"),
            ("b", "loft", "no longer there"),
        ] {
            assert_eq!(run(&storage, agent, rel, &[]).await, unknown(why), "{agent}/{rel}");
        }
    }

    #[tokio::test]
    async fn a_scratch_entry_with_too_many_repos_or_named_git_is_not_checked() {
        let (storage, _) = setup();
        let many = storage.join("a/scratch/many");
        for i in 0..=MAX_REPOS {
            sh(&storage.join("a"), &["init", "-q", many.join(format!("r{i}")).to_str().unwrap()]);
        }
        assert_eq!(scratch(&storage, "a", "many").await, unknown("too many git repos in it"));
        fs::remove_dir_all(many.join("r0")).unwrap();
        assert_eq!(scratch(&storage, "a", "many").await.state, "safe");
        sh(&storage.join("a"), &["init", "-q", storage.join("a/scratch").to_str().unwrap()]);
        assert_eq!(scratch(&storage, "a", ".git").await, unknown("a git folder: move it or delete it by hand"));
        assert_eq!(scratch(&storage, "a", "../loft").await, unknown("not in a workspace"));
    }

    #[tokio::test]
    async fn only_commits_on_a_remote_that_outlasts_the_deletion_count_as_pushed() {
        let (storage, loft) = setup();
        let ws = storage.join("a");
        // Pushed to a remote that lives inside the clone: it goes with it.
        fs::create_dir_all(loft.join("node_modules")).unwrap();
        sh(&loft, &["init", "-q", "--bare", "-b", "main", "node_modules/inner.git"]);
        sh(&loft, &["remote", "set-url", "origin", "node_modules/inner.git"]);
        sh(&loft, &["push", "-q", "origin", "main"]);
        fs::write(loft.join(".git/info/exclude"), "node_modules\n").unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (main)", "Remote origin is inside agent storage: it can go too"]);
        // `file://` the same.
        sh(&loft, &["remote", "set-url", "origin", &format!("file://{}", loft.join("node_modules/inner.git").display())]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (main)", "Remote origin is inside agent storage: it can go too"]);
        // A remote that isn't there any more holds nothing.
        sh(&loft, &["remote", "set-url", "origin", ws.join("gone.git").to_str().unwrap()]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (main)", "Remote origin is gone"]);
        // Nor does a remote-tracking branch of a remote the config no longer names.
        sh(&loft, &["config", "--unset", "remote.origin.url"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (main)"]);
        // Only the remote outside agent storage counts: `a` stays, `a/b` goes.
        sh(&loft, &["config", "remote.a.url", storage.parent().unwrap().join("origin.git").to_str().unwrap()]);
        sh(&loft, &["config", "remote.a/b.url", "node_modules/inner.git"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
        // A remote that can't be reached keeps the folder.
        sh(&loft, &["config", "remote.a.url", "https://127.0.0.1:1/x.git"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("remote a can't be reached"));
        // A name a `--remotes` glob would read as a pattern.
        sh(&loft, &["config", "remote.a*.url", "node_modules/inner.git"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("unusual remote name"));
    }

    #[tokio::test]
    async fn a_stale_tracking_ref_doesn_t_count_and_a_sibling_remote_in_storage_doesn_t_either() {
        let (storage, loft) = setup();
        // Pushed only to a bare repo beside the clone in agent storage: the same pass may remove both.
        let sibling = storage.join("a/sibling.git");
        sh(&storage.join("a"), &["init", "-q", "--bare", "-b", "main", "sibling.git"]);
        sh(&loft, &["remote", "set-url", "origin", sibling.to_str().unwrap()]);
        commit(&loft, "b.txt");
        sh(&loft, &["push", "-q", "origin", "main"]);
        let c = run(&storage, "a", "loft", &[]).await;
        assert_eq!(c.lines, ["2 commits not pushed (main)", "Remote origin is inside agent storage: it can go too"]);
        // A remote outside storage, whose tracking ref says pushed but the remote doesn't have the commit.
        let out = storage.parent().unwrap().join("origin.git");
        sh(&loft, &["remote", "set-url", "origin", out.to_str().unwrap()]);
        sh(&loft, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (main)"]);
        sh(&loft, &["push", "-q", "origin", "main"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
    }

    #[tokio::test]
    async fn unpushed_tags_ignored_files_and_submodules_keep_the_folder() {
        let (storage, loft) = setup();
        sh(&loft, &["tag", "v1"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 tag not pushed (v1)"]);
        sh(&loft, &["push", "-q", "origin", "v1"]);
        sh(&loft, &["tag", "-a", "-m", "v2", "v2"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 tag not pushed (v2)"]);
        sh(&loft, &["push", "-q", "origin", "v2"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
        // Build output and `.DS_Store` may go; any other ignored file is work.
        fs::write(loft.join(".gitignore"), ".env
node_modules
.DS_Store
").unwrap();
        sh(&loft, &["add", ".gitignore"]);
        sh(&loft, &["commit", "-q", "-m", "ignore"]);
        sh(&loft, &["push", "-q", "origin", "main"]);
        fs::create_dir_all(loft.join("node_modules/x")).unwrap();
        fs::write(loft.join("node_modules/x/a.js"), "a").unwrap();
        fs::write(loft.join(".DS_Store"), "a").unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
        fs::write(loft.join(".env"), "SECRET=1").unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["Ignored files that aren't build output (.env)"]);
        fs::remove_file(loft.join(".env")).unwrap();
        // A submodule (its work isn't looked at, and status skips it).
        let sub = storage.parent().unwrap().join("sub");
        fs::create_dir_all(&sub).unwrap();
        sh(&sub, &["init", "-q", "-b", "main"]);
        sh(&sub, &["config", "user.name", "T"]);
        sh(&sub, &["config", "user.email", "t@example.com"]);
        commit(&sub, "s.txt");
        sh(&loft, &["-c", "protocol.file.allow=always", "submodule", "add", "-q", sub.to_str().unwrap(), "lib"]);
        sh(&loft, &["commit", "-q", "-m", "sub"]);
        sh(&loft, &["push", "-q", "origin", "main"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("has submodules: their work isn't checked"));
    }

    // The fake gh is a shell script: Unix only.
    #[cfg(unix)]
    /// A `gh` that answers `pr list` from files in its folder, one per `<owner>_<repo>`: its text is the answer;
    /// no file, no answer (GitHub unreachable).
    fn fake_gh() -> PathBuf {
        let dir = crate::testdir::for_this_process("fakegh");
        let gh = dir.join("gh");
        if !gh.exists() {
            let script = format!("#!/bin/sh\nwhile [ $# -gt 0 ]; do case $1 in -R) slug=$2;; esac; shift; done\ncat \"{}/$(echo $slug | tr / _)\"\n", dir.display());
            fs::write(&gh, script).unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        }
        TEST_GH.get_or_init(|| gh.clone());
        gh.parent().unwrap().to_path_buf()
    }

    // The fake gh is a shell script: Unix only.
    #[cfg(unix)]
    /// A clone of a GitHub-named remote outside storage (`<base>/github.com/octo/<repo>.git`) with `feat` pushed,
    /// then its remote branch deleted, as after a squash merge. The tip of `feat` is returned.
    fn merged_and_deleted(repo: &str) -> (PathBuf, PathBuf, String) {
        let (storage, loft) = setup();
        let remote = storage.parent().unwrap().join(format!("github.com/octo/{repo}.git"));
        fs::create_dir_all(remote.parent().unwrap()).unwrap();
        sh(remote.parent().unwrap(), &["clone", "-q", "--bare", storage.parent().unwrap().join("origin.git").to_str().unwrap(), &format!("{repo}.git")]);
        sh(&loft, &["remote", "set-url", "origin", remote.to_str().unwrap()]);
        sh(&loft, &["switch", "-q", "-c", "feat"]);
        commit(&loft, "f.txt");
        sh(&loft, &["push", "-q", "origin", "feat"]);
        sh(&loft, &["push", "-q", "origin", "--delete", "feat"]);
        sh(&loft, &["update-ref", "refs/remotes/origin/feat", "HEAD"]);
        let tip = String::from_utf8(crate::sys::command("git").arg("-C").arg(&loft).args(["rev-parse", "HEAD"]).output().unwrap().stdout).unwrap();
        (storage, loft, tip.trim().to_string())
    }

    // The fake gh is a shell script: Unix only.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_branch_whose_pr_was_merged_and_deleted_counts_as_pushed_only_at_the_pr_s_head() {
        let gh = fake_gh();
        let (storage, loft, tip) = merged_and_deleted("merged1");
        // GitHub can't be asked: the folder stays.
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (feat)", "Couldn't check GitHub for a merged PR"]);
        // Merged at this very tip: the work is on GitHub.
        fs::write(gh.join("octo_merged1"), format!("[{{\"headRefName\":\"other\",\"headRefOid\":\"{tip}\"}}]")).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (feat)"], "another branch's PR");
        fs::write(gh.join("octo_merged1"), format!("[{{\"headRefName\":\"feat\",\"headRefOid\":\"{tip}\"}}]")).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
        // Commits after the merge are not on it.
        commit(&loft, "later.txt");
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["2 commits not pushed (feat)"]);
    }

    #[tokio::test]
    async fn an_embedded_repo_and_a_remote_named_only_in_a_worktree_config_keep_the_folder() {
        let (storage, loft) = setup();
        // A repo added to the clone without `.gitmodules`: its commits are in no remote.
        sh(&loft, &["init", "-q", "-b", "main", "inner"]);
        let inner = loft.join("inner");
        sh(&inner, &["config", "user.name", "T"]);
        sh(&inner, &["config", "user.email", "t@example.com"]);
        commit(&inner, "i.txt");
        sh(&loft, &["add", "inner"]);
        sh(&loft, &["commit", "-q", "-m", "inner"]);
        sh(&loft, &["push", "-q", "origin", "main"]);
        commit(&inner, "j.txt");
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("has submodules: their work isn't checked"));
        sh(&loft, &["rm", "-q", "-f", "--cached", "inner"]);
        fs::remove_dir_all(&inner).unwrap();
        sh(&loft, &["commit", "-q", "-m", "drop"]);
        sh(&loft, &["push", "-q", "origin", "main"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
        // A "remote" only `config.worktree` names, which git reads as a path inside the clone.
        commit(&loft, "k.txt");
        sh(&loft, &["init", "-q", "--bare", "-b", "main", ".git/zz"]);
        sh(&loft, &["push", "-q", ".git/zz", "main"]);
        sh(&loft, &["config", "--unset", "remote.origin.url"]);
        fs::write(loft.join(".git/config.worktree"), "[remote \".git/zz\"]\n\turl = https://example.invalid/x.git\n").unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["4 commits not pushed (main)"]);
    }

    #[test]
    fn github_slugs() {
        assert_eq!(github_slug("https://github.com/octo/loft.git").as_deref(), Some("octo/loft"));
        assert_eq!(github_slug("git@github.com:octo/loft").as_deref(), Some("octo/loft"));
        assert_eq!(github_slug("git@gitlab.com:octo/loft"), None);
        assert_eq!(github_slug("ssh://git@github.com/octo/loft.git").as_deref(), Some("octo/loft"));
        // The host, not any part of the url.
        for evil in ["https://evil.example/github.com/x/y", "https://github.com.evil.example/x/y", "https://evil.example/a@github.com/x/y", "evil.example:github.com/x/y", "ftp://github.com/x/y", "https://github.com/git@127.0.0.1:o/r", "git@github.com:git@127.0.0.1:o/r", "./a@github.com:o/r", "https://github.com/-x/y"] {
            assert_eq!(github_slug(evil), None, "{evil}");
        }
    }

    #[test]
    fn remote_urls_are_read_as_git_writes_them() {
        let text = "[core]\n\turl = no\n[remote \"origin\"]\n\turl = git@github.com:a/b.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[remote.Old]\n\tURL = \"/x/y z\" # a comment\n[branch \"main\"]\n\tremote = origin\n";
        assert_eq!(remote_urls(text), [("origin".to_string(), "git@github.com:a/b.git".to_string()), ("old".into(), "/x/y z".into())]);
        let goes = Path::new("/nowhere/at/all");
        assert_eq!(remote_at(goes, "https://github.com/a/b", goes), Remote::Elsewhere);
        assert_eq!(remote_at(goes, "host:a/b", goes), Remote::Elsewhere);
        assert_eq!(remote_at(goes, "./a:b", goes), Remote::Missing, "a path, colon and all");
    }

    #[test]
    fn a_repo_s_git_folder_isn_t_searched_for_repos() {
        let dir = crate::testdir::for_this_test("gitcheck-walk");
        fs::create_dir_all(dir.join("r/.git/modules/x/.git")).unwrap();
        fs::create_dir_all(dir.join("r/sub/.git")).unwrap();
        assert_eq!(repos_in(&dir).unwrap(), [dir.join("r"), dir.join("r/sub")]);
    }

    #[test]
    fn config_keys_are_read_as_git_writes_them() {
        let text = "[core]\n\trepositoryformatversion = 0\n\tbare = false\n; a comment\n[remote \"origin\"]\n\turl = git@github.com:a/b.git\n[branch \"feat/x.y\"]\n\tremote = origin\n";
        assert_eq!(keys(text).unwrap(), ["core.repositoryformatversion", "core.bare", "remote.origin.url", "branch.feat/x.y.remote"]);
        assert!(keys("[core]\n\tbare = false \\\n").is_none());
        assert!(keys("bare = false\n").is_none(), "a key before any section");
        assert!(keys("[core]\n\tbare! = false\n").is_none());
    }

    #[test]
    fn a_name_with_a_backslash_or_a_colon_is_not_plain() {
        assert!(plain("loft") && plain("my repo") && plain("a.b-c_d"));
        for bad in ["a\\b", "C:", "a:b", "a/b", "..", "", "a\nb"] {
            assert!(!plain(bad), "{bad:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn at_most_four_checks_run_at_once_and_the_rest_wait() {
        let st = crate::tasks::tests::state();
        let held: Vec<_> = futures::future::join_all((0..CHECKS_AT_ONCE).map(|_| CHECK_GATE.acquire())).await;
        let body = || axum::Json(CheckBody { agent: "a".into(), rel: "loft".into() });
        let mut fifth = Box::pin(check(axum::extract::State(st.clone()), body()));
        let waiting = tokio::time::timeout(std::time::Duration::from_millis(200), &mut fifth).await;
        assert!(waiting.is_err(), "a fifth check ran while four held the gate");
        drop(held);
        let done = tokio::time::timeout(std::time::Duration::from_secs(10), fifth).await;
        assert!(done.is_ok(), "it runs once a turn frees up");
    }
}
