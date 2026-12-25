//! Pushes that change GitHub Actions workflows, on any branch (#708). A workflow or action pushed to a branch of the
//! repo runs with the repo's secrets, with or without a PR, and a head replaced before the PR poll reads it still ran.
//! So every push an agent makes from its clone is checked once: Loft reads the clones' reflogs as text (each push is
//! an `update by push` line on the remote-tracking ref, of any remote on GitHub; no git is run in agents' repos),
//! compares the pushed commit with the default branch on GitHub (a push to that branch with the commit it replaced),
//! and keeps the result. One that changed `.github/workflows/` or `.github/actions/`, or more files than GitHub lists,
//! goes to Needs you with its commit and the Actions run, until the user dismisses it. A push that updates no
//! remote-tracking ref (`git push <url>`, a branch a single-branch clone doesn't track) isn't seen: the claim is the
//! agents' honest pushes, since an agent owns the files read (#1071). A push of unrelated history (a force-push over
//! the default branch, an orphan branch like `pages`) has no compare on GitHub (404): the two commits' `.github`
//! trees are compared instead (#1097, #1103); on a branch that isn't the default, only the workflows it adds or
//! changes count, since a file the branch never had isn't one it removed. A dismissed
//! `many-<branch>` item hides that branch's later pushes of more files than GitHub lists for up to 30 days.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::state::AppState;

/// Pushes older than this aren't checked, and those that changed no workflow are forgotten after it.
const WINDOW_DAYS: i64 = 2;

/// A flagged push's Actions run is looked for this long after the push; a workflow that only runs on, say,
/// `pull_request` never has one.
const RUN_LOOKUP_MINUTES: i64 = 60;

/// At most this many compares per poll; the other new pushes wait for the next one.
const COMPARES_PER_POLL: usize = 10;

/// Only the end of a reflog is read, where the recent pushes are.
const REFLOG_TAIL: u64 = 1 << 20;

/// GitHub lists at most this many files in a compare: one with this many may change a workflow it doesn't list.
const COMPARE_MAX_FILES: usize = 300;

/// A push read from a clone's reflog.
#[derive(Debug, PartialEq)]
struct Push {
    repo: String,
    branch: String,
    /// The remote-tracking ref's commit before the push: all zeros for a new branch.
    old: String,
    sha: String,
    at: DateTime<Utc>,
    /// The branch it's compared with: the remote's `HEAD` in the clone; empty when the clone has none, and then
    /// GitHub's default branch.
    base: String,
}

/// What was found for a checked push.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub(crate) struct Checked {
    pub branch: String,
    pub at: String,
    /// [`crate::prs::workflows_key`] of what it changes against the default branch, or `many-<branch>` for one with
    /// [`Checked::many`] and no workflow listed (one item per branch, not per push); empty when it changes none, or
    /// when the compare failed for good (a repo the token can't read, a commit that's gone).
    pub key: String,
    /// What it was compared with: the default branch, or the commit before it on a push to the default branch;
    /// empty for a push checked by its trees (GitHub has no compare of the two) or before it was kept.
    #[serde(default)]
    pub base: String,
    /// The workflow and action files it changes.
    pub files: Vec<String>,
    /// It changes more files than GitHub lists ([`COMPARE_MAX_FILES`]), or a tree read in its place was cut short, so
    /// a workflow may have changed unseen: flagged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub many: bool,
    /// The Actions run of the pushed commit that ran a changed workflow (else its first run), once GitHub lists one.
    pub run_url: String,
}

/// A flagged push, for Needs you.
pub(crate) struct Flagged {
    pub repo: String,
    pub sha: String,
    pub checked: Checked,
}

/// An `owner/repo` that can go into an API path as is.
fn is_slug(slug: &str) -> bool {
    let name = |n: &str| !n.is_empty() && n.len() <= 100 && n != "." && n != ".." && n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    slug.split_once('/').is_some_and(|(owner, repo)| name(owner) && name(repo))
}

/// The end of the regular file at `path`, as text; a link, a folder or a device isn't read.
fn tail_of(path: &Path, max: u64) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(meta.len().saturating_sub(max))).ok()?;
    let mut bytes = vec![];
    f.take(max).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The clone's remotes on GitHub, from its git config: (name, owner/repo). A name that isn't one plain folder is left
/// out, since it names the reflogs' folder.
fn remotes_of(clone: &Path) -> Vec<(String, String)> {
    let Some(cfg) = tail_of(&clone.join(".git/config"), 1 << 16) else { return vec![] };
    let plain = |n: &str| crate::planning::is_branch_name(n) && !n.contains('/') && n != ".";
    crate::git_check::remote_urls(&cfg).into_iter().filter(|(name, _)| plain(name)).filter_map(|(name, url)| Some((name, crate::repos::github_slug(&url)?))).collect()
}

/// The pushes in `clone`'s reflogs of the branches of `remote` (on GitHub as `repo`) since `since`. Links in the
/// clone's `.git` aren't followed, so nothing outside it is read and a looping link can't stall the poll.
fn pushes_of(clone: &Path, remote: &str, repo: &str, since: DateTime<Utc>) -> Vec<Push> {
    let Some(git) = std::fs::canonicalize(clone).ok().map(|c| c.join(".git")) else { return vec![] };
    let root = git.join("logs/refs/remotes").join(remote);
    // A link anywhere on the way to the reflogs gives another real path.
    if !is_slug(repo) || std::fs::canonicalize(&root).ok().as_ref() != Some(&root) {
        return vec![];
    }
    let head = git.join("refs/remotes").join(remote).join("HEAD");
    let base = Some(&head)
        .filter(|h| std::fs::canonicalize(h).ok().as_ref() == Some(h))
        .and_then(|h| tail_of(h, 1024))
        .and_then(|s| s.trim().strip_prefix(&format!("ref: refs/remotes/{remote}/")).map(str::to_string))
        .filter(|b| crate::planning::is_branch_name(b))
        .unwrap_or_default();
    let hex = |s: &str| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let mut out = vec![];
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let (p, Ok(kind)) = (e.path(), e.file_type()) else { continue };
            if kind.is_dir() {
                dirs.push(p);
                continue;
            }
            let Some(branch) = p.strip_prefix(&root).ok().map(|b| b.to_string_lossy().replace('\\', "/")) else { continue };
            let Some(log) = tail_of(&p, REFLOG_TAIL) else { continue };
            for line in log.lines() {
                // `<old> <new> <name> <email> <seconds> <zone>\tupdate by push`
                let Some((who, "update by push")) = line.split_once('\t') else { continue };
                let words: Vec<&str> = who.split(' ').collect();
                let (Some(old), Some(sha), Some(secs)) = (words.first(), words.get(1), words.len().checked_sub(2).and_then(|i| words[i].parse::<i64>().ok())) else { continue };
                let at = DateTime::from_timestamp(secs, 0).unwrap_or_default();
                if hex(old) && hex(sha) && *sha != "0".repeat(40) && at >= since {
                    out.push(Push { repo: repo.to_string(), branch: branch.clone(), old: old.to_string(), sha: sha.to_string(), at, base: base.clone() });
                }
            }
        }
    }
    out
}

