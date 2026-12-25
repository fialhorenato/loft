//! The Home's Stats tab: this calendar week's numbers (local time, weeks start on Monday) and the 11
//! weeks before it, with last week's up to the same moment. Commits come from each project's git log,
//! merged PRs and closed tickets from GitHub, runs and their estimated cost from the run ledger.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::Serialize;
use serde_json::Value;

use crate::state::AppState;

/// This week and the 11 before it.
pub const WEEKS: usize = 12;
/// Commits per day for Velocity: today and the 13 days before.
pub const DAYS: usize = 14;
/// A repo's merged PRs and closed issues are read from GitHub at most this often.
const GITHUB_TTL: Duration = Duration::from_secs(10 * 60);
/// Pages of 100 read per list and repo, at most: far past any real repo, it stops a server that never ends.
const MAX_PAGES: usize = 100;

/// The Monday 00:00 that starts the week `now` is in, in `now`'s zone.
pub fn week_start<Tz: TimeZone>(now: &DateTime<Tz>) -> DateTime<Tz> {
    let day = now.date_naive();
    midnight(&now.timezone(), day - chrono::Duration::days(day.weekday().num_days_from_monday().into()))
}

/// The same moment a week before `now`: the same weekday and wall-clock time (a DST change in between moves
/// it by an hour, not the clock).
pub fn last_week_same_moment<Tz: TimeZone>(now: &DateTime<Tz>) -> DateTime<Tz> {
    let wall = now.naive_local() - chrono::Duration::days(7);
    now.timezone().from_local_datetime(&wall).earliest().unwrap_or_else(|| now.clone() - chrono::Duration::days(7))
}

/// The start of day `d` in `tz`; 01:00 where a DST change skips midnight.
fn midnight<Tz: TimeZone>(tz: &Tz, d: NaiveDate) -> DateTime<Tz> {
    tz.from_local_datetime(&d.and_time(NaiveTime::MIN))
        .earliest()
        .or_else(|| tz.from_local_datetime(&d.and_hms_opt(1, 0, 0).unwrap()).earliest())
        .expect("a day has a start")
}

/// One number per week, oldest first, last week's up to the same moment as now, and the same split by
/// project (commits, PRs, tickets) or by agent id (runs, cost).
#[derive(Debug, Serialize)]
pub struct Series<T> {
    pub weeks: Vec<T>,
    pub previous: T,
    pub by: BTreeMap<String, Vec<T>>,
}

#[derive(Debug, Serialize)]
pub struct AgentName {
    pub id: String,
    /// None once the agent is deleted.
    pub name: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Daily {
    /// Local dates, oldest first: the last is today.
    pub days: Vec<String>,
    pub by: BTreeMap<String, Vec<i64>>,
}

/// `GET /api/stats/weeks`.
#[derive(Debug, Serialize)]
pub struct Weeks {
    pub now: String,
    /// Each week's Monday 00:00, oldest first: the last is this week.
    pub weeks: Vec<String>,
    /// The same moment last week: `previous` counts last week up to here.
    pub previous_until: String,
    pub commits: Series<i64>,
    pub prs_merged: Series<i64>,
    pub tickets_closed: Series<i64>,
    pub runs: Series<i64>,
    /// The same API list-price equivalent as the agents summary, in USD.
    pub cost_usd: Series<f64>,
    /// The agents in `runs.by` and `cost_usd.by`.
    pub agents: Vec<AgentName>,
    pub daily: Daily,
    /// The GitHub repos PRs and tickets are read from, each counted once.
    pub github_repos: usize,
    /// GitHub repos whose PRs or issues couldn't be read: "owner/repo: why". Their numbers are missing.
    pub github_errors: Vec<String>,
}

/// The weeks' bounds in milliseconds: week `i` is `starts[i]..starts[i + 1]`, this one ends at `now`.
struct Bounds {
    starts: Vec<i64>,
    now: i64,
    previous: (i64, i64),
}

impl Bounds {
    fn week(&self, t: i64) -> Option<usize> {
        if t < self.starts[0] || t >= self.now {
            return None;
        }
        Some(self.starts.partition_point(|s| *s <= t) - 1)
    }

    fn in_previous(&self, t: i64) -> bool {
        (self.previous.0..self.previous.1).contains(&t)
    }
}

impl<T: Copy + Default + std::ops::AddAssign> Series<T> {
    fn new() -> Self {
        Series { weeks: vec![T::default(); WEEKS], previous: T::default(), by: BTreeMap::new() }
    }

