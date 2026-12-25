//! Clean's Check: whether a clone or worktree in an agent's workspace is safe to delete, asked only when the
//! user clicks Check (`POST /api/workspaces/clean/check`). The sweep also asks, before it deletes a build folder
//! in a clone, whether git tracks any file in it ([`tracks`]), the same way. A `scratch/` entry gets the same
//! check on every repo in it, at any depth ([`scratch`]), from Clean's listing and the daily sweep.
//!
//! The agent owns the repo and its config, and git runs as Loft, so Loft finds the git folders itself and reads
//! their config files first, and runs nothing when they hold any key outside a short allowlist (filter drivers,
//! promisor remotes, fsmonitor, includes…, and a ref storage other than files). Git is then told those exact
//! folders (`GIT_DIR`, `GIT_COMMON_DIR`, `GIT_WORK_TREE`) and discovers nothing, so it reads no config Loft didn't.
//! Only read-only commands run, each with a timeout and capped output: `git status --porcelain
//! --untracked-files=normal` (whatever the user's gitconfig says), `git ls-files -s -v` for skip-worktree and
//! assume-unchanged files, `git ls-remote --heads --tags <remote>` for each remote outside agent storage, `git rev-list
//! --count <ref> --not <the tips ls-remote named>` for each branch and other ref (`refs/notes/commits`) its refs files
//! name and for a detached HEAD, `git for-each-ref` for tags, `git ls-files -o -i` for ignored files, and the sweep's
//! `git ls-files`. Pushed is what the remote says now,
//! never a remote-tracking ref, which goes stale; a remote that can't be reached keeps the folder. A commit counts as
//! pushed only to a remote its config names that lives outside agent storage, where the same pass (or any agent) may
//! remove it: a local-path url in storage (or one that's gone) goes with it. Unpushed tags, and ignored files that
//! aren't build output (`.DS_Store` aside), keep the folder too; a repo with a submodule is refused ("has
//! submodules"). When the remotes' tips this clone has don't hold a ref's commits, a GitHub remote is asked (see
//! [`on_github`]): a tip GitHub holds on a branch or a tag, or as or under a pull request's last commit (open,
//! merged or closed), counts as pushed, with what's under it. A tip GitHub can't be asked about (no `gh`, logged out,
//! offline, too many) or couldn't finish comparing, and every tip when a remote that isn't GitHub has branches or tags
//! the clone hasn't fetched, is "Can't confirm" (state "unknown"), not "not pushed"; one GitHub doesn't have at all
//! stays "not pushed". Check fetches nothing and writes nothing. With hooks and fsmonitor off, no lazy fetch and no optional locks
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
/// Past this many refs of any kind besides tags (`refs/changes/*` from Gerrit too), Check answers "unknown".
const MAX_REFS: usize = 1000;
/// Past this many distinct branch tips on a remote, Check answers "unknown".
const MAX_TIPS: usize = 1000;
/// Past this many git repos in a `scratch/` entry, its check answers "unknown".
const MAX_REPOS: usize = 20;
/// Past this many ref tips to ask GitHub about they are "Can't confirm"; so are those still unproven after this many
/// calls of at most this many (tip, branch or tag) comparisons each.
const MAX_ASK: usize = 20;
const MAX_COMPARE: usize = 100;
const MAX_COMPARE_CALLS: usize = 4;
/// Past this many GitHub repos (remotes) asked about in one check, the tips still unproven are "Can't confirm": each
/// costs up to five calls of [`TIMEOUT`] on the user's rate limit, inside Clean's lock.
const MAX_GITHUB_REPOS: usize = 3;
/// Past this many ignored files, Clean doesn't offer Delete anyway: the user couldn't read the list.
const MAX_ANYWAY: usize = 200;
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
    /// "safe" (clean and pushed), "unsafe" (unpushed commits or uncommitted changes) or "unknown" (not checked, or
    /// commits it can't confirm are pushed).
    pub state: &'static str,
    /// What to say, like "3 commits not pushed (feat/x)" or "Can't check: unusual git config".
    pub lines: Vec<String>,
    /// When ignored files that aren't build output are all that keeps it: each one as git lists it (a folder whole,
    /// ending in `/`), for Clean's Delete anyway. Empty otherwise.
    pub ignored: Vec<String>,
}

fn unknown(why: &str) -> GitCheck {
    GitCheck { state: "unknown", lines: vec![format!("Can't check: {why}")], ignored: vec![] }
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
    // A folder's files are under `<rel>/`; a build file (`*.tsbuildinfo`) is `<rel>` itself.
    let spec = if folder.is_dir() { format!(":(literal){rel}/") } else { format!(":(literal){rel}") };
    let out = git(repo, &dirs, &["ls-files", "-z", "--", &spec]).await?;
    Some(!out.is_empty())
}

/// Whether git ignores `folder` itself (not only files in it), inside the clone or worktree `repo` of workspace `ws`;
/// None when git can't answer, as for [`tracks`].
pub async fn ignores(ws: &Path, repo: &Path, folder: &Path) -> Option<bool> {
    let rel = crate::sys::forward_slashes(folder.strip_prefix(repo).ok()?);
    let dirs = plain_config(ws, repo).ok()?;
    let out = git(repo, &dirs, &["ls-files", "-z", "-o", "-i", "--exclude-standard", "--directory", "--", &format!(":(literal){rel}")]).await?;
    let whole = format!("{rel}/");
    Some(out.split('\0').any(|f| f == whole))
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
    checked(storage, agent, rel, projects, false).await
}

/// [`run`] for the daily sweep, which only needs to know whether the clone is safe: a stash, linked worktrees or
/// uncommitted changes keep it whatever its remotes say, so it stops there, before `ls-remote` and GitHub.
pub async fn for_sweep(storage: &Path, agent: &str, rel: &str, projects: &[String]) -> GitCheck {
    checked(storage, agent, rel, projects, true).await
}

async fn checked(storage: &Path, agent: &str, rel: &str, projects: &[String], quick: bool) -> GitCheck {
    let (ws, repo) = match place(storage, agent, rel) {
        Ok(p) => p,
        Err(why) => return unknown(why),
    };
    let mut c = check_repo(&ws, storage, &repo, quick).await;
    // Ignored files alone (Clean's Delete anyway) let it go too.
    if (c.state == "safe" || !c.ignored.is_empty()) && lends(storage, &repo).await {
        return GitCheck { state: "unsafe", lines: vec![LENDS.into()], ignored: vec![] };
    }
    if c.state == "safe" && crate::sweep::main_clones(&ws, projects).contains_key(rel) {
        c.lines.push("the agent clones it again on its next ticket".into());
    }
    c
}

/// The check of the `scratch/<name>` entry of `agent`'s workspace: each git repo in it, at any depth, checked like a
/// clone, its git folders inside the entry. Safe when every one is (a repo with no commit and no file is); otherwise
/// each line names its repo, like "projects/demo: 1 commit not pushed (main)".
pub async fn scratch(storage: &Path, agent: &str, name: &str) -> GitCheck {
    match scratch_place(storage, agent, name) {
        Ok(entry) => repos_check(storage, &entry, name, &format!("scratch/{name}")).await,
        Err(why) => unknown(why),
    }
}

/// The check of a folder at the top of `agent`'s workspace that isn't a repo but holds some (`projects/demo/.git`):
/// each checked as for a `scratch/` entry, its git folders inside this one.
pub async fn folder(storage: &Path, agent: &str, name: &str) -> GitCheck {
    match place(storage, agent, name) {
        Ok((_, dir)) if dir.join(".git").symlink_metadata().is_err() => repos_check(storage, &dir, name, name).await,
        Ok(_) => unknown("a git repo itself"),
        Err(why) => unknown(why),
    }
}

/// The check of build folder `folder` (`rel` in its workspace) that holds git repos (`.venv/src/<pkg>`), before the
/// sweep deletes it: each repo checked as for a `scratch/` entry, its git folders inside `folder`.
pub async fn build_folder(storage: &Path, folder: &Path, rel: &str) -> GitCheck {
    repos_check(storage, folder, rel, rel).await
}

/// Each repo in `entry` (`name` in the lines, `shown` where its git folders must be), as for [`scratch`].
async fn repos_check(storage: &Path, entry: &Path, name: &str, shown: &str) -> GitCheck {
    let entry = entry.to_path_buf();
    let Some(repos) = repos_in(&entry) else { return unknown("too many git repos in it") };
    let (mut state, mut lines) = ("safe", vec![]);
    for repo in &repos {
        // Its branches have no work tree to compare: it stays unless the user deletes it, or the sweep's clone days.
        let c = if is_bare(repo) { unknown("a bare repo: its branches aren't checked") } else { check_repo(&entry, storage, repo, false).await };
        if c.state == "safe" {
            continue;
        }
        if c.state == "unknown" || state == "safe" {
            state = c.state;
        }
        let at = repo.strip_prefix(&entry).ok().filter(|r| !r.as_os_str().is_empty()).map_or_else(|| name.to_string(), crate::sys::forward_slashes);
        let outside = format!("Can't check: {OUTSIDE}");
        lines.extend(c.lines.into_iter().map(|l| if l == outside { format!("{at}: Can't check: git folder outside {shown}") } else { format!("{at}: {l}") }));
    }
    if state == "safe" && lends(storage, &entry).await {
        return GitCheck { state: "unsafe", lines: vec![LENDS.into()], ignored: vec![] };
    }
    if state == "safe" {
        let n = repos.len();
        lines = vec![format!("{n} git repo{} in it with nothing uncommitted, unpushed or stashed: safe to delete", if n == 1 { "" } else { "s" })];
    }
    GitCheck { state, lines, ignored: vec![] }
}

pub(crate) const LENDS: &str = "A repo outside it uses its git objects (alternates)";

