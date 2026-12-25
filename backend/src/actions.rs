//! GitHub Actions minutes: how long the workflow runs of a branch took, each job rounded up to the minute as
//! GitHub bills it. A Delivery keeps its branch's runs, so its card and its done summary say what it spent.
//!
//! Each Billing account (the org or account that owns a repo) has its month too: the sum of its private repos Loft
//! knows, weighted as GitHub uses up Included usage (each job by its runner's price, [`RUNNER_PRICES`]), or the org's own billed minutes when
//! the token may read them (`admin:org`), against its Included usage in Linux minutes: the plan GitHub says when the
//! token may read it (`admin:org` for an org the user owns, `read:user` for the user's own account), else the one the
//! user picked in Settings, else Free. A month or plan not read from GitHub is an estimate. It resets at 00:00 UTC on the 1st. Reaching 70%, 90% and 100% of it is a Needs you item each, once
//! a month, for every Billing account with a private repo, its plan picked or presumed.

use crate::api::{ApiResult, bad};
use crate::state::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use chrono::{DateTime, Datelike, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Runs and jobs per page, GitHub's most.
const PER_PAGE: usize = 100;

/// Pages read at most from one listing: 1,000 runs, or jobs in one run.
const MAX_PAGES: usize = 10;

/// What one workflow run took, as a Delivery keeps it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct RunMinutes {
    /// The run's attempt when it was read: a rerun is read again.
    pub attempt: u32,
    /// Its jobs' minutes, every attempt's, each finished job rounded up.
    pub minutes: u32,
    /// The run had completed: it isn't read again until a rerun.
    pub done: bool,
    /// `minutes` as they use up a Billing account's Included usage, in Linux minutes: each job's times its runner's
    /// [`job_weight`], the run's sum rounded to the minute.
    #[serde(default)]
    pub weighted: u32,
}

/// The total of `runs`: the time their jobs took.
pub fn total(runs: &BTreeMap<String, RunMinutes>) -> u32 {
    runs.values().map(|r| r.minutes).sum()
}

/// The weighted total of `runs`: what they used up of their Billing account's Included usage.
pub fn weighted_total(runs: &BTreeMap<String, RunMinutes>) -> u32 {
    runs.values().map(|r| r.weighted).sum()
}

/// What a minute of each GitHub-hosted runner costs, in dollars, by the start of a label that picks it: GitHub's
/// prices on 30/11/2026 (docs.github.com/en/billing/reference/actions-runner-pricing). A job none of them matches
/// runs on Linux, at [`LINUX_DOLLARS_PER_MINUTE`].
pub const RUNNER_PRICES: [(&str, f64); 2] = [("macos", 0.062), ("windows", 0.010)];

/// How many Linux minutes of a Billing account's Included usage one minute of `job` uses up: its runner's price,
/// by its labels (see [`RUNNER_PRICES`]), over Linux's.
pub fn job_weight(job: &Value) -> f64 {
    let labels = job["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_ascii_lowercase).collect::<Vec<_>>();
    let price = RUNNER_PRICES.iter().find(|(prefix, _)| labels.iter().any(|l| l.starts_with(prefix))).map_or(LINUX_DOLLARS_PER_MINUTE, |(_, p)| *p);
    price / LINUX_DOLLARS_PER_MINUTE
}

/// The weights of [`RUNNER_PRICES`] in words: "macOS jobs count 10.3×, Windows 1.67×".
pub fn weights_text() -> String {
    let name = |prefix: &str| match prefix {
        "macos" => "macOS".to_string(),
        "windows" => "Windows".to_string(),
        other => other.to_string(),
    };
    let weights = RUNNER_PRICES.iter().enumerate().map(|(i, (prefix, price))| format!("{}{} {}×", name(prefix), if i == 0 { " jobs count" } else { "" }, three_digits(price / LINUX_DOLLARS_PER_MINUTE)));
    weights.collect::<Vec<_>>().join(", ")
}

/// `x` to three significant digits, without trailing zeros: 10.3, 1.67, 2.
fn three_digits(x: f64) -> String {
    let decimals = if x >= 100.0 { 0 } else if x >= 10.0 { 1 } else { 2 };
    let s = format!("{x:.decimals$}");
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s }
}

/// The minutes GitHub bills for `job`: its time rounded up to the minute. A skipped job, one still running and one
/// on a self-hosted runner cost none.
pub fn job_minutes(job: &Value) -> u32 {
    if job["conclusion"] == "skipped" || job["labels"].as_array().is_some_and(|l| l.iter().any(|x| x == "self-hosted")) {
        return 0;
    }
    let at = |k: &str| job[k].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok());
    let (Some(start), Some(end)) = (at("started_at"), at("completed_at")) else { return 0 };
    let secs = end.signed_duration_since(start).num_seconds().max(0);
    u32::try_from((secs + 59) / 60).unwrap_or(u32::MAX)
}

/// The workflow runs of `branch` on `repo` created since `since` (RFC 3339), with what each took: `known`, with the
/// runs read now added or replaced. A completed run `known` has at the same attempt isn't read again, and a run
/// GitHub no longer lists keeps what it took.
pub async fn of_branch(state: &AppState, repo: &str, branch: &str, since: &str, known: &BTreeMap<String, RunMinutes>) -> anyhow::Result<BTreeMap<String, RunMinutes>> {
    of_runs(state, repo, &format!("branch={}&", encode(branch)), since, known).await
}

/// [`of_branch`] for the runs `filter` (`key=value&`, or empty for all of them) lists.
async fn of_runs(state: &AppState, repo: &str, filter: &str, since: &str, known: &BTreeMap<String, RunMinutes>) -> anyhow::Result<BTreeMap<String, RunMinutes>> {
    let mut out = known.clone();
    let created = since.get(..10).map(|day| format!("created=%3E%3D{day}&")).unwrap_or_default();
    for page in 1..=MAX_PAGES {
        let v = crate::github::get(state, &format!("/repos/{repo}/actions/runs?{filter}{created}per_page={PER_PAGE}&page={page}")).await?;
        let runs = v["workflow_runs"].as_array().cloned().unwrap_or_default();
        for r in &runs {
            let Some(id) = r["id"].as_i64() else { continue };
            let attempt = r["run_attempt"].as_u64().and_then(|a| u32::try_from(a).ok()).unwrap_or(1);
            if known.get(&id.to_string()).is_some_and(|k| k.done && k.attempt == attempt) {
                continue;
            }
            let (minutes, weighted) = run_minutes(state, repo, id).await?;
            out.insert(id.to_string(), RunMinutes { attempt, minutes, done: r["status"] == "completed", weighted });
        }
        let listed = v["total_count"].as_u64().map_or(usize::MAX, |n| n as usize);
        if runs.len() < PER_PAGE || page * PER_PAGE >= listed {
            break;
        }
    }
    Ok(out)
}

/// The minutes of run `id`'s jobs, every attempt's, and weighted (see [`job_weight`]).
async fn run_minutes(state: &AppState, repo: &str, id: i64) -> anyhow::Result<(u32, u32)> {
    let (mut minutes, mut weighted) = (0, 0.0);
    for page in 1..=MAX_PAGES {
        let v = crate::github::get(state, &format!("/repos/{repo}/actions/runs/{id}/jobs?filter=all&per_page={PER_PAGE}&page={page}")).await?;
        let jobs = v["jobs"].as_array().cloned().unwrap_or_default();
        minutes += jobs.iter().map(job_minutes).sum::<u32>();
        weighted += jobs.iter().map(|j| f64::from(job_minutes(j)) * job_weight(j)).sum::<f64>();
        let listed = v["total_count"].as_u64().map_or(usize::MAX, |n| n as usize);
        if jobs.len() < PER_PAGE || page * PER_PAGE >= listed {
            break;
        }
    }
    Ok((minutes, weighted.round() as u32))
}

// ---- Each Billing account's month, against its Included usage ----

/// How often each repo's month, and each org's billing, is read again.
const MONTH_EVERY: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// How long a repo's own facts (private or not, whose) are kept before they're read again.
const META_HOURS: i64 = 6;

/// How far back from the last read the next one lists runs: GitHub lists a run by the day it was created, and one
/// queued and run for longer than this isn't read again. A rerun of an older run isn't either.
const OVERLAP_DAYS: i64 = 2;

/// The warning lines, in percent of a Billing account's Included usage.
pub const LINES: [u32; 3] = [70, 90, 100];

/// The most minutes of an `other` plan.
const MAX_MINUTES: u64 = 1_000_000;

/// What lets Loft's token read a Billing account's plan and minutes: `admin:org` (on an org the user owns) and
/// `read:user`.
pub const ESTIMATE_COMMAND: &str = "gh auth refresh -s admin:org,read:user";

/// What a minute of GitHub's standard Linux runner costs, in dollars: Loft shows Included usage, a dollar amount on
/// GitHub, as these minutes.
pub const LINUX_DOLLARS_PER_MINUTE: f64 = 0.006;

/// `minutes` of the Linux runner in dollars, to the cent.
pub fn dollars(minutes: u32) -> f64 {
    (f64::from(minutes) * LINUX_DOLLARS_PER_MINUTE * 100.0).round() / 100.0
}

/// A Billing account's GitHub plan, which sets its Included usage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "name")]
pub enum Plan {
    /// US$12.
    Free,
    /// Team or Pro: US$18.
    Team,
    /// US$300.
    Enterprise,
    /// Any other Included usage, in Linux minutes.
    Other { minutes: u32 },
}

impl Plan {
    /// Its Included usage in Linux minutes.
    pub fn minutes(self) -> u32 {
        match self {
            Plan::Free => 2_000,
            Plan::Team => 3_000,
            Plan::Enterprise => 50_000,
            Plan::Other { minutes } => minutes,
        }
    }

    /// The plan of GitHub's `plan.name`: none for a name Loft doesn't know.
    pub fn named(name: &str) -> Option<Plan> {
        match name.to_ascii_lowercase().as_str() {
            "free" => Some(Plan::Free),
            "pro" | "team" => Some(Plan::Team),
            "enterprise" => Some(Plan::Enterprise),
            _ => None,
        }
    }

    /// Its name in the API.
    pub fn name(self) -> &'static str {
        match self {
            Plan::Free => "free",
            Plan::Team => "team",
            Plan::Enterprise => "enterprise",
            Plan::Other { .. } => "other",
        }
    }
}

/// A repo's Actions minutes in a month, as Loft keeps it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepoMonth {
    /// Only a private repo's minutes are billed, so a public one's runs aren't read.
    #[serde(default)]
    pub private: bool,
    /// Its owner's kind on GitHub: `Organization` or `User`.
    #[serde(default)]
    pub owner_type: String,
    /// When `private` and `owner_type` were read (RFC 3339).
    #[serde(default)]
    pub meta_at: String,
    /// The month's runs, by id.
    #[serde(default)]
    pub runs: BTreeMap<String, RunMinutes>,
    /// When its runs were last read (RFC 3339), empty before the first read.
    #[serde(default)]
    pub read_at: String,
}

/// What Loft keeps of a Billing account: the plan the user picked, the org's billed minutes, and the lines reached.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Account {
    /// None picked: Free is presumed.
    #[serde(default)]
    pub plan: Option<Plan>,
    /// The minutes a month the user typed before plans: read as an `other` plan of as many, and no longer saved.
    #[serde(default, skip_serializing)]
    quota: Option<u32>,
    /// The org's minutes as GitHub bills them, read when the token may (`admin:org`).
    #[serde(default)]
    pub billed: Option<Billed>,
    /// Its plan as GitHub says, read when the token may: it comes before the one picked.
    #[serde(default)]
    pub github_plan: Option<Plan>,
    /// The org's Actions budget on GitHub, read when the token may (an org admin or billing manager).
    #[serde(default)]
    pub budget: Option<Budget>,
    /// The org's public repos on GitHub, as lowercase `org/name`: kept `META_HOURS`, as a repo's own facts are.
    #[serde(default)]
    pub public: BTreeSet<String>,
    /// When `public` was read (RFC 3339), empty before the first read.
    #[serde(default)]
    pub public_at: String,
    /// `YYYY-MM:<line>` -> when the month's minutes first reached that line of the Included usage (RFC 3339).
    #[serde(default)]
    pub crossed: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Billed {
    pub month: String,
    pub minutes: u32,
}