    /// Count `v` at time `t` (ms) for `key` (none: in the totals only).
    fn add(&mut self, b: &Bounds, t: i64, key: Option<&str>, v: T) {
        let Some(i) = b.week(t) else { return };
        self.weeks[i] += v;
        if b.in_previous(t) {
            self.previous += v;
        }
        if let Some(k) = key {
            self.by.entry(k.to_string()).or_insert_with(|| vec![T::default(); WEEKS])[i] += v;
        }
    }
}

/// A GitHub repo's merged PRs and closed issues, as times in ms, since `since` (ms).
#[derive(Clone, Default)]
pub struct GithubTimes {
    since: i64,
    merged: Vec<i64>,
    closed: Vec<i64>,
}

fn ms(v: &Value) -> Option<i64> {
    v.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.timestamp_millis())
}

/// Reads `slug`'s PRs merged and issues closed since `since`, a page of 100 at a time, newest first, to the end.
async fn read_github(state: &AppState, slug: &str, since: DateTime<Utc>) -> Result<GithubTimes> {
    let from = since.timestamp_millis();
    let mut out = GithubTimes { since: from, ..Default::default() };
    for page in 1..=MAX_PAGES {
        let v = crate::github::get(state, &format!("/repos/{slug}/pulls?state=closed&sort=updated&direction=desc&per_page=100&page={page}")).await?;
        let items = v.as_array().cloned().unwrap_or_default();
        out.merged.extend(items.iter().filter_map(|p| ms(&p["merged_at"])).filter(|t| *t >= from));
        // Sorted by last update: once one is older than `since`, every later one is too.
        if items.len() < 100 || items.last().and_then(|p| ms(&p["updated_at"])).is_some_and(|t| t < from) {
            break;
        }
        if page == MAX_PAGES {
            tracing::warn!("stats: {slug}: stopped reading merged PRs at {MAX_PAGES} pages");
        }
    }
    let since_q = since.format("%Y-%m-%dT%H:%M:%SZ");
    for page in 1..=MAX_PAGES {
        let v = crate::github::get(state, &format!("/repos/{slug}/issues?state=closed&since={since_q}&per_page=100&page={page}")).await?;
        let items = v.as_array().cloned().unwrap_or_default();
        // A ticket closed as not planned or a duplicate wasn't done; the issues list holds PRs too.
        let done = |i: &&Value| i.get("pull_request").is_none() && !matches!(i["state_reason"].as_str(), Some("not_planned" | "duplicate"));
        out.closed.extend(items.iter().filter(done).filter_map(|i| ms(&i["closed_at"])).filter(|t| *t >= from));
        if items.len() < 100 {
            break;
        }
        if page == MAX_PAGES {
            tracing::warn!("stats: {slug}: stopped reading closed issues at {MAX_PAGES} pages");
        }
    }
    Ok(out)
}

/// `slug`'s times since `since`, from the cache while it's fresh and reaches back far enough.
async fn github_times(state: &AppState, slug: &str, since: DateTime<Utc>) -> Result<GithubTimes> {
    if let Some((at, t)) = state.repos.stats.lock().unwrap().get(slug)
        && at.elapsed() < GITHUB_TTL
        && t.since <= since.timestamp_millis()
    {
        return Ok(t.clone());
    }
    let t = crate::github::as_source("stats", read_github(state, slug, since)).await?;
    state.repos.stats.lock().unwrap().insert(slug.to_string(), (Instant::now(), t.clone()));
    Ok(t)
}