/// Whether a repo anywhere in agent storage `storage`, outside `folder`, borrows git objects from inside it
/// (`git clone --shared` or `--reference`): deleting `folder` would leave that repo unreadable. True when it can't
/// tell.
async fn lends(storage: &Path, folder: &Path) -> bool {
    let (Ok(root), Ok(folder)) = (storage.canonical(), folder.canonical()) else { return true };
    tokio::task::spawn_blocking(move || crate::sweep::borrowed(&crate::sweep::lent(&root), &folder)).await.unwrap_or(true)
}

/// Whether `dir` is a bare repo (`seed.git`), or a git folder kept apart from its work tree: its own git folder, with
/// `HEAD`, `objects` and `refs` of any kind (symlinks too: shared objects) and maybe no `config`, as git reads it.
/// Taking a folder wrongly for one only locks it.
pub fn is_bare(dir: &Path) -> bool {
    dir.file_name().is_some_and(|n| n != ".git") && dir.join(".git").symlink_metadata().is_err() && ["HEAD", "objects", "refs"].iter().all(|f| dir.join(f).symlink_metadata().is_ok())
}

/// The repos in `dir`, itself included: each folder in it, at any depth, with a `.git` of any kind (a `.git` folder
/// of its own included), and each bare repo. Symlinks aren't followed, nor `.git` folders or bare repos, which hold no
/// repo of their own, sorted by path so a check's lines read the same on every OS. None past [`MAX_REPOS`].
fn repos_in(dir: &Path) -> Option<Vec<PathBuf>> {
    repos_under(dir, MAX_REPOS)
}

/// [`repos_in`], None past `max`.
pub(crate) fn repos_under(dir: &Path, max: usize) -> Option<Vec<PathBuf>> {
    fn walk(dir: &Path, max: usize, out: &mut Vec<PathBuf>) -> bool {
        let bare = is_bare(dir);
        if bare || dir.join(".git").symlink_metadata().is_ok() {
            out.push(dir.to_path_buf());
            if out.len() > max {
                return false;
            }
        }
        if bare {
            return true;
        }
        std::fs::read_dir(dir).into_iter().flatten().flatten().all(|e| e.file_name() == ".git" || !e.file_type().is_ok_and(|t| t.is_dir()) || walk(&e.path(), max, out))
    }
    let mut out = vec![];
    walk(dir, max, &mut out).then(|| {
        out.sort();
        out
    })
}

/// The repo's check, its git folders all inside `within` (the workspace, or a `scratch/` entry). A remote anywhere in
/// agent storage `storage` doesn't count: the same pass may remove its folder, and the agents can delete it. `quick`
/// returns as soon as a local reason keeps it (see [`for_sweep`]).
async fn check_repo(within: &Path, storage: &Path, repo: &Path, quick: bool) -> GitCheck {
    let Ok(goes) = storage.canonical() else { return unknown("can't find agent storage") };
    let goes = goes.as_path();
    let dirs = match plain_config(within, repo) {
        Ok(d) => d,
        Err(why) => return unknown(why),
    };
    let Some(remotes) = remotes(repo, &dirs, goes) else { return unknown("unusual remote name") };
    let Ok(packed) = read_small(&dirs.common.join("packed-refs")) else { return unknown("can't read its refs") };
    let packed = packed.unwrap_or_default();
    let refs = match local_refs(&dirs.common, &packed) {
        Ok(r) => r,
        Err(why) => return unknown(why),
    };
    // Untracked files are listed whatever the user's `status.showUntrackedFiles` says.
    let Some(status) = git(repo, &dirs, &["status", "--porcelain", "--untracked-files=normal", "--ignore-submodules=all"]).await else { return unknown("git failed") };
    // Each index entry, tagged (`-v`): `S` is skip-worktree and a lower-case tag assume-unchanged, both hidden from status.
    let Some(staged) = git(repo, &dirs, &["ls-files", "-s", "-v", "-z"]).await else { return unknown("git failed") };
    let staged: Vec<(&str, &str)> = staged.split('\0').filter_map(|e| e.split_once(' ')).collect();
    // A repo inside the clone, added to the index (a gitlink, with or without `.gitmodules`), is hidden from status.
    if staged.iter().any(|e| e.1.starts_with("160000 ")) {
        return unknown("has submodules: their work isn't checked");
    }
    // A skip-worktree file that isn't on disk (outside a sparse checkout's cone) holds nothing the commit doesn't. A
    // name that isn't UTF-8 (U+FFFD once read) can't be looked up: it counts as on disk.
    let on_disk = |e: &str| e.split_once('\t').is_some_and(|(_, f)| f.contains('\u{FFFD}') || repo.join(f).symlink_metadata().is_ok());
    let hidden = staged.iter().filter(|e| (e.0 == "S" && on_disk(e.1)) || e.0.bytes().next().is_some_and(|c| c.is_ascii_lowercase())).count();
    let changed = status.lines().filter(|l| !l.is_empty()).count();
    if quick {
        let mut lines = vec![];
        if has_stash(&dirs.common, &packed) {
            lines.push("Stashed changes".to_string());
        }
        if dirs.dir == dirs.common && has_worktrees(&dirs.common) {
            lines.push("Has worktrees: delete them first".into());
        }
        lines.extend(local_changes(changed, hidden));
        if !lines.is_empty() {
            return GitCheck { state: "unsafe", lines, ignored: vec![] };
        }
    }
    // Branches by their name, other refs (`refs/notes/commits`) whole.
    let mut refs: Vec<(String, String)> = refs.into_iter().map(|r| (r.clone(), r.strip_prefix("refs/heads/").unwrap_or(&r).to_string())).collect();
    // A detached HEAD's commits are on no branch.
    let Ok(Some(head)) = read_small(&dirs.dir.join("HEAD")) else { return unknown("can't read its HEAD") };
    if !head.starts_with("ref:") {
        refs.push(("HEAD".into(), "detached HEAD".into()));
    }
    let Some(tags) = git(repo, &dirs, &["for-each-ref", "--format=%(objectname) %(refname)", "refs/tags"]).await else { return unknown("git failed") };
    // Pushed means what the remotes that stay say now (`ls-remote`), never the remote-tracking refs, which go stale.
    // Each remote's branch and tag tips, as (remote, ref, sha).
    let mut named = vec![];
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
                named.push((name.clone(), r.to_string(), sha.to_string()));
            } else if r.starts_with("refs/tags/") && !r.ends_with("^{}") {
                // A tag's commits are on GitHub too; `rev-list --not` peels an annotated tag.
                named.push((name.clone(), r.to_string(), sha.to_string()));
                pushed_tags.push(format!("{sha} {r}"));
            }
        }
    }
    let mut tips: Vec<&str> = named.iter().map(|n| n.2.as_str()).collect();
    tips.sort();
    tips.dedup();
    if tips.len() > MAX_TIPS {
        return unknown("too many branches on the remote");
    }
    // A tip this clone doesn't have holds nothing of it that this clone could name; whether it holds a commit, only
    // GitHub can say.
    let mut known = vec![];
    for t in tips {
        if has_commit(repo, &dirs, t).await {
            known.push(t.to_string());
        }
    }
    // Each remote's branches and tags whose tip this clone doesn't have, as (remote, full ref).
    let fetched_not: Vec<(&str, &str)> = named.iter().filter(|n| !known.contains(&n.2)).map(|n| (n.0.as_str(), n.1.as_str())).collect();
    let mut not = vec!["--not".to_string()];
    not.extend(known);
    // The refs with commits the remotes' tips this clone has don't hold: (name, how many, tip).
    let mut open = vec![];
    for (r, name) in refs.into_iter().filter(|_| unreachable.is_none()) {
        // The ref goes last, after `--end-of-options` (which no `--not` may follow): the tips to leave out come first.
        let args: Vec<&str> = ["rev-list", "--count"].into_iter().chain(not.iter().map(String::as_str)).chain(["--not", "--end-of-options", &r]).collect();
        let Some(n) = git(repo, &dirs, &args).await else { return unknown("git failed") };
        match n.trim().parse::<usize>() {
            Ok(0) => {}
            Ok(n) => {
                let Some(tip) = git(repo, &dirs, &["rev-parse", "--verify", "--end-of-options", &format!("{r}^{{commit}}")]).await else { return unknown("git failed") };
                open.push((name, n, tip.trim().to_string()));
            }
            Err(_) => return unknown("git failed"),
        }
    }
    let mut lines = vec![];
    // Lines that say something is surely lost, against those that say Check can't tell.
    let mut sure = false;
    if !open.is_empty() {
        let placed = on_github(repo, &dirs, &remotes, &fetched_not, &open).await;
        // What GitHub holds of a ref isn't lost with it: only commits under no proven tip count.
        not.extend(placed.proven.iter().cloned());
        // A ref surely not pushed counts only the commits under no tip in doubt: those are said on their own line.
        let mut sure_not = not.clone();
        sure_not.extend(placed.doubt.iter().filter(|d| !placed.proven.contains(d)).cloned());
        let mut doubt = false;
        for (name, n, tip) in &open {
            if placed.proven.contains(tip) {
                continue;
            }
            let doubted = placed.doubt.contains(tip);
            let n = &if placed.proven.is_empty() && (doubted || placed.doubt.is_empty()) {
                *n
            } else {
                let args: Vec<&str> = ["rev-list", "--count", tip.as_str()].into_iter().chain(if doubted { &not } else { &sure_not }.iter().map(String::as_str)).collect();
                match git(repo, &dirs, &args).await.and_then(|c| c.trim().parse::<usize>().ok()) {
                    Some(0) => continue,
                    Some(c) => c,
                    None => return unknown("git failed"),
                }
            };
            let s = if *n == 1 { "" } else { "s" };
            if doubted {
                doubt = true;
                lines.push(format!("Can't confirm {n} commit{s} {} pushed ({name})", if *n == 1 { "is" } else { "are" }));
            } else {
                sure = true;
                lines.push(format!("{n} commit{s} not pushed ({name})"));
            }
        }
        if doubt {
            lines.extend(placed.why);
        }
    }
    let unpushed: Vec<&str> = tags.lines().filter(|_| unreachable.is_none()).filter(|t| !pushed_tags.iter().any(|p| p == t)).filter_map(|t| t.split_once(" refs/tags/").map(|x| x.1)).collect();
    if !unpushed.is_empty() {
        let n = unpushed.len();
        sure = true;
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
        sure = true;
        lines.push("Stashed changes".into());
    }
    if dirs.dir == dirs.common && has_worktrees(&dirs.common) {
        sure = true;
        lines.push("Has worktrees: delete them first".into());
    }
    // Ignored files that aren't build output (the sweep's table) are work too; `--directory` shows a folder whole.
    let Some(ignored) = git(repo, &dirs, &["ls-files", "-z", "-o", "-i", "--exclude-standard", "--directory"]).await else { return unknown("git failed") };
    let listed: Vec<&str> = ignored.split('\0').filter(|f| !f.is_empty()).collect();
    // A folder that holds nothing but ignored files is listed with what's in it, each judged on its own.
    let ignored: Vec<&str> = listed
        .iter()
        .copied()
        .filter(|f| !(f.ends_with('/') && listed.iter().any(|o| o.len() > f.len() && o.starts_with(f))))
        .filter(|f| {
            let path = repo.join(f.trim_end_matches('/'));
            // Judged like the sweep does: a file named like a build folder is somebody's file.
            let dir = !path.symlink_metadata().is_ok_and(|m| m.is_file());
            !f.ends_with(".DS_Store") && !crate::sweep::is_build(&path, dir)
        })
        .collect();
    // Only these keep it: Clean may offer to delete it anyway, naming each one.
    let anyway = lines.is_empty() && changed == 0 && hidden == 0 && unreachable.is_none() && !ignored.is_empty() && ignored.len() <= MAX_ANYWAY;
    if !ignored.is_empty() {
        sure = true;
        lines.push(format!("Ignored files that aren't build output ({})", ignored.iter().take(5).copied().collect::<Vec<_>>().join(", ")));
    }
    let local = local_changes(changed, hidden);
    sure |= !local.is_empty();
    lines.extend(local);
    if !lines.is_empty() {
        let ignored = if anyway { ignored.iter().map(|f| f.to_string()).collect() } else { vec![] };
        return GitCheck { state: if sure { "unsafe" } else { "unknown" }, lines, ignored };
    }
    if let Some(name) = unreachable {
        return unknown(&format!("remote {name} can't be reached"));
    }
    GitCheck { state: "safe", lines: vec!["Clean, all pushed: safe to delete".into()], ignored: vec![] }
}