/// An org's Actions budget on GitHub: what happens once the Included usage is used up.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Budget {
    /// `prevent_further_usage`: GitHub stops running jobs at the budget.
    pub stops: bool,
    /// The budget in whole dollars: what GitHub charges at most past the Included usage.
    pub dollars: u32,
}

/// Where a Billing account's plan comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanSource {
    /// Read from GitHub.
    Github,
    /// Picked by the user.
    Chosen,
    /// Neither: Free.
    Presumed,
}

impl PlanSource {
    /// Its name in the API.
    pub fn name(self) -> &'static str {
        match self {
            PlanSource::Github => "github",
            PlanSource::Chosen => "chosen",
            PlanSource::Presumed => "presumed",
        }
    }
}

/// A Billing account's month: its minutes, where they come from, and its Included usage.
#[derive(Debug, Clone)]
pub struct AccountMonth {
    pub account: String,
    /// `Organization` or `User`; empty when no repo of it was read yet.
    pub kind: String,
    /// The month's minutes: `billed` when GitHub gave the org's own, else the sum of its private repos.
    pub minutes: u32,
    pub billed: bool,
    /// Its repos read this month: (`owner/repo`, minutes, private).
    pub repos: Vec<(String, u32, bool)>,
    /// The plan its Included usage comes from: GitHub's, else the one the user picked, else Free.
    pub plan: Plan,
    pub source: PlanSource,
    /// An org's Actions budget, when the token may read it and there is one.
    pub budget: Option<Budget>,
    pub crossed: BTreeMap<String, String>,
}

impl AccountMonth {
    /// Its minutes or its plan weren't read from GitHub.
    pub fn estimate(&self) -> bool {
        !self.billed || self.source != PlanSource::Github
    }

    fn new(account: &str) -> Self {
        AccountMonth { account: account.to_string(), kind: String::new(), minutes: 0, billed: false, repos: vec![], plan: Plan::Free, source: PlanSource::Presumed, budget: None, crossed: BTreeMap::new() }
    }
}

/// The month `now` is in, `YYYY-MM`, as GitHub bills it (UTC).
pub fn month_of(now: DateTime<Utc>) -> String {
    now.format("%Y-%m").to_string()
}

fn month_start(now: DateTime<Utc>) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0).single().unwrap_or(now)
}

/// When the Included usage resets after `now`: 00:00 UTC on the 1st of the next month.
pub fn next_reset(now: DateTime<Utc>) -> DateTime<Utc> {
    let (year, month) = if now.month() == 12 { (now.year() + 1, 1) } else { (now.year(), now.month() + 1) };
    Utc.with_ymd_and_hms(year, month, 1, 0, 0, 0).single().unwrap_or(now)
}

/// The Billing account of `repo`: its owner on GitHub.
fn account_of(repo: &str) -> &str {
    repo.split('/').next().unwrap_or(repo)
}

fn at(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&Utc))
}

/// `minutes` reached `line` percent of `included` minutes.
fn reached(minutes: u32, included: u32, line: u32) -> bool {
    u64::from(minutes) * 100 >= u64::from(included) * u64::from(line)
}

/// What was read of `repo` in `month`.
pub fn repo_month(state: &AppState, repo: &str, month: &str) -> Option<RepoMonth> {
    state.db.actions_month(repo, month).ok().flatten().and_then(|d| serde_json::from_str(&d).ok())
}

/// The Billing accounts Loft keeps, a quota saved before plans read as the `other` plan.
fn accounts(state: &AppState) -> BTreeMap<String, Account> {
    state
        .db
        .actions_owners()
        .unwrap_or_default()
        .into_iter()
        .map(|(name, d)| {
            let mut a: Account = serde_json::from_str(&d).unwrap_or_default();
            if let Some(minutes) = a.quota.take().filter(|&m| m > 0) {
                a.plan = a.plan.or(Some(Plan::Other { minutes }));
            }
            (name, a)
        })
        .collect()
}

fn save_account(state: &AppState, name: &str, a: &Account) {
    if let Err(e) = serde_json::to_string(a).map_err(anyhow::Error::from).and_then(|d| state.db.save_actions_owner(name, &d)) {
        tracing::warn!("actions: saving Billing account {name}: {e}");
    }
}

/// Each Billing account's month at `now`: those of the repos read this month, and those with a plan read or picked.
pub fn months(state: &AppState, now: DateTime<Utc>) -> Vec<AccountMonth> {
    let month = month_of(now);
    let saved = accounts(state);
    let mut by: BTreeMap<String, AccountMonth> = BTreeMap::new();
    for (repo, data) in state.db.actions_months(&month).unwrap_or_default() {
        let Ok(m) = serde_json::from_str::<RepoMonth>(&data) else { continue };
        let name = account_of(&repo);
        let a = by.entry(name.to_string()).or_insert_with(|| AccountMonth::new(name));
        let minutes = if m.private { weighted_total(&m.runs) } else { 0 };
        if m.private {
            a.minutes += minutes;
        }
        if !m.owner_type.is_empty() {
            a.kind = m.owner_type.clone();
        }
        a.repos.push((repo, minutes, m.private));
    }
    for (name, a) in &saved {
        if a.plan.is_some() || a.github_plan.is_some() {
            by.entry(name.clone()).or_insert_with(|| AccountMonth::new(name));
        }
    }
    by.into_values()
        .map(|mut u| {
            if let Some(a) = saved.get(&u.account) {
                if let Some(b) = a.billed.as_ref().filter(|b| b.month == month && u.kind == "Organization") {
                    (u.minutes, u.billed) = (b.minutes, true);
                }
                if let Some(plan) = a.github_plan {
                    (u.plan, u.source) = (plan, PlanSource::Github);
                } else if let Some(plan) = a.plan {
                    (u.plan, u.source) = (plan, PlanSource::Chosen);
                }
                u.budget = a.budget.filter(|_| u.kind == "Organization");
                u.crossed = a.crossed.clone();
            }
            u
        })
        .collect()
}

/// The repos Loft knows on GitHub: its projects' `origin`s.
async fn known_repos(state: &AppState) -> BTreeSet<String> {
    crate::repos::list(state, false).await.into_iter().filter_map(|r| r.github).collect()
}

/// `key` wasn't read in the last `MONTH_EVERY`; it counts as read now.
fn due(state: &AppState, key: &str) -> bool {
    let mut rt = state.rt.lock().unwrap();
    let due = rt.actions_month_read.get(key).is_none_or(|t| t.elapsed() >= MONTH_EVERY);
    if due {
        rt.actions_month_read.insert(key.to_string(), std::time::Instant::now());
    }
    due
}

/// Reads the month of each repo Loft knows, and each Billing account's plan and org's billing and Actions budget, every `MONTH_EVERY`,
/// then notes the lines of Included usage reached.
pub async fn poller(state: AppState) {
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(60));
    crate::github::as_source("actions", async {
        loop {
            tick.tick().await;
            follow(&state, Utc::now()).await;
        }
    })
    .await
}

/// One tick of [`poller`], as at `now`.
pub(crate) async fn follow(state: &AppState, now: DateTime<Utc>) {
    let month = month_of(now);
    // Each org, with whether it has a private repo (only those have billing to read).
    let mut orgs: BTreeMap<String, bool> = BTreeMap::new();
    let mut users = BTreeSet::new();
    for repo in known_repos(state).await {
        if due(state, &repo)
            && let Err(e) = read_repo(state, &repo, now).await
            && !crate::github::is_paused(&e)
            && !crate::github::is_gone(&e)
        {
            tracing::warn!("actions: {repo}: {e}");
        }
        match repo_month(state, &repo, &month) {
            Some(m) if m.owner_type == "Organization" => {
                *orgs.entry(account_of(&repo).to_string()).or_default() |= m.private;
            }
            Some(m) if m.owner_type == "User" => {
                users.insert(account_of(&repo).to_string());
            }
            _ => {}
        }
    }
    for (org, private) in orgs {
        if due(state, &format!("org:{org}")) {
            if let Some(v) = plan_answer(state, &org, &format!("/orgs/{org}")).await {
                keep_plan(state, &org, plan_of(&v));
            }
            if private {
                read_billed(state, &org, now).await;
                read_budget(state, &org).await;
            }
        }
    }
    if !users.is_empty()
        && due(state, "user")
        && let Some(me) = plan_answer(state, "the signed-in account", "/user").await
    {
        // GitHub gives only the signed-in account's plan.
        for user in users {
            let mine = me["login"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(&user));
            keep_plan(state, &user, if mine { plan_of(&me) } else { None });
        }
    }
    note_crossed(state, now);
}

/// Reads `repo`'s runs this month since a little before its last read, and its own facts when they're old.
async fn read_repo(state: &AppState, repo: &str, now: DateTime<Utc>) -> anyhow::Result<()> {
    let month = month_of(now);
    let mut m = repo_month(state, repo, &month).unwrap_or_default();
    if at(&m.meta_at).is_none_or(|t| now - t >= chrono::Duration::hours(META_HOURS)) {
        let r = crate::github::get(state, &format!("/repos/{repo}")).await?;
        m.private = r["private"].as_bool().unwrap_or(false);
        m.owner_type = r["owner"]["type"].as_str().unwrap_or_default().to_string();
        m.meta_at = now.to_rfc3339();
    }
    if m.private {
        let since = at(&m.read_at).map_or(month_start(now), |t| (t - chrono::Duration::days(OVERLAP_DAYS)).max(month_start(now)));
        m.runs = of_runs(state, repo, "", &since.to_rfc3339(), &m.runs).await?;
    }
    m.read_at = now.to_rfc3339();
    state.db.save_actions_month(repo, &month, &serde_json::to_string(&m)?)?;
    Ok(())
}

/// GitHub turned the request down for good: the token may not read it, or it isn't there.
fn refused(e: &anyhow::Error) -> bool {
    let m = e.to_string();
    crate::github::is_gone(e) || ((m.starts_with("GitHub 403") || m.starts_with("GitHub 401")) && !m.contains("rate limit"))
}

/// GitHub's answer at `path` (`/orgs/{org}` or `/user`) to read `whose` plan from: null when the token may not read
/// it, none on any other error, so the plan read before stays.
async fn plan_answer(state: &AppState, whose: &str, path: &str) -> Option<Value> {
    match crate::github::get(state, path).await {
        Ok(v) => Some(v),
        Err(e) if refused(&e) => Some(Value::Null),
        Err(e) => {
            if !crate::github::is_paused(&e) {
                tracing::warn!("actions: plan of {whose}: {e}");
            }
            None
        }
    }
}

/// The plan GitHub's answer names: none without one (the token lacks the scope) or with a name Loft doesn't know.
fn plan_of(v: &Value) -> Option<Plan> {
    v["plan"]["name"].as_str().and_then(Plan::named)
}

/// Keeps `plan` as Billing account `account`'s plan read from GitHub.
fn keep_plan(state: &AppState, account: &str, plan: Option<Plan>) {
    let mut a = accounts(state).remove(account).unwrap_or_default();
    if a.github_plan != plan {
        a.github_plan = plan;
        save_account(state, account, &a);
    }
}

/// Reads `org`'s billed minutes this month: kept when the token may read them, dropped when it may not, and left as
/// they were on any other error.
async fn read_billed(state: &AppState, org: &str, now: DateTime<Utc>) {
    let got = billed_minutes(state, org, now).await;
    let mut a = accounts(state).remove(org).unwrap_or_default();
    a.billed = match got {
        Ok(minutes) => minutes.map(|minutes| Billed { month: month_of(now), minutes }),
        Err(e) => {
            if !crate::github::is_paused(&e) {
                tracing::warn!("actions: billing of {org}: {e}");
            }
            return;
        }
    };
    save_account(state, org, &a);
}