/// Every push in the clones under `root`, to any of their remotes on GitHub (whether or not `origin` is), since `since`.
fn all_pushes(root: &Path, since: DateTime<Utc>) -> Vec<Push> {
    let clones = crate::github_inbox::git_clones(root);
    clones.iter().flat_map(|(clone, _)| remotes_of(clone).into_iter().flat_map(move |(remote, repo)| pushes_of(clone, &remote, &repo, since))).collect()
}

/// Checks the agents' new pushes, and looks for the Actions run of flagged ones that have none yet. One GitHub
/// compare per new push (and four tree reads more when it has none, see [`ci_changes`]: five GETs at most), at most
/// [`COMPARES_PER_POLL`] pushes per poll, the ones never tried first (newest first), so pushes
/// that keep failing can't hold up the others; nothing is read again for a push already checked.
pub async fn check(state: &AppState) {
    if crate::github::token(state).is_none() {
        return;
    }
    let since = Utc::now() - Duration::days(WINDOW_DAYS);
    let _ = state.db.forget_plain_pushes(&since.to_rfc3339());
    // Reading the workspaces' files is done off the async workers.
    let root = state.cfg.storage_dir.clone();
    let pushes = tokio::task::spawn_blocking(move || all_pushes(&root, since)).await.unwrap_or_default();
    let mut new: Vec<Push> = pushes.into_iter().filter(|p| !state.db.has_workflow_push(&p.repo, &p.sha).unwrap_or(true)).collect();
    let tried = {
        let mut rt = state.rt.lock().unwrap();
        rt.push_compares_tried.retain(|k| new.iter().any(|p| (&p.repo, &p.sha) == (&k.0, &k.1)));
        rt.push_compares_tried.clone()
    };
    new.sort_by_key(|p| (tried.contains(&(p.repo.clone(), p.sha.clone())), std::cmp::Reverse(p.at)));
    let mut compared: Vec<(String, String)> = vec![];
    let mut defaults: std::collections::HashMap<String, Result<String, String>> = Default::default();
    for mut p in new {
        // The same push in two clones is compared once.
        if compared.contains(&(p.repo.clone(), p.sha.clone())) {
            continue;
        }
        if compared.len() >= COMPARES_PER_POLL {
            break;
        }
        compared.push((p.repo.clone(), p.sha.clone()));
        // A clone with no `HEAD` for the remote: GitHub's default branch, asked once per repo and poll.
        if p.base.is_empty() {
            if !defaults.contains_key(&p.repo) {
                let got = crate::github::get(state, &format!("/repos/{}", p.repo)).await.map_err(|e| e.to_string());
                let got = got.and_then(|v| v["default_branch"].as_str().filter(|b| crate::planning::is_branch_name(b)).map(str::to_string).ok_or_else(|| "GitHub gave no default branch".into()));
                defaults.insert(p.repo.clone(), got);
            }
            match &defaults[&p.repo] {
                Ok(b) => p.base = b.clone(),
                Err(e) => {
                    failed(state, &p, e);
                    continue;
                }
            }
        }
        // A push to the default branch is compared with the commit it replaced: against the branch it changes nothing.
        let from = if p.branch == p.base && p.old != "0".repeat(40) { p.old.clone() } else { p.base.clone() };
        let mut base = from.clone();
        let (files, cut) = match crate::github::get(state, &format!("/repos/{}/compare/{from}...{}", p.repo, p.sha)).await.map_err(|e| e.to_string()) {
            Ok(v) => (v["files"].as_array().cloned().unwrap_or_default(), false),
            // Unrelated history (a force-push over the default branch, an orphan branch) has no compare: its workflow
            // folders are compared. Against the default branch, a file the branch never had isn't one it removed.
            Err(e) if e.contains("GitHub 404:") => match ci_changes(state, &p.repo, &from, &p.sha).await {
                Ok((files, cut)) => {
                    base.clear();
                    (files.into_iter().filter(|f| from == p.old || f["status"] != "removed").collect(), cut)
                }
                Err(e) => {
                    failed(state, &p, &e);
                    continue;
                }
            },
            Err(e) => {
                failed(state, &p, &e);
                continue;
            }
        };
        let many = cut || files.len() >= COMPARE_MAX_FILES;
        let key = crate::prs::workflows_key(&files).or_else(|| many.then(|| format!("many-{}", p.branch))).unwrap_or_default();
        let ci = |n: &str| n.starts_with(".github/workflows/") || n.starts_with(".github/actions/");
        let files = files.iter().flat_map(|f| [&f["filename"], &f["previous_filename"]]).filter_map(Value::as_str).filter(|n| ci(n)).map(String::from).collect();
        let c = Checked { branch: p.branch, at: p.at.to_rfc3339(), key, base, files, many, run_url: String::new() };
        save(state, &p.repo, &p.sha, &c);
    }
    // The run shows up once GitHub queued it: looked for on each poll for an hour after the push.
    let recent = (Utc::now() - Duration::minutes(RUN_LOOKUP_MINUTES)).to_rfc3339();
    for f in flagged(state).into_iter().filter(|f| f.checked.run_url.is_empty() && f.checked.at >= recent) {
        if let Ok(v) = crate::github::get(state, &format!("/repos/{}/actions/runs?head_sha={}&per_page=30", f.repo, f.sha)).await {
            let runs = v["workflow_runs"].as_array().cloned().unwrap_or_default();
            let used = runs.iter().find(|r| r["path"].as_str().is_some_and(|p| f.checked.files.iter().any(|x| x == p))).or(runs.first());
            if let Some(url) = used.and_then(|r| r["html_url"].as_str()) {
                save(state, &f.repo, &f.sha, &Checked { run_url: url.to_string(), ..f.checked });
            }
        }
    }
}