/// What keeps a clone with `changed` files in `git status` and `hidden` ones git was told not to look at
/// (skip-worktree, assume-unchanged): their changes, if any, are only in the work tree.
fn local_changes(changed: usize, hidden: usize) -> Vec<String> {
    let s = |n: usize| if n == 1 { "" } else { "s" };
    let mut lines = vec![];
    if changed > 0 {
        lines.push(format!("Uncommitted changes ({changed} file{})", s(changed)));
    }
    if hidden > 0 {
        lines.push(format!("Files git status doesn't look at ({hidden} file{} marked skip-worktree or assume-unchanged)", s(hidden)));
    }
    lines
}

/// Whether the clone has `sha` as a commit (a tag object peeled).
async fn has_commit(repo: &Path, dirs: &GitDirs, sha: &str) -> bool {
    git(repo, dirs, &["cat-file", "-e", &format!("{sha}^{{commit}}")]).await.is_some()
}

/// What GitHub said about the tips of refs whose commits the clone alone can't show are pushed.
#[derive(Default)]
struct Placed {
    /// The tips GitHub holds on a branch or a tag, or as (or under) a pull request's last commit, its state whatever
    /// it is.
    proven: Vec<String>,
    /// The tips it didn't prove that may be pushed anyway: GitHub couldn't be asked about them or couldn't finish
    /// comparing them, or a remote that isn't GitHub has refs the clone hasn't fetched. Any other unproven tip surely
    /// isn't pushed: every GitHub repo answered it doesn't have it, or that none of its refs holds it.
    doubt: Vec<String>,
    /// Why, one line each.
    why: Vec<String>,
}

/// Asks GitHub about `open` (name, commits, tip), a few `gh api graphql` calls per GitHub repo of the remotes that
/// stay: the pull requests holding each tip (search finds them in any state) and, for a tip GitHub has, whether a
/// branch or tag whose tip this clone hasn't fetched (`fetched_not`, as (remote, full ref)) holds it, the default
/// branch first.
async fn on_github(repo: &Path, dirs: &GitDirs, remotes: &[(String, Remote)], fetched_not: &[(&str, &str)], open: &[(String, usize, String)]) -> Placed {
    let mut placed = Placed::default();
    let staying = |n: &str| remotes.iter().any(|r| r.0 == n && r.1 == Remote::Elsewhere);
    let mut slugs: Vec<(String, String)> = dirs.remote_urls().filter(|(n, _)| staying(n)).filter_map(|(n, u)| Some((github_slug(&u)?, n))).collect();
    slugs.sort();
    slugs.dedup();
    let mut tips: Vec<String> = open.iter().map(|o| o.2.clone()).collect();
    tips.sort();
    tips.dedup();
    // A remote elsewhere that isn't on GitHub, with branches or tags this clone hasn't fetched: they may hold any commit.
    let mut others: Vec<&str> = fetched_not.iter().map(|f| f.0).filter(|n| !slugs.iter().any(|s| s.1 == *n)).collect();
    others.dedup();
    for n in others {
        placed.why.push(format!("Remote {n} isn't GitHub and has branches or tags this clone hasn't fetched"));
        placed.doubt = tips.clone();
    }
    if slugs.is_empty() {
        return placed;
    }
    if tips.len() > MAX_ASK {
        placed.why.push("Too many commits to ask GitHub about".into());
        placed.doubt = tips;
        return placed;
    }
    let mut asked: Vec<&str> = vec![];
    for (slug, remote) in &slugs {
        let todo: Vec<String> = tips.iter().filter(|t| !placed.proven.contains(t)).cloned().collect();
        if todo.is_empty() || asked.contains(&slug.as_str()) {
            continue;
        }
        if asked.len() == MAX_GITHUB_REPOS {
            placed.why.push("Too many GitHub remotes to ask about".into());
            placed.doubt.extend(todo);
            break;
        }
        asked.push(slug);
        let prs = match github(slug, &prs_query(slug, &todo)).await {
            Ok(d) => d,
            Err(why) => {
                placed.why.push(why.into());
                placed.doubt.extend(todo);
                continue;
            }
        };
        let (on, heads) = read_prs(&prs, &todo);
        let default = prs["repository"]["defaultBranchRef"]["name"].as_str().unwrap_or_default().to_string();
        for (tip, hs) in todo.iter().zip(heads) {
            // A pull request's last commit holds the commits under it; one the clone has can show that.
            let mut held = false;
            for h in hs {
                if h == *tip || (has_commit(repo, dirs, &h).await && git(repo, dirs, &["merge-base", "--is-ancestor", tip, &h]).await.is_some()) {
                    held = true;
                    break;
                }
            }
            if held {
                placed.proven.push(tip.clone());
            }
        }
        prove_under(repo, dirs, &todo, &mut placed.proven).await;
        // A tip GitHub doesn't have at all is on none of its refs. The others are compared with each ref, the tips no
        // other one holds first: a proven tip proves what's under it, and the tips under one no ref holds go next.
        let mut held: Vec<String> = todo.iter().zip(&on).filter(|(t, on)| **on && !placed.proven.contains(t)).map(|x| x.0.clone()).collect();
        // GitHub's default branch first, alone: it holds most of what was merged.
        let mut refs: Vec<&str> = fetched_not.iter().filter(|f| f.0 == remote).map(|f| f.1).collect();
        refs.sort();
        refs.dedup();
        let default = format!("refs/heads/{default}");
        let first = refs.iter().position(|r| *r == default).map(|n| refs.remove(n));
        let mut calls = 0;
        let mut stopped = false;
        while !held.is_empty() && !stopped {
            let mut left = vec![];
            for t in &held {
                let mut under = false;
                for u in &held {
                    if t != u && git(repo, dirs, &["merge-base", "--is-ancestor", t, u]).await.is_some() {
                        under = true;
                        break;
                    }
                }
                if !under {
                    left.push(t.clone());
                }
            }
            let compared = left.clone();
            let mut queue: std::collections::VecDeque<&str> = first.into_iter().chain(refs.iter().copied()).collect();
            while !queue.is_empty() && !left.is_empty() {
                if calls == MAX_COMPARE_CALLS {
                    placed.why.push(format!("Too many GitHub branches and tags to compare: fetch {remote}, then check again"));
                    stopped = true;
                    break;
                }
                let take = if calls == 0 && first.is_some() { 1 } else { (MAX_COMPARE / left.len()).max(1) };
                let batch: Vec<&str> = queue.drain(..take.min(queue.len())).collect();
                let pairs: Vec<(String, String)> = left.iter().flat_map(|t| batch.iter().map(move |r| (t.clone(), r.to_string()))).collect();
                calls += 1;
                match github(slug, &compare_query(slug, &pairs)).await {
                    Ok(d) => {
                        for (t, held) in pairs.iter().map(|p| &p.0).zip(read_compare(&d, pairs.len())) {
                            if held && !placed.proven.contains(t) {
                                placed.proven.push(t.clone());
                            }
                        }
                    }
                    Err(why) => {
                        placed.why.push(why.into());
                        stopped = true;
                        break;
                    }
                }
                left.retain(|t| !placed.proven.contains(t));
            }
            prove_under(repo, dirs, &todo, &mut placed.proven).await;
            // Compared with every ref: what's still unproven is on none of them.
            if !stopped {
                held.retain(|t| !placed.proven.contains(t) && !compared.contains(t));
            }
        }
        // What couldn't be compared to the end may be on a ref not compared yet.
        placed.doubt.extend(held.into_iter().filter(|t| !placed.proven.contains(t)));
    }
    placed.why.dedup();
    placed
}