/// What `org`'s Actions minutes took off its Included usage this month, in minutes of the Linux runner: the discount
/// of all but its public repos (Loft's projects or not), whose standard runners are free and don't draw from the
/// Included usage. GitHub's usage summary gives it when the org has no public repo, else its usage report, which
/// names each item's repo. None when the token may not read the org's billing.
async fn billed_minutes(state: &AppState, org: &str, now: DateTime<Utc>) -> anyhow::Result<Option<u32>> {
    let month = format!("year={}&month={}", now.year(), now.month());
    let discount = async {
        let public = public_repos(state, org, now).await?;
        if public.is_empty() {
            return anyhow::Ok(discount(&crate::github::get(state, &format!("/organizations/{org}/settings/billing/usage/summary?{month}&product=actions")).await?));
        }
        let report = crate::github::get(state, &format!("/organizations/{org}/settings/billing/usage?{month}")).await?;
        anyhow::Ok(discount_of(&report, |i| !i["repositoryName"].as_str().is_some_and(|r| public.contains(&full_name(org, r)))))
    };
    match discount.await {
        Ok(dollars) => Ok(Some(u32::try_from((dollars.max(0.0) / LINUX_DOLLARS_PER_MINUTE).round() as u64).unwrap_or(u32::MAX))),
        Err(e) if refused(&e) => Ok(None),
        Err(e) => Err(e),
    }
}

/// `org`'s public repos on GitHub, as lowercase `org/name`: listed again only once those kept are `META_HOURS` old.
async fn public_repos(state: &AppState, org: &str, now: DateTime<Utc>) -> anyhow::Result<BTreeSet<String>> {
    let a = accounts(state).remove(org).unwrap_or_default();
    if at(&a.public_at).is_some_and(|t| now - t < chrono::Duration::hours(META_HOURS)) {
        return Ok(a.public);
    }
    let mut public = BTreeSet::new();
    for page in 1..=100 {
        let v = crate::github::get(state, &format!("/orgs/{org}/repos?type=public&per_page=100&page={page}")).await?;
        let repos = v.as_array().map(Vec::as_slice).unwrap_or_default();
        public.extend(repos.iter().filter_map(|r| r["name"].as_str()).map(|r| full_name(org, r)));
        if repos.len() < 100 {
            break;
        }
    }
    // Loaded again: a plan picked or a line noted while the pages were read stays.
    let mut a = accounts(state).remove(org).unwrap_or_default();
    (a.public, a.public_at) = (public.clone(), now.to_rfc3339());
    save_account(state, org, &a);
    Ok(public)
}

/// `repo` (`org/name` or a bare name) as lowercase `org/name`.
fn full_name(org: &str, repo: &str) -> String {
    if repo.contains('/') { repo.to_lowercase() } else { format!("{org}/{repo}").to_lowercase() }
}

/// Reads `org`'s Actions budget: kept when the token may read the org's budgets, dropped when it may not or none is
/// for Actions, and left as it was on any other error.
async fn read_budget(state: &AppState, org: &str) {
    let got = actions_budget(state, org).await;
    let mut a = accounts(state).remove(org).unwrap_or_default();
    let budget = match got {
        Ok(b) => b,
        Err(e) => {
            if !crate::github::is_paused(&e) {
                tracing::warn!("actions: budgets of {org}: {e}");
            }
            return;
        }
    };
    if a.budget != budget {
        a.budget = budget;
        save_account(state, org, &a);
    }
}