/// The files under `.github/workflows/` and `.github/actions/` that differ between `old` (a commit or a branch) and
/// commit `new`, as a compare lists them (filename, status, sha), read from the two `.github` trees: four GETs at
/// most. True with them when GitHub cut a listing short (100,000 entries or 7 MB), so a workflow may be missing from it.
async fn ci_changes(state: &AppState, repo: &str, old: &str, new: &str) -> Result<(Vec<Value>, bool), String> {
    let ((a, a_cut), (b, b_cut)) = (ci_blobs(state, repo, old).await?, ci_blobs(state, repo, new).await?);
    let mut out = vec![];
    for (path, sha) in &b {
        match a.get(path) {
            Some(was) if was == sha => {}
            was => out.push(json!({ "filename": path, "status": if was.is_some() { "modified" } else { "added" }, "sha": sha })),
        }
    }
    out.extend(a.iter().filter(|(path, _)| !b.contains_key(*path)).map(|(path, sha)| json!({ "filename": path, "status": "removed", "sha": sha })));
    Ok((out, a_cut || b_cut))
}

/// The files under `.github/workflows/` and `.github/actions/` at `commit`, by path, with their blob shas, and
/// whether either listing read for them was cut short.
async fn ci_blobs(state: &AppState, repo: &str, commit: &str) -> Result<(std::collections::BTreeMap<String, String>, bool), String> {
    let get = |path: String| async move { crate::github::get(state, &path).await.map_err(|e| e.to_string()) };
    let root = get(format!("/repos/{repo}/git/trees/{commit}")).await?;
    let root_cut = root["truncated"] == true;
    let Some(dot) = root["tree"].as_array().into_iter().flatten().find(|e| e["path"] == ".github" && e["type"] == "tree").and_then(|e| e["sha"].as_str()) else {
        return Ok((Default::default(), root_cut));
    };
    let tree = get(format!("/repos/{repo}/git/trees/{dot}?recursive=1")).await?;
    let cut = root_cut || tree["truncated"] == true;
    let blobs = tree["tree"].as_array().into_iter().flatten().filter(|e| e["type"] == "blob");
    let ci = blobs.filter_map(|e| Some((format!(".github/{}", e["path"].as_str()?), e["sha"].as_str()?.to_string())));
    Ok((ci.filter(|(p, _)| p.starts_with(".github/workflows/") || p.starts_with(".github/actions/")).collect(), cut))
}

/// A push whose compare failed: one that won't go away (a commit or repo that's gone: 404, 422) is kept as changing
/// nothing; the others, an expired token's 401 or 403 among them, are tried again after the pushes never tried.
fn failed(state: &AppState, p: &Push, e: &str) {
    tracing::warn!("compare {}@{}: {e}", p.repo, p.sha);
    if e.contains("GitHub 404:") || e.contains("GitHub 422:") {
        save(state, &p.repo, &p.sha, &Checked { branch: p.branch.clone(), at: p.at.to_rfc3339(), base: p.base.clone(), ..Default::default() });
    } else {
        state.rt.lock().unwrap().push_compares_tried.insert((p.repo.clone(), p.sha.clone()));
    }
}

fn save(state: &AppState, repo: &str, sha: &str, c: &Checked) {
    if let Ok(data) = serde_json::to_string(c) {
        let _ = state.db.save_workflow_push(repo, sha, &c.at, &data);
    }
}