/// Adds to `proven` each of `tips` under one already in it: what a branch or a pull request holds, it holds whole.
async fn prove_under(repo: &Path, dirs: &GitDirs, tips: &[String], proven: &mut Vec<String>) {
    for t in tips {
        if proven.contains(t) {
            continue;
        }
        for p in proven.clone() {
            if git(repo, dirs, &["merge-base", "--is-ancestor", t, &p]).await.is_some() {
                proven.push(t.clone());
                break;
            }
        }
    }
}

/// A GitHub repo `owner/repo` as a GraphQL `repository(…)` field.
fn repository(slug: &str) -> String {
    let (owner, name) = slug.split_once('/').unwrap_or((slug, ""));
    format!("repository(owner: {}, name: {})", gql(owner), gql(name))
}

/// A string as a GraphQL literal: JSON's escapes are GraphQL's.
fn gql(s: &str) -> String {
    serde_json::Value::from(s).to_string()
}

/// The pull requests that hold each tip (`p<n>`, their last commits), and whether GitHub has it at all (`o<n>`).
fn prs_query(slug: &str, tips: &[String]) -> String {
    let mut q = String::from("query {");
    for (n, t) in tips.iter().enumerate() {
        q += &format!(" p{n}: search(query: {}, type: ISSUE, first: 50) {{ nodes {{ ... on PullRequest {{ headRefOid }} }} }}", gql(&format!("repo:{slug} is:pr {t}")));
    }
    q += &format!(" {} {{ defaultBranchRef {{ name }}", repository(slug));
    for (n, t) in tips.iter().enumerate() {
        q += &format!(" o{n}: object(oid: {}) {{ oid }}", gql(t));
    }
    q + " } }"
}

/// Whether GitHub has each of `tips`, and the last commits of the pull requests search found for each.
fn read_prs(d: &serde_json::Value, tips: &[String]) -> (Vec<bool>, Vec<Vec<String>>) {
    let on = (0..tips.len()).map(|n| d["repository"][format!("o{n}")]["oid"].is_string()).collect();
    let heads = (0..tips.len()).map(|n| d[format!("p{n}")]["nodes"].as_array().into_iter().flatten().filter_map(|p| p["headRefOid"].as_str().filter(|h| is_sha(h)).map(str::to_string)).collect()).collect();
    (on, heads)
}

/// Whether each ref holds each tip, as (tip, full ref name): `c<n>`, the ref compared to the tip.
fn compare_query(slug: &str, pairs: &[(String, String)]) -> String {
    let mut q = format!("query {{ {} {{", repository(slug));
    for (n, (t, b)) in pairs.iter().enumerate() {
        q += &format!(" c{n}: ref(qualifiedName: {}) {{ compare(headRef: {}) {{ aheadBy }} }}", gql(b), gql(t));
    }
    q + " } }"
}

/// For each pair, whether the ref holds the tip: the tip has no commit the ref hasn't. A ref gone meanwhile holds
/// nothing.
fn read_compare(d: &serde_json::Value, n: usize) -> Vec<bool> {
    (0..n).map(|i| d["repository"][format!("c{i}")]["compare"]["aheadBy"].as_u64() == Some(0)).collect()
}

fn is_sha(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
pub(crate) static TEST_GH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
#[cfg(test)]
/// Fake GitHub repos by `owner/repo`: a bare repo whose `refs/heads/*` are its branches and `refs/pull/<n>/head` its
/// pull requests' last commits; None runs a `gh` that isn't there. A slug not here runs [`TEST_GH`].
pub(crate) static FAKE_GITHUB: std::sync::Mutex<Vec<(String, Option<PathBuf>)>> = std::sync::Mutex::new(vec![]);

const NO_GH: &str = "Couldn't ask GitHub: install gh, then run gh auth login";

/// One GraphQL `query` to GitHub through `gh`, its `data`; else what to tell the user. Tests answer `slug` from
/// [`FAKE_GITHUB`].
#[cfg_attr(not(test), allow(unused_variables))]
async fn github(slug: &str, query: &str) -> Result<serde_json::Value, &'static str> {
    #[cfg(test)]
    let fake = FAKE_GITHUB.lock().unwrap().iter().find(|f| f.0 == slug).map(|f| f.1.clone());
    #[cfg(test)]
    if let Some(Some(bare)) = &fake {
        return Ok(tests::fake_answer(bare, query));
    }
    #[cfg(test)]
    let program = if fake.is_some() { "/nonexistent/gh".into() } else { TEST_GH.get().cloned().unwrap_or_else(|| "gh".into()) };
    // Where Loft finds it anywhere else, a service's short PATH aside.
    #[cfg(not(test))]
    let Some(program) = crate::sys::find_tool("gh") else { return Err(NO_GH) };
    let mut cmd = crate::sys::async_command(program);
    cmd.args(["api", "graphql", "-f", &format!("query={query}")])
        .env("GH_PROMPT_DISABLED", "1")
        .env_remove("GH_HOST")
        .env_remove("GH_REPO")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let o = match tokio::time::timeout(TIMEOUT, cmd.output()).await {
        Ok(Ok(o)) => o,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => return Err(NO_GH),
        _ => return Err("Couldn't ask GitHub: check the network, then check again"),
    };
    // gh exits 4 when it isn't logged in.
    if o.status.code() == Some(4) {
        return Err("Couldn't ask GitHub: run gh auth login");
    }
    let body: Option<serde_json::Value> = serde_json::from_slice(&o.stdout).ok();
    match body {
        Some(b) if o.status.success() && b["errors"].is_null() && b["data"].is_object() => Ok(b["data"].clone()),
        _ => Err("Couldn't ask GitHub: check the network, then check again"),
    }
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
            Ok(c) if crate::sys::within(&c, within) => real.push(c),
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
        Ok(p) if crate::sys::within(&p, goes) => Remote::Inside,
        Ok(_) => Remote::Elsewhere,
        Err(_) => Remote::Missing,
    }
}

/// Each `remote.<name>.url` a git config file sets, as (name, url), in either section form (`[remote "a"]` or the
/// old `[remote.a]`). Read after [`keys`] found only plain keys.
pub(crate) fn remote_urls(text: &str) -> Vec<(String, String)> {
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
pub(crate) fn read_small(f: &Path) -> std::io::Result<Option<String>> {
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

/// Whether a linked worktree still lives off this clone: its commits and staged changes are kept in this `.git`. A
/// worktree whose folder is gone is stale (git prunes it); one that can't be read counts.
fn has_worktrees(common: &Path) -> bool {
    crate::sweep::worktrees(common).is_none_or(|w| w.iter().any(|(tree, _)| tree.exists()))
}

/// The refs the repo's refs files name (loose under `refs/`, and `packed-refs`), sorted, except tags, remote-tracking
/// refs and the stash, which are checked their own way: branches, and refs like `refs/notes/commits` whose commits
/// are work too. Symlinks are left out. An error past [`MAX_BRANCHES`] branches or [`MAX_REFS`] refs, for a name git
/// could read as more than a ref (`a..b`, `x~1`) or as an option, and for a ref file it can't read the name or kind of
/// (a name that isn't UTF-8).
fn local_refs(common: &Path, packed: &str) -> Result<Vec<String>, &'static str> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> bool {
        std::fs::read_dir(dir).into_iter().flatten().all(|e| {
            let Ok(e) = e else { return false };
            let (Ok(t), Some(name)) = (e.file_type(), e.file_name().to_str().map(str::to_string)) else { return false };
            let full = format!("{prefix}{name}");
            if t.is_dir() {
                return walk(&e.path(), &format!("{full}/"), out);
            }
            if t.is_file() {
                out.push(full);
            }
            true
        })
    }
    let mut out = vec![];
    if !walk(&common.join("refs"), "refs/", &mut out) {
        return Err("a ref name git wouldn't write");
    }
    out.extend(packed.lines().filter(|l| !l.starts_with(['#', '^'])).filter_map(|l| l.split_once(' ')).map(|r| r.1.to_string()));
    out.retain(|r| !r.starts_with("refs/tags/") && !r.starts_with("refs/remotes/") && r != "refs/stash");
    out.sort();
    out.dedup();
    if out.iter().filter(|r| r.starts_with("refs/heads/")).count() > MAX_BRANCHES {
        return Err("too many branches");
    }
    if out.len() > MAX_REFS {
        return Err("too many refs");
    }
    // Every ref is under `refs/`: a packed-refs line naming anything else (`<sha> --output=<file>`) would reach git as
    // an option.
    let plain = |r: &str| r.starts_with("refs/") && !r.contains(|c: char| c.is_control() || " ~^:?*[\\".contains(c)) && !r.contains("..") && !r.contains("@{") && !r.split('/').any(|p| p.is_empty() || p.starts_with('.'));
    if !out.iter().all(|r| plain(r)) {
        return Err("a ref name git wouldn't write");
    }
    Ok(out)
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

// The user's global git config, as a test sets it for the git this thread runs.
#[cfg(test)]
thread_local!(static FAKE_GLOBAL: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) });