/// `org`'s budget for all of its Actions (not one SKU's, a repo's or a cost center's): none when there is none or the
/// token may not read its budgets.
async fn actions_budget(state: &AppState, org: &str) -> anyhow::Result<Option<Budget>> {
    let is = |b: &Value, k: &str, want: &str| b[k].as_str().is_none_or(|s| s.eq_ignore_ascii_case(want));
    for page in 1..=10 {
        let v = match crate::github::get(state, &format!("/organizations/{org}/settings/billing/budgets?per_page=100&page={page}")).await {
            Ok(v) => v,
            Err(e) if refused(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        let budgets = v["budgets"].as_array().map(Vec::as_slice).unwrap_or_default();
        let found = budgets.iter().find(|b| {
            b["budget_product_sku"].as_str().is_some_and(|s| s.eq_ignore_ascii_case("actions")) && is(b, "budget_type", "ProductPricing") && is(b, "budget_scope", "organization")
        });
        if let Some(b) = found {
            let dollars = b["budget_amount"].as_f64().unwrap_or(0.0).max(0.0).round();
            return Ok(Some(Budget { stops: b["prevent_further_usage"].as_bool().unwrap_or(false), dollars: u32::try_from(dollars as u64).unwrap_or(u32::MAX) }));
        }
        if v["has_next_page"].as_bool() != Some(true) {
            break;
        }
    }
    Ok(None)
}

/// The dollars a usage summary took off the Included usage for Actions minutes (not storage).
fn discount(summary: &Value) -> f64 {
    discount_of(summary, |_| true)
}

/// The dollars the items of a usage summary or report that `keep` took off the Included usage for Actions minutes.
fn discount_of(usage: &Value, keep: impl Fn(&Value) -> bool) -> f64 {
    let is = |i: &Value, k: &str, want: &str| i[k].as_str().is_some_and(|s| s.eq_ignore_ascii_case(want));
    let items = usage["usageItems"].as_array().map(Vec::as_slice).unwrap_or_default();
    items.iter().filter(|i| is(i, "product", "actions") && is(i, "unitType", "minutes") && keep(i)).filter_map(|i| i["discountAmount"].as_f64()).sum()
}

/// Notes when each Billing account's month first reached each line of its Included usage, picked or presumed, and
/// forgets the lines of other months.
pub(crate) fn note_crossed(state: &AppState, now: DateTime<Utc>) {
    let month = month_of(now);
    for u in months(state, now) {
        let mut a = accounts(state).remove(&u.account).unwrap_or_default();
        let before = a.crossed.clone();
        a.crossed.retain(|k, _| k.starts_with(&format!("{month}:")));
        for line in LINES.into_iter().filter(|&l| reached(u.minutes, u.plan.minutes(), l)) {
            a.crossed.entry(format!("{month}:{line}")).or_insert_with(|| now.to_rfc3339());
        }
        if a.crossed != before {
            save_account(state, &u.account, &a);
        }
    }
}

/// A Billing account over a line of its Included usage this month, for Needs you.
pub struct Warning {
    pub account: String,
    pub month: String,
    pub line: u32,
    pub minutes: u32,
    /// The Included usage, in Linux minutes.
    pub included: u32,
    pub billed: bool,
    /// Its minutes or its plan weren't read from GitHub.
    pub estimate: bool,
    /// The org's Actions budget: what happens once the Included usage is used up.
    pub budget: Option<Budget>,
    /// When the month's minutes reached the line.
    pub at: String,
    /// The Billing account's billing page on GitHub.
    pub billing_url: String,
}

/// The billing page on GitHub of Billing account `account` of `kind`: an org's own, or the signed-in account's.
pub fn billing_url(account: &str, kind: &str) -> String {
    if kind == "Organization" { format!("https://github.com/organizations/{account}/settings/billing") } else { "https://github.com/settings/billing".to_string() }
}

/// The Billing accounts with a private repo over a line of their Included usage, picked or presumed: the highest line
/// each reached this month and is still over.
pub fn warnings(state: &AppState, now: DateTime<Utc>) -> Vec<Warning> {
    let month = month_of(now);
    months(state, now)
        .into_iter()
        .filter(|u| u.repos.iter().any(|(_, _, private)| *private))
        .filter_map(|u| {
            let included = u.plan.minutes();
            let line = LINES.into_iter().rev().find(|&l| reached(u.minutes, included, l) && u.crossed.contains_key(&format!("{month}:{l}")))?;
            let at = u.crossed[&format!("{month}:{line}")].clone();
            let billing_url = billing_url(&u.account, &u.kind);
            let estimate = u.estimate();
            Some(Warning { account: u.account, month: month.clone(), line, minutes: u.minutes, included, billed: u.billed, estimate, budget: u.budget, at, billing_url })
        })
        .collect()
}

fn month_json(u: &AccountMonth, now: DateTime<Utc>) -> Value {
    json!({
        "account": u.account, "kind": u.kind, "minutes": u.minutes, "dollars": dollars(u.minutes), "source": if u.billed { "billing" } else { "repos" },
        "included": { "plan": u.plan.name(), "minutes": u.plan.minutes(), "dollars": dollars(u.plan.minutes()), "source": u.source.name() },
        "estimate": u.estimate(),
        "budget": u.budget.map(|b| json!({ "stops": b.stops, "dollars": b.dollars })),
        "resets_at": next_reset(now).to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        "repos": u.repos.iter().map(|(repo, minutes, private)| json!({ "repo": repo, "minutes": minutes, "private": private })).collect::<Vec<_>>(),
    })
}

fn months_json(state: &AppState, now: DateTime<Utc>) -> Value {
    let plans = [Plan::Free, Plan::Team, Plan::Enterprise].map(|p| json!({ "plan": p.name(), "minutes": p.minutes(), "dollars": dollars(p.minutes()) }));
    json!({
        "month": month_of(now), "accounts": months(state, now).iter().map(|u| month_json(u, now)).collect::<Vec<_>>(),
        "plans": plans, "linux_dollars_per_minute": LINUX_DOLLARS_PER_MINUTE, "weights": weights_text(),
    })
}

/// `GET /api/actions/accounts`: each Billing account's Actions minutes this month, its Included usage, where both
/// come from (`estimate` when either wasn't read from GitHub), when the Included usage resets, and an org's Actions
/// `budget` (null when none could be read): whether the CI stops or GitHub charges up to it once it's used up. With
/// the `plans` to pick (each one's Included usage), a Linux minute's price and the runners' `weights` in words.
pub async fn accounts_get(State(state): State<AppState>) -> Json<Value> {
    Json(months_json(&state, Utc::now()))
}

/// `PUT /api/actions/accounts/{account}` with `{ "plan": "free" | "team" | "enterprise" }`, `{ "plan": "other",
/// "minutes": <n> }`, or `{ "plan": null }` to presume Free again: picks the Billing account's plan. Every Billing
/// account's month after it. A plan read from GitHub comes before the pick.
pub async fn set_plan(State(state): State<AppState>, Path(account): Path<String>, Json(body): Json<Value>) -> ApiResult<Value> {
    let account = account.trim();
    // Only an account the list shows: any other name would save a row nothing ever lists or deletes.
    let now = Utc::now();
    let listed = months(&state, now).iter().any(|u| u.account == account) || known_repos(&state).await.iter().any(|r| account_of(r) == account);
    if !listed {
        return Err(bad(format!("`{account}` isn't a GitHub account or org.")));
    }
    // Only an explicit null forgets the pick: a body without `plan` (an old `{ "quota": n }`) is a mistake.
    let plan = match body.get("plan").map(Value::as_str) {
        Some(None) if body["plan"].is_null() => None,
        Some(Some("free")) => Some(Plan::Free),
        Some(Some("team")) => Some(Plan::Team),
        Some(Some("enterprise")) => Some(Plan::Enterprise),
        Some(Some("other")) => match body["minutes"].as_u64() {
            Some(n) if (1..=MAX_MINUTES).contains(&n) => u32::try_from(n).ok().map(|minutes| Plan::Other { minutes }),
            _ => return Err(bad("An `other` plan's Included usage is a whole number of minutes, from 1 to 1,000,000.")),
        },
        _ => return Err(bad("The plan is `free`, `team`, `enterprise`, `other` with its `minutes`, or null to presume Free.")),
    };
    let mut a = accounts(&state).remove(account).unwrap_or_default();
    a.plan = plan;
    save_account(&state, account, &a);
    note_crossed(&state, now);
    Ok(Json(months_json(&state, now)))
}

#[derive(Deserialize)]
pub struct ProjectQuery {
    project: String,
}

/// `GET /api/actions/project?project=<name>`: the project's repo minutes this month, and its Billing account's month
/// and Included usage.
pub async fn project(State(state): State<AppState>, Query(q): Query<ProjectQuery>) -> ApiResult<Value> {
    let project = crate::project_settings::known_project(&state, &q.project)?;
    let repo = match crate::repos::github_repo(&state, &project).await {
        Ok(r) => r,
        Err(why) => return Ok(Json(json!({ "project": project, "repo": null, "why": format!("{why}.") }))),
    };
    let now = Utc::now();
    let m = repo_month(&state, &repo, &month_of(now));
    let name = account_of(&repo);
    let account = months(&state, now).into_iter().find(|u| u.account == name).unwrap_or_else(|| AccountMonth::new(name));
    Ok(Json(json!({
        "project": project, "repo": repo, "month": month_of(now), "read": m.is_some(),
        "private": m.as_ref().map(|m| m.private), "minutes": m.as_ref().filter(|m| m.private).map_or(0, |m| weighted_total(&m.runs)),
        "account": month_json(&account, now),
    })))
}

/// `branch` for a query string: a branch name can hold `/`, `#`, `&` or `+`.
fn encode(branch: &str) -> String {
    branch.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_job_is_billed_rounded_up_to_the_minute() {
        let job = |start: &str, end: Value| json!({ "conclusion": "success", "started_at": start, "completed_at": end, "labels": ["ubuntu-latest"] });
        assert_eq!(job_minutes(&job("2026-11-24T10:00:00Z", json!("2026-11-24T10:00:01Z"))), 1);
        assert_eq!(job_minutes(&job("2026-11-24T10:00:00Z", json!("2026-11-24T10:01:00Z"))), 1);
        assert_eq!(job_minutes(&job("2026-11-24T10:00:00Z", json!("2026-11-24T10:01:01Z"))), 2);
        assert_eq!(job_minutes(&job("2026-11-24T10:00:00Z", json!("2026-11-24T10:00:00Z"))), 0);
        assert_eq!(job_minutes(&job("2026-11-24T10:00:00Z", Value::Null)), 0, "still running");
        let mut skipped = job("2026-11-24T10:00:00Z", json!("2026-11-24T10:00:03Z"));
        skipped["conclusion"] = json!("skipped");
        assert_eq!(job_minutes(&skipped), 0);
        let mut own = job("2026-11-24T10:00:00Z", json!("2026-11-24T10:05:00Z"));
        own["labels"] = json!(["self-hosted", "macOS"]);
        assert_eq!(job_minutes(&own), 0, "GitHub doesn't bill a self-hosted runner");
    }

    #[tokio::test]
    async fn a_billing_accounts_month_weights_macos_and_windows_jobs_by_their_runners_price() {
        let price = |prefix: &str| RUNNER_PRICES.iter().find(|(p, _)| *p == prefix).unwrap().1;
        let (mac, win) = (price("macos") / LINUX_DOLLARS_PER_MINUTE, price("windows") / LINUX_DOLLARS_PER_MINUTE);
        assert_eq!([json!(["ubuntu-latest"]), json!(["macos-14"]), json!(["macOS-latest-xlarge"]), json!(["windows-2022"]), json!(null)].iter().map(|l| job_weight(&json!({ "labels": l }))).collect::<Vec<_>>(), vec![1.0, mac, mac, win, 1.0]);
        // GitHub's prices today: macOS $0.062 a minute, Windows $0.010, against Linux's $0.006.
        assert_eq!(weights_text(), "macOS jobs count 10.3×, Windows 1.67×");
        let st = crate::tasks::tests::state();
        // Settings shows the prices, weights and plans as the API gives them, not copies of its own.
        let v = accounts_now(&st).await;
        assert_eq!((&v["linux_dollars_per_minute"], &v["weights"]), (&json!(0.006), &json!("macOS jobs count 10.3×, Windows 1.67×")));
        assert_eq!(v["plans"], json!([{ "plan": "free", "minutes": 2000, "dollars": 12.0 }, { "plan": "team", "minutes": 3000, "dollars": 18.0 }, { "plan": "enterprise", "minutes": 50000, "dollars": 300.0 }]));
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "app", Some("https://github.com/mobile/app.git"));
        let repo = "mobile/app";
        fake.route("GET", &format!("/repos/{repo}"), 200, json!({ "private": true, "owner": { "type": "User" } }));
        fake.route("GET", &format!("/repos/{repo}/actions/runs"), 200, json!({ "total_count": 1, "workflow_runs": [run(1)] }));
        let job = |secs: i64, label: &str| json!({ "conclusion": "success", "started_at": "2026-11-24T10:00:00Z", "completed_at": (chrono::DateTime::parse_from_rfc3339("2026-11-24T10:00:00Z").unwrap() + chrono::Duration::seconds(secs)).to_rfc3339(), "labels": [label] });
        let mut skipped = job(600, "windows-latest");
        skipped["conclusion"] = json!("skipped");
        let own = json!({ "conclusion": "success", "started_at": "2026-11-24T10:00:00Z", "completed_at": "2026-11-24T10:10:00Z", "labels": ["self-hosted", "macOS"] });
        // 2 min on Linux, 3 on macOS, 6 on Windows: 11 minutes of jobs, 2 + 31 + 10 of the included ones. A skipped job
        // and one on a self-hosted runner cost none, whatever their labels.
        fake.route("GET", &format!("/repos/{repo}/actions/runs/1/jobs"), 200, json!({ "total_count": 5, "jobs": [job(120, "ubuntu-latest"), job(180, "macos-14"), job(360, "windows-latest"), skipped, own] }));
        let out = of_branch(&st, repo, "spec/1-x", "2026-11-24T09:00:00Z", &BTreeMap::new()).await.unwrap();
        let weighted = (2.0 + 3.0 * mac + 6.0 * win).round() as u32;
        assert_eq!((total(&out), weighted_total(&out), weighted), (11, weighted, 43));
        follow(&st, Utc::now()).await;
        let v = accounts_now(&st).await;
        assert_eq!((&account(&v, "mobile")["minutes"], &account(&v, "mobile")["repos"][0]["minutes"]), (&json!(43), &json!(43)));
    }

    /// A finished job of a minute.
    fn minute() -> Value {
        json!({ "conclusion": "success", "started_at": "2026-11-24T10:00:00Z", "completed_at": "2026-11-24T10:01:00Z", "labels": ["ubuntu-latest"] })
    }

    /// A completed run, first attempt.
    fn run(id: i64) -> Value {
        json!({ "id": id, "run_attempt": 1, "status": "completed" })
    }

    #[tokio::test]
    async fn a_branch_over_one_page_of_runs_or_jobs_counts_every_page() {
        let st = crate::github::tests::state_with_token();
        let fake = crate::github::tests::own_fake(&st);
        let repo = "octo/many-runs";
        let runs = format!("/repos/{repo}/actions/runs");
        let jobs = |id: i64| format!("/repos/{repo}/actions/runs/{id}/jobs");
        // 130 runs over two pages; GitHub's total_count can be more than it lists, so the short page ends the listing.
        let page = |ids: std::ops::RangeInclusive<i64>| json!({ "total_count": 1000, "workflow_runs": ids.map(run).collect::<Vec<_>>() });
        fake.in_turn("GET", &runs, vec![(200, page(1..=100)), (200, page(101..=130)), (200, page(500..=500))]);
        for id in 2..=130 {
            fake.route("GET", &jobs(id), 200, json!({ "total_count": 1, "jobs": [minute()] }));
        }
        // Run 1 has 105 jobs over two pages.
        let jobs_page = |n: usize| json!({ "total_count": 105, "jobs": vec![minute(); n] });
        fake.in_turn("GET", &jobs(1), vec![(200, jobs_page(100)), (200, jobs_page(5)), (200, jobs_page(100))]);

        let out = of_branch(&st, repo, "spec/1-x", "2026-11-24T09:00:00Z", &BTreeMap::new()).await.unwrap();
        assert_eq!(out.len(), 130);
        assert_eq!(out["1"], RunMinutes { attempt: 1, minutes: 105, done: true, weighted: 105 });
        assert_eq!(total(&out), 105 + 129);
        let listed: Vec<_> = fake.seen(&format!("{runs}?")).into_iter().map(|s| s.path).collect();
        assert!(listed.len() == 2 && listed[0].ends_with("&page=1") && listed[1].ends_with("&page=2"), "{listed:?}");
        let read: Vec<_> = fake.seen(&format!("{}?", jobs(1))).into_iter().map(|s| s.path).collect();
        assert!(read.len() == 2 && read[1].ends_with("&page=2"), "{read:?}");

        // A full page that is all GitHub has ends the listing too.
        let fake = crate::github::tests::own_fake(&st);
        fake.in_turn("GET", &runs, vec![(200, json!({ "total_count": 100, "workflow_runs": (1..=100).map(run).collect::<Vec<_>>() })), (200, page(500..=500))]);
        for id in 1..=100 {
            fake.route("GET", &jobs(id), 200, json!({ "total_count": 1, "jobs": [minute()] }));
        }
        let out = of_branch(&st, repo, "spec/1-x", "2026-11-24T09:00:00Z", &BTreeMap::new()).await.unwrap();
        assert_eq!((out.len(), total(&out)), (100, 100));
        assert_eq!(fake.seen(&format!("{runs}?")).len(), 1);
    }

    // ---- Each Billing account's month (#472, #528) ----

    /// A project folder in the projects folder with this `origin`, if any.
    fn project(st: &AppState, name: &str, origin: Option<&str>) {
        let dir = st.settings.boot().projects_dir.join(name);
        assert!(dir.starts_with(std::env::temp_dir()), "tests never write into the real projects folder");
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| assert!(crate::sys::command("git").arg("-C").arg(&dir).args(args).output().unwrap().status.success());
        git(&["init", "-q"]);
        if let Some(o) = origin {
            git(&["remote", "add", "origin", o]);
        }
    }

    /// A repo on the fake: private or not, whose, and its runs this month with their jobs' seconds.
    fn repo_on(fake: &crate::github::tests::Fake, repo: &str, private: bool, kind: &str, runs: &[(i64, &[i64])]) {
        fake.route("GET", &format!("/repos/{repo}"), 200, json!({ "private": private, "owner": { "type": kind } }));
        if kind == "Organization" {
            // No public repos, unless a test lists some.
            fake.route("GET", &format!("/orgs/{}/repos", account_of(repo)), 200, json!([]));
        }
        let listed: Vec<Value> = runs.iter().map(|(id, _)| run(*id)).collect();
        fake.route("GET", &format!("/repos/{repo}/actions/runs"), 200, json!({ "total_count": listed.len(), "workflow_runs": listed }));
        for (id, secs) in runs {
            let start = chrono::DateTime::parse_from_rfc3339("2026-11-24T10:00:00Z").unwrap();
            let jobs: Vec<Value> = secs.iter().map(|s| json!({ "conclusion": "success", "started_at": start.to_rfc3339(), "completed_at": (start + chrono::Duration::seconds(*s)).to_rfc3339() })).collect();
            fake.route("GET", &format!("/repos/{repo}/actions/runs/{id}/jobs"), 200, json!({ "total_count": jobs.len(), "jobs": jobs }));
        }
    }

    async fn accounts_now(st: &AppState) -> Value {
        accounts_get(State(st.clone())).await.0
    }

    fn account<'a>(v: &'a Value, name: &str) -> &'a Value {
        v["accounts"].as_array().unwrap().iter().find(|o| o["account"] == name).unwrap_or_else(|| panic!("no {name} in {v:#}"))
    }

    /// `PUT /api/actions/accounts/{account}` with `body`.
    async fn pick(st: &AppState, account: &str, body: Value) -> Result<Value, (axum::http::StatusCode, String)> {
        set_plan(State(st.clone()), Path(account.to_string()), Json(body)).await.map(|j| j.0).map_err(|e| (e.0, e.1))
    }

    /// Picks the `other` plan of `minutes`, or none with null.
    async fn quota(st: &AppState, account: &str, minutes: Value) -> Result<Value, (axum::http::StatusCode, String)> {
        let body = if minutes.is_null() { json!({ "plan": null }) } else { json!({ "plan": "other", "minutes": minutes }) };
        pick(st, account, body).await
    }

    /// The Needs you items about Actions Included usage: (id, title, reason).
    fn quota_items(st: &AppState) -> Vec<(String, String, String)> {
        let v = crate::needs_you::snapshot(st).unwrap();
        v["items"].as_array().unwrap().iter().filter(|i| i["type"] == "actions_quota").map(|i| (i["id"].as_str().unwrap().into(), i["title"].as_str().unwrap().into(), i["reason"].as_str().unwrap().into())).collect()
    }

    /// Reads every repo and org again at once, as if `MONTH_EVERY` had passed.
    fn again(st: &AppState) {
        st.rt.lock().unwrap().actions_month_read.clear();
    }

    #[tokio::test]
    async fn a_billing_accounts_month_sums_its_private_repos_and_warns_at_70_and_90_percent_of_a_picked_plan_once_a_month() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "acme-api", Some("https://github.com/acme/api.git"));
        project(&st, "acme-site", Some("git@github.com:acme/site.git"));
        project(&st, "tool", Some("https://github.com/solo-dev/tool"));
        project(&st, "scratch", None);
        // 2 min 1 s is 3 minutes, and 4 more; the public site's runs are free, so they aren't read.
        repo_on(&fake, "acme/api", true, "Organization", &[(1, &[121, 240])]);
        repo_on(&fake, "acme/site", false, "Organization", &[(9, &[600])]);
        repo_on(&fake, "solo-dev/tool", true, "User", &[(5, &[30])]);
        // The token may not read the org's billing: its month is the sum of its repos.
        fake.route("GET", "/organizations/acme/settings/billing/usage/summary", 403, json!({ "message": "Must have admin rights" }));

        let now = Utc::now();
        let month = month_of(now);
        follow(&st, now).await;
        let v = accounts_now(&st).await;
        assert_eq!(v["month"], json!(month));
        let acme = account(&v, "acme");
        assert_eq!((&acme["minutes"], &acme["source"], &acme["kind"]), (&json!(7), &json!("repos"), &json!("Organization")));
        assert_eq!(acme["included"], json!({ "plan": "free", "minutes": 2000, "dollars": 12.0, "source": "presumed" }));
        assert_eq!(acme["repos"], json!([{ "repo": "acme/api", "minutes": 7, "private": true }, { "repo": "acme/site", "minutes": 0, "private": false }]));
        assert_eq!((&account(&v, "solo-dev")["minutes"], &account(&v, "solo-dev")["kind"]), (&json!(1), &json!("User")));
        assert!(fake.seen("/repos/acme/site/actions").is_empty(), "a public repo's runs aren't read");
        let listed = fake.seen("/repos/acme/api/actions/runs?")[0].path.clone();
        assert_eq!(listed, format!("/repos/acme/api/actions/runs?created=%3E%3D{month}-01&per_page=100&page=1"));
        assert!(fake.seen("/orgs/acme/settings").is_empty(), "GitHub removed the older billing");
        assert!(fake.seen("/organizations/solo-dev").is_empty(), "an account has no org billing");
        assert!(quota_items(&st).is_empty(), "7 minutes are far under the presumed Free's 2000");

        // Within `MONTH_EVERY` nothing is read again.
        let reads = fake.seen("/repos/").len();
        follow(&st, now).await;
        assert_eq!(fake.seen("/repos/").len(), reads);

        // A plan of other minutes the month is past 70% of: one item, with a push, at once.
        assert_eq!(quota(&st, "acme", json!(0.5)).await.unwrap_err().0, axum::http::StatusCode::BAD_REQUEST);
        assert_eq!(quota(&st, "acme", json!(2_000_000)).await.unwrap_err().1, "An `other` plan's Included usage is a whole number of minutes, from 1 to 1,000,000.");
        assert_eq!(quota(&st, "acme", json!(0)).await.unwrap_err().0, axum::http::StatusCode::BAD_REQUEST);
        assert_eq!(pick(&st, "acme", json!({ "plan": "business" })).await.unwrap_err().1, "The plan is `free`, `team`, `enterprise`, `other` with its `minutes`, or null to presume Free.");
        assert_eq!(quota(&st, "acme/../x", json!(10)).await.unwrap_err().1, "`acme/../x` isn't a GitHub account or org.");
        // A well-formed name Loft doesn't list is refused too, and saves no row.
        assert_eq!(quota(&st, "stranger", json!(10)).await.unwrap_err(), (axum::http::StatusCode::BAD_REQUEST, "`stranger` isn't a GitHub account or org.".to_string()));
        assert!(!accounts(&st).contains_key("stranger"));
        let v = quota(&st, "acme", json!(10)).await.unwrap();
        assert_eq!(account(&v, "acme")["included"], json!({ "plan": "other", "minutes": 10, "dollars": 0.06, "source": "chosen" }));
        let id70 = format!("actions_quota:acme:{month}:70");
        assert_eq!(quota_items(&st), vec![(id70.clone(), "acme used 70% of its GitHub Actions Included usage".into(), "7 of 10 minutes this month, past 70% of the Included usage.".into())]);
        let item = crate::needs_you::collect(&st).unwrap().into_iter().find(|i| i.kind == "actions_quota").unwrap();
        let push = crate::needs_you::to_push(&item);
        assert_eq!((push.title.as_str(), push.kind), ("GitHub Actions: acme at 70% of its Included usage", "delivery_stalled"), "phones get it with Delivery stalled");

        // Two minutes more: 90% takes 70%'s place.
        repo_on(&fake, "acme/api", true, "Organization", &[(1, &[121, 240]), (2, &[90])]);
        again(&st);
        follow(&st, now).await;
        let id90 = format!("actions_quota:acme:{month}:90");
        assert_eq!(quota_items(&st).into_iter().map(|i| i.0).collect::<Vec<_>>(), vec![id90.clone()]);
        // The second read lists runs from a little before the first, and doesn't read a completed run again.
        assert!(fake.seen("/repos/acme/api/actions/runs?").last().unwrap().path.contains(&format!("created=%3E%3D{month}-")));
        assert_eq!(fake.seen("/repos/acme/api/actions/runs/1/jobs").len(), 1);

        // Done: it doesn't come back this month, however often the month is read.
        let _ = crate::needs_you::dismiss_item(State(st.clone()), Path(id90.clone())).await.unwrap();
        again(&st);
        follow(&st, now).await;
        assert!(quota_items(&st).is_empty());
        let crossed = |st: &AppState| accounts(st)["acme"].crossed.keys().cloned().collect::<Vec<_>>();
        assert_eq!(crossed(&st), vec![format!("{month}:70"), format!("{month}:90")]);

        // A bigger plan: under the lines, nothing to warn about.
        quota(&st, "acme", json!(100)).await.unwrap();
        assert!(warnings(&st, now).is_empty());
        quota(&st, "acme", json!(10)).await.unwrap();
        assert_eq!(warnings(&st, now).iter().map(|w| w.line).collect::<Vec<_>>(), vec![90], "the line reached this month stays reached");

        // Next month starts from nothing, and warns again once it gets there.
        let next = month_start(now) + chrono::Duration::days(40);
        assert!(warnings(&st, next).is_empty());
        again(&st);
        follow(&st, next).await;
        let w = warnings(&st, next);
        assert_eq!(w.iter().map(|w| (w.month.clone(), w.line, w.minutes)).collect::<Vec<_>>(), vec![(month_of(next), 90, 9)]);
        assert_eq!(crossed(&st), vec![format!("{}:70", month_of(next)), format!("{}:90", month_of(next))], "last month's lines are forgotten");

        // No plan picked: Free is presumed again, and 9 of its 2000 minutes are under every line.
        quota(&st, "acme", Value::Null).await.unwrap();
        assert!(warnings(&st, next).is_empty());
        assert_eq!(months(&st, next).iter().find(|u| u.account == "acme").map(|u| (u.minutes, u.plan, u.source)), Some((9, Plan::Free, PlanSource::Presumed)));
    }

    /// The Needs you item about Actions Included usage, as clients get it, and its push.
    fn quota_item(st: &AppState) -> (Value, crate::needs_you::PushItem) {
        let v = crate::needs_you::snapshot(st).unwrap();
        let item = v["items"].as_array().unwrap().iter().find(|i| i["type"] == "actions_quota").expect("an Actions item").clone();
        let push = crate::needs_you::to_push(&crate::needs_you::collect(st).unwrap().into_iter().find(|i| i.kind == "actions_quota").unwrap());
        (item, push)
    }

    #[tokio::test]
    async fn a_billing_account_with_nothing_set_warns_at_70_90_and_100_percent_once_a_month_with_its_billing_on_github() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "api", Some("https://github.com/acme/api"));
        project(&st, "site", Some("https://github.com/acme/site"));
        project(&st, "tool", Some("https://github.com/solo-dev/tool"));
        fake.route("GET", "/organizations/acme/settings/billing/usage/summary", 403, json!({ "message": "Must have admin rights" }));
        // No plan picked: the presumed Free's 2000 minutes.
        // acme/api's runs so far, a completed run being read once: each new one brings the month to `minutes`.
        let runs = std::cell::RefCell::new(vec![(1i64, vec![1399 * 60])]);
        let at = |fake: &crate::github::tests::Fake, minutes: i64| {
            let mut r = runs.borrow_mut();
            let so_far: i64 = r.iter().map(|(_, s)| s[0] / 60).sum();
            if minutes > so_far {
                let id = r.len() as i64 + 1;
                r.push((id, vec![(minutes - so_far) * 60]));
            }
            let listed: Vec<(i64, &[i64])> = r.iter().map(|(id, s)| (*id, s.as_slice())).collect();
            repo_on(fake, "acme/api", true, "Organization", &listed);
        };
        at(&fake, 1399);
        repo_on(&fake, "acme/site", false, "Organization", &[]);
        repo_on(&fake, "solo-dev/tool", true, "User", &[(5, &[60])]);
        let now = Utc::now();
        let month = month_of(now);
        follow(&st, now).await;
        assert_eq!(account(&accounts_now(&st).await, "acme")["included"]["source"], json!("presumed"));
        assert!(quota_items(&st).is_empty(), "1399 of 2000 is under 70%");

        // 70%, then 90%: each line its own item, linking the org's billing on GitHub and Settings.
        let billing = "https://github.com/organizations/acme/settings/billing";
        at(&fake, 1400);
        again(&st);
        follow(&st, now).await;
        assert_eq!(quota_items(&st), vec![(format!("actions_quota:acme:{month}:70"), "acme used 70% of its GitHub Actions Included usage".into(), "1400 of 2000 minutes this month, past 70% of the Included usage.".into())]);
        let (item, push) = quota_item(&st);
        assert_eq!(item["links"], json!([{ "label": "Billing on GitHub", "url": billing }, { "label": "Settings → Accounts", "path": "/settings/accounts#github" }]));
        assert_eq!(item["actions"][0], json!({ "kind": "open", "label": "Open billing", "target": { "url": billing } }));
        assert_eq!(push.target, json!({ "url": billing }), "tapping the push opens the billing");
        at(&fake, 1800);
        again(&st);
        follow(&st, now).await;
        assert_eq!(quota_items(&st).into_iter().map(|i| i.0).collect::<Vec<_>>(), vec![format!("actions_quota:acme:{month}:90")]);

        // 100%: used up, the CI may stop or start charging.
        at(&fake, 2000);
        again(&st);
        follow(&st, now).await;
        let id100 = format!("actions_quota:acme:{month}:100");
        assert_eq!(quota_items(&st), vec![(id100.clone(), "acme used up its GitHub Actions Included usage".into(), "Included usage used up: the CI may stop or start charging. 2000 of 2000 minutes this month.".into())]);
        let (item, push) = quota_item(&st);
        assert_eq!(item["links"][0], json!({ "label": "Billing on GitHub", "url": billing }));
        assert_eq!(push.title, "GitHub Actions: acme used up its Included usage");
        assert!(item["text"].as_str().unwrap().contains("GitHub stops running its jobs or starts charging"), "{}", item["text"]);
        assert!(item["text"].as_str().unwrap().ends_with("An estimate: to let Loft read the real minutes and plan, run `gh auth refresh -s admin:org,read:user`."), "{}", item["text"]);

        // Done: no line comes back this month, however often the month is read and however far past it goes.
        let _ = crate::needs_you::dismiss_item(State(st.clone()), Path(id100.clone())).await.unwrap();
        at(&fake, 2600);
        again(&st);
        follow(&st, now).await;
        assert!(quota_items(&st).is_empty());
        assert_eq!(accounts(&st)["acme"].crossed.keys().cloned().collect::<Vec<_>>(), vec![format!("{month}:100"), format!("{month}:70"), format!("{month}:90")]);

        // Next month each line comes again: the month's minutes start over, here straight past 100%.
        let next = month_start(now) + chrono::Duration::days(40);
        again(&st);
        follow(&st, next).await;
        let w = warnings(&st, next);
        assert_eq!(w.iter().map(|w| (w.account.as_str(), w.month.clone(), w.line)).collect::<Vec<_>>(), vec![("acme", month_of(next), 100)]);
        assert_eq!(accounts(&st)["acme"].crossed.len(), 3, "this month's three lines, last month's forgotten");

        // A personal account links the signed-in account's billing.
        repo_on(&fake, "solo-dev/tool", true, "User", &[(5, &[60]), (6, &[1499 * 60])]);
        again(&st);
        follow(&st, next).await;
        let w = warnings(&st, next).into_iter().find(|w| w.account == "solo-dev").expect("solo-dev at 75%");
        assert_eq!((w.line, w.billing_url.as_str()), (70, "https://github.com/settings/billing"));
    }

    #[tokio::test]
    async fn with_admin_org_an_orgs_month_is_what_its_private_repos_took_off_the_included_usage() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "big", Some("https://github.com/bigco/big"));
        project(&st, "site", Some("https://github.com/bigco/site"));
        repo_on(&fake, "bigco/big", true, "Organization", &[(1, &[60])]);
        repo_on(&fake, "bigco/site", false, "Organization", &[]);
        let now = Utc::now();
        let usage = "/organizations/bigco/settings/billing/usage/summary";
        let report = "/organizations/bigco/settings/billing/usage";
        let repos = "/orgs/bigco/repos";
        let month = format!("year={}&month={}", now.year(), now.month());
        // Its public repos on GitHub: the site Loft knows, and docs, which isn't a Loft project.
        fake.route("GET", repos, 200, json!([{ "name": "site", "private": false }, { "name": "Docs", "private": false }]));
        // The month's usage report, item by repo: what big's Linux and macOS minutes took off the Included usage. The
        // site's 600 Linux minutes and docs' 300 are free, so they aren't the Included usage's; storage and Packages
        // don't count, nor the minutes billed past it.
        let item = |repo: &str, product: &str, sku: &str, unit: &str, dollars: f64| json!({ "date": "2026-11-02T00:00:00Z", "product": product, "sku": sku, "unitType": unit, "discountAmount": dollars, "organizationName": "bigco", "repositoryName": repo });
        fake.route("GET", report, 200, json!({ "usageItems": [
            item("bigco/big", "Actions", "actions_linux", "Minutes", 9.0),
            item("bigco/big", "actions", "actions_macos", "minutes", 1.55),
            item("bigco/site", "actions", "actions_linux", "Minutes", 3.6),
            item("bigco/Docs", "actions", "actions_linux", "Minutes", 1.8),
            item("bigco/big", "actions", "actions_storage", "GigabyteHours", 0.3),
            item("bigco/big", "packages", "packages_storage", "Minutes", 9.0),
        ] }));
        follow(&st, now).await;
        let o = account(&accounts_now(&st).await, "bigco").clone();
        // ($9.00 + $1.55) / $0.006 a Linux minute.
        assert_eq!((&o["minutes"], &o["dollars"], &o["source"]), (&json!(1758), &json!(10.55), &json!("billing")));
        assert_eq!(o["repos"][0]["minutes"], json!(1), "its repos are still listed");
        assert_eq!(fake.seen(repos).iter().map(|s| s.path.clone()).collect::<Vec<_>>(), [format!("{repos}?type=public&per_page=100&page=1")]);
        assert_eq!(fake.seen(&format!("{report}?")).iter().map(|s| s.path.clone()).collect::<Vec<_>>(), [format!("{report}?{month}")], "one report for all its repos");
        assert!(fake.seen(usage).is_empty(), "with public repos the report alone gives the minutes");
        assert!(fake.seen("/orgs/bigco/settings").is_empty(), "GitHub removed the older billing");

        // The public repos are kept six hours, as a repo's facts are; the report is read each time.
        again(&st);
        follow(&st, now).await;
        assert_eq!((fake.seen(repos).len(), fake.seen(&format!("{report}?")).len()), (1, 2));
        age_public(&st, "bigco", now);
        again(&st);
        follow(&st, now).await;
        assert_eq!((fake.seen(repos).len(), fake.seen(&format!("{report}?")).len()), (2, 3), "listed again after six hours");

        // A server error keeps what was read, on the public repos or the report.
        for path in [repos, report] {
            fake.route("GET", path, 502, json!({ "message": "Bad Gateway" }));
            age_public(&st, "bigco", now);
            again(&st);
            follow(&st, now).await;
            assert_eq!(account(&accounts_now(&st).await, "bigco")["minutes"], json!(1758), "after a 502 on {path}");
            fake.route("GET", path, 200, if path == repos { json!([{ "name": "site" }]) } else { json!({ "usageItems": [] }) });
        }
        assert_eq!(fake.seen(&format!("{report}?")).len(), 4, "the report's 502 was asked");

        // A token without `admin:org` falls back to the repos, as an estimate: refused the report when the org has
        // public repos, the summary when it has none. So does a summary GitHub took away.
        let spent = json!({ "usageItems": [{ "product": "actions", "unitType": "Minutes", "discountAmount": 6.0, "repositoryName": "bigco/big" }] });
        for (public, path, status) in [(json!([{ "name": "site" }]), report, 403), (json!([]), usage, 403), (json!([]), usage, 410)] {
            fake.route("GET", repos, 200, public);
            fake.route("GET", usage, 200, spent.clone());
            fake.route("GET", report, 200, spent.clone());
            age_public(&st, "bigco", now);
            again(&st);
            follow(&st, now).await;
            assert_eq!(account(&accounts_now(&st).await, "bigco")["minutes"], json!(1000));
            fake.route("GET", path, status, json!({ "message": "Must have admin rights to Repository." }));
            again(&st);
            follow(&st, now).await;
            let o = account(&accounts_now(&st).await, "bigco").clone();
            assert_eq!((&o["minutes"], &o["source"], &o["estimate"]), (&json!(1), &json!("repos"), &json!(true)), "after a {status} on {path}");
        }

        // The billed minutes count against the Included usage too. Without public repos, the summary alone gives them.
        fake.route("GET", usage, 200, json!({ "usageItems": [{ "product": "actions", "unitType": "Minutes", "discountAmount": 16.8 }] }));
        let reports = fake.seen(&format!("{report}?")).len();
        again(&st);
        follow(&st, now).await;
        assert_eq!(fake.seen(&format!("{report}?")).len(), reports);
        assert_eq!(fake.seen(&format!("{usage}?")).last().unwrap().path, format!("{usage}?{month}&product=actions"));
        assert!(fake.seen(usage).iter().all(|s| !s.path.contains("repository=")), "no summary per repo");
        quota(&st, "bigco", json!(3000)).await.unwrap();
        let items = quota_items(&st);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].2, "2800 of 3000 minutes this month, past 90% of the Included usage.");
    }

    /// Makes the public repos kept of org `org` older than six hours at `now`.
    fn age_public(st: &AppState, org: &str, now: DateTime<Utc>) {
        let mut a = accounts(st).remove(org).unwrap_or_default();
        a.public_at = (now - chrono::Duration::hours(META_HOURS)).to_rfc3339();
        save_account(st, org, &a);
    }

    /// Collects what `tracing` logs on this thread.
    #[derive(Clone, Default)]
    struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Log {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Log {
        type Writer = Log;
        fn make_writer(&'a self) -> Log {
            self.clone()
        }
    }

    #[tokio::test]
    async fn a_repo_blocked_with_451_is_skipped_without_a_warning_and_the_others_are_still_read() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "blocked", Some("https://github.com/JonyPlo/monolisa-font"));
        project(&st, "shop", Some("https://github.com/acme2/shop"));
        fake.route("GET", "/repos/JonyPlo/monolisa-font", 451, json!({ "message": "Repository access blocked" }));
        repo_on(&fake, "acme2/shop", true, "User", &[(1, &[600])]);
        let log = Log::default();
        let guard = tracing::subscriber::set_default(tracing_subscriber::fmt().with_writer(log.clone()).with_ansi(false).finish());
        let now = Utc::now();
        follow(&st, now).await;
        drop(guard);
        let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(!logged.contains("451") && !logged.contains("monolisa"), "no warning for the blocked repo: {logged}");
        assert_eq!(repo_month(&st, "acme2/shop", &month_of(now)).map(|m| m.private), Some(true), "the other repo was read");

        // Another error still warns.
        fake.route("GET", "/repos/JonyPlo/monolisa-font", 403, json!({ "message": "Forbidden" }));
        let log = Log::default();
        let guard = tracing::subscriber::set_default(tracing_subscriber::fmt().with_writer(log.clone()).with_ansi(false).finish());
        again(&st);
        follow(&st, now).await;
        drop(guard);
        let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        assert!(logged.contains("GitHub 403"), "{logged}");
    }

    #[test]
    fn a_451_is_gone_like_a_404_and_a_410_but_a_403_and_a_500_are_not() {
        for (code, gone) in [(404, true), (410, true), (451, true), (403, false), (500, false), (429, false)] {
            assert_eq!(crate::github::is_gone(&anyhow::anyhow!("GitHub {code}: x")), gone, "{code}");
        }
    }

    #[tokio::test]
    async fn an_orgs_public_repos_are_left_out_even_when_loft_knows_none_of_them() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "big", Some("https://github.com/bigco/big"));
        repo_on(&fake, "bigco/big", true, "Organization", &[(1, &[60])]);
        let now = Utc::now();
        // 1158 minutes off its private big, 600 off its public site, which isn't a Loft project.
        fake.route("GET", "/orgs/bigco/repos", 200, json!([{ "name": "site" }]));
        fake.route("GET", "/organizations/bigco/settings/billing/usage", 200, json!({ "usageItems": [
            { "product": "actions", "unitType": "Minutes", "discountAmount": 6.948, "repositoryName": "bigco/big" },
            { "product": "actions", "unitType": "Minutes", "discountAmount": 3.6, "repositoryName": "bigco/site" },
        ] }));
        follow(&st, now).await;
        let o = account(&accounts_now(&st).await, "bigco").clone();
        assert_eq!((&o["minutes"], &o["source"]), (&json!(1158), &json!("billing")));
    }

    #[tokio::test]
    async fn a_plan_picked_while_an_orgs_public_repos_are_listed_stays_picked() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "big", Some("https://github.com/bigco/big"));
        repo_on(&fake, "bigco/big", true, "Organization", &[(1, &[60])]);
        fake.route("GET", "/orgs/bigco/repos", 200, json!([{ "name": "site" }]));
        fake.slow("GET", "/orgs/bigco/repos", std::time::Duration::from_millis(600));
        fake.route("GET", "/organizations/bigco/settings/billing/usage", 200, json!({ "usageItems": [] }));
        let picking = async {
            while fake.seen("/orgs/bigco/repos").is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            pick(&st, "bigco", json!({ "plan": "enterprise" })).await.unwrap();
        };
        tokio::join!(follow(&st, Utc::now()), picking);
        let a = &accounts(&st)["bigco"];
        assert_eq!(a.plan, Some(Plan::Enterprise), "the pick made while the pages were read");
        assert_eq!(a.public, BTreeSet::from(["bigco/site".to_string()]));
    }

    #[tokio::test]
    async fn an_orgs_public_repos_are_listed_past_the_first_page() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "big", Some("https://github.com/bigco/big"));
        repo_on(&fake, "bigco/big", true, "Organization", &[(1, &[60])]);
        let first: Vec<Value> = (0..100).map(|n| json!({ "name": format!("lib{n}") })).collect();
        fake.route("GET", "/orgs/bigco/repos?type=public&per_page=100&page=1", 200, json!(first));
        fake.route("GET", "/orgs/bigco/repos?type=public&per_page=100&page=2", 200, json!([{ "name": "site" }]));
        fake.route("GET", "/organizations/bigco/settings/billing/usage", 200, json!({ "usageItems": [
            { "product": "actions", "unitType": "Minutes", "discountAmount": 5.4, "repositoryName": "bigco/big" },
            { "product": "actions", "unitType": "Minutes", "discountAmount": 3.0, "repositoryName": "bigco/site" },
            { "product": "actions", "unitType": "Minutes", "discountAmount": 0.6, "repositoryName": "bigco/lib7" },
        ] }));
        follow(&st, Utc::now()).await;
        assert_eq!(account(&accounts_now(&st).await, "bigco")["minutes"], json!(900));
        assert!(fake.seen("/orgs/bigco/repos?type=public&per_page=100&page=3").is_empty());
    }

    #[tokio::test]
    async fn an_orgs_actions_budget_says_whether_the_ci_stops_or_github_charges_up_to_it_once_the_included_usage_is_used_up() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "api", Some("https://github.com/acme/api"));
        project(&st, "tool", Some("https://github.com/solo-dev/tool"));
        repo_on(&fake, "acme/api", true, "Organization", &[(1, &[60])]);
        repo_on(&fake, "solo-dev/tool", true, "User", &[(5, &[60])]);
        // 2000 minutes, all of the presumed Free's Included usage.
        fake.route("GET", "/organizations/acme/settings/billing/usage/summary", 200, json!({ "usageItems": [{ "product": "actions", "unitType": "Minutes", "discountAmount": 12.0 }] }));
        let budgets = "/organizations/acme/settings/billing/budgets";
        let budget = |id: &str, kind: &str, sku: &str, scope: &str, amount: u32, stops: bool| {
            json!({ "id": id, "budget_type": kind, "budget_product_sku": sku, "budget_scope": scope, "budget_entity_name": "acme", "budget_amount": amount, "prevent_further_usage": stops, "budget_alerting": { "will_alert": true, "alert_recipients": [] } })
        };
        let read = |fake: &crate::github::tests::Fake, answer: (u16, Value)| {
            fake.route("GET", budgets, answer.0, answer.1);
            again(&st);
        };
        let now = Utc::now();
        let used_up = |limit: &str| format!("Included usage used up: {limit}. 2000 of 2000 minutes this month.");
        let reason = || quota_items(&st).into_iter().map(|i| i.2).collect::<Vec<_>>();
        let text = || quota_item(&st).0["text"].as_str().unwrap().to_string();

        // A budget that blocks further usage: the CI stops. Only the org's budget for all of Actions counts, not one
        // runner's or a repo's.
        read(&fake, (200, json!({ "budgets": [
            budget("a", "SkuPricing", "actions_linux", "organization", 5, false),
            budget("b", "ProductPricing", "actions", "repository", 7, false),
            budget("c", "ProductPricing", "packages", "organization", 9, false),
            budget("d", "ProductPricing", "actions", "organization", 0, true),
        ], "has_next_page": false, "total_count": 4 })));
        follow(&st, now).await;
        assert_eq!(account(&accounts_now(&st).await, "acme")["budget"], json!({ "stops": true, "dollars": 0 }));
        assert_eq!(reason(), vec![used_up("the CI stops, as its Actions budget blocks further usage")]);
        assert!(text().contains("GitHub stops running its jobs, as its Actions budget blocks further usage"), "{}", text());
        assert!(fake.seen(budgets).iter().all(|s| s.path.contains("per_page=100")));

        // One that doesn't block: GitHub charges up to it.
        read(&fake, (200, json!({ "budgets": [budget("d", "ProductPricing", "Actions", "organization", 50, false)], "has_next_page": false })));
        follow(&st, now).await;
        assert_eq!(account(&accounts_now(&st).await, "acme")["budget"], json!({ "stops": false, "dollars": 50 }));
        assert_eq!(reason(), vec![used_up("GitHub charges up to $50, its Actions budget")]);
        assert!(text().contains("GitHub charges for its jobs, up to its Actions budget of $50"), "{}", text());

        // A server error keeps what was read.
        read(&fake, (502, json!({ "message": "Bad Gateway" })));
        follow(&st, now).await;
        assert_eq!(account(&accounts_now(&st).await, "acme")["budget"], json!({ "stops": false, "dollars": 50 }));

        // No Actions budget, or a token that may not read the budgets: nothing more is said.
        let plain = used_up("the CI may stop or start charging");
        for answer in [(200, json!({ "budgets": [budget("a", "SkuPricing", "actions_macos", "organization", 5, true)], "has_next_page": false })), (403, json!({ "message": "Must be an organization admin" }))] {
            read(&fake, (200, json!({ "budgets": [budget("d", "ProductPricing", "actions", "organization", 0, true)] })));
            follow(&st, now).await;
            assert_eq!(account(&accounts_now(&st).await, "acme")["budget"]["stops"], json!(true));
            read(&fake, answer.clone());
            follow(&st, now).await;
            assert_eq!(account(&accounts_now(&st).await, "acme")["budget"], Value::Null, "after {answer:?}");
            assert_eq!(reason(), vec![plain.clone()]);
            assert!(text().contains("GitHub stops running its jobs or starts charging"), "{}", text());
        }

        // A personal account has no org budget to read.
        assert_eq!(account(&accounts_now(&st).await, "solo-dev")["budget"], Value::Null);
        assert!(fake.seen("/organizations/solo-dev").is_empty());
    }

    #[tokio::test]
    async fn an_orgs_actions_budget_is_looked_for_past_the_first_page() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "api", Some("https://github.com/acme/api"));
        repo_on(&fake, "acme/api", true, "Organization", &[(1, &[60])]);
        let budgets = "/organizations/acme/settings/billing/budgets";
        fake.route("GET", &format!("{budgets}?per_page=100&page=1"), 200, json!({ "budgets": [{ "budget_type": "SkuPricing", "budget_product_sku": "actions_linux", "budget_scope": "organization", "budget_amount": 5, "prevent_further_usage": true }], "has_next_page": true }));
        fake.route("GET", &format!("{budgets}?per_page=100&page=2"), 200, json!({ "budgets": [{ "budget_type": "ProductPricing", "budget_product_sku": "actions", "budget_scope": "organization", "budget_amount": 120, "prevent_further_usage": false }], "has_next_page": false }));
        follow(&st, Utc::now()).await;
        assert_eq!(account(&accounts_now(&st).await, "acme")["budget"], json!({ "stops": false, "dollars": 120 }));
    }

    #[tokio::test]
    async fn a_billing_accounts_plan_read_from_github_comes_before_the_pick_and_a_refused_or_unknown_one_falls_back() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "team-api", Some("https://github.com/teamco/api"));
        project(&st, "mine", Some("https://github.com/me/tool"));
        project(&st, "theirs", Some("https://github.com/someone/lib"));
        repo_on(&fake, "teamco/api", true, "Organization", &[(1, &[60])]);
        repo_on(&fake, "me/tool", true, "User", &[(2, &[60])]);
        repo_on(&fake, "someone/lib", true, "User", &[(3, &[60])]);
        let usage = "/organizations/teamco/settings/billing/usage/summary";
        fake.route("GET", usage, 403, json!({ "message": "Must have admin rights" }));
        // `admin:org` on an org the user owns, and `read:user`: GitHub names both plans.
        fake.route("GET", "/orgs/teamco", 200, json!({ "login": "teamco", "plan": { "name": "team", "space": 976562499, "seats": 5 } }));
        fake.route("GET", "/user", 200, json!({ "login": "Me", "plan": { "name": "pro", "space": 976562499 } }));
        let included = |v: &Value, name: &str| account(v, name)["included"].clone();
        let estimate = |v: &Value, name: &str| account(v, name)["estimate"].clone();

        let now = Utc::now();
        follow(&st, now).await;
        let v = accounts_now(&st).await;
        assert_eq!(included(&v, "teamco"), json!({ "plan": "team", "minutes": 3000, "dollars": 18.0, "source": "github" }));
        assert_eq!(included(&v, "me"), json!({ "plan": "team", "minutes": 3000, "dollars": 18.0, "source": "github" }), "Pro is Team's Included usage");
        assert_eq!(included(&v, "someone")["source"], json!("presumed"), "GitHub gives only the signed-in account's plan");
        assert_eq!(fake.seen("/user").len(), 1, "one read for every account");
        assert_eq!(estimate(&v, "teamco"), json!(true), "its minutes are the repos' sum");
        assert_eq!(estimate(&v, "me"), json!(true), "an account's minutes are always the repos' sum");

        // The plan read comes before the one picked, which stays for when it can't be read.
        let v = pick(&st, "teamco", json!({ "plan": "enterprise" })).await.unwrap();
        assert_eq!(included(&v, "teamco")["source"], json!("github"));
        assert_eq!(included(&v, "teamco")["plan"], json!("team"));

        // Without `admin:org` GitHub answers with no `plan`; without `read:user` too: back to the pick, or Free.
        fake.route("GET", "/orgs/teamco", 200, json!({ "login": "teamco" }));
        fake.route("GET", "/user", 200, json!({ "login": "Me" }));
        again(&st);
        follow(&st, now).await;
        let v = accounts_now(&st).await;
        assert_eq!(included(&v, "teamco"), json!({ "plan": "enterprise", "minutes": 50000, "dollars": 300.0, "source": "chosen" }));
        assert_eq!(included(&v, "me")["source"], json!("presumed"));

        // A server error keeps what was read; a 403 drops it.
        fake.route("GET", "/orgs/teamco", 200, json!({ "login": "teamco", "plan": { "name": "Free" } }));
        again(&st);
        follow(&st, now).await;
        assert_eq!(included(&accounts_now(&st).await, "teamco"), json!({ "plan": "free", "minutes": 2000, "dollars": 12.0, "source": "github" }));
        fake.route("GET", "/orgs/teamco", 502, json!({ "message": "Bad Gateway" }));
        again(&st);
        follow(&st, now).await;
        assert_eq!(included(&accounts_now(&st).await, "teamco")["source"], json!("github"));
        fake.route("GET", "/orgs/teamco", 403, json!({ "message": "Forbidden" }));
        again(&st);
        follow(&st, now).await;
        assert_eq!(included(&accounts_now(&st).await, "teamco")["plan"], json!("enterprise"));

        // A plan name Loft doesn't know counts as not read.
        fake.route("GET", "/orgs/teamco", 200, json!({ "login": "teamco", "plan": { "name": "medium" } }));
        again(&st);
        follow(&st, now).await;
        assert_eq!(included(&accounts_now(&st).await, "teamco")["source"], json!("chosen"));

        // The plan and the minutes both read: no longer an estimate.
        fake.route("GET", "/orgs/teamco", 200, json!({ "login": "teamco", "plan": { "name": "enterprise" } }));
        fake.route("GET", usage, 200, json!({ "usageItems": [{ "product": "actions", "sku": "actions_linux", "unitType": "Minutes", "discountAmount": 0.24 }] }));
        again(&st);
        follow(&st, now).await;
        let v = accounts_now(&st).await;
        assert_eq!((&account(&v, "teamco")["source"], &included(&v, "teamco")["source"], estimate(&v, "teamco")), (&json!("billing"), &json!("github"), json!(false)));
        assert_eq!(estimate(&v, "me"), json!(true));

        // Its Needs you item then has no command to read the real numbers.
        fake.route("GET", "/orgs/teamco", 200, json!({ "login": "teamco", "plan": { "name": "free" } }));
        fake.route("GET", usage, 200, json!({ "usageItems": [{ "product": "actions", "sku": "actions_linux", "unitType": "Minutes", "discountAmount": 9.0 }] }));
        again(&st);
        follow(&st, now).await;
        let w = warnings(&st, now).into_iter().find(|w| w.account == "teamco").expect("teamco at 75%");
        assert!(!w.estimate);
        let text = quota_item(&st).0["text"].as_str().unwrap().to_string();
        assert!(!text.contains("gh auth refresh"), "{text}");
    }

    #[tokio::test]
    async fn a_projects_page_shows_its_repos_minutes_and_its_billing_accounts_included_usage() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "shop", Some("https://github.com/acme2/shop"));
        project(&st, "docs", Some("https://github.com/acme2/docs"));
        project(&st, "local", None);
        repo_on(&fake, "acme2/shop", true, "User", &[(1, &[600])]);
        repo_on(&fake, "acme2/docs", true, "User", &[(2, &[300])]);
        let read = |name: &'static str| project_get(&st, name);
        let v = read("shop").await.unwrap();
        assert_eq!((&v["repo"], &v["read"], &v["minutes"], &v["account"]["included"]["source"]), (&json!("acme2/shop"), &json!(false), &json!(0), &json!("presumed")), "nothing read yet");

        follow(&st, Utc::now()).await;
        quota(&st, "acme2", json!(60)).await.unwrap();
        let v = read("shop").await.unwrap();
        assert_eq!((&v["read"], &v["private"], &v["minutes"]), (&json!(true), &json!(true), &json!(10)));
        assert_eq!((&v["account"]["account"], &v["account"]["minutes"], &v["account"]["included"]["minutes"]), (&json!("acme2"), &json!(15), &json!(60)));

        let v = read("local").await.unwrap();
        assert_eq!((&v["repo"], &v["why"]), (&Value::Null, &json!("The project local has no `origin` remote.")));
        assert_eq!(read("nowhere").await.unwrap_err().0, axum::http::StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn a_failed_read_keeps_the_month_and_a_repos_facts_are_read_again_after_six_hours() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "app", Some("https://github.com/facts/app"));
        repo_on(&fake, "facts/app", true, "User", &[(1, &[60])]);
        let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let minutes = |st: &AppState, now| months(st, now).iter().find(|u| u.account == "facts").map(|u| u.minutes);
        let listed = |fake: &crate::github::tests::Fake| fake.seen("/repos/facts/app/actions/runs?").last().unwrap().path.clone();

        // The 1st of the month lists from the 1st; the next read, from two days before the last one.
        let first = at("2026-11-01T08:00:00Z");
        follow(&st, first).await;
        assert!(listed(&fake).contains("created=%3E%3D2026-11-01&"), "{}", listed(&fake));
        assert_eq!(minutes(&st, first), Some(1));
        let later = at("2026-11-20T08:00:00Z");
        again(&st);
        follow(&st, later).await;
        again(&st);
        follow(&st, at("2026-11-21T09:00:00Z")).await;
        assert!(listed(&fake).contains("created=%3E%3D2026-11-18&"), "{}", listed(&fake));

        // Its facts are kept six hours.
        let facts = |fake: &crate::github::tests::Fake| fake.seen("/repos/facts/app").iter().filter(|s| s.path == "/repos/facts/app").count();
        assert_eq!(facts(&fake), 3, "read on the 1st, the 20th and the 21st");
        again(&st);
        follow(&st, at("2026-11-21T13:00:00Z")).await;
        assert_eq!(facts(&fake), 3, "within six hours of the 21st 09:00 read");

        // It went public: its runs are no longer read and it costs nothing.
        repo_on(&fake, "facts/app", false, "User", &[(1, &[60]), (2, &[600])]);
        let reads = fake.seen("/repos/facts/app/actions").len();
        again(&st);
        let now = at("2026-11-21T16:00:00Z");
        follow(&st, now).await;
        assert_eq!(fake.seen("/repos/facts/app/actions").len(), reads);
        assert_eq!(minutes(&st, now), Some(0));

        // A GitHub error keeps what the month had.
        repo_on(&fake, "facts/app", true, "User", &[(1, &[60]), (2, &[600])]);
        again(&st);
        let now = at("2026-11-22T16:00:00Z");
        follow(&st, now).await;
        assert_eq!(minutes(&st, now), Some(11));
        fake.route("GET", "/repos/facts/app/actions/runs", 200, json!({ "total_count": 3, "workflow_runs": [run(1), run(2), run(3)] }));
        fake.route("GET", "/repos/facts/app/actions/runs/3/jobs", 500, json!({ "message": "Server Error" }));
        again(&st);
        follow(&st, at("2026-11-23T16:00:00Z")).await;
        assert_eq!(minutes(&st, now), Some(11));
        assert_eq!(repo_month(&st, "facts/app", "2026-11").unwrap().read_at, "2026-11-22T16:00:00+00:00", "a failed read isn't a read");
    }

    #[tokio::test]
    async fn a_billing_account_presumes_free_until_the_user_picks_a_plan_and_the_pick_outlives_a_restart() {
        let st = crate::tasks::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        project(&st, "app", Some("https://github.com/plans/app"));
        // An account of a repo Loft knows is listed before any repo of it is read.
        project(&st, "far", Some("https://github.com/elsewhere/far"));
        repo_on(&fake, "plans/app", true, "Organization", &[(1, &[600])]);
        fake.route("GET", "/organizations/plans/settings/billing/usage/summary", 403, json!({ "message": "Must have admin rights" }));
        follow(&st, Utc::now()).await;
        let v = accounts_now(&st).await;
        let plans = account(&v, "plans");
        assert_eq!((&plans["minutes"], &plans["dollars"]), (&json!(10), &json!(0.06)));
        assert_eq!(plans["included"], json!({ "plan": "free", "minutes": 2000, "dollars": 12.0, "source": "presumed" }));

        let included = |v: &Value, name: &str| account(v, name)["included"].clone();
        let v = pick(&st, "plans", json!({ "plan": "team" })).await.unwrap();
        assert_eq!(included(&v, "plans"), json!({ "plan": "team", "minutes": 3000, "dollars": 18.0, "source": "chosen" }));
        let v = pick(&st, "plans", json!({ "plan": "enterprise" })).await.unwrap();
        assert_eq!(included(&v, "plans"), json!({ "plan": "enterprise", "minutes": 50000, "dollars": 300.0, "source": "chosen" }));
        // Picking Free is a choice, not a presumption.
        let v = pick(&st, "plans", json!({ "plan": "free" })).await.unwrap();
        assert_eq!(included(&v, "plans")["source"], json!("chosen"));
        // A Billing account with a plan picked is listed before any repo of it is read.
        let v = pick(&st, "elsewhere", json!({ "plan": "other", "minutes": 4500 })).await.unwrap();
        assert_eq!((included(&v, "elsewhere"), &account(&v, "elsewhere")["minutes"]), (json!({ "plan": "other", "minutes": 4500, "dollars": 27.0, "source": "chosen" }), &json!(0)));

        // Loft restarted: the same database, a new state.
        let again = AppState { db: crate::db::Db::open(&st.cfg.root.join("loft.db")).unwrap(), ..st.clone() };
        let v = accounts_now(&again).await;
        assert_eq!((&included(&v, "plans")["plan"], &included(&v, "elsewhere")["minutes"]), (&json!("free"), &json!(4500)));
        assert_eq!(included(&v, "plans")["source"], json!("chosen"));

        // A body without `plan`, like an old quota, is refused and keeps the pick.
        for body in [json!({}), json!({ "quota": 3000 })] {
            assert_eq!(pick(&again, "plans", body).await.unwrap_err().0, axum::http::StatusCode::BAD_REQUEST);
        }
        assert_eq!(included(&accounts_now(&again).await, "plans")["source"], json!("chosen"));

        // Null forgets the pick: Free is presumed again.
        let v = pick(&again, "plans", json!({ "plan": null })).await.unwrap();
        assert_eq!(included(&v, "plans")["source"], json!("presumed"));
    }

    #[tokio::test]
    async fn a_quota_saved_before_plans_is_an_other_plan_of_as_many_minutes() {
        let st = crate::tasks::tests::state();
        let month = month_of(Utc::now());
        st.db.save_actions_owner("old", &json!({ "quota": 2500, "crossed": { format!("{month}:70"): "2026-11-02T10:00:00+00:00" } }).to_string()).unwrap();
        st.db.save_actions_owner("none", &json!({ "quota": null }).to_string()).unwrap();
        let v = accounts_now(&st).await;
        assert_eq!(account(&v, "old")["included"], json!({ "plan": "other", "minutes": 2500, "dollars": 15.0, "source": "chosen" }));
        assert!(v["accounts"].as_array().unwrap().iter().all(|a| a["account"] != "none"), "no quota, no plan: nothing to list");
        assert_eq!(accounts(&st)["old"].crossed.len(), 1, "the lines reached stay");

        // Saved again, it keeps the plan and drops the quota.
        pick(&st, "old", json!({ "plan": "team" })).await.unwrap();
        let saved: Value = serde_json::from_str(&st.db.actions_owners().unwrap().into_iter().find(|(n, _)| n == "old").unwrap().1).unwrap();
        assert_eq!((&saved["plan"], saved.get("quota")), (&json!({ "name": "team" }), None));
        // A plan saved beside an old quota wins over it.
        st.db.save_actions_owner("both", &json!({ "plan": { "name": "enterprise" }, "quota": 10 }).to_string()).unwrap();
        assert_eq!(account(&accounts_now(&st).await, "both")["included"]["plan"], json!("enterprise"));
    }

    #[test]
    fn the_included_usage_resets_at_midnight_utc_on_the_first_of_the_next_month() {
        let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let reset = |s: &str| next_reset(at(s)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        assert_eq!(reset("2026-11-30T23:59:59Z"), "2026-12-01T00:00:00Z");
        assert_eq!(reset("2026-11-01T00:00:00Z"), "2026-12-01T00:00:00Z");
        assert_eq!(reset("2026-12-01T00:00:00Z"), "2027-01-01T00:00:00Z", "at the reset, the next one is a month away");
        assert_eq!(reset("2026-12-31T23:30:00Z"), "2027-01-01T00:00:00Z");
        assert_eq!(reset("2027-02-14T12:00:00-03:00"), "2027-03-01T00:00:00Z");
    }

    #[tokio::test]
    async fn each_billing_account_says_when_its_included_usage_resets() {
        let st = crate::tasks::tests::state();
        project(&st, "api", Some("https://github.com/acme/api"));
        pick(&st, "acme", json!({ "plan": "team" })).await.unwrap();
        let at = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let v = months_json(&st, at("2026-12-31T22:00:00Z"));
        assert_eq!((&v["month"], &account(&v, "acme")["resets_at"]), (&json!("2026-12"), &json!("2027-01-01T00:00:00Z")));
        let v = accounts_now(&st).await;
        assert_eq!(account(&v, "acme")["resets_at"], json!(next_reset(Utc::now()).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)));
    }

    async fn project_get(st: &AppState, name: &str) -> Result<Value, (axum::http::StatusCode, String)> {
        super::project(State(st.clone()), Query(ProjectQuery { project: name.into() })).await.map(|j| j.0).map_err(|e| (e.0, e.1))
    }

    #[test]
    fn a_branch_name_is_encoded_for_the_query() {
        assert_eq!(encode("spec/454-ci-seguro"), "spec/454-ci-seguro");
        assert_eq!(encode("a+b&c#d"), "a%2Bb%26c%23d");
    }
}