/// The Stats tab's numbers for the 12 weeks up to `now`.
pub async fn weeks(state: &AppState, now: DateTime<Local>) -> Result<Weeks> {
    let this_week = week_start(&now);
    let monday = this_week.date_naive();
    let starts: Vec<DateTime<Local>> =
        (0..WEEKS).map(|i| midnight(&Local, monday - chrono::Duration::weeks((WEEKS - 1 - i) as i64))).collect();
    let until = last_week_same_moment(&now);
    let b = Bounds {
        starts: starts.iter().map(|s| s.timestamp_millis()).collect(),
        now: now.timestamp_millis(),
        previous: (starts[WEEKS - 2].timestamp_millis(), until.timestamp_millis()),
    };
    let first = starts[0].with_timezone(&Utc);

    // Commits, by project, from every branch's log but `pr-assets`, which only holds PR screenshots.
    let repos = crate::repos::list(state, false).await;
    let (after, before) = (format!("--since=@{}", first.timestamp()), format!("--until=@{}", now.timestamp()));
    let logs = futures::future::join_all(repos.iter().map(|r| {
        let dir = std::path::PathBuf::from(&r.path);
        let (after, before) = (after.clone(), before.clone());
        async move { crate::repos::git(&dir, &["log", "--exclude=refs/heads/pr-assets", "--exclude=refs/remotes/*/pr-assets", "--all", &after, &before, "--format=%ct"]).await.unwrap_or_default() }
    }))
    .await;
    let today = now.date_naive();
    let days: Vec<NaiveDate> = (0..DAYS).map(|i| today - chrono::Duration::days((DAYS - 1 - i) as i64)).collect();
    let mut commits = Series::new();
    let mut daily = BTreeMap::<String, Vec<i64>>::new();
    for (r, log) in repos.iter().zip(&logs) {
        for ts in log.lines().filter_map(|l| l.trim().parse::<i64>().ok()) {
            let t = ts * 1000;
            commits.add(&b, t, Some(&r.name), 1);
            let Some(day) = Local.timestamp_millis_opt(t).single().map(|d| d.date_naive()) else { continue };
            if t < b.now && let Some(i) = days.iter().position(|d| *d == day) {
                daily.entry(r.name.clone()).or_insert_with(|| vec![0; DAYS])[i] += 1;
            }
        }
    }

    // Merged PRs and closed tickets, by project; a GitHub repo two project folders share counts once.
    let mut seen = HashSet::new();
    let on_github: Vec<(String, String)> =
        repos.iter().filter_map(|r| Some((r.name.clone(), r.github.clone()?))).filter(|(_, s)| seen.insert(s.to_lowercase())).collect();
    let read = futures::future::join_all(on_github.iter().map(|(_, slug)| github_times(state, slug, first))).await;
    let (mut prs_merged, mut tickets_closed) = (Series::new(), Series::new());
    let mut github_errors = vec![];
    for ((name, slug), r) in on_github.iter().zip(read) {
        match r {
            Ok(t) => {
                t.merged.iter().for_each(|m| prs_merged.add(&b, *m, Some(name), 1));
                t.closed.iter().for_each(|c| tickets_closed.add(&b, *c, Some(name), 1));
            }
            Err(e) => github_errors.push(format!("{slug}: {e}")),
        }
    }

    // Runs and their cost, by agent.
    let (mut runs, mut cost_usd) = (Series::new(), Series::new());
    for (ended, agent, cost) in state.db.ledger_runs(&first.to_rfc3339(), &now.with_timezone(&Utc).to_rfc3339())? {
        let Some(t) = DateTime::parse_from_rfc3339(&ended).ok().map(|t| t.timestamp_millis()) else { continue };
        runs.add(&b, t, agent.as_deref(), 1);
        cost_usd.add(&b, t, agent.as_deref(), cost);
    }
    let names: HashMap<String, String> = state.db.list_agents()?.into_iter().map(|a| (a.id, a.name)).collect();
    let agents = runs.by.keys().map(|id| AgentName { id: id.clone(), name: names.get(id).cloned() }).collect();

    Ok(Weeks {
        now: now.to_rfc3339(),
        weeks: starts.iter().map(|s| s.to_rfc3339()).collect(),
        previous_until: until.to_rfc3339(),
        commits,
        prs_merged,
        tickets_closed,
        runs,
        cost_usd,
        agents,
        daily: Daily { days: days.iter().map(|d| d.format("%Y-%m-%d").to_string()).collect(), by: daily },
        github_repos: on_github.len(),
        github_errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, Timelike, Weekday};
    use serde_json::json;

    fn at(s: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(s).unwrap()
    }

    #[test]
    fn a_week_starts_on_monday_at_midnight_and_last_week_is_read_up_to_the_same_moment() {
        assert_eq!(week_start(&at("2026-12-03T15:40:00-03:00")), at("2026-11-30T00:00:00-03:00"));
        assert_eq!(week_start(&at("2026-11-30T00:00:00-03:00")), at("2026-11-30T00:00:00-03:00"), "Monday 00:00 starts its own week");
        assert_eq!(week_start(&at("2026-11-29T23:59:59-03:00")), at("2026-11-23T00:00:00-03:00"), "Sunday is the week's last day");
        assert_eq!(week_start(&at("2027-01-01T10:00:00+09:00")), at("2026-12-28T00:00:00+09:00"), "across a year");
        assert_eq!(last_week_same_moment(&at("2026-12-03T15:40:00-03:00")), at("2026-11-26T15:40:00-03:00"));
    }

    /// Commit an empty commit in `dir` dated `t`.
    fn commit(dir: &std::path::Path, t: DateTime<Local>, msg: &str) {
        let date = format!("@{} +0000", t.timestamp());
        let ok = crate::sys::command("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=T", "-c", "user.email=t@x.io", "commit", "-q", "--allow-empty", "-m", msg])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_DATE", &date)
            .env("GIT_COMMITTER_DATE", &date)
            .status()
            .unwrap()
            .success();
        assert!(ok);
    }

    /// A run of `agent` that ended at `t` and cost `cost`, as the run ledger keeps it.
    fn ran(st: &AppState, agent: &str, t: DateTime<Local>, cost: f64) {
        st.db.add_message(agent, None, "system", "run_end", "", json!({ "cost_usd": cost })).unwrap();
        st.db.conn().execute("UPDATE run_ledger SET ended_at = ?1 WHERE rowid = (SELECT max(rowid) FROM run_ledger)", [t.with_timezone(&Utc).to_rfc3339()]).unwrap();
    }

    #[tokio::test]
    async fn the_week_numbers_count_by_calendar_week_project_and_agent_with_last_week_up_to_now() {
        let st = crate::mirror::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        crate::mirror::tests::project(&st, "alpha", Some("https://github.com/octo/alpha"));
        crate::mirror::tests::project(&st, "beta", Some(""));
        let projects = st.settings.boot().projects_dir.clone();

        // Now is this week's Thursday 15:40, or last week's while this one's is still ahead.
        let real = Local::now();
        let mut now = midnight(&Local, week_start(&real).date_naive() + chrono::Duration::days(3)).with_hour(15).unwrap().with_minute(40).unwrap();
        if now > real {
            now = midnight(&Local, now.date_naive() - chrono::Duration::days(7)).with_hour(15).unwrap().with_minute(40).unwrap();
        }
        let start = week_start(&now);
        assert_eq!((start.weekday(), start.hour(), start.minute()), (Weekday::Mon, 0, 0));
        let last = midnight(&Local, start.date_naive() - chrono::Duration::days(7));
        let same = last_week_same_moment(&now);
        let first = midnight(&Local, start.date_naive() - chrono::Duration::weeks(11));
        let h = chrono::Duration::hours;
        let m = chrono::Duration::minutes;

        let alpha = projects.join("alpha");
        commit(&alpha, first - h(1), "before the 12 weeks");
        commit(&alpha, first + h(1), "the oldest week");
        commit(&alpha, last + h(1), "last Monday");
        commit(&alpha, same - m(1), "last week, just before the same moment");
        commit(&alpha, same + m(1), "last week, just after it");
        commit(&alpha, start - h(1), "Sunday night");
        commit(&alpha, start + h(1), "Monday 01:00");
        commit(&alpha, now + m(5), "after now");
        let beta = projects.join("beta");
        commit(&beta, start + h(2), "Monday 02:00");
        commit(&beta, start + chrono::Duration::days(1), "Tuesday");

        let iso = |t: DateTime<Local>| t.with_timezone(&Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        fake.route("GET", "/repos/octo/alpha/pulls", 200, json!([
            { "number": 5, "merged_at": iso(start + h(3)), "updated_at": iso(start + h(3)) },
            { "number": 4, "merged_at": null, "updated_at": iso(start + h(2)) },
            { "number": 3, "merged_at": iso(same + m(1)), "updated_at": iso(same + m(1)) },
            { "number": 2, "merged_at": iso(same - m(1)), "updated_at": iso(same - m(1)) },
            { "number": 1, "merged_at": iso(first - h(1)), "updated_at": iso(first - h(1)) },
        ]));
        fake.route("GET", "/repos/octo/alpha/issues", 200, json!([
            { "number": 15, "closed_at": iso(start + h(4)), "state_reason": "completed" },
            { "number": 14, "closed_at": iso(start + h(4)), "pull_request": {} },
            { "number": 13, "closed_at": iso(start + h(4)), "state_reason": "not_planned" },
            { "number": 12, "closed_at": iso(last + h(4)), "state_reason": "completed" },
        ]));

        let ids: HashMap<String, String> = st.db.list_agents().unwrap().into_iter().map(|a| (a.name.clone(), a.id)).collect();
        let (a, b) = (ids["alpha-dev"].as_str(), ids["beta-dev"].as_str());
        ran(&st, a, start + h(1), 1.0);
        ran(&st, a, start + h(5), 0.5);
        ran(&st, b, start + h(6), 0.25);
        ran(&st, a, last + h(1), 2.0);
        ran(&st, b, same + m(1), 4.0);
        ran(&st, a, now + m(1), 8.0);

        let w = weeks(&st, now).await.unwrap();
        assert_eq!(w.weeks.len(), WEEKS);
        assert_eq!(w.weeks[WEEKS - 1], start.to_rfc3339());
        assert_eq!(w.weeks[0], first.to_rfc3339());
        assert_eq!(w.previous_until, same.to_rfc3339());
        let (this, prev) = (WEEKS - 1, WEEKS - 2);

        assert_eq!((w.commits.weeks[this], w.commits.weeks[prev], w.commits.weeks[0]), (3, 4, 1), "Sunday night is last week; Monday 01:00 this one; nothing after now");
        assert_eq!(w.commits.previous, 2, "last Monday and just before the same moment");
        assert_eq!(w.commits.by["alpha"][this], 1);
        assert_eq!(w.commits.by["beta"][this], 2);
        assert_eq!(w.commits.weeks.iter().sum::<i64>(), 8);
        let tue = w.daily.days.iter().position(|d| *d == (start + chrono::Duration::days(1)).format("%Y-%m-%d").to_string()).unwrap();
        assert_eq!(w.daily.days.len(), DAYS);
        assert_eq!(w.daily.days[DAYS - 1], now.format("%Y-%m-%d").to_string());
        assert_eq!(w.daily.by["beta"][tue], 1);
        assert_eq!(w.daily.by["alpha"][tue - 1], 1, "Monday 01:00");

        assert_eq!((w.prs_merged.weeks[this], w.prs_merged.weeks[prev], w.prs_merged.previous), (1, 2, 1), "a closed PR that wasn't merged doesn't count");
        assert_eq!(w.prs_merged.by["alpha"][this], 1);
        assert!(!w.prs_merged.by.contains_key("beta"), "a project with no GitHub repo has no PRs");
        assert_eq!((w.tickets_closed.weeks[this], w.tickets_closed.previous), (1, 1), "PRs and tickets closed as not planned don't count");

        assert_eq!((w.runs.weeks[this], w.runs.weeks[prev], w.runs.previous), (3, 2, 1));
        assert_eq!((w.runs.by[a][this], w.runs.by[b][this]), (2, 1));
        assert!((w.cost_usd.weeks[this] - 1.75).abs() < 1e-9);
        assert!((w.cost_usd.previous - 2.0).abs() < 1e-9);
        assert!((w.cost_usd.by[b][prev] - 4.0).abs() < 1e-9);
        let names: Vec<(&str, Option<&str>)> = w.agents.iter().map(|x| (x.id.as_str(), x.name.as_deref())).collect();
        assert!(names.contains(&(a, Some("alpha-dev"))) && names.contains(&(b, Some("beta-dev"))));
        assert!(w.github_errors.is_empty());
        assert_eq!(w.github_repos, 1);

        // GitHub is read once in a while, not on every visit.
        let reads = fake.seen("/repos/octo/alpha").len();
        assert_eq!(reads, 2);
        weeks(&st, now).await.unwrap();
        assert_eq!(fake.seen("/repos/octo/alpha").len(), reads);
    }

    #[tokio::test]
    async fn pr_screenshots_arent_commits_and_a_busy_repo_is_read_to_the_end() {
        let st = crate::mirror::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        crate::mirror::tests::project(&st, "busy", Some("https://github.com/octo/busy"));
        let now = Local::now();
        let t = week_start(&now) + (now - week_start(&now)) / 2;
        let dir = st.settings.boot().projects_dir.join("busy");
        let git = |args: &[&str]| assert!(crate::sys::command("git").arg("-C").arg(&dir).args(args).status().unwrap().success());
        commit(&dir, t, "work");
        let out = crate::sys::command("git").arg("-C").arg(&dir).args(["symbolic-ref", "--short", "HEAD"]).output().unwrap();
        let branch = String::from_utf8(out.stdout).unwrap().trim().to_string();
        // Screenshots go on an orphan `pr-assets` branch, here and on the remote.
        git(&["checkout", "-q", "--orphan", "pr-assets"]);
        commit(&dir, t, "pr1/shot.png");
        commit(&dir, t, "pr2/shot.png");
        git(&["update-ref", "refs/remotes/origin/pr-assets", "HEAD"]);
        git(&["checkout", "-q", &branch]);

        // 601 PRs merged this week: six full pages and one more.
        let iso = t.with_timezone(&Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let pr = |n: usize| json!({ "number": n, "merged_at": iso, "updated_at": iso });
        for page in 1..=6 {
            let path = format!("/repos/octo/busy/pulls?state=closed&sort=updated&direction=desc&per_page=100&page={page}");
            fake.route("GET", &path, 200, json!((0..100).map(|i| pr(page * 100 + i)).collect::<Vec<_>>()));
        }
        fake.route("GET", "/repos/octo/busy/pulls", 200, json!([pr(1)]));
        fake.route("GET", "/repos/octo/busy/issues", 200, json!([]));

        let w = weeks(&st, now).await.unwrap();
        assert_eq!(w.commits.weeks[WEEKS - 1], 1, "only the commit outside pr-assets");
        assert_eq!(w.prs_merged.weeks[WEEKS - 1], 601, "every page, not the first five");
        assert!(w.github_errors.is_empty(), "{:?}", w.github_errors);
    }

    struct Sink(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_server_that_answers_full_pages_forever_is_read_to_the_cap() {
        let st = crate::mirror::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        crate::mirror::tests::project(&st, "endless", Some("https://github.com/octo/endless"));
        let now = Local::now();
        let iso = now.with_timezone(&Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string();
        // Every page is full and recent, whatever page is asked for.
        fake.route("GET", "/repos/octo/endless/pulls", 200, json!((0..100).map(|n| json!({ "number": n, "merged_at": iso, "updated_at": iso })).collect::<Vec<_>>()));
        fake.route("GET", "/repos/octo/endless/issues", 200, json!((0..100).map(|n| json!({ "number": n, "closed_at": iso })).collect::<Vec<_>>()));

        // The warnings, caught on this test's thread; a missing cap fails on the timeout instead of hanging.
        let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let sink = log.clone();
        let _logs = tracing::subscriber::set_default(
            tracing_subscriber::fmt().with_ansi(false).with_writer(move || Sink(sink.clone())).finish(),
        );
        let w = tokio::time::timeout(Duration::from_secs(30), weeks(&st, now)).await.expect("stopped at the cap").unwrap();
        let log = String::from_utf8(log.lock().unwrap().clone()).unwrap();
        assert!(log.contains("octo/endless: stopped reading merged PRs at 100 pages"), "{log}");
        assert!(log.contains("octo/endless: stopped reading closed issues at 100 pages"), "{log}");
        assert_eq!(fake.seen("/repos/octo/endless/pulls").len(), MAX_PAGES);
        assert_eq!(fake.seen("/repos/octo/endless/issues").len(), MAX_PAGES);
        assert_eq!(w.prs_merged.weeks[WEEKS - 1], 100 * MAX_PAGES as i64, "what was read still counts");
        assert!(w.github_errors.is_empty(), "{:?}", w.github_errors);
    }

    #[tokio::test]
    async fn a_github_repo_that_cant_be_read_leaves_the_rest() {
        let st = crate::mirror::tests::state();
        let fake = crate::github::tests::own_fake(&st);
        crate::mirror::tests::project(&st, "gone", Some("https://github.com/octo/gone"));
        let now = Local::now();
        commit(&st.settings.boot().projects_dir.join("gone"), week_start(&now) + (now - week_start(&now)) / 2, "this week");
        fake.route("GET", "/repos/octo/gone/pulls", 404, json!({ "message": "Not Found" }));
        let w = weeks(&st, now).await.unwrap();
        assert_eq!(w.commits.weeks[WEEKS - 1], 1);
        assert_eq!((w.github_errors.len(), w.github_repos), (1, 1));
        assert!(w.github_errors[0].starts_with("octo/gone: "), "{:?}", w.github_errors);
        assert!(w.prs_merged.weeks.iter().all(|n| *n == 0));
    }
}