/// Runs read-only git on exactly the repo's folders, with hooks and fsmonitor off, no lazy fetch and no optional
/// locks, killed after [`TIMEOUT`]; its output if it succeeded within [`MAX_OUTPUT`].
async fn git(repo: &Path, dirs: &GitDirs, args: &[&str]) -> Option<String> {
    use tokio::io::AsyncReadExt;
    let mut cmd = crate::sys::async_command("git");
    #[cfg(test)]
    if let Some(g) = FAKE_GLOBAL.with(|g| g.borrow().clone()) {
        cmd.env("GIT_CONFIG_GLOBAL", g);
    }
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
        assert_eq!(c, GitCheck { state: "safe", lines: vec!["Clean, all pushed: safe to delete".into()], ignored: vec![] });
        // Its project names the clone's repo (`origin`), so it is the agent's main clone.
        let c = run(&storage, "a", "loft", &["origin".into()]).await;
        assert_eq!(c.lines, ["Clean, all pushed: safe to delete", "the agent clones it again on its next ticket"]);
    }

    /// A clone or scratch entry another repo borrows objects from (`git clone --shared`) isn't safe, wherever in agent
    /// storage the borrower is and however deep.
    #[tokio::test]
    async fn a_repo_another_repo_borrows_objects_from_is_not_safe() {
        let (storage, loft) = setup();
        let base = storage.parent().unwrap();
        let seed = storage.join("a/scratch/9/seed");
        sh(&storage.join("a"), &["clone", "-q", base.join("origin.git").to_str().unwrap(), seed.to_str().unwrap()]);
        // Borrowers deeper than the top of a workspace or a scratch entry.
        fs::create_dir_all(storage.join("b/projects")).unwrap();
        sh(&storage.join("b/projects"), &["clone", "-q", "--shared", loft.to_str().unwrap(), "demo"]);
        fs::create_dir_all(storage.join("b/scratch/341/a")).unwrap();
        sh(&storage.join("b/scratch/341/a"), &["clone", "-q", "--shared", seed.to_str().unwrap(), "b"]);
        let lends = GitCheck { state: "unsafe", lines: vec![LENDS.into()], ignored: vec![] };
        assert_eq!(run(&storage, "a", "loft", &[]).await, lends);
        assert_eq!(for_sweep(&storage, "a", "loft", &[]).await, lends);
        assert_eq!(scratch(&storage, "a", "9").await, lends);
    }

    /// A linked worktree's `.git` file, where its alternates can't be, lends nothing: it doesn't keep every repo.
    #[tokio::test]
    async fn a_worktree_at_the_top_of_a_workspace_lends_nothing() {
        let (storage, loft) = setup();
        sh(&loft, &["worktree", "add", "-q", "--detach", "../../c/wt"]);
        let seed = storage.join("a/scratch/9/seed");
        sh(&storage.join("a"), &["clone", "-q", storage.parent().unwrap().join("origin.git").to_str().unwrap(), seed.to_str().unwrap()]);
        assert_eq!(scratch(&storage, "a", "9").await.state, "safe");
    }

    #[tokio::test]
    async fn an_alternates_file_that_cant_be_read_lends_from_all_of_storage() {
        let (storage, _) = setup();
        let odd = storage.join("b/odd");
        fs::create_dir_all(&odd).unwrap();
        sh(&odd, &["init", "-q"]);
        // A folder where the file should be: it can't be read.
        fs::create_dir_all(odd.join(".git/objects/info/alternates")).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, [LENDS]);
    }

    /// Outside a sparse checkout's cone, files are skip-worktree and not on disk: they hold nothing the commit doesn't.
    #[tokio::test]
    async fn skip_worktree_files_not_on_disk_dont_keep_a_clone() {
        let (storage, loft) = setup();
        commit(&loft, "b.txt");
        sh(&loft, &["push", "-q"]);
        sh(&loft, &["update-index", "--skip-worktree", "b.txt"]);
        fs::remove_file(loft.join("b.txt")).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
    }

    /// A skip-worktree file whose name isn't UTF-8 (Linux allows it) can't be looked up on disk: it counts as there.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_skip_worktree_file_whose_name_isnt_utf8_keeps_the_clone() {
        use std::os::unix::ffi::OsStrExt;
        let (storage, loft) = setup();
        let name = std::ffi::OsStr::from_bytes(b"caf\xe9.txt");
        fs::write(loft.join(name), "a").unwrap();
        sh(&loft, &["add", "-A"]);
        sh(&loft, &["commit", "-q", "-m", "latin-1"]);
        sh(&loft, &["push", "-q"]);
        let out = crate::sys::command("git").arg("-C").arg(&loft).args(["update-index", "--skip-worktree", "--"]).arg(name).env("GIT_CONFIG_GLOBAL", "/dev/null").output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        fs::write(loft.join(name), "work").unwrap();
        let want = GitCheck { state: "unsafe", lines: vec!["Files git status doesn't look at (1 file marked skip-worktree or assume-unchanged)".into()], ignored: vec![] };
        assert_eq!(run(&storage, "a", "loft", &[]).await, want);
    }

    /// Refs that aren't branches (Gerrit's `refs/changes/*`) don't count toward the branches' cap, only toward their own.
    #[tokio::test]
    async fn many_pushed_custom_refs_dont_make_too_many_branches() {
        let (storage, loft) = setup();
        let head = fs::read_to_string(loft.join(".git/refs/heads/main")).unwrap();
        let changes = loft.join(".git/refs/changes");
        fs::create_dir_all(&changes).unwrap();
        for i in 0..=MAX_BRANCHES {
            fs::write(changes.join(i.to_string()), &head).unwrap();
        }
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
        for i in MAX_BRANCHES..=MAX_REFS {
            fs::write(changes.join(i.to_string()), &head).unwrap();
        }
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("too many refs"));
    }

    /// A loose ref whose file name isn't UTF-8 (Linux allows it) can't be named to git: the check can't tell.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_ref_whose_name_isnt_utf8_makes_the_check_unknown() {
        use std::os::unix::ffi::OsStrExt;
        let (storage, loft) = setup();
        commit(&loft, "b.txt");
        let head = fs::read_to_string(loft.join(".git/refs/heads/main")).unwrap();
        sh(&loft, &["reset", "-q", "--hard", "HEAD~1"]);
        fs::write(loft.join(".git/refs/heads").join(std::ffi::OsStr::from_bytes(b"caf\xe9")), head).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("a ref name git wouldn't write"));
    }

    /// A packed-refs line naming an option instead of a ref never reaches git: the file it names is left alone.
    #[tokio::test]
    async fn a_packed_ref_that_reads_as_an_option_is_refused() {
        let (storage, loft) = setup();
        commit(&loft, "b.txt");
        let victim = storage.join("victim");
        fs::write(&victim, "keep me").unwrap();
        let sha = sha(&loft, "HEAD");
        for name in [format!("--output={}", victim.display()), "-x".to_string(), "heads/main".to_string()] {
            fs::write(loft.join(".git/packed-refs"), format!("# pack-refs with: peeled fully-peeled sorted \n{sha} {name}\n")).unwrap();
            let c = run(&storage, "a", "loft", &[]).await;
            assert_eq!(fs::read_to_string(&victim).unwrap(), "keep me", "{name}");
            assert_eq!(c, unknown("a ref name git wouldn't write"), "{name}");
        }
    }

    #[tokio::test]
    async fn the_sweep_s_check_stops_at_a_local_reason_to_keep_the_clone() {
        let (storage, loft) = setup();
        assert_eq!(for_sweep(&storage, "a", "loft", &[]).await, run(&storage, "a", "loft", &[]).await, "a safe clone gets the whole check");
        commit(&loft, "b.txt");
        fs::write(loft.join("a.txt"), "x").unwrap();
        sh(&loft, &["stash", "-q"]);
        sh(&loft, &["worktree", "add", "-q", "--detach", "../wt"]);
        fs::write(loft.join("c.txt"), "c").unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines[0], "1 commit not pushed (main)");
        let local = vec!["Stashed changes".into(), "Has worktrees: delete them first".into(), "Uncommitted changes (1 file)".into()];
        // Not asked about main: its remote is never reached.
        assert_eq!(for_sweep(&storage, "a", "loft", &[]).await, GitCheck { state: "unsafe", lines: local, ignored: vec![] });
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
        assert_eq!(c, GitCheck { state: "unsafe", lines: vec!["3 commits not pushed (feat/x)".into(), "1 commit not pushed (main)".into(), "Uncommitted changes (2 files)".into()], ignored: vec![] });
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
        assert_eq!(run(&storage, "a", "wt", &[]).await, GitCheck { state: "unsafe", lines: vec!["1 commit not pushed (detached HEAD)".into()], ignored: vec![] });
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unsafe", lines: vec!["Has worktrees: delete them first".into()], ignored: vec![] });
        sh(&loft, &["worktree", "remove", "--force", "../wt"]);
        sh(&loft, &["switch", "-q", "--detach"]);
        commit(&loft, "d.txt");
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (detached HEAD)"]);
        sh(&loft, &["switch", "-q", "main"]);
        fs::write(loft.join("a.txt"), "x").unwrap();
        sh(&loft, &["stash", "-q"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unsafe", lines: vec!["Stashed changes".into()], ignored: vec![] });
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

    /// What GitHub answers `query` (built by [`prs_query`] or [`compare_query`]), from the fake GitHub repo `bare`:
    /// search finds the pull requests whose last commit is or descends from the tip.
    pub(super) fn fake_answer(bare: &Path, query: &str) -> serde_json::Value {
        let ok = |args: &[&str]| crate::sys::command("git").arg("--git-dir").arg(bare).args(args).output().unwrap().status.success();
        let out = |args: &[&str]| String::from_utf8(crate::sys::command("git").arg("--git-dir").arg(bare).args(args).output().unwrap().stdout).unwrap();
        // The JSON string after `marker` in `q`.
        let lit = |q: &str, marker: &str| -> Option<(String, usize)> {
            let at = q.find(marker)? + marker.len();
            let s = serde_json::Deserializer::from_str(&q[at..]).into_iter::<String>().next()?.ok()?;
            Some((s, at))
        };
        let heads = out(&["for-each-ref", "--format=%(objectname)", "refs/pull"]);
        let mut d = serde_json::json!({ "repository": { "defaultBranchRef": { "name": "main" } } });
        for n in 0.. {
            let Some((search, _)) = lit(query, &format!(" p{n}: search(query: ")) else { break };
            let tip = search.rsplit(' ').next().unwrap().to_string();
            let nodes: Vec<_> = heads.lines().filter(|h| *h == tip || ok(&["merge-base", "--is-ancestor", &tip, h])).map(|h| serde_json::json!({ "headRefOid": h })).collect();
            d[format!("p{n}")] = serde_json::json!({ "nodes": nodes });
            let (oid, _) = lit(query, &format!(" o{n}: object(oid: ")).unwrap();
            d["repository"][format!("o{n}")] = if ok(&["cat-file", "-e", &format!("{oid}^{{commit}}")]) { serde_json::json!({ "oid": oid }) } else { serde_json::Value::Null };
        }
        // Each ref's commit (a tag peeled), and each (tip, commit) answer once: tests compare hundreds of refs.
        let refs: std::collections::HashMap<String, String> = out(&["for-each-ref", "--format=%(refname) %(objectname) %(*objectname)"])
            .lines()
            .filter_map(|l| {
                let mut w = l.split(' ');
                let (r, o, peeled) = (w.next()?, w.next()?, w.next().unwrap_or(""));
                Some((r.to_string(), if peeled.is_empty() { o } else { peeled }.to_string()))
            })
            .collect();
        let mut held = std::collections::HashMap::new();
        for n in 0.. {
            let Some((r, at)) = lit(query, &format!(" c{n}: ref(qualifiedName: ")) else { break };
            let (tip, _) = lit(&query[at..], "compare(headRef: ").unwrap();
            d["repository"][format!("c{n}")] = match refs.get(&r) {
                Some(c) => {
                    let h = *held.entry((tip.clone(), c.clone())).or_insert_with(|| ok(&["merge-base", "--is-ancestor", &tip, c]));
                    serde_json::json!({ "compare": { "aheadBy": if h { 0 } else { 1 } } })
                }
                None => serde_json::Value::Null,
            };
        }
        d
    }

    // The fake gh is a shell script: Unix only.
    #[cfg(unix)]
    /// A `gh` that fails: logged out (exit 4) for repo `octo/loggedout`, offline for any other.
    fn failing_gh() {
        let dir = crate::testdir::for_this_process("fakegh");
        let gh = dir.join("gh");
        if !gh.exists() {
            fs::write(&gh, "#!/bin/sh\ncase \"$*\" in\n  *octo/loggedout*) echo 'To get started with GitHub CLI, please run:  gh auth login' >&2; exit 4;;\n  *) exit 1;;\nesac\n").unwrap();
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        }
        TEST_GH.get_or_init(|| gh.clone());
    }

    /// The tip of `rev` in `dir`.
    fn sha(dir: &Path, rev: &str) -> String {
        String::from_utf8(crate::sys::command("git").arg("-C").arg(dir).args(["rev-parse", rev]).output().unwrap().stdout).unwrap().trim().to_string()
    }

    // GitHub-named remotes are local folders named like the url (`/…/github.com/o/r.git`): Unix paths.
    #[cfg(unix)]
    /// A clone whose remote is the fake GitHub repo `<base>/github.com/octo/<repo>.git` (outside storage), main pushed.
    /// `on_github` says whether `gh` answers from that repo; otherwise it's the failing `gh`.
    fn github_clone(repo: &str, on_github: bool) -> (PathBuf, PathBuf, PathBuf) {
        failing_gh();
        let (storage, loft) = setup();
        let remote = storage.parent().unwrap().join(format!("github.com/octo/{repo}.git"));
        fs::create_dir_all(remote.parent().unwrap()).unwrap();
        sh(remote.parent().unwrap(), &["clone", "-q", "--bare", storage.parent().unwrap().join("origin.git").to_str().unwrap(), &format!("{repo}.git")]);
        sh(&loft, &["remote", "set-url", "origin", remote.to_str().unwrap()]);
        if on_github {
            FAKE_GITHUB.lock().unwrap().push((format!("octo/{repo}"), Some(remote.clone())));
        }
        (storage, loft, remote)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_branch_whose_pr_was_merged_and_deleted_counts_as_pushed_only_at_the_pr_s_head() {
        let (storage, loft, remote) = github_clone("merged1", true);
        sh(&loft, &["switch", "-q", "-c", "feat"]);
        commit(&loft, "f.txt");
        let tip = sha(&loft, "HEAD");
        // Pushed, then its branch deleted, as after a squash merge; the tracking ref stays and says nothing.
        sh(&loft, &["push", "-q", "origin", "feat"]);
        sh(&loft, &["push", "-q", "origin", "--delete", "feat"]);
        sh(&loft, &["update-ref", "refs/remotes/origin/feat", "HEAD"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (feat)"], "GitHub has it on no branch and in no pull request");
        // The pull request's last commit is this very tip.
        sh(&remote, &["update-ref", "refs/pull/7/head", &tip]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
        // Commits after it are on nothing.
        commit(&loft, "later.txt");
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unsafe", lines: vec!["2 commits not pushed (feat)".into()], ignored: vec![] });
        // A pull request whose last commit came after this tip holds it too, once the clone has that commit.
        sh(&loft, &["reset", "-q", "--hard", "HEAD~1"]);
        sh(&remote, &["update-ref", "-d", "refs/pull/7/head"]);
        commit(&loft, "pr.txt");
        sh(&loft, &["push", "-q", "origin", "HEAD:refs/pull/8/head"]);
        sh(&loft, &["reset", "-q", "--hard", "HEAD~1"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_detached_head_on_github_s_develop_the_clone_hasn_t_fetched_is_safe() {
        let (storage, loft, remote) = github_clone("develop1", true);
        sh(&loft, &["switch", "-q", "--detach"]);
        commit(&loft, "x.txt");
        sh(&loft, &["push", "-q", "origin", "HEAD:refs/heads/develop"]);
        // develop moves on, on GitHub only: this clone never fetches it.
        let other = storage.parent().unwrap().join("other-develop1");
        sh(storage.parent().unwrap(), &["clone", "-q", "-b", "develop", remote.to_str().unwrap(), other.to_str().unwrap()]);
        sh(&other, &["config", "user.name", "T"]);
        sh(&other, &["config", "user.email", "t@example.com"]);
        commit(&other, "y.txt");
        sh(&other, &["push", "-q", "origin", "develop"]);
        let before = fs::read_dir(loft.join(".git/refs/remotes/origin")).unwrap().count();
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "safe", lines: vec!["Clean, all pushed: safe to delete".into()], ignored: vec![] });
        // Nothing fetched, no ref written.
        assert!(crate::sys::command("git").arg("-C").arg(&loft).args(["cat-file", "-e", &sha(&other, "HEAD")]).output().unwrap().status.code() != Some(0));
        assert_eq!(fs::read_dir(loft.join(".git/refs/remotes/origin")).unwrap().count(), before);
        // A commit GitHub has nowhere stays not pushed, even with branches the clone hasn't fetched to compare.
        commit(&loft, "z.txt");
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["2 commits not pushed (detached HEAD)"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_clone_that_leaves_pr_assets_out_of_its_fetch_is_safe_while_github_s_pr_assets_moves_on() {
        let (storage, loft, remote) = github_clone("prassets1", true);
        // An agent publishes PR images on pr-assets through GitHub's contents API: commits only GitHub has.
        let api = storage.parent().unwrap().join("api-prassets1");
        sh(storage.parent().unwrap(), &["clone", "-q", remote.to_str().unwrap(), api.to_str().unwrap()]);
        sh(&api, &["config", "user.name", "T"]);
        sh(&api, &["config", "user.email", "t@example.com"]);
        sh(&api, &["switch", "-q", "--orphan", "pr-assets"]);
        commit(&api, "shot1.png");
        sh(&api, &["push", "-q", "origin", "pr-assets"]);
        // The clone leaves it out, as the prompt says, and fetches: no pr-assets ref, none of its commits.
        sh(&loft, &["config", "--add", "remote.origin.fetch", "^refs/heads/pr-assets"]);
        sh(&loft, &["fetch", "-q", "origin"]);
        let has = |rev: &str| crate::sys::command("git").arg("-C").arg(&loft).args(["cat-file", "-e", rev]).output().unwrap().status.success();
        assert!(!has(&sha(&api, "HEAD")), "pr-assets wasn't fetched");
        assert!(!loft.join(".git/refs/remotes/origin/pr-assets").exists());
        sh(&loft, &["switch", "-q", "-c", "feat"]);
        commit(&loft, "f.txt");
        sh(&loft, &["push", "-q", "origin", "feat"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "safe", lines: vec!["Clean, all pushed: safe to delete".into()], ignored: vec![] });
        // A local branch whose commits GitHub has only on pr-assets, which moved on since: GitHub's pr-assets holds them.
        sh(&loft, &["switch", "-q", "-c", "shots", "main"]);
        commit(&loft, "old.png");
        sh(&loft, &["push", "-q", "--force", "origin", "shots:pr-assets"]);
        sh(&api, &["fetch", "-q", "origin"]);
        sh(&api, &["reset", "-q", "--hard", "origin/pr-assets"]);
        commit(&api, "shot2.png");
        sh(&api, &["push", "-q", "origin", "pr-assets"]);
        assert!(!has(&sha(&api, "HEAD")));
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe", "the commit is on GitHub's pr-assets");
        // A commit on no GitHub ref is still not pushed, counted with what's under it as for any branch not fetched.
        commit(&loft, "new.png");
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["2 commits not pushed (shots)"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_clone_weeks_behind_with_several_open_refs_and_many_unfetched_branches_is_safe() {
        let (storage, loft, remote) = github_clone("behind1", true);
        // `dev` and `older` (under it) are on GitHub's develop; `side` on GitHub's `side`: both moved on since.
        sh(&loft, &["switch", "-q", "-c", "dev"]);
        commit(&loft, "x0.txt");
        sh(&loft, &["branch", "older"]);
        commit(&loft, "x1.txt");
        sh(&loft, &["push", "-q", "origin", "dev:develop"]);
        sh(&loft, &["switch", "-q", "-c", "side", "main"]);
        commit(&loft, "s.txt");
        sh(&loft, &["push", "-q", "origin", "side"]);
        sh(&loft, &["update-ref", "-d", "refs/remotes/origin/develop"]);
        sh(&loft, &["update-ref", "-d", "refs/remotes/origin/side"]);
        let other = storage.parent().unwrap().join("other-behind1");
        sh(storage.parent().unwrap(), &["clone", "-q", remote.to_str().unwrap(), other.to_str().unwrap()]);
        sh(&other, &["config", "user.name", "T"]);
        sh(&other, &["config", "user.email", "t@example.com"]);
        for b in ["develop", "side"] {
            sh(&other, &["switch", "-q", b]);
            commit(&other, &format!("{b}-later.txt"));
            sh(&other, &["push", "-q", "origin", b]);
        }
        // 120 more branches this clone never fetched, none holding its commits.
        commit(&other, "elsewhere.txt");
        let tip = sha(&other, "HEAD");
        sh(&other, &["push", "-q", "origin", "HEAD:refs/heads/aaa-unrelated"]);
        for i in 0..120 {
            sh(&remote, &["update-ref", &format!("refs/heads/b{i:03}"), &tip]);
        }
        // Detached on dev's tip: three open refs, two tips no other one holds, 122 branches to compare them with.
        sh(&loft, &["switch", "-q", "--detach", "dev"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "safe", lines: vec!["Clean, all pushed: safe to delete".into()], ignored: vec![] });
        // Only what GitHub doesn't hold counts: dev's commits are on develop, the new one is on nothing.
        commit(&loft, "w.txt");
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (detached HEAD)"]);
    }

    /// Another clone of the fake GitHub repo `remote`, to push what this clone never fetches.
    fn pusher(storage: &Path, remote: &Path, name: &str) -> PathBuf {
        let other = storage.parent().unwrap().join(name);
        sh(storage.parent().unwrap(), &["clone", "-q", remote.to_str().unwrap(), other.to_str().unwrap()]);
        sh(&other, &["config", "user.name", "T"]);
        sh(&other, &["config", "user.email", "t@example.com"]);
        other
    }

    /// `n` more branches in the bare repo `bare`, all at `tip`.
    fn many_branches(bare: &Path, n: usize, tip: &str) {
        use std::io::Write;
        let mut c = crate::sys::command("git").arg("--git-dir").arg(bare).args(["update-ref", "--stdin"]).stdin(std::process::Stdio::piped()).spawn().unwrap();
        let input: String = (0..n).map(|i| format!("create refs/heads/b{i:03} {tip}\n")).collect();
        c.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        assert!(c.wait().unwrap().success());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_commit_github_holds_only_under_a_tag_the_clone_hasn_t_fetched_is_safe() {
        let (storage, loft, remote) = github_clone("tag1", true);
        sh(&loft, &["switch", "-q", "--detach"]);
        commit(&loft, "x.txt");
        sh(&loft, &["push", "-q", "origin", "HEAD:refs/heads/tmp"]);
        // Someone tags a commit on top of it, and the branch goes: only the tag holds it.
        let other = pusher(&storage, &remote, "other-tag1");
        sh(&other, &["switch", "-q", "--detach", "origin/tmp"]);
        commit(&other, "y.txt");
        sh(&other, &["tag", "-a", "v9", "-m", "v9"]);
        sh(&other, &["push", "-q", "origin", "v9", ":refs/heads/tmp"]);
        sh(&loft, &["update-ref", "-d", "refs/remotes/origin/tmp"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "safe", lines: vec!["Clean, all pushed: safe to delete".into()], ignored: vec![] });
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tip_under_one_no_ref_holds_is_compared_on_its_own() {
        let (storage, loft, remote) = github_clone("under1", true);
        // `low` is on GitHub's develop, which moved on since; HEAD, on top of it, GitHub has on no ref.
        sh(&loft, &["switch", "-q", "-c", "low"]);
        commit(&loft, "t.txt");
        sh(&loft, &["push", "-q", "origin", "low:develop"]);
        sh(&loft, &["switch", "-q", "--detach"]);
        commit(&loft, "u.txt");
        sh(&loft, &["push", "-q", "origin", "HEAD:refs/heads/tmp"]);
        sh(&loft, &["push", "-q", "origin", "--delete", "tmp"]);
        let other = pusher(&storage, &remote, "other-under1");
        sh(&other, &["switch", "-q", "develop"]);
        commit(&other, "d.txt");
        sh(&other, &["push", "-q", "origin", "develop"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unsafe", lines: vec!["1 commit not pushed (detached HEAD)".into()], ignored: vec![] });
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tip_github_couldn_t_finish_comparing_is_can_t_confirm_and_one_it_lacks_stays_not_pushed() {
        let (storage, loft, remote) = github_clone("cap1", true);
        // Pushed, then its branch deleted: GitHub has it, on no ref.
        sh(&loft, &["switch", "-q", "-c", "gone"]);
        commit(&loft, "g.txt");
        sh(&loft, &["push", "-q", "origin", "gone"]);
        sh(&loft, &["push", "-q", "origin", "--delete", "gone"]);
        // More unfetched branches than four calls of 100 comparisons cover.
        let other = pusher(&storage, &remote, "other-cap1");
        commit(&other, "elsewhere.txt");
        sh(&other, &["push", "-q", "origin", "HEAD:refs/heads/aaa"]);
        many_branches(&remote, MAX_COMPARE * MAX_COMPARE_CALLS, &sha(&other, "HEAD"));
        let why = "Too many GitHub branches and tags to compare: fetch origin, then check again";
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unknown", lines: vec!["Can't confirm 1 commit is pushed (gone)".into(), why.into()], ignored: vec![] });
        // A commit GitHub doesn't have at all is surely not pushed, whatever else it couldn't finish.
        sh(&loft, &["switch", "-q", "-c", "newer", "main"]);
        commit(&loft, "n.txt");
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unsafe", lines: vec!["Can't confirm 1 commit is pushed (gone)".into(), "1 commit not pushed (newer)".into(), why.into()], ignored: vec![] });
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn past_too_many_tips_to_ask_github_about_each_is_can_t_confirm() {
        let (storage, loft, _) = github_clone("ask1", true);
        for i in 0..=MAX_ASK {
            sh(&loft, &["switch", "-q", "-c", &format!("b{i:02}"), "main"]);
            commit(&loft, &format!("b{i}.txt"));
        }
        let c = run(&storage, "a", "loft", &[]).await;
        assert_eq!(c.state, "unknown");
        let mut lines: Vec<String> = (0..=MAX_ASK).map(|i| format!("Can't confirm 1 commit is pushed (b{i:02})")).collect();
        lines.push("Too many commits to ask GitHub about".into());
        assert_eq!(c.lines, lines);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn past_a_few_github_repos_the_rest_aren_t_asked_and_their_tips_are_can_t_confirm() {
        let (storage, loft, _) = github_clone("many1", true);
        sh(&loft, &["switch", "-q", "--detach"]);
        commit(&loft, "x.txt");
        // More GitHub remotes than one check asks; only the last one asked, by name, has the commit.
        let base = storage.parent().unwrap().join("github.com/octo");
        let mut last = PathBuf::new();
        for i in 0..MAX_GITHUB_REPOS {
            let name = format!("many1-{i}");
            sh(&base, &["clone", "-q", "--bare", storage.parent().unwrap().join("origin.git").to_str().unwrap(), &format!("{name}.git")]);
            last = base.join(format!("{name}.git"));
            FAKE_GITHUB.lock().unwrap().push((format!("octo/{name}"), Some(last.clone())));
            sh(&loft, &["remote", "add", &format!("r{i}"), last.to_str().unwrap()]);
        }
        sh(&loft, &["push", "-q", last.to_str().unwrap(), "HEAD:refs/pull/1/head"]);
        let c = run(&storage, "a", "loft", &[]).await;
        assert_eq!(c, GitCheck { state: "unknown", lines: vec!["Can't confirm 1 commit is pushed (detached HEAD)".into(), "Too many GitHub remotes to ask about".into()], ignored: vec![] });
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_squash_merged_pr_s_last_commit_only_github_has_is_safe() {
        let (storage, loft, _) = github_clone("squash1", true);
        sh(&loft, &["switch", "-q", "--detach"]);
        commit(&loft, "s.txt");
        // A reviewer's clone at the pull request's head; the branch is gone and main got a squashed copy.
        sh(&loft, &["push", "-q", "origin", "HEAD:refs/pull/12/head"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn without_github_a_commit_only_it_could_place_is_can_t_confirm() {
        for (repo, why) in [("offline1", "Couldn't ask GitHub: check the network, then check again"), ("loggedout", "Couldn't ask GitHub: run gh auth login"), ("nogh1", "Couldn't ask GitHub: install gh, then run gh auth login")] {
            let (storage, loft, _) = github_clone(repo, false);
            if repo == "nogh1" {
                FAKE_GITHUB.lock().unwrap().push(("octo/nogh1".into(), None));
            }
            sh(&loft, &["switch", "-q", "--detach"]);
            commit(&loft, "x.txt");
            let c = run(&storage, "a", "loft", &[]).await;
            assert_eq!(c, GitCheck { state: "unknown", lines: vec!["Can't confirm 1 commit is pushed (detached HEAD)".into(), why.into()], ignored: vec![] }, "{repo}");
            // Work Check is sure of still says so.
            fs::write(loft.join("a.txt"), "changed").unwrap();
            assert_eq!(run(&storage, "a", "loft", &[]).await.state, "unsafe", "{repo}");
        }
    }

    #[tokio::test]
    async fn a_remote_that_isn_t_github_with_branches_not_fetched_is_can_t_confirm() {
        let (storage, loft) = setup();
        commit(&loft, "b.txt");
        // All the remote's tips are here: the commit surely isn't on it.
        assert_eq!(run(&storage, "a", "loft", &[]).await.lines, ["1 commit not pushed (main)"]);
        // A branch someone else pushed, this clone never fetched: it could hold anything.
        let other = storage.parent().unwrap().join("other");
        sh(storage.parent().unwrap(), &["clone", "-q", storage.parent().unwrap().join("origin.git").to_str().unwrap(), other.to_str().unwrap()]);
        sh(&other, &["config", "user.name", "T"]);
        sh(&other, &["config", "user.email", "t@example.com"]);
        commit(&other, "o.txt");
        sh(&other, &["push", "-q", "origin", "HEAD:refs/heads/theirs"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, GitCheck { state: "unknown", lines: vec!["Can't confirm 1 commit is pushed (main)".into(), "Remote origin isn't GitHub and has branches or tags this clone hasn't fetched".into()], ignored: vec![] });
    }

    #[tokio::test]
    async fn only_ignored_files_offer_delete_anyway_naming_them_and_build_output_doesn_t_count() {
        let (storage, loft) = setup();
        fs::write(loft.join(".gitignore"), ".env\n.loft/\ndist\n*.tsbuildinfo\n").unwrap();
        sh(&loft, &["add", ".gitignore"]);
        sh(&loft, &["commit", "-q", "-m", "ignore"]);
        sh(&loft, &["push", "-q", "origin", "main"]);
        // `dist/` beside a `package.json`, and `*.tsbuildinfo`, are build output.
        fs::create_dir_all(loft.join("web/dist")).unwrap();
        fs::write(loft.join("web/dist/app.js"), "a").unwrap();
        fs::write(loft.join("web/tsconfig.tsbuildinfo"), "{}").unwrap();
        fs::write(loft.join("web/package.json"), "{}").unwrap();
        fs::create_dir_all(loft.join("site")).unwrap();
        fs::write(loft.join("site/package.json"), "{}").unwrap();
        sh(&loft, &["add", "web/package.json", "site/package.json"]);
        sh(&loft, &["commit", "-q", "-m", "web"]);
        sh(&loft, &["push", "-q", "origin", "main"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
        // `dist/` with no `package.json` beside it is someone's files.
        fs::create_dir_all(loft.join("docs/dist")).unwrap();
        fs::write(loft.join("docs/dist/a.pdf"), "a").unwrap();
        fs::write(loft.join(".env"), "SECRET=1").unwrap();
        fs::create_dir_all(loft.join(".loft")).unwrap();
        fs::write(loft.join(".loft/loft.db"), "a").unwrap();
        // A file named `dist`, even beside a `package.json`, is someone's file.
        fs::write(loft.join("site/dist"), "notes").unwrap();
        let c = run(&storage, "a", "loft", &[]).await;
        assert_eq!(c.state, "unsafe");
        assert_eq!(c.lines, ["Ignored files that aren't build output (.env, .loft/, docs/dist/, site/dist)"]);
        assert_eq!(c.ignored, [".env", ".loft/", "docs/dist/", "site/dist"]);
        // Anything else keeping it takes Delete anyway away.
        commit(&loft, "b.txt");
        assert!(run(&storage, "a", "loft", &[]).await.ignored.is_empty(), "a commit not pushed");
        sh(&loft, &["push", "-q", "origin", "main"]);
        fs::write(loft.join("a.txt"), "changed").unwrap();
        assert!(run(&storage, "a", "loft", &[]).await.ignored.is_empty(), "uncommitted changes");
        sh(&loft, &["stash", "-q"]);
        assert!(run(&storage, "a", "loft", &[]).await.ignored.is_empty(), "a stash");
    }

    #[test]
    fn github_s_answers_are_read_as_it_writes_them() {
        let (x, y) = ("a".repeat(40), "b".repeat(40));
        let q = prs_query("octo/loft", &[x.clone(), y.clone()]);
        assert!(q.contains(&format!("p0: search(query: \"repo:octo/loft is:pr {x}\", type: ISSUE")) && q.contains(&format!("o1: object(oid: \"{y}\")")), "{q}");
        assert!(q.contains("repository(owner: \"octo\", name: \"loft\")"), "{q}");
        // As GitHub answered: no pull request and no commit for one, a pull request for the other.
        let d = serde_json::json!({ "p0": { "nodes": [] }, "p1": { "nodes": [{ "headRefOid": y }, {}] }, "repository": { "o0": null, "o1": { "oid": y } } });
        assert_eq!(read_prs(&d, &[x.clone(), y.clone()]), (vec![false, true], vec![vec![], vec![y.clone()]]));
        // A ref name is a string literal, whatever it holds.
        let q = compare_query("octo/loft", &[(x.clone(), "refs/heads/feat/\"a\"".into()), (x.clone(), "refs/tags/v1".into())]);
        assert!(q.contains(&format!("c0: ref(qualifiedName: \"refs/heads/feat/\\\"a\\\"\") {{ compare(headRef: \"{x}\") {{ aheadBy }} }}")) && q.contains("c1: ref(qualifiedName: \"refs/tags/v1\")"), "{q}");
        let d = serde_json::json!({ "repository": { "c0": null, "c1": { "compare": { "status": "BEHIND", "aheadBy": 0, "behindBy": 132 } } } });
        assert_eq!(read_compare(&d, 2), [false, true]);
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

    #[tokio::test]
    async fn an_untracked_file_counts_whatever_the_user_s_gitconfig_says() {
        let (storage, loft) = setup();
        let global = storage.parent().unwrap().join("gitconfig");
        fs::write(&global, "[status]\n\tshowUntrackedFiles = no\n").unwrap();
        FAKE_GLOBAL.with(|g| *g.borrow_mut() = Some(global));
        fs::write(loft.join("notes.md"), "work").unwrap();
        let want = GitCheck { state: "unsafe", lines: vec!["Uncommitted changes (1 file)".into()], ignored: vec![] };
        assert_eq!(run(&storage, "a", "loft", &[]).await, want);
        assert_eq!(for_sweep(&storage, "a", "loft", &[]).await, want);
    }

    #[tokio::test]
    async fn a_file_git_status_was_told_not_to_look_at_keeps_the_clone() {
        let (storage, loft) = setup();
        let want = GitCheck { state: "unsafe", lines: vec!["Files git status doesn't look at (1 file marked skip-worktree or assume-unchanged)".into()], ignored: vec![] };
        for flag in ["skip-worktree", "assume-unchanged"] {
            sh(&loft, &["update-index", &format!("--{flag}"), "a.txt"]);
            fs::write(loft.join("a.txt"), "changed").unwrap();
            assert_eq!(run(&storage, "a", "loft", &[]).await, want, "{flag}");
            assert_eq!(for_sweep(&storage, "a", "loft", &[]).await, want, "{flag}");
            sh(&loft, &["update-index", &format!("--no-{flag}"), "a.txt"]);
            sh(&loft, &["checkout", "-q", "a.txt"]);
        }
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
    }

    #[tokio::test]
    async fn notes_custom_refs_and_every_branch_name_count_as_work() {
        let (storage, loft) = setup();
        commit(&loft, "b.txt");
        // Names git takes: one past 255 bytes (not on Windows: its path is past 260), one starting with a dash, one
        // with a no-break space.
        let long = format!("{}x", "long/".repeat(52));
        let names: Vec<&str> = [long.as_str(), "-dash", "no\u{a0}break"].into_iter().filter(|b| cfg!(unix) || b.len() < 255).collect();
        for b in &names {
            sh(&loft, &["update-ref", &format!("refs/heads/{b}"), "HEAD"]);
        }
        sh(&loft, &["update-ref", "refs/keep/x", "HEAD"]);
        sh(&loft, &["reset", "-q", "--hard", "HEAD~1"]);
        sh(&loft, &["notes", "add", "-m", "a note"]);
        let c = run(&storage, "a", "loft", &[]).await;
        let mut want: Vec<&str> = names.into_iter().chain(["refs/keep/x", "refs/notes/commits"]).collect();
        want.sort();
        let want: Vec<String> = want.iter().map(|r| format!("1 commit not pushed ({r})")).collect();
        assert_eq!(c, GitCheck { state: "unsafe", lines: want, ignored: vec![] });
        // Packed refs count the same.
        sh(&loft, &["pack-refs", "--all"]);
        assert_eq!(run(&storage, "a", "loft", &[]).await, c);
        // A refs file git would read as more than a ref (`x~1` is x's parent) can't be checked.
        let sha = sha(&loft, "HEAD");
        fs::write(loft.join(".git/refs/heads/x~1"), format!("{sha}\n")).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await, unknown("a ref name git wouldn't write"));
    }

    #[tokio::test]
    async fn a_worktree_whose_gitdir_git_wrote_relative_keeps_its_base_clone() {
        let (storage, loft) = setup();
        sh(&loft, &["worktree", "add", "-q", "-b", "wt", "../wt"]);
        // As git 2.48 writes it with `worktree.useRelativePaths`: from the worktree's folder in the base clone.
        fs::write(loft.join(".git/worktrees/wt/gitdir"), "../../../../wt/.git\n").unwrap();
        let want = GitCheck { state: "unsafe", lines: vec!["Has worktrees: delete them first".into()], ignored: vec![] };
        assert_eq!(for_sweep(&storage, "a", "loft", &[]).await, want);
        assert_eq!(run(&storage, "a", "loft", &[]).await, want);
        // Its folder gone, it is stale.
        fs::remove_dir_all(storage.join("a/wt")).unwrap();
        assert_eq!(run(&storage, "a", "loft", &[]).await.state, "safe");
    }
}