/// The pushes that changed workflows, one per repo and change (the latest push of it).
pub(crate) fn flagged(state: &AppState) -> Vec<Flagged> {
    let mut out: Vec<Flagged> = vec![];
    for (repo, sha, data) in state.db.workflow_pushes().unwrap_or_default() {
        let Ok(checked) = serde_json::from_str::<Checked>(&data) else { continue };
        if checked.key.is_empty() {
            continue;
        }
        out.retain(|f| !(f.repo == repo && f.checked.key == checked.key));
        out.push(Flagged { repo, sha, checked });
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::github::tests::{own_fake, state_with_token};
    use serde_json::json;

    /// An agent's clone of `repo` in its workspace, with these reflog lines on `origin/<branch>`.
    pub(crate) fn clone_with(st: &AppState, name: &str, repo: &str, logs: &[(&str, &str)]) -> std::path::PathBuf {
        let clone = st.cfg.storage_dir.join("agent-1").join(name);
        let git = clone.join(".git");
        std::fs::create_dir_all(git.join("refs/remotes/origin")).unwrap();
        std::fs::write(git.join("config"), format!("[core]\n\tbare = false\n[remote \"origin\"]\n\turl = git@github.com:{repo}.git\n")).unwrap();
        std::fs::write(git.join("refs/remotes/origin/HEAD"), "ref: refs/remotes/origin/develop\n").unwrap();
        for (branch, text) in logs {
            let p = git.join("logs/refs/remotes/origin").join(branch);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        clone
    }

    /// A reflog line for a push of `sha` `ago` minutes ago.
    pub(crate) fn pushed(old: &str, sha: &str, ago: i64) -> String {
        format!("{old} {sha} Dev <dev@example.com> {} +0000\tupdate by push\n", (Utc::now() - Duration::minutes(ago)).timestamp())
    }

    fn sha(c: char) -> String {
        c.to_string().repeat(40)
    }

    #[test]
    fn pushes_are_read_from_the_reflogs_of_the_remote_branches() {
        let st = crate::tasks::tests::state();
        let zero = "0".repeat(40);
        let log = format!(
            "{}{}{}{}",
            pushed(&zero, &sha('a'), 10),
            format_args!("{} {} Dev <d@e> {} +0000\tfetch: fast-forward\n", sha('a'), sha('b'), Utc::now().timestamp()),
            pushed(&sha('b'), &sha('c'), 5),
            pushed(&sha('c'), &zero, 1),
        );
        let old = pushed(&zero, &sha('d'), 60 * 24 * 3);
        let clone = clone_with(&st, "web", "octo/web", &[("feat/x", &log), ("old", &old)]);
        let got: Vec<(String, String, String)> = pushes_of(&clone, "origin", "octo/web", Utc::now() - Duration::days(WINDOW_DAYS)).into_iter().map(|p| (p.branch, p.sha, p.base)).collect();
        assert_eq!(got, [("feat/x".to_string(), sha('a'), "develop".to_string()), ("feat/x".to_string(), sha('c'), "develop".to_string())], "pushes only, not fetches or deletes, and not older than the window");
    }

    /// #708: a push to a branch with no PR that changes a workflow, and a head replaced since, are both flagged in
    /// Needs you with the commit and the Actions run that used the changed workflow; kept across a restart (in the
    /// database) and checked once.
    #[tokio::test]
    async fn a_push_changing_a_workflow_is_flagged_with_its_commit_and_run() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (bad, fixed, plain) = (sha('a'), sha('b'), sha('c'));
        let log = format!("{}{}", pushed(&"0".repeat(40), &bad, 20), pushed(&bad, &fixed, 10));
        clone_with(&st, "web", "octo/web", &[("feat/x", &log), ("docs", &pushed(&"0".repeat(40), &plain, 5))]);
        let ci = json!({ "filename": ".github/workflows/ci.yml", "status": "modified", "sha": "blob1" });
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{bad}"), 200, json!({ "files": [{ "filename": "src/a.rs" }, ci] }));
        // Replaced by a head that reverts the workflow: the first push still ran it.
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{fixed}"), 200, json!({ "files": [{ "filename": "src/a.rs" }] }));
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{plain}"), 200, json!({ "files": [{ "filename": "README.md" }] }));
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={bad}&per_page=30"), 200, json!({ "workflow_runs": [] }));

        check(&st).await;
        let items = || crate::needs_you::collect(&st).unwrap().into_iter().filter(|i| i.kind == "push_workflows").collect::<Vec<_>>();
        assert_eq!(items().len(), 1);
        let v = crate::needs_you::snapshot(&st).unwrap();
        let i = v["items"].as_array().unwrap().iter().find(|i| i["type"] == "push_workflows").unwrap().clone();
        assert!(i["title"].as_str().unwrap().starts_with("octo/web: feat/x"), "{i}");
        assert!(i["reason"].as_str().unwrap().contains(".github/workflows/ci.yml"), "{i}");
        assert_eq!(i["links"], json!([{ "label": "Commit", "url": format!("https://github.com/octo/web/compare/develop...{bad}") }, { "label": "Actions runs", "url": "https://github.com/octo/web/actions?query=branch%3Afeat%2Fx" }]), "no run listed yet");

        // The run shows up on a later poll; nothing is compared again.
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={bad}&per_page=30"), 200, json!({ "workflow_runs": [
            { "path": ".github/workflows/lint.yml", "html_url": "https://github.com/octo/web/actions/runs/1" },
            { "path": ".github/workflows/ci.yml", "html_url": "https://github.com/octo/web/actions/runs/2" },
        ] }));
        check(&st).await;
        assert_eq!(fake.seen(&format!("/repos/octo/web/compare/develop...{bad}")).len(), 1, "checked once");
        let v = crate::needs_you::snapshot(&st).unwrap();
        let i = v["items"].as_array().unwrap().iter().find(|i| i["type"] == "push_workflows").unwrap().clone();
        assert_eq!(i["links"][1], json!({ "label": "Actions run", "url": "https://github.com/octo/web/actions/runs/2" }), "the run of the changed workflow");

        // Dismissed, it stays dismissed.
        let id = i["id"].as_str().unwrap().to_string();
        let _ = crate::needs_you::dismiss_item(axum::extract::State(st.clone()), axum::extract::Path(id)).await.unwrap();
        assert!(crate::needs_you::snapshot(&st).unwrap()["items"].as_array().unwrap().iter().all(|i| i["type"] != "push_workflows"));
    }

    /// #1069 (security L1): links in the clone's `.git` are never followed: not a looping folder link, not a link to
    /// a folder or a reflog outside the clone, and not a reflogs folder that is itself a link.
    #[cfg(unix)]
    #[test]
    fn links_in_the_clone_are_never_followed() {
        use std::os::unix::fs::symlink;
        let st = crate::tasks::tests::state();
        let zero = "0".repeat(40);
        let clone = clone_with(&st, "web", "octo/web", &[("feat/x", &pushed(&zero, &sha('a'), 5))]);
        let outside = st.cfg.storage_dir.join("outside");
        std::fs::create_dir_all(outside.join("logs/refs/remotes/origin")).unwrap();
        std::fs::write(outside.join("theirs"), pushed(&zero, &sha('b'), 5)).unwrap();
        let logs = clone.join(".git/logs/refs/remotes/origin");
        symlink(".", logs.join("loop")).unwrap();
        symlink(&outside, logs.join("away")).unwrap();
        symlink(outside.join("theirs"), logs.join("theirs")).unwrap();
        let since = Utc::now() - Duration::days(WINDOW_DAYS);
        let got: Vec<(String, String)> = pushes_of(&clone, "origin", "octo/web", since).into_iter().map(|p| (p.branch, p.sha)).collect();
        assert_eq!(got, [("feat/x".to_string(), sha('a'))]);

        // A `.git/logs` that is a link to somewhere else isn't read at all.
        std::fs::write(outside.join("logs/refs/remotes/origin/main"), pushed(&zero, &sha('c'), 5)).unwrap();
        let other = clone_with(&st, "api", "octo/api", &[]);
        symlink(outside.join("logs"), other.join(".git/logs")).unwrap();
        assert!(pushes_of(&other, "origin", "octo/api", since).is_empty());
    }

    /// #1069: a slug or a base that isn't a plain name never reaches the API path: no pushes for the slug, none for
    /// the base (GitHub's default branch is asked for instead).
    #[test]
    fn a_bad_slug_or_base_never_reaches_the_api_path() {
        let st = crate::tasks::tests::state();
        let log = pushed(&"0".repeat(40), &sha('a'), 5);
        let clone = clone_with(&st, "web", "octo/web", &[("feat/x", &log)]);
        let since = Utc::now() - Duration::days(WINDOW_DAYS);
        for slug in ["octo/..", "octo/web?ref=x", "octo/we b", "../web", "octo"] {
            assert!(pushes_of(&clone, "origin", slug, since).is_empty(), "{slug}");
        }
        std::fs::write(clone.join(".git/refs/remotes/origin/HEAD"), "ref: refs/remotes/origin/../../x?y\n").unwrap();
        assert_eq!(pushes_of(&clone, "origin", "octo/web", since)[0].base, "", "GitHub's default branch, then");
    }

    /// #1069: a compare GitHub refuses for good (a 404) is made once; one that fails for now (a 500) is tried again.
    #[tokio::test]
    async fn a_failed_compare_is_tried_a_bounded_number_of_times() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (gone, flaky) = (sha('a'), sha('b'));
        clone_with(&st, "web", "octo/web", &[("gone", &pushed(&"0".repeat(40), &gone, 5)), ("flaky", &pushed(&"0".repeat(40), &flaky, 5))]);
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{flaky}"), 500, json!({ "message": "oops" }));
        for _ in 0..3 {
            check(&st).await;
        }
        assert_eq!(fake.seen(&format!("/repos/octo/web/compare/develop...{gone}")).len(), 1, "the 404 isn't asked again");
        assert_eq!(fake.seen(&format!("/repos/octo/web/compare/develop...{flaky}")).len(), 3);
        assert!(flagged(&st).is_empty());
    }

    /// #1069 (security L3): a compare refused for an expired or missing token (401) isn't saved as changing nothing:
    /// once the token works the push is compared again and flagged.
    #[tokio::test]
    async fn a_401_compare_is_tried_again() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let s = sha('a');
        clone_with(&st, "web", "octo/web", &[("feat/ci", &pushed(&"0".repeat(40), &s, 5))]);
        let compare = format!("/repos/octo/web/compare/develop...{s}");
        fake.route("GET", &compare, 401, json!({ "message": "Bad credentials" }));
        check(&st).await;
        assert!(!st.db.has_workflow_push("octo/web", &s).unwrap(), "not kept");
        fake.route("GET", &compare, 200, json!({ "files": [{ "filename": ".github/workflows/ci.yml" }] }));
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        assert_eq!(fake.seen(&compare).len(), 2);
        assert_eq!(flagged(&st).len(), 1);
    }

    /// #1069 (security, from #1066): a flagged push is forgotten with the dismissal that hid it, of its own item or
    /// of a PR's item for the same change, so it doesn't come back when the dismissal is forgotten after 30 days.
    #[tokio::test]
    async fn a_flagged_push_goes_with_its_dismissal() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (a, b, c) = (sha('a'), sha('b'), sha('c'));
        let zero = "0".repeat(40);
        clone_with(&st, "web", "octo/web", &[("x", &pushed(&zero, &a, 5)), ("y", &pushed(&zero, &b, 5)), ("z", &pushed(&zero, &c, 5))]);
        for (s, file) in [(&a, "a.yml"), (&b, "b.yml"), (&c, "c.yml")] {
            fake.route("GET", &format!("/repos/octo/web/compare/develop...{s}"), 200, json!({ "files": [{ "filename": format!(".github/workflows/{file}") }] }));
            fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        }
        check(&st).await;
        let key = |s: &str| flagged(&st).into_iter().find(|f| f.sha == s).unwrap().checked.key;
        let (ka, kb) = (key(&a), key(&b));
        st.db.dismiss_needs_you(&format!("push_workflows:octo/web:{ka}")).unwrap();
        st.db.save_pull_request(&crate::db::PullRequest { id: "some-pr".into(), agent_id: "a".into(), slug: "octo/web".into(), number: 7, ..Default::default() }).unwrap();
        st.db.dismiss_needs_you(&format!("pr_workflows:some-pr:{kb}")).unwrap();
        st.db.dismiss_needs_you("push_workflows:octo/web:other").unwrap();
        st.db.dismissed_needs_you().unwrap();
        assert_eq!(flagged(&st).len(), 3, "kept while the dismissals hold");

        let old = (Utc::now() - Duration::days(31)).to_rfc3339();
        st.db.conn().execute("UPDATE needs_you_dismissed SET dismissed_at = ?1", [&old]).unwrap();
        assert!(st.db.dismissed_needs_you().unwrap().is_empty());
        let left: Vec<String> = flagged(&st).into_iter().map(|f| f.sha).collect();
        assert_eq!(left, [c.clone()], "the undismissed one stays");
        let items = crate::needs_you::collect(&st).unwrap();
        assert_eq!(items.iter().filter(|i| i.kind == "push_workflows").count(), 1);
    }

    /// #1069: at most COMPARES_PER_POLL compares per poll; the other pushes are checked on the next one.
    #[tokio::test]
    async fn compares_are_capped_per_poll() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let shas: Vec<String> = (0..COMPARES_PER_POLL + 2).map(|i| format!("{:040x}", i + 1)).collect();
        let logs: Vec<(String, String)> = shas.iter().enumerate().map(|(i, s)| (format!("b{i}"), pushed(&"0".repeat(40), s, 5))).collect();
        clone_with(&st, "web", "octo/web", &logs.iter().map(|(b, l)| (b.as_str(), l.as_str())).collect::<Vec<_>>());
        for s in &shas {
            fake.route("GET", &format!("/repos/octo/web/compare/develop...{s}"), 200, json!({ "files": [] }));
        }
        let compares = || fake.seen("/repos/octo/web/compare/").len();
        check(&st).await;
        assert_eq!(compares(), COMPARES_PER_POLL);
        check(&st).await;
        assert_eq!(compares(), COMPARES_PER_POLL + 2, "the rest on the next poll, none twice");
    }

    /// #1069: a flagged push's run is looked for during the hour after the push, not after.
    #[tokio::test]
    async fn the_run_lookup_stops_an_hour_after_the_push() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (old, new) = (sha('a'), sha('b'));
        clone_with(&st, "web", "octo/web", &[("old", &pushed(&"0".repeat(40), &old, RUN_LOOKUP_MINUTES + 5)), ("new", &pushed(&"0".repeat(40), &new, 5))]);
        for (s, file) in [(&old, "ci.yml"), (&new, "lint.yml")] {
            let files = json!({ "files": [{ "filename": format!(".github/workflows/{file}") }] });
            fake.route("GET", &format!("/repos/octo/web/compare/develop...{s}"), 200, files);
            fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        }
        check(&st).await;
        check(&st).await;
        assert_eq!(flagged(&st).len(), 2);
        assert!(fake.seen(&format!("/repos/octo/web/actions/runs?head_sha={old}")).is_empty());
        assert_eq!(fake.seen(&format!("/repos/octo/web/actions/runs?head_sha={new}")).len(), 2);
    }

    /// `clone` also pushes to `remote` (`owner/repo` on GitHub), with these reflog lines on its branches; `head` is the
    /// remote's default branch in the clone, if it has one.
    fn add_remote(clone: &Path, remote: &str, repo: &str, head: Option<&str>, logs: &[(&str, &str)]) {
        let git = clone.join(".git");
        let cfg = std::fs::read_to_string(git.join("config")).unwrap();
        std::fs::write(git.join("config"), format!("{cfg}[remote \"{remote}\"]\n\turl = https://github.com/{repo}.git\n")).unwrap();
        std::fs::create_dir_all(git.join("refs/remotes").join(remote)).unwrap();
        if let Some(h) = head {
            std::fs::write(git.join("refs/remotes").join(remote).join("HEAD"), format!("ref: refs/remotes/{remote}/{h}\n")).unwrap();
        }
        for (branch, text) in logs {
            let p = git.join("logs/refs/remotes").join(remote).join(branch);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
    }

    fn workflow(file: &str) -> Value {
        json!({ "files": [{ "filename": format!(".github/workflows/{file}"), "status": "modified", "sha": "blob1" }] })
    }

    /// #1071: a push to a remote other than `origin` is checked against that remote's repo and its default branch.
    #[tokio::test]
    async fn a_push_to_another_remote_is_flagged_for_that_remotes_repo() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let s = sha('a');
        let clone = clone_with(&st, "web", "octo/web", &[]);
        add_remote(&clone, "upstream", "up/web", Some("trunk"), &[("feat/ci", &pushed(&"0".repeat(40), &s, 5))]);
        fake.route("GET", &format!("/repos/up/web/compare/trunk...{s}"), 200, workflow("ci.yml"));
        fake.route("GET", &format!("/repos/up/web/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        let got: Vec<(String, String, String)> = flagged(&st).into_iter().map(|f| (f.repo, f.checked.branch, f.checked.base)).collect();
        assert_eq!(got, [("up/web".to_string(), "feat/ci".to_string(), "trunk".to_string())]);
    }

    /// #1071: with no `HEAD` for the remote in the clone, the push is compared with GitHub's default branch, asked
    /// once per repo and poll; once checked, nothing is asked again.
    #[tokio::test]
    async fn with_no_remote_head_the_default_branch_comes_from_github() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (a, b) = (sha('a'), sha('b'));
        let clone = clone_with(&st, "web", "octo/web", &[("x", &pushed(&"0".repeat(40), &a, 5)), ("y", &pushed(&"0".repeat(40), &b, 5))]);
        std::fs::remove_file(clone.join(".git/refs/remotes/origin/HEAD")).unwrap();
        fake.route("GET", "/repos/octo/web", 200, json!({ "default_branch": "trunk" }));
        for s in [&a, &b] {
            fake.route("GET", &format!("/repos/octo/web/compare/trunk...{s}"), 200, json!({ "files": [{ "filename": "README.md" }] }));
        }
        check(&st).await;
        let asked = fake.seen("/repos/octo/web").len();
        assert_eq!((fake.seen("/repos/octo/web/compare/trunk...").len(), asked), (2, 3), "the default branch once, then each compare");
        assert!(st.db.has_workflow_push("octo/web", &a).unwrap() && st.db.has_workflow_push("octo/web", &b).unwrap());
        check(&st).await;
        assert_eq!(fake.seen("/repos/octo/web").len(), asked, "nothing asked again");
    }

    /// #1071: a push to the default branch is compared with the commit it replaced, since against the branch itself it
    /// changes nothing.
    #[tokio::test]
    async fn a_push_to_the_default_branch_is_compared_with_the_commit_it_replaced() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (old, new) = (sha('a'), sha('b'));
        clone_with(&st, "web", "octo/web", &[("develop", &pushed(&old, &new, 5))]);
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{new}"), 200, json!({ "files": [] }));
        fake.route("GET", &format!("/repos/octo/web/compare/{old}...{new}"), 200, workflow("ci.yml"));
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={new}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        let f = flagged(&st);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].checked.branch.as_str(), f[0].checked.base.as_str()), ("develop", old.as_str()), "the commit link compares old...new");
    }

    /// #1071: a compare listing GitHub's 300 files, none of them a workflow, is flagged: one may have changed unseen.
    #[tokio::test]
    async fn a_compare_with_300_files_is_flagged() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let s = sha('a');
        clone_with(&st, "web", "octo/web", &[("big", &pushed(&"0".repeat(40), &s, 5))]);
        let files: Vec<Value> = (0..COMPARE_MAX_FILES).map(|i| json!({ "filename": format!("src/f{i}.rs") })).collect();
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{s}"), 200, json!({ "files": files }));
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        let f = flagged(&st);
        assert!(f.len() == 1 && f[0].checked.many, "flagged");
        let v = crate::needs_you::snapshot(&st).unwrap();
        let i = v["items"].as_array().unwrap().iter().find(|i| i["type"] == "push_workflows").unwrap().clone();
        assert!(i["reason"].as_str().unwrap().starts_with("A push changed more files than GitHub lists"), "{i}");
        // Another push of that branch, still over 300 files: the same item, not a new one per commit.
        let s2 = sha('b');
        clone_with(&st, "web", "octo/web", &[("big", &format!("{}{}", pushed(&"0".repeat(40), &s, 5), pushed(&s, &s2, 2)))]);
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{s2}"), 200, json!({ "files": files }));
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={s2}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        assert!(st.db.has_workflow_push("octo/web", &s2).unwrap());
        let v = crate::needs_you::snapshot(&st).unwrap();
        let ids: Vec<&str> = v["items"].as_array().unwrap().iter().filter(|i| i["type"] == "push_workflows").filter_map(|i| i["id"].as_str()).collect();
        assert_eq!(ids, ["push_workflows:octo/web:many-big"]);
    }

    /// #1071 (Security on #1091): Done on the 300-file item of a non-ASCII branch posts to a URL that decodes back to
    /// the item's id, so it dismisses it.
    #[tokio::test]
    async fn done_dismisses_the_item_of_a_non_ascii_branch() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let s = sha('a');
        clone_with(&st, "web", "octo/web", &[("café/日本語", &pushed(&"0".repeat(40), &s, 5))]);
        let files: Vec<Value> = (0..COMPARE_MAX_FILES).map(|i| json!({ "filename": format!("src/f{i}.rs") })).collect();
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{s}"), 200, json!({ "files": files }));
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        let v = crate::needs_you::snapshot(&st).unwrap();
        let i = v["items"].as_array().unwrap().iter().find(|i| i["type"] == "push_workflows").unwrap().clone();
        assert_eq!(i["id"], "push_workflows:octo/web:many-café/日本語");
        let done = i["actions"].as_array().unwrap().iter().find(|a| a["kind"] == "dismiss").unwrap();
        let path = done["path"].as_str().unwrap();
        let seg = path.strip_prefix("/api/needs-you/").and_then(|p| p.strip_suffix("/dismiss")).unwrap();
        // Decoded the way the router decodes a path segment: %XX bytes, then UTF-8.
        let mut bytes = Vec::new();
        let mut it = seg.bytes();
        while let Some(b) = it.next() {
            bytes.push(if b == b'%' { u8::from_str_radix(&format!("{}{}", it.next().unwrap() as char, it.next().unwrap() as char), 16).unwrap() } else { b });
        }
        let id = String::from_utf8(bytes).unwrap();
        let _ = crate::needs_you::dismiss_item(axum::extract::State(st.clone()), axum::extract::Path(id)).await.unwrap();
        assert!(crate::needs_you::snapshot(&st).unwrap()["items"].as_array().unwrap().iter().all(|i| i["type"] != "push_workflows"));
    }

    /// A force-push of `new` over `old` on the default branch, which GitHub can't compare (the compare 404s): the two
    /// commits' `.github` trees, with `ci.yml` at blob `old_ci` and `new_ci`.
    fn unrelated_trees(fake: &crate::github::tests::Fake, old: &str, new: &str, old_ci: &str, new_ci: &str) {
        for (commit, dot, ci, owners) in [(old, "g1", old_ci, "c1"), (new, "g2", new_ci, "c2")] {
            fake.route("GET", &format!("/repos/octo/web/git/trees/{commit}"), 200, json!({ "tree": [{ "path": "src", "type": "tree", "sha": "s1" }, { "path": ".github", "type": "tree", "sha": dot }] }));
            fake.route("GET", &format!("/repos/octo/web/git/trees/{dot}?recursive=1"), 200, json!({ "tree": [
                { "path": "workflows", "type": "tree", "sha": format!("t-{ci}") },
                { "path": "workflows/ci.yml", "type": "blob", "sha": ci },
                { "path": "CODEOWNERS", "type": "blob", "sha": owners },
            ] }));
        }
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={new}&per_page=30"), 200, json!({ "workflow_runs": [] }));
    }

    /// #1097: a force-push of unrelated history to the default branch that changes a workflow is flagged, by its
    /// `.github` trees.
    #[tokio::test]
    async fn a_force_push_of_unrelated_history_to_the_default_branch_is_flagged_by_its_trees() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (old, new) = (sha('a'), sha('b'));
        clone_with(&st, "web", "octo/web", &[("develop", &pushed(&old, &new, 5))]);
        unrelated_trees(&fake, &old, &new, "w1", "w2");
        check(&st).await;
        assert_eq!(fake.seen(&format!("/repos/octo/web/compare/{old}...{new}")).len(), 1, "compared first");
        let f = flagged(&st);
        assert_eq!(f.len(), 1);
        // GitHub has no compare of the two either: the link is the commit.
        assert_eq!((f[0].checked.files.clone(), f[0].checked.base.as_str()), (vec![".github/workflows/ci.yml".to_string()], ""));
    }

    /// #1097: one that changes no workflow (only CODEOWNERS in `.github`) isn't flagged, and isn't read again.
    #[tokio::test]
    async fn a_force_push_of_unrelated_history_that_changes_no_workflow_isnt_flagged() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (old, new) = (sha('a'), sha('b'));
        clone_with(&st, "web", "octo/web", &[("develop", &pushed(&old, &new, 5))]);
        unrelated_trees(&fake, &old, &new, "w1", "w1");
        check(&st).await;
        check(&st).await;
        assert!(flagged(&st).is_empty());
        assert!(st.db.has_workflow_push("octo/web", &new).unwrap());
        assert_eq!(fake.seen("/repos/octo/web/git/trees/g2?recursive=1").len(), 1, "its trees were read, once");
    }

    /// #1097 (Security L1 on #1102): a `.github` listing GitHub cut short may hide a workflow, so the push is
    /// flagged like one with more files than a compare lists, though the part read changes none.
    #[tokio::test]
    async fn a_force_push_whose_tree_listing_is_cut_short_is_flagged() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (old, new) = (sha('a'), sha('b'));
        clone_with(&st, "web", "octo/web", &[("develop", &pushed(&old, &new, 5))]);
        unrelated_trees(&fake, &old, &new, "w1", "w1");
        fake.route("GET", "/repos/octo/web/git/trees/g2?recursive=1", 200, json!({ "truncated": true, "tree": [
            { "path": "workflows/ci.yml", "type": "blob", "sha": "w1" },
            { "path": "CODEOWNERS", "type": "blob", "sha": "c2" },
        ] }));
        check(&st).await;
        let f = flagged(&st);
        assert!(f.len() == 1 && f[0].checked.many, "flagged");
        assert_eq!(f[0].checked.key, "many-develop");
    }

    /// `commit`'s tree, with `.github/` at tree `dot` holding these blobs (path under `.github/`, sha); none for no `.github`.
    fn tree_of(fake: &crate::github::tests::Fake, commit: &str, dot: &str, blobs: &[(&str, &str)]) {
        let mut root = vec![json!({ "path": "src", "type": "tree", "sha": "s1" })];
        if !blobs.is_empty() {
            root.push(json!({ "path": ".github", "type": "tree", "sha": dot }));
            let tree: Vec<Value> = blobs.iter().map(|(p, s)| json!({ "path": p, "type": "blob", "sha": s })).collect();
            fake.route("GET", &format!("/repos/octo/web/git/trees/{dot}?recursive=1"), 200, json!({ "tree": tree }));
        }
        fake.route("GET", &format!("/repos/octo/web/git/trees/{commit}"), 200, json!({ "tree": root }));
    }

    /// #1103 (Security L2 on #1102): an orphan branch `pages` adding a workflow has no compare with the default
    /// branch (404), and is flagged by its trees; the default branch's own workflow, unchanged, isn't listed.
    #[tokio::test]
    async fn an_orphan_branch_adding_a_workflow_is_flagged_by_its_trees() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let s = sha('a');
        clone_with(&st, "web", "octo/web", &[("pages", &pushed(&"0".repeat(40), &s, 5))]);
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{s}"), 404, json!({ "message": "No common ancestor between develop and pages." }));
        tree_of(&fake, "develop", "g1", &[("workflows/ci.yml", "w1")]);
        tree_of(&fake, &s, "g2", &[("workflows/ci.yml", "w1"), ("workflows/evil.yml", "e1")]);
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        let f = flagged(&st);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].checked.branch.as_str(), f[0].checked.files.clone()), ("pages", vec![".github/workflows/evil.yml".to_string()]));
    }

    /// #1103: an orphan branch with no `.github` isn't flagged: the default branch's workflows it doesn't have
    /// aren't ones it removed.
    #[tokio::test]
    async fn an_orphan_branch_with_no_github_folder_isnt_flagged() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let s = sha('a');
        clone_with(&st, "web", "octo/web", &[("pages", &pushed(&"0".repeat(40), &s, 5))]);
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{s}"), 404, json!({ "message": "No common ancestor between develop and pages." }));
        tree_of(&fake, "develop", "g1", &[("workflows/ci.yml", "w1")]);
        tree_of(&fake, &s, "g2", &[]);
        check(&st).await;
        assert!(flagged(&st).is_empty());
        assert!(st.db.has_workflow_push("octo/web", &s).unwrap(), "kept as changing nothing");
        assert_eq!(fake.seen(&format!("/repos/octo/web/git/trees/{s}")).len(), 1, "its tree was read");
    }

    /// #1071 (Reviewer and Security on #1091): a remote named `.` would read every remote's reflogs: left out.
    #[test]
    fn a_remote_named_dot_is_left_out() {
        let st = crate::tasks::tests::state();
        let clone = clone_with(&st, "web", "octo/web", &[]);
        add_remote(&clone, ".", "octo/other", None, &[]);
        add_remote(&clone, "..", "octo/other", None, &[]);
        assert_eq!(remotes_of(&clone), [("origin".to_string(), "octo/web".to_string())]);
    }

    /// #1071 (Security on #1091): a clone whose `origin` isn't on GitHub is still read for its remotes that are.
    #[tokio::test]
    async fn a_clone_whose_origin_isnt_on_github_is_read_for_its_github_remotes() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let s = sha('a');
        let clone = clone_with(&st, "web", "octo/web", &[]);
        std::fs::write(clone.join(".git/config"), "[remote \"origin\"]\n\turl = https://gitlab.com/octo/web.git\n").unwrap();
        add_remote(&clone, "gh", "octo/web", Some("main"), &[("feat/ci", &pushed(&"0".repeat(40), &s, 5))]);
        fake.route("GET", &format!("/repos/octo/web/compare/main...{s}"), 200, workflow("ci.yml"));
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        assert_eq!(flagged(&st).into_iter().map(|f| (f.repo, f.checked.branch)).collect::<Vec<_>>(), [("octo/web".to_string(), "feat/ci".to_string())]);
    }

    /// #1071 (Reviewer on #1077): pushes whose compare keeps failing (a 403 that isn't a rate limit) are tried after the
    /// ones never tried, so they can't use up the per-poll compares and hold the others up.
    #[tokio::test]
    async fn pushes_that_keep_failing_dont_starve_the_others() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let failing: Vec<String> = (0..COMPARES_PER_POLL).map(|i| format!("{:040x}", i + 1)).collect();
        let good = sha('e');
        // The good push is older and last in the reflog.
        let log: String = failing.iter().map(|s| pushed(&"0".repeat(40), s, 5)).chain([pushed(&"0".repeat(40), &good, 30)]).collect();
        clone_with(&st, "web", "octo/web", &[("x", &log)]);
        for s in &failing {
            fake.route("GET", &format!("/repos/octo/web/compare/develop...{s}"), 403, json!({ "message": "Resource protected by organization SAML enforcement." }));
        }
        fake.route("GET", &format!("/repos/octo/web/compare/develop...{good}"), 200, workflow("ci.yml"));
        fake.route("GET", &format!("/repos/octo/web/actions/runs?head_sha={good}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        check(&st).await;
        check(&st).await;
        assert_eq!(fake.seen(&format!("/repos/octo/web/compare/develop...{good}")).len(), 1);
        assert_eq!(flagged(&st).len(), 1);
        assert!(failing.iter().all(|s| !st.db.has_workflow_push("octo/web", s).unwrap()), "the 403s are still tried again");
    }

    /// #1071 (security L5 on #1077): a PR item's dismissal prunes the pushes of the same change in that PR's repo
    /// only: the same change pushed in another repo, never dismissed, stays.
    #[tokio::test]
    async fn a_prs_dismissal_prunes_only_its_own_repos_push() {
        let st = state_with_token();
        let fake = own_fake(&st);
        let (a, b) = (sha('a'), sha('b'));
        clone_with(&st, "web", "octo/web", &[("x", &pushed(&"0".repeat(40), &a, 5))]);
        clone_with(&st, "api", "octo/api", &[("x", &pushed(&"0".repeat(40), &b, 5))]);
        for (repo, s) in [("octo/web", &a), ("octo/api", &b)] {
            fake.route("GET", &format!("/repos/{repo}/compare/develop...{s}"), 200, workflow("ci.yml"));
            fake.route("GET", &format!("/repos/{repo}/actions/runs?head_sha={s}&per_page=30"), 200, json!({ "workflow_runs": [] }));
        }
        check(&st).await;
        let f = flagged(&st);
        assert!(f.len() == 2 && f[0].checked.key == f[1].checked.key, "the same change in both repos");
        st.db.save_pull_request(&crate::db::PullRequest { id: "web-pr".into(), agent_id: "a".into(), slug: "octo/web".into(), number: 7, ..Default::default() }).unwrap();
        st.db.dismiss_needs_you(&format!("pr_workflows:web-pr:{}", f[0].checked.key)).unwrap();
        let old = (Utc::now() - Duration::days(31)).to_rfc3339();
        st.db.conn().execute("UPDATE needs_you_dismissed SET dismissed_at = ?1", [&old]).unwrap();
        st.db.dismissed_needs_you().unwrap();
        let left: Vec<String> = flagged(&st).into_iter().map(|f| f.repo).collect();
        assert_eq!(left, ["octo/api"]);
    }
}
