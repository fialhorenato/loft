//! Deliveries: Loft running a spec's tickets from published to merged, with no agent coordinating it. The
//! Dev builds one ticket at a time, and starts the next unblocked one while its last is in review. The
//! record (`db::Delivery`) is written when the spec is published and its tickets added as they are; "Start
//! delivery" on the end-of-planning card, or on a spec's or a standalone ticket's issue page, starts the
//! first one. A spec published earlier gets its record from GitHub there.

use axum::Json;
use chrono::{DateTime, Utc};
use axum::extract::{Path, State};
use serde_json::{Value, json};

use crate::api::{ApiResult, bad, not_found};
use crate::db::{Delivery, DeliveryTicket};
use crate::state::AppState;
use crate::sys::Canonical;

/// Has Loft track the Delivery's PR, owned by its Dev or else its planner, so its card shows and checkers can
/// set verdicts on it. A PR Loft already tracks keeps its owner and is read again: the planner, when it was
/// opened before a Dev was assigned, which is the same team.
pub async fn track_pr(state: &AppState, d: &Delivery) {
    let Some(pr) = d.pr else { return };
    if let Ok(Some(known)) = state.db.pull_request_by_number(&d.repo, pr) {
        let _ = crate::prs::refresh(state, &known.id).await;
        return;
    }
    let owner = [&d.dev, &d.planner].into_iter().find(|id| !id.is_empty() && matches!(state.db.get_agent(id), Ok(Some(_))));
    if let Some(owner) = owner
        && let Err(e) = crate::prs::register(state, owner, &d.repo, pr, None).await
    {
        tracing::warn!("delivery {}#{}: couldn't track PR #{pr}: {e}", d.repo, d.spec);
    }
}

/// On start-up: tracks the PRs of Deliveries not yet settled, opened before Loft tracked them.
pub async fn track_open_prs(state: AppState) {
    for s in ["planned", "running", "final_review", "final_fixes", "needs_human", "stalled", "paused"] {
        for d in state.db.deliveries_in_state(s).unwrap_or_default() {
            track_pr(&state, &d).await;
        }
    }
}

/// The Delivery of spec #spec on `repo`, made when the spec is published, with its branch. A record
/// already there keeps what it has, and gets the branch if it had none.
pub fn record_spec(state: &AppState, repo: &str, spec: i64, project: &str, planner: &str, branch: &str) {
    locked(repo, spec, || {
        let d = match state.db.get_delivery(repo, spec) {
            Ok(Some(mut d)) => {
                if d.branch.is_empty() {
                    d.branch = branch.into();
                }
                if d.project.is_empty() {
                    (d.project, d.planner) = (project.into(), planner.into());
                    d.group = group_for(&state.db.list_agents().unwrap_or_default(), project, planner);
                }
                d
            }
            Ok(None) => Delivery {
                repo: repo.into(),
                spec,
                project: project.into(),
                planner: planner.into(),
                group: group_for(&state.db.list_agents().unwrap_or_default(), project, planner),
                branch: branch.into(),
                pr: None,
                state: "planned".into(),
                resume_to: String::new(),
                stall_reason: String::new(),
                stall_resets_at: String::new(),
                stalled_at: String::new(),
                stalled_on: vec![],
                stall_ask: None,
                lead_resumes: vec![],
                brake: String::new(),
                auto_resumes: vec![],
                quiet: false,
                taken_by: String::new(),
                kept_label: vec![],
                opened: false,
                done_at: String::new(),
                ready_retry: false,
                merge_closed: false,
                tickets: vec![],
                current: None,
                dev: String::new(),
                final_rounds: 0,
                final_ci: String::new(),
                final_ci_since: String::new(),
                final_ci_fix: String::new(),
                final_no_ci: String::new(),
                actions_runs: Default::default(),
                reviewed_to: String::new(),
                draft_again: None,
                billing: None,
                infra: None,
                ci_queued_since: String::new(),
                ci_head: String::new(),
                ci_head_seen: String::new(),
                workflows: None,
                last_notes: String::new(),
                migrated: false,
                standalone: false,
                local: false,
                spec_id: String::new(),
                base: String::new(),
                bases: Default::default(),
                title: String::new(),
                design: None,
                created_at: crate::db::now(),
            },
            Err(e) => return tracing::warn!("delivery {repo}#{spec}: {e}"),
        };
        if state.db.save_delivery(&d).is_ok() {
            changed(state, &d);
        }
    });
}

/// Tells the clients showing the Delivery that it changed.
fn changed(state: &AppState, d: &Delivery) {
    state.emit(crate::state::Event::Delivery { repo: d.repo.clone(), spec: d.spec });
}

/// The Delivery of standalone ticket #n on `repo`, its only ticket, on the branch `ticket/<N>-<slug>`.
/// One already there is left as it is. The branch and its PR are made when the Delivery starts.
pub fn record_standalone(state: &AppState, repo: &str, n: i64, title: &str, project: &str, planner: &str) {
    if !matches!(state.db.get_delivery(repo, n), Ok(None)) {
        return;
    }
    record_spec(state, repo, n, project, planner, &crate::planning::ticket_branch(n, title));
    update(state, repo, n, |d| d.standalone = true);
    record_ticket(state, repo, n, n, title, vec![]);
}

/// The `repo` key of a plan kept in Loft in `project`.
pub fn local_repo(project: &str) -> String {
    format!("loft:{}", project.trim())
}

/// The Delivery of the plan kept in Loft whose spec is Loft issue `spec_id`.
pub fn local_of(state: &AppState, project: &str, spec_id: &str) -> Option<Delivery> {
    state.db.deliveries(&local_repo(project), false).ok()?.into_iter().find(|d| d.spec_id == spec_id)
}

/// The Delivery kept in Loft whose spec (or standalone ticket) is Loft issue `id`, in whichever project it
/// started: one whose issue moved to another project since keeps it.
pub(crate) fn local_of_issue(state: &AppState, id: &str) -> Option<Delivery> {
    state.db.all_deliveries().ok()?.into_iter().find(|d| d.local && d.spec_id == id)
}

/// The Delivery of a plan kept in Loft, made when its spec is saved: the next number in the project, and
/// the spec branch `spec/<number>-<slug>` it gets in the project's own repo when it starts.
pub fn record_local_spec(state: &AppState, project: &str, spec_id: &str, title: &str, planner: &str) {
    if local_of(state, project, spec_id).is_some() {
        return;
    }
    let repo = local_repo(project);
    let n = state.db.deliveries(&repo, false).unwrap_or_default().iter().map(|d| d.spec).max().unwrap_or(0) + 1;
    record_spec(state, &repo, n, project.trim(), planner, &crate::planning::spec_branch(n, title));
    update(state, &repo, n, |d| (d.local, d.spec_id, d.title) = (true, spec_id.into(), title.into()));
}

/// Adds a ticket of a plan kept in Loft to its Delivery: numbered in the plan, blocked by the tickets with
/// the Loft issues `blocked_by`, changing `repo` inside the project folder (empty: the folder itself). One
/// already there is left as it is, but takes a `repo` given before the Delivery starts.
pub fn record_local_ticket(state: &AppState, project: &str, spec_id: &str, id: &str, title: &str, blocked_by: &[String], repo: &str) {
    let Some(d) = local_of(state, project, spec_id) else { return };
    update(state, &d.repo, d.spec, |d| {
        let planned = d.state == "planned";
        if let Some(t) = d.tickets.iter_mut().find(|t| t.id == id) {
            if planned && !repo.is_empty() {
                t.repo = repo.into();
            }
            return;
        }
        let number = d.tickets.iter().map(|t| t.number).max().unwrap_or(0) + 1;
        let blocked_by = d.tickets.iter().filter(|t| blocked_by.contains(&t.id)).map(|t| t.number).collect();
        d.tickets.push(DeliveryTicket { id: id.into(), repo: repo.into(), ..DeliveryTicket::new(number, title, blocked_by, "open") });
    });
}

/// The Delivery of standalone Loft issue `id`, a ticket under no spec, kept in Loft like a plan: its only
/// ticket, on the branch `ticket/<number>-<slug>` it gets in the project's own repo when it starts. One
/// already there is left as it is.
pub fn record_local_standalone(state: &AppState, project: &str, id: &str, title: &str, planner: &str) {
    if local_of(state, project, id).is_some() {
        return;
    }
    record_local_spec(state, project, id, title, planner);
    let Some(d) = local_of(state, project, id) else { return };
    update(state, &d.repo, d.spec, |d| {
        (d.standalone, d.branch) = (true, crate::planning::ticket_branch(d.spec, title));
        d.tickets = vec![DeliveryTicket { id: id.into(), ..DeliveryTicket::new(1, title, vec![], "open") }];
    });
}

/// Changes the Delivery of spec #spec on `repo`, if it has one, and saves it. An ended one keeps no spec mockups and no
/// design: also one attached while it ended, and, when it is reopened, one it kept from a build before this rule.
pub fn update(state: &AppState, repo: &str, spec: i64, f: impl FnOnce(&mut Delivery)) -> Option<Delivery> {
    let saved = locked(repo, spec, || {
        let mut d = state.db.get_delivery(repo, spec).ok()??;
        let ended = |d: &Delivery| matches!(d.state.as_str(), "settled" | "merged");
        let was = ended(&d);
        f(&mut d);
        // The spec has ended (or had, before a reopen): its mockups are gone or go, and so does the design that names them.
        let now = ended(&d);
        if was || now {
            d.design = None;
        }
        state.db.save_delivery(&d).ok()?;
        Some((d, now))
    });
    let (d, now) = saved?;
    if now {
        crate::design::forget_mockups(state, &d);
    }
    changed(state, &d);
    Some(d)
}

/// Runs `body` (a read of the Delivery of spec #spec on `repo`, a change and its save) holding that Delivery's lock, so
/// two changes at once (an end and a design attached) both stay.
fn locked<T>(repo: &str, spec: i64, body: impl FnOnce() -> T) -> T {
    let key = (repo.to_string(), spec);
    let lock = UPDATING.lock().unwrap_or_else(|e| e.into_inner()).entry(key.clone()).or_default().clone();
    let done = {
        let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
        body()
    };
    // Its lock goes once nothing else holds it (only the map and this call do): one waiting keeps it.
    let mut locks = UPDATING.lock().unwrap_or_else(|e| e.into_inner());
    if std::sync::Arc::strong_count(&lock) == 2 {
        locks.remove(&key);
    }
    done
}

/// The lock of each Delivery that [`locked`] holds, by repo and spec: without it the later of two saves writes back what it read
/// before the other saved, and the other's change is lost. A lock is taken out of it, and an update takes its own, only
/// with the map held, so one nothing else holds can go.
type Locks = std::collections::HashMap<(String, i64), std::sync::Arc<std::sync::Mutex<()>>>;
static UPDATING: std::sync::LazyLock<std::sync::Mutex<Locks>> = std::sync::LazyLock::new(Default::default);

/// What a Delivery wake asks of its agent: the step, and the call that moves it on.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// Hand the ready tickets out to Devs: ends with `assign_ticket`, or with nothing left to hand out.
    Assign,
    /// Build ticket #ticket, after `round` changes rounds: ends with `submit_ticket`.
    Build { ticket: i64, round: u32 },
    /// Review ticket #ticket as `role` in changes round `round`: ends with `review_ticket`.
    Review { ticket: i64, role: String, round: u32 },
    /// The final Code Review, after `round` rounds of fixes: ends with `review_ticket`.
    FinalReview { round: u32 },
    /// Fix what the final Code Review found in round `round`: ends with `submit_ticket`.
    FinalFixes { round: u32 },
}

impl Step {
    /// Whether `d` still waits on this step: its call never came.
    fn waiting(&self, state: &AppState, d: &Delivery) -> bool {
        match self {
            // Tickets being worked keep the Delivery going, and their close wakes the Lead again; one whose Dev waits doesn't.
            Step::Assign => d.state == "running" && !ready_tickets(state, d).is_empty() && none_working(d),
            // A ticket its Dev reported as waiting (`wait_ticket`) waits on what it names, not on the Dev.
            Step::Build { ticket, round } => d.ticket(*ticket).is_some_and(|t| t.building() && t.rounds == *round),
            Step::Review { ticket, role, round } => d.ticket(*ticket).is_some_and(|t| t.state == "review" && t.rounds == *round && t.verdicts.get(role).is_some_and(|v| v == "pending")),
            // A pass whose ready call failed waits on Loft's retry, not on the Code reviewer.
            Step::FinalReview { round } => d.step_state() == "final_review" && d.final_rounds == *round && !d.ready_retry,
            Step::FinalFixes { round } => d.step_state() == "final_fixes" && d.final_rounds == *round,
        }
    }
}

/// A Delivery wake: the step of the Delivery of spec #spec on `repo` it woke an agent for. It goes with the
/// wake's prompt, queued or not, to the run that takes it (`agents::start_with`), checked when that run ends.
#[derive(Clone, Debug, PartialEq)]
pub struct Wake {
    pub repo: String,
    pub spec: i64,
    pub step: Step,
}

fn wake_for(d: &Delivery, step: Step) -> Wake {
    Wake { repo: d.repo.clone(), spec: d.spec, step }
}

/// A run of `agent_id` ended (`failed`: claude reported an error, or exited without a result nobody asked
/// for). Each Delivery step it was woken for that still waits on its call stalls its Delivery, unless
/// another Delivery wake for the agent is still queued: the run that takes it carries on.
#[cfg(test)]
pub async fn run_ended(state: &AppState, agent_id: &str, failed: bool) {
    run_ended_with(state, agent_id, failed.then_some("")).await
}

/// Like `run_ended`, with the error the failed run ended with (None when it didn't fail): a stall says whether
/// it was the plan's usage limit, an API error or any other failure.
pub async fn run_ended_with(state: &AppState, agent_id: &str, error: Option<&str>) {
    let ended = {
        let mut rt = state.rt.lock().unwrap();
        let ended = rt.delivery_running.remove(agent_id).unwrap_or_default();
        if let Some(q) = rt.delivery_queued.get_mut(agent_id).filter(|q| !q.is_empty()) {
            // The run that takes the queue carries on: it checks these steps too when it ends, whichever
            // Delivery its own wake is for.
            q.extend(ended.into_iter().map(|w| (w, None)));
            return;
        }
        ended
    };
    for w in ended {
        let _held = state.publish_locks.of(&w.repo).lock_owned().await;
        let Some(d) = state.db.get_delivery(&w.repo, w.spec).ok().flatten() else { continue };
        // A Dev whose ticket the Lead moved to another one has nothing left to submit.
        if let Step::Build { ticket, .. } = &w.step
            && d.ticket(*ticket).is_some_and(|t| builder_id(&d, t) != agent_id)
        {
            continue;
        }
        if w.step.waiting(state, &d) {
            let ticket = match &w.step {
                Step::Build { ticket, .. } | Step::Review { ticket, .. } => Some(*ticket),
                _ => None,
            };
            let ask = last_ask(state, agent_id, ticket);
            let (reason, resets_at) = match error {
                Some(e) => classify_run_error(state, e).await,
                None => ("no_call", None),
            };
            stall_for(state, &d, reason, resets_at, ticket.into_iter().collect(), Some(agent_id), ask);
        }
    }
}

/// Why a failed run stalled its Delivery, from the error it ended with: "usage_limit" (Claude Code's plan limit
/// message, with when it frees), "api_error" (529, overloaded or another 5xx from the API) or "run_failed".
async fn classify_run_error(state: &AppState, error: &str) -> (&'static str, Option<DateTime<Utc>>) {
    let now = Utc::now();
    let (reason, resets_at) = classify_error_text(error, now);
    if reason != "usage_limit" || resets_at.is_some() {
        return (reason, resets_at);
    }
    // The error names no time: the plan's 5-hour window says, else five hours from now.
    let usage = crate::usage::get(state).await;
    let window = usage["windows"].as_array().and_then(|w| w.iter().find(|w| w["key"] == "five_hour"));
    let from_plan = window.and_then(|w| w["resets_at"].as_str()).and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.with_timezone(&Utc)).filter(|t| *t > now);
    (reason, Some(from_plan.unwrap_or(now + chrono::Duration::hours(5))))
}

/// The pure part of `classify_run_error`: the reason, and the reset time when the message carries one.
fn classify_error_text(error: &str, now: DateTime<Utc>) -> (&'static str, Option<DateTime<Utc>>) {
    let m = error.to_lowercase();
    let limit = m.contains("usage limit") || m.contains("hit your limit") || m.contains("hit your session limit") || m.contains("hit your weekly limit") || (m.contains("limit reached") && !m.contains("rate"));
    if limit {
        return ("usage_limit", limit_resets_at(error, now));
    }
    let server = m.contains("overloaded") || m.contains("529") || m.contains("internal server error") || m.contains("service unavailable") || m.contains("bad gateway") || m.contains("gateway timeout")
        || m.find("api error: 5").is_some_and(|i| m[i + 11..].starts_with(|c: char| c.is_ascii_digit()));
    if server {
        return ("api_error", None);
    }
    ("run_failed", None)
}

/// When a usage limit frees, from Claude Code's message: "Claude AI usage limit reached|1760000000" (Unix seconds),
/// or "You've hit your limit · resets 3pm (America/Sao_Paulo)" / "resets 3:30pm" / "resets Nov 24, 9am", on this Mac's clock.
fn limit_resets_at(error: &str, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    use chrono::{Local, NaiveDate, TimeZone};
    if let Some((_, tail)) = error.split_once('|') {
        let digits: String = tail.trim_start().chars().take_while(char::is_ascii_digit).collect();
        if (10..=13).contains(&digits.len()) {
            let n: i64 = digits.parse().ok()?;
            return DateTime::from_timestamp(if digits.len() == 13 { n / 1000 } else { n }, 0);
        }
    }
    let lower = error.to_lowercase();
    let rest = lower.split_once("resets")?.1.trim_start().trim_start_matches("at").trim_start();
    let rest = rest.split('(').next()?.trim();
    // An optional "Nov 24," before the time.
    let (date, clock) = match rest.split_once(',') {
        Some((d, c)) => (Some(d.trim()), c.trim()),
        None => (None, rest),
    };
    let clock = clock.split_whitespace().collect::<String>();
    let (num, pm) = clock.strip_suffix("pm").map(|n| (n, Some(true))).or_else(|| clock.strip_suffix("am").map(|n| (n, Some(false)))).unwrap_or((clock.as_str(), None));
    let (h, min) = num.split_once(':').map_or((num, "0"), |(h, m)| (h, m));
    let (mut h, min): (u32, u32) = (h.parse().ok()?, min.parse().ok()?);
    match pm {
        Some(true) if h < 12 => h += 12,
        Some(false) if h == 12 => h = 0,
        _ => {}
    }
    let today = now.with_timezone(&Local).date_naive();
    let at = |day: NaiveDate| Local.from_local_datetime(&day.and_hms_opt(h, min, 0)?).earliest().map(|t| t.with_timezone(&Utc));
    match date {
        None => {
            let t = at(today)?;
            if t > now { Some(t) } else { at(today.succ_opt()?) }
        }
        Some(d) => {
            let (mon, day) = d.split_once(' ')?;
            let month = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| mon.starts_with(m))? as u32 + 1;
            let day: u32 = day.trim().parse().ok()?;
            let t = at(NaiveDate::from_ymd_opt(chrono::Datelike::year(&today), month, day)?)?;
            if t > now { Some(t) } else { at(NaiveDate::from_ymd_opt(chrono::Datelike::year(&today) + 1, month, day)?) }
        }
    }
}

/// What the run of `agent_id` that just ended asked the user, when its last reply ends with a question: a
/// Delivery it stalls shows it in Needs you, so the user sees what the agent waits for.
fn last_ask(state: &AppState, agent_id: &str, ticket: Option<i64>) -> Option<crate::db::StallAsk> {
    let msgs = state.db.list_messages(agent_id, 50, None).ok()?;
    let last = msgs.iter().rposition(|m| m.role == "assistant" && m.kind == "text" && m.meta["subagent"].is_null())?;
    // A reply from an earlier run doesn't count: this one ended without any.
    if msgs[last..].iter().any(|m| m.kind == "run_start") {
        return None;
    }
    let reply = &msgs[last];
    Some(crate::db::StallAsk { agent: agent_id.into(), ticket, question: asked(&reply.content)?, text: reply.content.clone() })
}

/// The question a reply ends with: the last line that ends with `?`, when it's among the reply's last three
/// lines (a closing "Let me know." still leaves the question at the end). Markdown emphasis is dropped.
fn asked(reply: &str) -> Option<String> {
    let lines: Vec<&str> = reply.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines.iter().rev().take(3).find(|l| l.trim_end_matches(['*', '_', ')', '`']).ends_with('?')).map(|l| {
        l.trim_start_matches(['#', '>', '-', '*', ' ']).replace("**", "").replace('`', "")
    })
}

/// Marks `d` stalled with `reason`, remembering the state to go back to. Only a Delivery whose step an
/// agent should be working on: never a paused one, nor one waiting for the user (`needs_human`). `who` is
/// the agent whose run ended, and `ask` what that run asked the user. The team's Lead is woken with it.
fn stall(state: &AppState, d: &Delivery, reason: &str, tickets: Vec<i64>, who: Option<&str>, ask: Option<crate::db::StallAsk>) -> Option<Delivery> {
    stall_for(state, d, reason, None, tickets, who, ask)
}

/// `stall`, with the time a "usage_limit" stall frees.
#[allow(clippy::too_many_arguments)]
fn stall_for(state: &AppState, d: &Delivery, reason: &str, resets_at: Option<DateTime<Utc>>, tickets: Vec<i64>, who: Option<&str>, ask: Option<crate::db::StallAsk>) -> Option<Delivery> {
    // A Billing block (or an infrastructure failure) takes over a stall already there: it's what the user must fix
    // first, and its Resume resumes the tickets that stalled before it too. A new stall, so a new Needs you item. It
    // never takes over another of its kind: a Billing block stays one until its Resume.
    if d.state == "stalled" && crate::db::ci_stall(reason) && !crate::db::ci_stall(&d.stall_reason) {
        tracing::info!("delivery {}#{}: stalled ({reason})", d.repo, d.spec);
        let d = update(state, &d.repo, d.spec, |d| {
            (d.stall_reason, d.stalled_at, d.quiet) = (reason.into(), crate::db::now(), false);
            d.stall_resets_at = resets_at.map(|t| t.to_rfc3339()).unwrap_or_default();
            let new: Vec<i64> = tickets.iter().copied().filter(|n| !d.stalled_on.contains(n)).collect();
            d.stalled_on.extend(new);
        })?;
        tell_lead(state, &d, &tickets, who);
        return Some(d);
    }
    // Already stalled: another ticket's step joins the ones that stall it.
    if d.state == "stalled" && !tickets.is_empty() {
        let new: Vec<i64> = tickets.iter().copied().filter(|n| !d.stalled_on.contains(n)).collect();
        let was_quiet = d.quiet;
        let d = update(state, &d.repo, d.spec, |d| {
            d.stalled_on.extend(&new);
            if ask.is_some() {
                d.stall_ask = ask;
            }
            // Joining a quiet restart stall: Loft won't resume it now, so it's a new Needs you item, pushed, and
            // the Lead told even with no new ticket.
            if d.quiet {
                (d.quiet, d.stalled_at) = (false, crate::db::now());
            }
        })?;
        if !new.is_empty() {
            tell_lead(state, &d, &new, who);
        } else if was_quiet {
            tell_lead(state, &d, &d.stalled_on, who);
        }
        return Some(d);
    }
    // The ready PR's CI stalls only for a Billing block or an infrastructure failure: Resume brings it back to
    // following that CI.
    if !matches!(d.state.as_str(), "running" | "final_review" | "final_fixes") && !(crate::db::ci_stall(reason) && follows_ready_ci(d)) {
        return None;
    }
    tracing::info!("delivery {}#{}: stalled ({reason})", d.repo, d.spec);
    let d = update(state, &d.repo, d.spec, |d| mark_stalled(d, reason, resets_at, tickets.clone(), ask))?;
    tell_lead(state, &d, &tickets, who);
    Some(d)
}

/// Stalls `d` for `reason`, remembering the state to go back to.
fn mark_stalled(d: &mut Delivery, reason: &str, resets_at: Option<DateTime<Utc>>, tickets: Vec<i64>, ask: Option<crate::db::StallAsk>) {
    d.resume_to = std::mem::replace(&mut d.state, "stalled".into());
    (d.stall_reason, d.stalled_at) = (reason.into(), crate::db::now());
    d.stall_resets_at = resets_at.map(|t| t.to_rfc3339()).unwrap_or_default();
    d.stalled_on = tickets;
    d.stall_ask = ask;
    d.quiet = false;
}

/// A needs-action wake to the team's Lead that `d` stalled, naming the tickets and why: it can't resume it (only
/// the user can), but it answers the question or tells the user. Not when the run that stalled it was the Lead's own.
fn tell_lead(state: &AppState, d: &Delivery, tickets: &[i64], who: Option<&str>) {
    let Some(lead) = team_role(state, d, "lead") else { return };
    if who == Some(lead.id.as_str()) {
        return;
    }
    let at = match tickets.iter().filter_map(|n| d.ticket(*n)).map(|t| tag(d, t)).collect::<Vec<_>>() {
        named if !named.is_empty() => format!(" at {}", list_of(&named)),
        _ => String::new(),
    };
    let asked = d.stall_ask.as_ref().map_or(String::new(), |a| {
        let name = state.db.get_agent(&a.agent).ok().flatten().map_or_else(|| "The agent".to_string(), |x| x.name);
        format!(" {name} ended its run asking: \"{}\"", a.question)
    });
    let text = format!(
        "[Loft Delivery: {}] The Delivery stalled{at}: {}.{asked}{resume} Answer what the agent asked if you can, and tell the user what the Delivery waits on.",
        subject(d),
        stall_why(&d.stall_reason, &d.stall_resets_at),
        resume = lead_resume_hint(state, d).unwrap_or_else(|| " Only the user can resume it (Needs you → Resume).".into()),
    );
    crate::agents::needs_action_from_loft(state, &lead, &text);
}

/// The id of a stalled Delivery's Needs you item: a new stall is a new item, pushed again.
pub(crate) fn stalled_item_id(d: &Delivery) -> String {
    // A brake that held the Lead back makes it a new item: pushed again, saying which brake.
    let brake = if d.brake.is_empty() { "" } else { ":brake" };
    format!("stalled:{}:{}:{}{brake}", d.repo, d.spec, d.stalled_at)
}

/// At start-up, before any run: runs and their queues live only in memory, so no agent is still working on
/// any Delivery's step. Each Delivery with a ticket being built or in review, or in its final review or
/// fixes, stalls: its run was lost to the restart. A final review that passed and only waits on the ready
/// retry doesn't. The lost run is Loft's doing, so the stall is quiet (no Needs you push, no Lead wake) and
/// the Deliveries returned are for [`resume_after_restart`] once agents can run. So is a quiet stall the last
/// start didn't get to resume (Loft exited first). One the brakes hold back ([`auto_resume_brake`]) stalls as
/// any other: its Needs you item is news, so it's pushed even though the pusher's first look takes what's
/// already waiting as old. One whose PR merged or closed meanwhile, by its card, settles instead.
pub fn stall_lost_runs(state: &AppState) -> Vec<(String, i64)> {
    let now = Utc::now();
    let mut quiet = vec![];
    let prs = state.db.list_pull_requests(None).unwrap_or_default();
    for d in ENDS_WITH_PR.iter().flat_map(|s| state.db.deliveries_in_state(s).unwrap_or_default()) {
        settle_if_pr_ended(state, &d, &prs);
    }
    // The quiet stalls left by the last start first, so the ones made here aren't read again.
    for s in ["stalled", "running", "final_review", "final_fixes"] {
        for d in state.db.deliveries_in_state(s).unwrap_or_default() {
            let lost = match s {
                // Or the Lead's wake: it has tickets to hand out, and nothing is in flight to wake it later.
                "running" => d.tickets.iter().any(lost_run) || waits_on_lead(state, &d),
                // A final review that passed only waits on Loft's ready retry, which survives the restart.
                "final_review" => !d.ready_retry,
                "stalled" => quiet_restart(&d),
                _ => true,
            };
            if !lost {
                continue;
            }
            // A restart Loft made on purpose (Restart, an update) isn't a crash loop: no brake (#1131).
            let brake = if state.rt.lock().unwrap().planned_restart { None } else { auto_resume_brake(&d, now) };
            if let Some(why) = &brake {
                tracing::info!("delivery {}#{}: not resumed after the restart: {why}", d.repo, d.spec);
            }
            if s == "stalled" {
                match brake {
                    // Its 30 minutes to go loud ([`QUIET_RESTART_MINUTES`]) count from this start.
                    None => {
                        update(state, &d.repo, d.spec, |d| d.stalled_at = crate::db::now());
                        quiet.push((d.repo, d.spec))
                    }
                    Some(_) => announce(state, &d.repo, d.spec),
                }
                continue;
            }
            let tickets: Vec<i64> = d.tickets.iter().filter(|t| lost_run(t)).map(|t| t.number).collect();
            if brake.is_none() {
                tracing::info!("delivery {}#{}: stalled (restart), resuming it once agents can run", d.repo, d.spec);
                let quietly = |d: &mut Delivery| {
                    mark_stalled(d, "restart", None, tickets, None);
                    d.quiet = true;
                };
                if let Some(d) = update(state, &d.repo, d.spec, quietly) {
                    quiet.push((d.repo, d.spec));
                }
            } else if let Some(d) = stall(state, &d, "restart", tickets, None, None) {
                state.rt.lock().unwrap().news_at_start.insert(stalled_item_id(&d));
            }
        }
    }
    quiet
}

/// Whether `d` is still the quiet `restart` stall [`stall_lost_runs`] made: nothing joined or replaced it, and
/// nobody resumed or paused it since.
fn quiet_restart(d: &Delivery) -> bool {
    d.state == "stalled" && d.quiet && d.stall_reason == "restart" && d.stall_ask.is_none()
}

/// How long a quiet restart stall may wait on GitHub (unreachable since the start) before it goes loud.
const QUIET_RESTART_MINUTES: i64 = 30;

/// Loft's automatic resumes after a restart allowed in an hour and in a day, as the Lead's defaults (ADR 0006).
const AUTO_RESUMES_PER_HOUR: usize = 2;
const AUTO_RESUMES_PER_DAY: usize = 6;

/// Why Loft doesn't resume `d` on its own after a restart at `now`, or None when it may: it (or the Lead, for a
/// restart) resumed it within `REPEAT_STALL_MINUTES`, so resuming loops, or its resumes of the hour or the day are used up.
fn auto_resume_brake(d: &Delivery, now: DateTime<Utc>) -> Option<String> {
    let age = |s: &str| DateTime::parse_from_rfc3339(s).ok().map(|t| now - t.with_timezone(&Utc));
    let lead = d.lead_resumes.iter().filter(|r| r.reason == "restart").map(|r| r.at.as_str());
    if d.auto_resumes.iter().map(String::as_str).chain(lead).filter_map(age).any(|a| a <= chrono::Duration::minutes(REPEAT_STALL_MINUTES)) {
        return Some(format!("it was resumed after a restart less than {REPEAT_STALL_MINUTES} minutes ago"));
    }
    let ages: Vec<chrono::Duration> = d.auto_resumes.iter().filter_map(|t| age(t)).collect();
    if ages.iter().filter(|a| **a < chrono::Duration::hours(1)).count() >= AUTO_RESUMES_PER_HOUR {
        return Some(format!("Loft already resumed it {AUTO_RESUMES_PER_HOUR} times in the last hour"));
    }
    (ages.iter().filter(|a| **a < chrono::Duration::days(1)).count() >= AUTO_RESUMES_PER_DAY).then(|| format!("Loft already resumed it {AUTO_RESUMES_PER_DAY} times in the last day"))
}

/// A quiet stall Loft won't resume becomes a stall as any other: a new Needs you item, pushed, and the Lead told.
fn announce(state: &AppState, repo: &str, spec: i64) {
    let loud = |d: &mut Delivery| {
        if d.state == "stalled" {
            (d.quiet, d.stalled_at) = (false, crate::db::now());
        }
    };
    let Some(d) = update(state, repo, spec, loud).filter(|d| d.state == "stalled") else { return };
    state.rt.lock().unwrap().news_at_start.insert(stalled_item_id(&d));
    tell_lead(state, &d, &d.stalled_on, None);
}

/// Resumes the Deliveries [`stall_lost_runs`] stalled quietly, as the user's Resume does, with a line in the
/// spec thread. Only one still in that stall, checked under the repo's publish lock: the server and the pollers
/// already run, so the user may have resumed or paused it, a CI stall replaced it or a question joined it. The
/// resume is counted before it starts, so a crash during it still counts. One Loft can't resume, even in part
/// (a second ticket's reviewer is gone), stalls as any other. One whose first look at GitHub fails (Loft started
/// before the network was up, or a 5xx) stays quiet and uncounted, nothing woken: the Delivery poll tries it again
/// each tick, and after [`QUIET_RESTART_MINUTES`] it's announced instead. A lasting GitHub error (a 401, a 404) is
/// announced at once. One whose spec has another Owner on GitHub now (taken over while Loft was down), or none (opened to
/// the team), is paused as the mirror's poll pauses it ([`owner_lost`]), nobody woken; GitHub's Owner is read like the
/// rest of that first look.
pub async fn resume_after_restart(state: &AppState, stalled: Vec<(String, i64)>) {
    for (repo, spec) in stalled {
        let _held = state.publish_locks.of(&repo).lock_owned().await;
        let Some(d) = state.db.get_delivery(&repo, spec).ok().flatten().filter(quiet_restart) else { continue };
        // Its PR merged or closed while Loft was down, by its card read since the start: nothing to resume.
        if settle_if_pr_ended(state, &d, &state.db.list_pull_requests(None).unwrap_or_default()) {
            continue;
        }
        // The card may not have been read since the start: GitHub says, before anyone is woken.
        let looked = match pr_ended_on_github(state, &d).await {
            Ok(Some(how)) => {
                settle(state, &d, how);
                continue;
            }
            // Its spec may have gone to someone else, or to the team, while Loft was down: GitHub says, as Start reads
            // it, and then it's paused here as the mirror's poll would pause it, nobody woken.
            Ok(None) => match owner_on_github(state, &d).await {
                Ok(Owner::Other(owner)) => {
                    owner_lost(state, d, &Lost::To(owner)).await;
                    continue;
                }
                Ok(Owner::Nobody(_)) => {
                    owner_lost(state, d, &Lost::Opened).await;
                    continue;
                }
                Ok(Owner::Mine) => reconcile(state, &d).await.map(|_| ()),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        if let Err(e) = looked {
            let since = DateTime::parse_from_rfc3339(&d.stalled_at).map_or(chrono::Duration::zero(), |t| Utc::now() - t.with_timezone(&Utc));
            if crate::github::is_lasting(&e) || since >= chrono::Duration::minutes(QUIET_RESTART_MINUTES) {
                tracing::warn!("delivery {repo}#{spec}: not resumed after the restart: {e}");
                announce(state, &repo, spec);
            } else {
                tracing::warn!("delivery {repo}#{spec}: not resumed after the restart yet, the Delivery poll tries again: {e}");
            }
            continue;
        }
        // Read again: a stall may have joined (without the publish lock) while GitHub answered.
        let Some(_) = state.db.get_delivery(&repo, spec).ok().flatten().filter(quiet_restart) else { continue };
        let now = Utc::now();
        let kept = |t: &&String| DateTime::parse_from_rfc3339(t).is_ok_and(|t| now - t.with_timezone(&Utc) < chrono::Duration::days(1));
        // A resume after a restart Loft made on purpose doesn't count against the brakes either.
        let planned = state.rt.lock().unwrap().planned_restart;
        let Some(d) = update(state, &repo, spec, |d| d.auto_resumes = d.auto_resumes.iter().filter(kept).cloned().chain((!planned).then(|| now.to_rfc3339())).collect()) else { continue };
        let mut resumed = vec![];
        match resume_held(state, &repo, spec, d, &mut resumed).await {
            Ok(line) => {
                tracing::info!("delivery {repo}#{spec}: {line}");
                if let Some(t) = state.db.get_delivery(&repo, spec).ok().flatten().and_then(|d| delivery_task(state, &d)) {
                    let at = now.with_timezone(&chrono::Local).format("%b %-d, %H:%M");
                    crate::tasks::log_status(state, &t, "loft", &format!("Resumed by Loft at {at}: its run was lost when Loft restarted."));
                }
            }
            Err(e) => {
                tracing::warn!("delivery {repo}#{spec}: couldn't resume it after the restart: {e}");
                match state.db.get_delivery(&repo, spec).ok().flatten() {
                    // Refused, nothing resumed: the attempt doesn't count against the brakes. Announced once: a
                    // loud stall isn't read again by the next start, so it isn't pushed again until it changes.
                    Some(d) if d.state == "stalled" => {
                        if !planned {
                            update(state, &repo, spec, |d| {
                                d.auto_resumes.pop();
                            });
                        }
                        announce(state, &repo, spec);
                    }
                    // Resumed in part: the tickets still waiting on a run stall it again, not the ones just resumed.
                    Some(d) => {
                        let tickets: Vec<i64> = d.tickets.iter().filter(|t| lost_run(t) && !resumed.contains(&t.number)).map(|t| t.number).collect();
                        if let Some(d) = stall(state, &d, "restart", tickets, None, None) {
                            state.rt.lock().unwrap().news_at_start.insert(stalled_item_id(&d));
                        }
                    }
                    None => {}
                }
            }
        }
    }
}

/// Whether ticket `t` waits on an agent's run: being built, or in review with a reviewer's verdict to come.
/// One that only waits for its CI waits on Loft, which follows it again after a restart, and so does one
/// waiting on an issue or an agent.
fn lost_run(t: &DeliveryTicket) -> bool {
    t.building() || t.state == "review" && !waiting_for_ci(t)
}

/// The call a stalled Delivery waited on for ticket #n came after all (say the user nudged the agent): it
/// carries on, unless another ticket still stalls it.
fn unstalled(state: &AppState, d: Delivery, n: i64) -> Delivery {
    if d.state != "stalled" {
        return d;
    }
    update(state, &d.repo.clone(), d.spec, |d| d.clear_stall(n)).unwrap_or(d)
}

/// Adds a published ticket to its spec's Delivery, after the tickets that block it. One already there is left as it is.
pub fn record_ticket(state: &AppState, repo: &str, spec: i64, number: i64, title: &str, blocked_by: Vec<i64>) {
    record_ticket_waiting(state, repo, spec, number, title, blocked_by, vec![]);
}

/// [`record_ticket`] for a ticket that also waits on open blockers outside its spec, as `owner/repo#n`. A
/// blocker that is a ticket of this same Delivery counts as one of its own.
pub fn record_ticket_waiting(state: &AppState, repo: &str, spec: i64, number: i64, title: &str, mut blocked_by: Vec<i64>, waiting_on: Vec<String>) {
    update(state, repo, spec, |d| {
        if d.ticket(number).is_some() {
            return;
        }
        let mut waiting = vec![];
        for w in waiting_on {
            match parse_blocker(&w).filter(|(r, _)| r.eq_ignore_ascii_case(&d.repo)).map(|(_, n)| n) {
                Some(n) if d.ticket(n).is_some() => blocked_by.push(n),
                _ => waiting.push(w),
            }
        }
        d.tickets.push(DeliveryTicket { waiting_on: waiting, ..DeliveryTicket::new(number, title, blocked_by, "open") });
    });
}

/// Marks ticket #number of spec #spec's Delivery on `repo` a UI ticket (published with `ui`): its Designer reviews it.
pub fn mark_ui(state: &AppState, repo: &str, spec: i64, number: i64) {
    if state.db.get_delivery(repo, spec).ok().flatten().is_some_and(|d| d.ticket(number).is_some_and(|t| !t.ui)) {
        update(state, repo, spec, |d| d.ticket_mut(number).into_iter().for_each(|t| t.ui = true));
    }
}

/// Whether ticket `t` is a UI ticket: published with `ui`, labelled `ui` on its Loft issue (mirrored from GitHub
/// for a GitHub ticket), or given a UI section by the spec's UI grill.
pub(crate) fn is_ui(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> bool {
    t.ui || d.design.as_ref().is_some_and(|g| g.tickets.contains(&t.number)) || loft_issue(state, d, Some(t)).is_some_and(|x| x.labels.iter().any(|l| l.eq_ignore_ascii_case("ui")))
}

/// Whether `d`'s UI tickets wait for the design (the LoftFlow's Design step): it's on, and the spec has no design
/// from its UI grill yet (`attach_design`), or its UI grill is still running.
pub(crate) fn design_pending(state: &AppState, d: &Delivery) -> bool {
    crate::loftflow::design_on(state, &d.project) && (d.design.is_none() || ui_grill(state, d).is_some())
}

/// Whether ticket `t` waits for the design: a UI ticket nobody has started while `d`'s design is pending.
pub(crate) fn waits_for_design(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> bool {
    t.state == "open" && t.agent.is_empty() && is_ui(state, d, t) && design_pending(state, d)
}

/// The UI tickets of `d` that only wait for the design, named as the Lead reads them: blocked by nothing else.
pub(crate) fn waiting_for_design(state: &AppState, d: &Delivery) -> Vec<String> {
    d.tickets.iter().filter(|t| waits_for_design(state, d, t) && t.waiting_on.is_empty() && open_blockers(d, t).is_empty()).map(|t| tag(d, t)).collect()
}

/// Whether `d`'s design can come: its UI grill runs, or its project has a Designer to run one.
fn can_design(state: &AppState, d: &Delivery) -> bool {
    ui_grill(state, d).is_some() || team_role(state, d, "designer").is_some()
}

/// What the cards and the Delivery's thread say of UI tickets `design` waiting for the design.
pub(crate) fn design_line(design: &[String]) -> String {
    match design {
        [one] => format!("{one} waits for your design approval: it starts once you approve the mockup in the UI grill."),
        _ => format!("{} wait for your design approval: they start once you approve the mockups in the UI grill.", list_of(design)),
    }
}

/// Whether a UI grill can still go on `d` once it started: the Design step is on, and its UI tickets (or ticket #n,
/// a UI one) are all still waiting, so none is built before its design.
pub(crate) fn designable(state: &AppState, d: &Delivery, n: Option<i64>) -> bool {
    let ui: Vec<&DeliveryTicket> = d.tickets.iter().filter(|t| n.is_none_or(|n| t.number == n) && is_ui(state, d, t)).collect();
    crate::loftflow::design_on(state, &d.project) && !matches!(d.state.as_str(), "ready" | "settled" | "merged") && !ui.is_empty() && ui.iter().all(|t| t.state == "open" && t.agent.is_empty())
}

/// The UI grill of `d`'s spec ended: with the Design step on, the UI tickets that waited for its design start now,
/// as any ticket does when it becomes ready (`advance`).
pub async fn design_settled(state: &AppState, repo: &str, spec: i64) {
    let _held = state.publish_locks.of(repo).lock_owned().await;
    let Some(d) = state.db.get_delivery(repo, spec).ok().flatten() else { return };
    if d.state != "running" || design_pending(state, &d) || !d.tickets.iter().any(|t| t.state == "open" && is_ui(state, &d, t)) {
        return;
    }
    let line = advance(state, repo, spec).await;
    tracing::info!("delivery {repo}#{spec}: the design is approved.{}", line.trim_end());
}

/// `project`'s LoftFlow turned its Design step off: a running Delivery whose UI tickets waited for the design starts them.
pub async fn flow_changed(state: &AppState, project: &str) {
    let running: Vec<(String, i64)> = state.db.all_deliveries().unwrap_or_default().into_iter().filter(|d| d.state == "running" && d.project.trim() == project.trim()).map(|d| (d.repo, d.spec)).collect();
    for (repo, spec) in running {
        design_settled(state, &repo, spec).await;
    }
}

/// Whether ticket `t` is a UI ticket whose branch has a DESIGN.md at its root: its Dev builds with it and the
/// Designer reviews against it. Only on GitHub.
async fn design_md(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> bool {
    !d.local && is_ui(state, d, t) && crate::design_md::on_branch(state, &d.repo, &d.branch).await
}

/// The Loft issue of ticket `t` (with None, of the spec or the standalone ticket): its own in a plan kept in Loft,
/// else the one mirroring its GitHub issue.
fn loft_issue(state: &AppState, d: &Delivery, t: Option<&DeliveryTicket>) -> Option<crate::db::Task> {
    if d.local {
        return state.db.get_task(t.map_or(d.spec_id.as_str(), |t| t.id.as_str())).ok().flatten();
    }
    // A ticket in another repo is mirrored from its own.
    let repo = t.map_or(d.repo.as_str(), |t| if t.repo.is_empty() { &d.repo } else { &t.repo });
    state.db.task_of_issue(repo, t.map_or(d.spec, |t| t.number)).ok().flatten()
}

/// `owner/repo#n`: how a blocker outside the spec is named.
pub(crate) fn blocker_name(repo: &str, n: i64) -> String {
    format!("{repo}#{n}")
}

/// The repo and number of a blocker named `owner/repo#n` ([`blocker_name`]). None for anything else: the repo
/// goes into a GitHub API path, so `..` as owner or repo, which would walk out of it, is refused, and so is a
/// number that isn't positive.
pub(crate) fn parse_blocker(s: &str) -> Option<(&str, i64)> {
    let (repo, n) = s.trim().split_once('#')?;
    plain_repo(repo).then_some(())?;
    Some((repo, n.parse::<i64>().ok().filter(|n| *n > 0)?))
}

/// Issue #n of `repo` closed: no ticket waits on it any more. Wakes the Lead of a running Delivery that
/// has a ticket to hand out now; a team without a Lead gets it from the mirror's next poll ([`retry`]).
/// The caller holds `held`'s publish lock; a Delivery of another repo changes under its own lock, and when
/// that is busy it is left for [`retry`] (waiting for it could deadlock two repos on each other).
pub async fn blocker_closed(state: &AppState, repo: &str, n: i64, held: &str) {
    let blocker = blocker_name(repo, n);
    let is_it = |t: &DeliveryTicket| t.state != "closed" && t.repo.eq_ignore_ascii_case(repo) && t.number == n;
    for d in state.db.all_deliveries().unwrap_or_default() {
        let elsewhere = !d.local && d.tickets.iter().any(is_it);
        if !elsewhere && !d.tickets.iter().any(|t| t.waiting_on.iter().any(|w| w.eq_ignore_ascii_case(&blocker))) {
            continue;
        }
        let _lock = if d.repo.eq_ignore_ascii_case(held) {
            None
        } else {
            match state.publish_locks.of(&d.repo).try_lock_owned() {
                Ok(l) => Some(l),
                Err(_) => continue,
            }
        };
        let Some(d) = update(state, &d.repo, d.spec, |d| {
            for t in &mut d.tickets {
                t.waiting_on.retain(|w| !w.eq_ignore_ascii_case(&blocker));
                if elsewhere && is_it(t) {
                    t.state = "closed".into();
                }
            }
        }) else {
            continue;
        };
        if elsewhere && d.state == "running" {
            match crate::planning::after_tickets(state, &d).await {
                Ok(Some(line)) => tracing::info!("delivery {}#{}: {blocker} closed.{}", d.repo, d.spec, line.trim_end()),
                Ok(None) => {}
                Err(e) => tracing::warn!("delivery {}#{}: {blocker} closed, but {e}", d.repo, d.spec),
            }
        }
        if let Some(lead) = lead_of(state, &d)
            && d.state == "running"
            && none_working(&d)
            && !ready_tickets(state, &d).is_empty()
        {
            wake_lead(state, &d, &lead, &format!("{blocker} closed: tickets that waited on it are ready."));
        }
    }
}

/// The mirror's catch-up for blockers closed where Loft doesn't see it (an issue that isn't a ticket, in a repo
/// that isn't a Loft project): each open blocker the unsettled Deliveries of `repo` wait on is read again, and
/// one that is closed stops being waited on. One that is gone or unreadable (404, 410) releases nothing: the
/// running Deliveries waiting on it stall with `blocker_gone`. An unchanged one answers 304, which costs nothing.
/// The caller holds `repo`'s publish lock.
async fn clear_closed_blockers(state: &AppState, repo: &str) {
    let mut open: Vec<String> = vec![];
    for d in state.db.deliveries(repo, true).unwrap_or_default() {
        // A ticket in another repo is read like a blocker: it's done once its issue closes.
        let elsewhere = d.tickets.iter().filter(|t| !d.local && !t.repo.is_empty() && t.state != "closed").map(|t| blocker_name(&t.repo, t.number));
        for w in d.tickets.iter().filter(|t| t.state != "closed").flat_map(|t| t.waiting_on.iter().cloned()).chain(elsewhere) {
            if !open.iter().any(|o| o.eq_ignore_ascii_case(&w)) {
                open.push(w);
            }
        }
    }
    for w in open {
        // The name was checked when it was stored, but it goes into an API path: check it again.
        let Some((r, n)) = parse_blocker(&w) else {
            tracing::warn!("delivery {repo}: {w} isn't a blocker name, left alone");
            continue;
        };
        let key = w.to_lowercase();
        let etag = state.mirror.wait_etags.lock().unwrap().get(&key).cloned();
        let closed = match crate::github::get_if_changed(state, &format!("/repos/{r}/issues/{n}"), etag.as_deref()).await {
            Ok(None) => false,
            Ok(Some((i, tag))) => {
                // Kept only while it's open: a closed one is read again until every Delivery is cleared of it.
                let closed = i["state"] == "closed";
                match tag.filter(|_| !closed) {
                    Some(tag) => state.mirror.wait_etags.lock().unwrap().insert(key, tag),
                    None => state.mirror.wait_etags.lock().unwrap().remove(&key),
                };
                closed
            }
            // Gone, or no longer readable (access lost): not the same as closed, so nothing is released. The
            // running Deliveries waiting on it stall, and Needs you shows why.
            Err(e) if crate::github::is_gone(&e) => {
                stall_on_lost_blocker(state, repo, &w);
                false
            }
            Err(e) if crate::github::is_paused(&e) => return,
            Err(e) => {
                tracing::warn!("delivery {repo}: couldn't read {w}: {e}");
                false
            }
        };
        if closed {
            blocker_closed(state, r, n, repo).await;
        }
    }
}

/// Stalls each running Delivery of `repo` with a ticket waiting on `blocker`, which Loft can't read any more. A
/// ticket in another repo that is `blocker` itself says so, and stalls the Delivery once nothing else is left to
/// build: Loft can't tell when it closes.
fn stall_on_lost_blocker(state: &AppState, repo: &str, blocker: &str) {
    for d in state.db.deliveries(repo, true).unwrap_or_default() {
        let waiting: Vec<i64> = d.tickets.iter().filter(|t| t.state != "closed" && t.waiting_on.iter().any(|w| w.eq_ignore_ascii_case(blocker))).map(|t| t.number).collect();
        if !waiting.is_empty() {
            stall(state, &d, "blocker_gone", waiting, None, None);
            continue;
        }
        let Some((r, n)) = parse_blocker(blocker) else { continue };
        let lost = |t: &DeliveryTicket| t.state == "elsewhere" && t.number == n && t.repo.eq_ignore_ascii_case(r);
        if d.local || !d.tickets.iter().any(lost) {
            continue;
        }
        let why = format!("{} Loft can't read it now (deleted, or no access), so it can't tell when it closes: restore its access, or take it off the spec.", elsewhere_in(r, n, &d.repo));
        let Some(d) = update(state, &d.repo, d.spec, |d| d.tickets.iter_mut().filter(|t| lost(t)).for_each(|t| t.skipped = why.clone())) else { continue };
        if d.state == "running" && d.tickets.iter().all(|t| matches!(t.state.as_str(), "closed" | "elsewhere")) {
            stall(state, &d, "elsewhere_gone", vec![], None, None);
        }
    }
}

/// The tickets by which `blocker` already waits, directly or through others, on `ticket` (both `(repo, number)`),
/// as `owner/repo#n` from the blocker on; None when it doesn't. Read from the Deliveries' records, so a loop is
/// found before anything is created: a ticket waiting on a blocker that waits on it would wait for ever.
pub fn wait_loop(state: &AppState, ticket: (&str, i64), blocker: (&str, i64)) -> Option<Vec<String>> {
    let all = state.db.all_deliveries().unwrap_or_default();
    let mut seen: Vec<(String, i64)> = vec![];
    let mut stack = vec![vec![(blocker.0.to_lowercase(), blocker.1)]];
    while let Some(path) = stack.pop() {
        let (r, n) = path.last().cloned().unwrap_or_default();
        if r == ticket.0.to_lowercase() && n == ticket.1 {
            return Some(path.iter().map(|(r, n)| blocker_name(r, *n)).collect());
        }
        if seen.contains(&(r.clone(), n)) {
            continue;
        }
        seen.push((r.clone(), n));
        for d in all.iter().filter(|d| d.repo.eq_ignore_ascii_case(&r)) {
            for t in d.ticket(n).into_iter().filter(|t| t.state != "closed") {
                let outside = t.waiting_on.iter().filter_map(|w| parse_blocker(w)).map(|(r, n)| (r.to_lowercase(), n));
                let inside = t.blocked_by.iter().map(|b| (r.clone(), *b));
                for next in outside.chain(inside) {
                    let mut p = path.clone();
                    p.push(next);
                    stack.push(p);
                }
            }
        }
    }
    None
}

/// What a ticket of `d` still waits on, as the briefs name it: its open blockers in the spec (`#7`) and
/// the ones outside it (`owner/repo#7`).
fn open_blockers(d: &Delivery, t: &DeliveryTicket) -> Vec<String> {
    let mut out: Vec<String> = t.blocked_by.iter().filter(|b| d.ticket(**b).is_some_and(|b| b.state != "closed")).map(|b| format!("#{b}")).collect();
    out.extend(t.waiting_on.iter().cloned());
    out
}

/// The Delivery that ticket #number on `repo` belongs to.
pub fn of_ticket(state: &AppState, repo: &str, number: i64) -> Option<Delivery> {
    state.db.deliveries(repo, false).ok()?.into_iter().find(|d| d.ticket(number).is_some())
}

/// Notes on its Delivery that ticket #number closed. The Delivery as it is now, if the ticket has one.
pub fn ticket_closed(state: &AppState, repo: &str, number: i64) -> Option<Delivery> {
    let d = of_ticket(state, repo, number)?;
    let was_closed = d.ticket(number).is_some_and(|t| t.state == "closed");
    let d = update(state, repo, d.spec, |d| {
        if let Some(t) = d.ticket_mut(number) {
            t.state = "closed".into();
        }
        if d.current == Some(number) {
            d.current = None;
        }
    })?;
    if !was_closed {
        sweep_ended(state, &d, number);
    }
    Some(d)
}

/// Ticket #n ended: the Sweep runs in the workspaces of the agents that worked on it, its Dev and the reviewers
/// whose verdict it has, each once out of its run ([`crate::sweep::ticket_ended`]).
fn sweep_ended(state: &AppState, d: &Delivery, n: i64) {
    let Some(t) = d.ticket(n) else { return };
    let mut agents = vec![builder_id(d, t).to_string()];
    agents.extend(t.verdicts.keys().filter(|role| *role != "ci").filter_map(|role| reviewer(state, d, t, role)).map(|a| a.id));
    crate::sweep::ticket_ended(state, &tag(d, t), &agents);
}

/// The next ticket to build: of the open ones whose blockers are all closed (and, for a UI ticket, whose design is
/// approved), the one with the highest priority, the first published on a tie.
pub(crate) fn next_ticket<'a>(state: &AppState, d: &'a Delivery) -> Option<&'a DeliveryTicket> {
    let closed = |n: &i64| d.ticket(*n).is_some_and(|t| t.state == "closed");
    let pending = design_pending(state, d);
    let open = d.tickets.iter().filter(|t| t.state == "open" && t.waiting_on.is_empty() && t.blocked_by.iter().all(closed) && !(pending && is_ui(state, d, t))).collect();
    by_priority(state, d, open).into_iter().next()
}

/// A priority's place in the order free Devs take work: high (and urgent) first, low last.
fn rank(priority: &str) -> u8 {
    match priority {
        "urgent" | "high" => 0,
        "low" => 2,
        _ => 1,
    }
}

/// The priority rank of ticket `t` of `d`, or of its spec with None, read from the Loft issue that holds it:
/// normal when there's none.
fn rank_of(state: &AppState, d: &Delivery, t: Option<&DeliveryTicket>) -> u8 {
    let task = match t {
        Some(t) if d.local => state.db.get_task(&t.id),
        Some(t) => state.db.task_of_issue(if t.repo.is_empty() { &d.repo } else { &t.repo }, t.number),
        None if d.local => state.db.get_task(&d.spec_id),
        None => state.db.task_of_issue(&d.repo, d.spec),
    };
    task.ok().flatten().map_or(1, |t| rank(&t.priority))
}

/// Tickets `ts` of `d`, the highest priority first; ties keep their order, the published one.
pub(crate) fn by_priority<'a>(state: &AppState, d: &Delivery, mut ts: Vec<&'a DeliveryTicket>) -> Vec<&'a DeliveryTicket> {
    ts.sort_by_cached_key(|t| rank_of(state, d, Some(t)));
    ts
}

/// The ready tickets of the running Deliveries of `d`'s project, in the order free Devs take them: the
/// highest-priority spec's first, each spec's highest-priority ticket first; ties keep the published order.
/// Named as the Lead reads them: `#7`, and `#12 (spec #10)` for a ticket of another spec than `d`'s.
fn hand_out_order(state: &AppState, d: &Delivery) -> Vec<String> {
    let project = d.project.trim();
    let mut ds: Vec<Delivery> = state.db.all_deliveries().unwrap_or_default().into_iter().filter(|o| o.state == "running" && !project.is_empty() && o.project.trim() == project).collect();
    if !ds.iter().any(|o| o.repo == d.repo && o.spec == d.spec) {
        ds.push(d.clone());
    }
    ds.sort_by_cached_key(|o| (rank_of(state, o, None), o.spec));
    ds.iter()
        .flat_map(|o| {
            let theirs = o.repo != d.repo || o.spec != d.spec;
            by_priority(state, o, ready_tickets(state, o)).into_iter().map(move |t| if theirs { format!("{} ({})", tag(o, t), subject(o)) } else { tag(o, t) })
        })
        .collect()
}

/// No ticket is being built, reviewed, waiting for its fix or waiting for the user: nothing will wake the
/// Lead by closing. A ticket whose Dev reported waiting (`wait_ticket`) doesn't count: that Dev is free.
fn none_working(d: &Delivery) -> bool {
    d.tickets.iter().all(|t| !matches!(t.state.as_str(), "review" | "changes" | "closing" | "needs_human") && !t.building())
}

/// Whether Dev `id` is building one of `d`'s tickets: started, and not waiting.
fn building(d: &Delivery, id: &str) -> bool {
    d.tickets.iter().any(|t| t.building() && builder_id(d, t) == id)
}

/// Whether Dev `id` can take a new ticket: it builds none and has at most one in review or waiting.
fn free(d: &Delivery, id: &str) -> bool {
    !building(d, id) && d.tickets.iter().filter(|t| (t.state == "review" || !t.wait_for.is_empty()) && builder_id(d, t) == id).count() <= 1
}

/// A running Delivery of a team with a Lead that has tickets to hand out and nothing in flight: it waits on the Lead.
fn waits_on_lead(state: &AppState, d: &Delivery) -> bool {
    d.state == "running" && none_working(d) && !ready_tickets(state, d).is_empty() && lead_of(state, d).is_some()
}

/// The tickets ready to hand out: open, with every blocker closed, nobody on them, and not waiting for the design.
pub(crate) fn ready_tickets<'a>(state: &AppState, d: &'a Delivery) -> Vec<&'a DeliveryTicket> {
    let closed = |n: &i64| d.ticket(*n).is_some_and(|t| t.state == "closed");
    let pending = design_pending(state, d);
    d.tickets.iter().filter(|t| t.state == "open" && t.agent.is_empty() && t.waiting_on.is_empty() && t.blocked_by.iter().all(closed) && !(pending && is_ui(state, d, t))).collect()
}

/// The agent building ticket `t`: the one it was handed to, else the Delivery's Dev.
fn builder_id<'a>(d: &'a Delivery, t: &'a DeliveryTicket) -> &'a str {
    if t.agent.is_empty() { &d.dev } else { &t.agent }
}

/// Whether issue `i` on GitHub has label `name` (in any case).
pub(crate) fn issue_has_label(i: &Value, name: &str) -> bool {
    i["labels"].as_array().into_iter().flatten().any(|l| l["name"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(name)))
}

/// The sub-issues of spec #`spec` on `repo` as GitHub lists them, issues only (a PR or a row with no number is left
/// out). Err says it couldn't read them.
async fn spec_subs(state: &AppState, repo: &str, spec: i64) -> Result<Vec<Value>, String> {
    let subs = crate::github::get(state, &format!("/repos/{repo}/issues/{spec}/sub_issues?per_page=100")).await.map_err(|e| format!("Couldn't read spec #{spec}'s tickets on {repo}: {e}"))?;
    Ok(subs.as_array().into_iter().flatten().filter(|x| x.get("pull_request").is_none() && x["number"].is_i64()).cloned().collect())
}

/// Whether `a` works in `project`: its main project or one of its projects. An empty project has nobody.
fn works_in(a: &crate::db::Agent, project: &str) -> bool {
    let project = project.trim();
    !project.is_empty() && (a.project.trim() == project || a.has_project(project))
}

/// The group delivering a Delivery of `project` that `planner` planned: the planner's group or, with no planner (or
/// one gone), the only group whose agents work in the project. Empty when there's none, or several: Start then asks
/// the user which one ([`group_choices`]); until then the team is the project's agents, as for agents with no group.
pub(crate) fn group_for(agents: &[crate::db::Agent], project: &str, planner: &str) -> String {
    if let Some(p) = agents.iter().find(|a| !planner.is_empty() && a.id == planner) {
        return p.team().to_string();
    }
    match &groups_in(agents, project)[..] {
        [one] => one.clone(),
        _ => String::new(),
    }
}

/// The groups whose agents work in `project`, sorted.
fn groups_in(agents: &[crate::db::Agent], project: &str) -> Vec<String> {
    let mut groups: Vec<String> = agents.iter().filter(|a| works_in(a, project)).map(|a| a.team().to_string()).filter(|g| !g.is_empty()).collect();
    groups.sort_unstable();
    groups.dedup();
    groups
}

/// The groups the user picks from to deliver a Delivery of `project` that `planner` planned: with no planner (or one
/// gone) and agents of more than one group in the project, those groups. Empty when the group is plain.
pub(crate) fn group_choices(agents: &[crate::db::Agent], project: &str, planner: &str) -> Vec<String> {
    if agents.iter().any(|a| !planner.is_empty() && a.id == planner) {
        return vec![];
    }
    let groups = groups_in(agents, project);
    if groups.len() > 1 { groups } else { vec![] }
}

/// The groups Start delivery on issue `t` asks the user to pick from ([`group_choices`]): its Delivery's while it
/// hasn't started and has no group, or for one with no Delivery yet, its project's with its author as the planner.
pub(crate) fn start_choices(state: &AppState, agents: &[crate::db::Agent], t: &crate::db::Task) -> Vec<String> {
    match delivery_of_task(state, t) {
        Some(d) if d.state != "planned" || !d.group.is_empty() => vec![],
        Some(d) => group_choices(agents, &d.project, &d.planner),
        None => group_choices(agents, &t.project, if t.created_by != "user" { &t.created_by } else { "" }),
    }
}

/// Why Start delivery of `what` in `project` waits for the user to pick one of `groups`.
fn pick_group(what: &str, project: &str, groups: &[String]) -> String {
    format!("The Delivery didn't start: agents of more than one group work in {} ({}), so the user picks the group that delivers {what}.", project.trim(), list_of(groups))
}

/// The group delivering `d`: the one it recorded or, for a record from before groups, [`group_for`] now.
fn team_group(agents: &[crate::db::Agent], d: &Delivery) -> String {
    if !d.group.is_empty() {
        return d.group.clone();
    }
    group_for(agents, &d.project, &d.planner)
}

/// Whether `a` is on the team of a Delivery of `project` delivered by `group`: an agent of that group, in any of its
/// projects. When the Delivery has no group, the rule is by project: any agent that works in the project. A role the
/// group lacks is filled from the project only: a reviewer role by the project's agents in it ([`outside_reviewers`]),
/// the Lead or a Dev by an agent with no group that works in the project. Another group's Lead or Dev never is.
fn on_team(agents: &[crate::db::Agent], group: &str, project: &str, a: &crate::db::Agent) -> bool {
    if group.is_empty() {
        return works_in(a, project);
    }
    if a.team() == group {
        return true;
    }
    if agents.iter().any(|b| b.team() == group && b.role == a.role) {
        return false;
    }
    if reviews(&a.role) {
        return outside_reviewers(agents, project, &a.role).iter().any(|o| o.id == a.id);
    }
    a.team().is_empty() && works_in(a, project)
}

/// Whether `role` reviews a Delivery's work: QA, Security, the Code reviewer or the Designer.
fn reviews(role: &str) -> bool {
    crate::project_settings::REVIEWER_ROLES.iter().any(|(r, _)| *r == role)
}

/// The agents a group without reviewer `role` borrows for its Deliveries of `project`, in list order: the ones with
/// that role that work in the project and have no group, or else the ones of the first other group (in list order)
/// that has one there. Empty when nobody in the project has it.
fn outside_reviewers<'a>(agents: &'a [crate::db::Agent], project: &str, role: &str) -> Vec<&'a crate::db::Agent> {
    let has = |a: &&crate::db::Agent| a.role == role && works_in(a, project);
    let Some(first) = agents.iter().filter(has).find(|a| a.team().is_empty()).or_else(|| agents.iter().find(has)) else { return vec![] };
    agents.iter().filter(has).filter(|a| a.team() == first.team()).collect()
}

/// Who a group without reviewer `role` borrows ([`outside_reviewers`]), mid-sentence: their names, then the role and
/// their group in brackets, and `one` or `many` after it (the verb). None when nobody in the project has the role.
fn borrowed(agents: &[crate::db::Agent], project: &str, role: &str, (one, many): (&str, &str)) -> Option<String> {
    let all = outside_reviewers(agents, project, role);
    let first = all.first()?;
    let label = crate::planning::role_label(role);
    let names = list_of(&all.iter().map(|a| a.name.clone()).collect::<Vec<_>>());
    let whose = if first.team().is_empty() { format!("{label}, with no group") } else { format!("{label} of the {} group", first.team()) };
    Some(format!("{names} ({whose}) {}", if all.len() > 1 { many } else { one }))
}

/// Whether `a` is on `d`'s team ([`on_team`]).
fn in_team(agents: &[crate::db::Agent], d: &Delivery, a: &crate::db::Agent) -> bool {
    on_team(agents, &team_group(agents, d), &d.project, a)
}

/// The agents (in list order) with `role` on the team of a Delivery of `project` delivered by `group` ([`on_team`]).
fn roles_on(agents: &[crate::db::Agent], group: &str, project: &str, role: &str) -> Vec<crate::db::Agent> {
    agents.iter().filter(|a| a.role == role && on_team(agents, group, project, a)).cloned().collect()
}

/// The first agent (in list order) with `role` on the team of a Delivery of `project` delivered by `group` ([`on_team`]).
fn role_on(agents: &[crate::db::Agent], group: &str, project: &str, role: &str) -> Option<crate::db::Agent> {
    agents.iter().find(|a| a.role == role && on_team(agents, group, project, a)).cloned()
}

/// The first agent (in list order) with `role` (the Lead, a Dev, QA, Security, Code reviewer, Designer) on `d`'s team,
/// if any: its group's ([`on_team`]). A group without a reviewer role borrows the project's; without the Lead or a
/// Dev, only an agent with no group that works in the project fills it in. With no group the rule is by project.
fn team_role(state: &AppState, d: &Delivery, role: &str) -> Option<crate::db::Agent> {
    let agents = state.db.list_agents().ok()?;
    role_on(&agents, &team_group(&agents, d), &d.project, role)
}

/// The agents with `role` that `project`'s Deliveries get by the team rule ([`on_team`]), when nobody planned them,
/// as Project settings and the LoftFlow editor show them. With agents of more than one group in the project, Start
/// asks which group delivers, so they're the agents every one of those groups gets; Err with each group's agents
/// when that depends on the group.
pub(crate) fn project_roles(agents: &[crate::db::Agent], project: &str, role: &str) -> Result<Vec<crate::db::Agent>, Vec<(String, Vec<crate::db::Agent>)>> {
    let groups = groups_in(agents, project);
    if groups.len() < 2 {
        return Ok(roles_on(agents, &group_for(agents, project, ""), project, role));
    }
    let each: Vec<(String, Vec<crate::db::Agent>)> = groups.iter().map(|g| (g.clone(), roles_on(agents, g, project, role))).collect();
    let ids = |all: &[crate::db::Agent]| all.iter().map(|a| a.id.clone()).collect::<Vec<_>>();
    if each.iter().all(|(_, all)| ids(all) == ids(&each[0].1)) {
        return Ok(each.into_iter().next().map(|(_, all)| all).unwrap_or_default());
    }
    Err(each)
}

/// The first agent with `role` that `project`'s Deliveries get ([`project_roles`]); Err with each group's first.
pub(crate) fn project_role(agents: &[crate::db::Agent], project: &str, role: &str) -> Result<Option<crate::db::Agent>, Vec<(String, Option<crate::db::Agent>)>> {
    project_roles(agents, project, role).map(|all| all.into_iter().next()).map_err(|each| each.into_iter().map(|(g, all)| (g, all.into_iter().next())).collect())
}

/// The spec thread's lines for the reviewer roles a Delivery delivered by a group uses and the group has no one in:
/// the agent the project lends it and its group, or, when nobody in the project has the role, that it's skipped. The
/// roles are the ones of the project's LoftFlow check steps (a role with a label only when a ticket carries it) and
/// the Code reviewer when the flow ends with the final Code Review. None for a Delivery with no group: its team is the
/// project's agents.
fn outside_reviewer_lines(state: &AppState, d: &Delivery) -> Vec<String> {
    let agents = state.db.list_agents().unwrap_or_default();
    let group = team_group(&agents, d);
    if group.is_empty() {
        return vec![];
    }
    let mut checks: Vec<String> = vec![];
    for r in crate::loftflow::checks(state, &d.project).into_iter().flatten() {
        if !checks.contains(&r.role) && r.label.as_deref().is_none_or(|l| d.tickets.iter().any(|t| has_label(state, d, t, l))) {
            checks.push(r.role);
        }
    }
    let mut roles = checks.clone();
    if crate::loftflow::has_final_review(state, &d.project) && !roles.iter().any(|r| r == "code_reviewer") {
        roles.push("code_reviewer".into());
    }
    let what = |role: &str| if checks.iter().any(|r| r == role) { "reviews its tickets" } else { "does its final review" };
    roles
        .iter()
        .map(String::as_str)
        .filter(|r| !agents.iter().any(|a| a.team() == group && a.role == *r))
        .map(|r| {
            let label = crate::planning::role_label(r);
            let verb = if what(r) == "reviews its tickets" { ("reviews its tickets", "review its tickets") } else { ("does its final review", "do its final review") };
            match borrowed(&agents, &d.project, r, verb) {
                Some(who) => format!("The {group} group has no {label}, so {who} for {}.", subject(d)),
                None => format!("The {group} group has no {label}, and nobody in {} has one either, so {} goes without a {label}.", d.project.trim(), subject(d)),
            }
        })
        .collect()
}

/// A Dev of the Delivery's team: an agent with the Dev role on it ([`on_team`]), even one that doesn't have the
/// project yet (it clones the repo).
fn is_team_dev(agents: &[crate::db::Agent], d: &Delivery, a: &crate::db::Agent) -> bool {
    !d.project.trim().is_empty() && a.role == "dev" && in_team(agents, d, a)
}

/// The team's Lead, when the team also has a Dev: then the Lead hands the tickets out (`assign_ticket`).
fn lead_of(state: &AppState, d: &Delivery) -> Option<crate::db::Agent> {
    team_role(state, d, "lead").filter(|_| team_role(state, d, "dev").is_some())
}

/// How `Agent::delivery_ticket` names ticket #n of `d`, or with None the final review of its spec PR. A
/// ticket gets the key a message naming it gets (`agents::message_ticket_key`): `owner/repo#N` on GitHub,
/// its Loft issue id in a plan kept in Loft. So a hand-off by message after a Delivery wake on the same
/// ticket isn't a new one.
fn ticket_key(d: &Delivery, n: Option<i64>) -> String {
    let fallback = || format!("{}#{}/{}", d.repo, d.spec, n.map_or("final".to_string(), |n| n.to_string()));
    match n {
        Some(n) if d.local => d.tickets.iter().find(|t| t.number == n && !t.id.is_empty()).map_or_else(fallback, |t| t.id.clone()),
        Some(n) => format!("{}#{n}", d.repo),
        None => fallback(),
    }
}

/// Whether the Fresh context setting applies to `a`: to every agent but a Lead that only coordinates. A
/// Lead builds the tickets when its team (its group) has no Dev (`builder`).
pub fn fresh_context_applies(state: &AppState, a: &crate::db::Agent) -> bool {
    a.role != "lead" || !state.db.list_agents().unwrap_or_default().iter().any(|o| o.role == "dev" && !a.team().is_empty() && o.team() == a.team())
}

/// What a Delivery delivers: "spec #40", "ticket #7" for a standalone ticket, or `spec "Title"` (`ticket
/// "Title"`) kept in Loft.
pub(crate) fn subject(d: &Delivery) -> String {
    let what = if d.standalone { "ticket" } else { "spec" };
    if d.local {
        return format!("{what} \"{}\"", d.title);
    }
    format!("{what} #{}", d.spec)
}

/// How a brief names a ticket: `#7 "Title" (its GitHub link)`, or `"Title" (Loft issue <id>)`.
fn ticket_ref(d: &Delivery, t: &DeliveryTicket) -> String {
    if d.local {
        format!("\"{}\" (Loft issue {})", t.title, t.id)
    } else {
        let repo = if t.repo.is_empty() { &d.repo } else { &t.repo };
        format!("{} \"{}\" (https://github.com/{repo}/issues/{n})", tag(d, t), t.title, n = t.number)
    }
}

/// What the Delivery tools take for a ticket: its number, or its Loft issue id.
fn ticket_arg(d: &Delivery, t: &DeliveryTicket) -> String {
    if d.local { format!("\"{}\"", t.id) } else { t.number.to_string() }
}

/// How a reply names a ticket: "#7", or its title in quotes.
fn tag(d: &Delivery, t: &DeliveryTicket) -> String {
    if d.local {
        format!("\"{}\"", t.title)
    } else if !t.repo.is_empty() {
        blocker_name(&t.repo, t.number)
    } else {
        format!("#{}", t.number)
    }
}

/// The commit trailer naming a ticket: `Refs #7`, or `Refs <its Loft issue id>`.
fn refs(d: &Delivery, t: &DeliveryTicket) -> String {
    if d.local { format!("Refs {}", t.id) } else { format!("Refs #{}", t.number) }
}

/// The project's own folder, where a plan kept in Loft keeps its spec branch: resolved inside the projects
/// folder, never an agent's workspace, and a repo with its own `.git` folder, so Loft never runs git in a
/// repo an agent made.
fn project_dir(state: &AppState, d: &Delivery) -> Result<std::path::PathBuf, String> {
    own_repo(state, &d.project)
}

/// [`project_dir`] for `project`: its folder, or why a Delivery kept in Loft can't run git there, mid-sentence.
fn own_repo(state: &AppState, project: &str) -> Result<std::path::PathBuf, String> {
    crate::repos::project_dir(state, project)
        .filter(|dir| crate::repos::own_git_dir(dir))
        .ok_or_else(|| crate::repos::project_hint(state, project).map(|h| format!("{h}, and its Delivery needs the project folder itself to be a git repo")).unwrap_or_else(|| format!("the project folder of {} isn't a git repo of its own in the projects folder, so Loft won't run git there", project.trim())))
}

/// The folder of `repo`, a ticket's repo in a plan kept in Loft: the project folder itself when empty, else
/// that subfolder of it, which must stay inside it and be a git repo of its own. Err says why, mid-sentence.
pub(crate) fn repo_dir(state: &AppState, project: &str, repo: &str) -> Result<std::path::PathBuf, String> {
    if repo.is_empty() {
        return own_repo(state, project);
    }
    let project = project.trim();
    if repo.contains(['/', '\\']) {
        return Err(format!("`{repo}` isn't a folder directly inside {project}: name the repo's own folder"));
    }
    let root = crate::repos::project_dir(state, project).ok_or_else(|| format!("there's no folder {project} in the projects folder"))?;
    crate::repos::project_dir(state, &format!("{project}/{repo}"))
        .filter(|dir| crate::sys::within(dir, &root) && *dir != root && crate::repos::own_git_dir(dir))
        .ok_or_else(|| format!("`{repo}` isn't a git repo of its own inside {project}"))
}

/// A ticket's repo as briefs name it.
fn repo_shown(state: &AppState, d: &Delivery, repo: &str) -> String {
    repo_dir(state, &d.project, repo).unwrap_or_else(|_| state.settings.boot().projects_dir.join(d.project.trim()).join(repo)).display().to_string()
}

/// The repos a plan kept in Loft changes, each once in ticket order (empty: the project folder), with the
/// branch its spec branch merges into there.
fn repos_of(d: &Delivery) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![];
    for t in &d.tickets {
        if !out.iter().any(|(r, _)| *r == t.repo) {
            let base = if t.repo.is_empty() { d.base.clone() } else { d.bases.get(&t.repo).cloned().unwrap_or_default() };
            out.push((t.repo.clone(), base));
        }
    }
    if out.is_empty() {
        out.push((String::new(), d.base.clone()));
    }
    out
}

/// What Merge merges a plan kept in Loft's branch into: "`main`", or "`main` in api and `master` in web".
pub(crate) fn merge_into(d: &Delivery) -> String {
    let repos = repos_of(d);
    if let [(r, base)] = repos.as_slice()
        && r.is_empty()
    {
        return format!("`{base}`");
    }
    let each: Vec<String> = repos.iter().map(|(r, base)| format!("`{base}` in {}", if r.is_empty() { d.project.trim() } else { r })).collect();
    list_of(&each)
}

/// How Needs you and its push name a Delivery: the spec's (or standalone ticket's) title, else its subject.
pub(crate) fn title_of(d: &Delivery, issue_title: Option<&str>) -> String {
    let title = if d.local { Some(d.title.as_str()) } else if d.standalone { d.tickets.first().map(|t| t.title.as_str()) } else { issue_title };
    title.filter(|t| !t.trim().is_empty()).map_or_else(|| subject(d), str::to_string)
}

/// Why a Delivery stalled, mid-sentence. `resets_at` is when a usage limit frees (RFC 3339).
fn stall_why(reason: &str, resets_at: &str) -> String {
    if reason == "usage_limit" {
        return match DateTime::parse_from_rfc3339(resets_at) {
            Ok(t) => format!("the plan's usage limit was reached; it frees at {}", when(t.with_timezone(&Utc))),
            Err(_) => "the plan's usage limit was reached".into(),
        };
    }
    stall_why_fixed(reason).to_string()
}

/// A time for a stall's text: the hour on this Mac's clock, with the date when it isn't today.
fn when(t: DateTime<Utc>) -> String {
    let t = t.with_timezone(&chrono::Local);
    let fmt = if t.date_naive() == chrono::Local::now().date_naive() { "%H:%M" } else { "%b %-d, %H:%M" };
    t.format(fmt).to_string()
}

fn stall_why_fixed(reason: &str) -> &'static str {
    match reason {
        "api_error" => "the Claude API failed (overloaded, 529 or a server error) while the run Loft woke for its step was working",
        "run_failed" => "the run Loft woke for its step failed",
        "restart" => "its run was lost when Loft restarted",
        "wait_gone" => "a ticket waited on an issue or agent that is gone (deleted, or Loft can no longer read it): tell its Dev what to do, then Resume",
        "blocker_gone" => "a ticket waits on an issue in another spec or repo that is gone or that Loft can no longer read: restore access to it, then Resume",
        "elsewhere_gone" => "a ticket in another repo is gone or Loft can no longer read it, so Loft can't tell when it closes: restore access to it, or take it off the spec, then Resume",
        "ci_missing" => "its submitted commits aren't on its branch on GitHub, so Loft can't follow its CI: push them, then Resume",
        "billing" => "GitHub Actions is blocked by billing (a failed payment or the spending limit): fix it on GitHub, then Resume, and Loft re-runs the failed jobs",
        "infra" => "its CI failed twice for GitHub's infrastructure, not the code: check GitHub Actions, then Resume, and Loft re-runs the failed jobs",
        "ci_queued" => "its CI sat queued for 30 minutes without starting, with no job running: check GitHub Actions (minutes left, runners), then Resume for 30 more minutes",
        _ => "the run Loft woke for its step ended without its call",
    }
}

/// The name of the agent building ticket `t`, else its id when the agent is gone.
fn builder_name(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> String {
    let id = builder_id(d, t);
    state.db.get_agent(id).ok().flatten().map_or_else(|| id.to_string(), |a| a.name)
}

/// The Devs who built the spec's tickets, each once, in ticket order.
pub(crate) fn builders(state: &AppState, d: &Delivery) -> Vec<String> {
    let mut names: Vec<String> = vec![];
    for t in d.tickets.iter().filter(|t| t.skipped.is_empty() && t.state != "open" && !builder_id(d, t).is_empty()) {
        let n = builder_name(state, d, t);
        if !names.contains(&n) {
            names.push(n);
        }
    }
    names
}

/// "A", "A and B", "A, B and C".
pub(crate) fn list_of(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Why a Delivery stalled and what waits, for Needs you: names and titles only.
pub(crate) fn stalled_reason(state: &AppState, d: &Delivery) -> String {
    let why = stall_why(&d.stall_reason, &d.stall_resets_at);
    let why = format!("{}{}", why[..1].to_uppercase(), &why[1..]);
    // Every ticket in flight, with the agent on it.
    let in_flight: Vec<&DeliveryTicket> = d.tickets.iter().filter(|t| matches!(t.state.as_str(), "started" | "review" | "closing")).collect();
    let on_ci: Vec<String> = d.stalled_on.iter().filter_map(|n| d.ticket(*n)).filter(|t| waits_for_ci(t)).map(|t| tag(d, t)).collect();
    let what = match d.resume_to.as_str() {
        "ready" => format!("the CI of the ready {}", final_tag(d)),
        _ if crate::db::ci_stall(&d.stall_reason) && !on_ci.is_empty() => format!("the CI of {}", list_of(&on_ci)),
        "final_review" => "the final Code Review".to_string(),
        "final_fixes" if d.final_ci == "fixing" => "the fixes for the CI of the ready PR".to_string(),
        "final_fixes" => "the fixes from the final Code Review".to_string(),
        _ if in_flight.is_empty() => "its next step".to_string(),
        _ => list_of(&in_flight.iter().map(|t| match t.state.as_str() {
            "started" if !t.wait_for.is_empty() => format!("{} {}", tag(d, t), waiting_text(state, d, t)),
            "started" => format!("building {} on {}", tag(d, t), builder_name(state, d, t)),
            "closing" => format!("closing {}", tag(d, t)),
            _ => format!("the review of {}", tag(d, t)),
        }).collect::<Vec<_>>()),
    };
    format!("{why}. Stopped at: {what}.")
}

/// "spec PR", or "PR" for a standalone ticket.
pub(crate) fn pr_name(d: &Delivery) -> &'static str {
    if d.standalone { "PR" } else { "spec PR" }
}

/// The number the final round's calls take: the spec PR's, or the spec's Loft issue in a plan kept in Loft.
fn final_number(d: &Delivery) -> String {
    if d.local { format!("\"{}\"", d.spec_id) } else { format!("#{}", d.pr.unwrap_or_default()) }
}

/// How replies name what the final Code Review looks at: "spec PR #500", or the spec branch.
fn final_tag(d: &Delivery) -> String {
    if d.local { format!("the {} `{}`", branch_name(d), d.branch) } else { format!("{} #{}", pr_name(d), d.pr.unwrap_or_default()) }
}

/// "spec branch", or "ticket branch" for a standalone ticket.
pub(crate) fn branch_name(d: &Delivery) -> &'static str {
    if d.standalone { "ticket branch" } else { "spec branch" }
}

/// The line every role brief ends its rules with: what the agent's own instructions can and can't change, and to decide
/// instead of ending on a question.
fn own_rules(what: &str) -> String {
    format!("Your own instructions can add anything to this brief, like how to {what} in this project, but they can't change the Delivery's tools, its branch or how the work closes or merges. Decide with sensible defaults and carry on: don't end your run on a question. If a decision truly belongs to the user, mark the ticket blocked with the question (`mcp__loft__update_issue`, status `blocked`, the question in `error`) instead.")
}

/// The base ticket `t`'s branch merges into, as `origin/<name>`: the PR's base, or a plan kept in Loft's own. When
/// Loft doesn't know it yet, `origin/<base>` and what `<base>` stands for.
fn origin_base(state: &AppState, d: &Delivery, t: Option<&DeliveryTicket>) -> String {
    let base = match (d.local, t) {
        (true, Some(t)) if !t.repo.is_empty() => d.bases.get(&t.repo).cloned().unwrap_or_default(),
        (true, _) => d.base.clone(),
        _ => tracked_pr(state, d).map(|p| p.base_ref).unwrap_or_default(),
    };
    if base.is_empty() { format!("origin/<base>` (`<base>` is the {}'s base branch)", if d.local { "spec branch" } else { pr_name(d) }) } else { format!("origin/{base}`") }
}

/// How a Dev hands its commits in: one push per submission, with the base merged in and the tests run first.
/// Every push runs the repo's CI, so a partial push costs a whole run.
fn one_push(state: &AppState, d: &Delivery, t: Option<&DeliveryTicket>) -> String {
    format!(
        "Push once per submission, when the work is done: `git fetch origin`, `git merge {base} into the branch (merge, not rebase), resolve any conflicts and run the tests, then pull the branch again (other Devs may push to it while you work) and push it with `git push origin {branch}`. Every push runs the repo's CI: never push work in progress.",
        base = origin_base(state, d, t),
        branch = d.branch,
    )
}

/// The Dev role brief, sent with the wake that hands a ticket to the Dev.
pub(crate) async fn dev_brief(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> String {
    let repo = &d.repo;
    let whose = if d.standalone { "ticket" } else { "spec" };
    let pr = d.pr.map(|pr| format!(" Open no PR: the {} https://github.com/{repo}/pull/{pr} is the {whose}'s only one.", pr_name(d))).unwrap_or_default();
    let spec = match (d.standalone, d.local) {
        (true, _) => String::new(),
        (_, true) => format!(" and its spec (Loft issue {})", d.spec_id),
        _ => format!(" and its spec #{}", d.spec),
    };
    let work = if d.local {
        format!("Work on the {} `{}` of the project's own repo `{}`, your clone's `origin`: fetch it and commit there. There is no PR.", branch_name(d), d.branch, repo_shown(state, d, &t.repo))
    } else {
        format!("Work on the {} `{}`: pull it and commit there.{pr}", branch_name(d), d.branch)
    };
    format!(
        "[Loft Delivery: {about}] This is not a message from the user. You are the Dev on this Delivery: build ticket {ticket}.\n\
         - Read the ticket{spec} first, and build only what the ticket asks.\n\
         {design}{design_md}- {work}\n\
         - {push}\n\
         - One or more commits, each message ending with `{refs}`.\n\
         - {own}\n\
         - When the commits are on GitHub and your local tests pass, call `mcp__loft__submit_ticket` with {arg} and all the ticket's commit SHAs, oldest first. Don't wait for the CI: Loft follows it. Loft hands the commits to the team's reviewers and closes the ticket when they pass{green}: never close it yourself.\n\
         - If the ticket can't go on until another issue closes or another agent answers, commit what you have, without pushing it, and call `mcp__loft__wait_ticket` with {arg}, what it waits on and why, then end your run. Never end your run mid-ticket without `submit_ticket` or `wait_ticket`: Loft would report the Delivery as stalled. Loft wakes you on the ticket when that issue closes or that agent messages you.",
        about = subject(d),
        ticket = ticket_ref(d, t),
        design = crate::design::brief_line(d, t.number, "build its screens from").map(|l| format!("- {l}\n")).unwrap_or_default(),
        design_md = if design_md(state, d, t).await {
            format!("- This project's look is in `DESIGN.md` at the root of the {}: read it and build the ticket's screens with its tokens and components, by their names, without inventing values it doesn't have. Change the file only when the ticket asks for it.\n", branch_name(d))
        } else {
            String::new()
        },
        refs = refs(d, t),
        arg = ticket_arg(d, t),
        own = own_rules("build and check the work"),
        push = one_push(state, d, Some(t)),
        green = if d.local {
            ""
        } else if crate::project_settings::ci_at_the_end(state, &d.project) {
            " (this project's CI mode is `at the end`: Loft checks the CI once the PR is ready)"
        } else {
            " and the CI is green"
        },
    )
}

/// Whether `d`'s tickets each wait for their CI before they close: on GitHub, unless its project's CI mode is
/// `at the end` (then only the ready PR's CI is followed).
fn ci_per_ticket(state: &AppState, d: &Delivery) -> bool {
    !d.local && !crate::project_settings::ci_at_the_end(state, &d.project)
}

/// Who builds the tickets: the team's Dev, or the agent that planned the spec when the team has none, as long
/// as it's on the team (or it can't hand the ticket in): see [`on_team`].
fn builder(state: &AppState, d: &Delivery, fallback: &str) -> Option<crate::db::Agent> {
    let all = state.db.list_agents().ok()?;
    let project = d.project.trim();
    let group = team_group(&all, d);
    let works_here = |a: &&crate::db::Agent| project.is_empty() || on_team(&all, &group, project, a);
    let dev = all.iter().find(|a| !project.is_empty() && a.role == "dev" && works_here(a));
    let planner = || all.iter().find(|a| a.id == d.planner).filter(works_here).or_else(|| all.iter().find(|a| a.id == fallback).filter(works_here));
    dev.or_else(planner).cloned()
}

/// The UI grill running on `d`'s spec, or on one of its tickets, or on its standalone ticket (`grill::ui_grill_on`), with
/// the agent running it: Start delivery waits for it. As `(agent id, name)`.
fn ui_grill(state: &AppState, d: &Delivery) -> Option<(String, String)> {
    let s = if d.local { crate::grill::ui_grill_on(state, "", 0, &d.spec_id) } else { crate::grill::ui_grill_on(state, &d.repo, d.spec, "") }?;
    let name = state.db.get_agent(&s.agent_id).ok().flatten().map_or_else(|| "the Designer".to_string(), |a| a.name);
    Some((s.agent_id, name))
}

/// The UI grill that keeps `d` from starting: its spec's, while it runs. With the LoftFlow's Design step on, none
/// does: the Delivery starts, and only its UI tickets wait for the design.
fn grill_blocks_start(state: &AppState, d: &Delivery) -> Option<(String, String)> {
    if crate::loftflow::design_on(state, &d.project) { None } else { ui_grill(state, d) }
}

/// Why `d` can't start yet: its spec's UI grill is still running.
fn ui_grill_refusal(state: &AppState, d: &Delivery) -> Option<String> {
    let (_, name) = grill_blocks_start(state, d)?;
    Some(format!("The Delivery didn't start: the UI grill of {} is still running with {name}. Start it once that grill ends, or stop the grill first.", subject(d)))
}

/// What Start delivery did: the ticket and the agent building it, and whether it had already started. `design`: the
/// UI tickets that wait for the design when they were all it had to start (`ticket` is then 0).
pub struct Started {
    pub ticket: i64,
    pub agent: crate::db::Agent,
    pub already: bool,
    pub design: Vec<String>,
}

/// Starts the Delivery of spec #spec on `repo`: labels the first unblocked ticket `in-progress` and wakes
/// the team's Dev (or `fallback`, the agent that planned it, with no Dev) with the Dev brief. A Delivery
/// already started starts nothing. With `claim` (a spec with no Owner), Loft's user becomes its Owner once
/// nothing else can refuse the Start, just before the first ticket goes out: a refused Start claims nothing. One whose
/// group the user picks ([`group_choices`]) is refused without `group`, one of those groups, which it records then.
pub async fn start(state: &AppState, repo: &str, spec: i64, fallback: &str, claim: Option<&Claim>, group: Option<&str>) -> Result<Started, String> {
    let _held = state.publish_locks.of(repo).lock_owned().await;
    let mut d = state.db.get_delivery(repo, spec).map_err(|e| e.to_string())?.ok_or_else(|| format!("Spec #{spec} on {repo} has no Delivery."))?;
    let choices = if d.state == "planned" && d.group.is_empty() { group_choices(&state.db.list_agents().unwrap_or_default(), &d.project, &d.planner) } else { vec![] };
    // Picked here, recorded once nothing else can refuse: until then it only chooses the team.
    let picked = match group.map(str::trim) {
        _ if choices.is_empty() => None,
        Some(g) if choices.iter().any(|c| c == g) => Some(g.to_string()),
        Some(g) => return Err(format!("The Delivery didn't start: {g} isn't one of the groups that work in {} ({}).", d.project.trim(), list_of(&choices))),
        None => return Err(pick_group(&subject(&d), &d.project, &choices)),
    };
    if let Some(g) = &picked {
        d.group = g.clone();
    }
    let agent = builder(state, &d, fallback).ok_or_else(|| format!("Nobody can build the tickets: {} has no Dev, and the agent that planned it is gone or doesn't work in it.", d.project.trim()))?;
    if d.state != "planned" {
        return Ok(Started { ticket: d.current.unwrap_or_default(), agent, already: true, design: vec![] });
    }
    if let Some(why) = ui_grill_refusal(state, &d) {
        return Err(why);
    }
    let d = if d.local && d.base.is_empty() && d.bases.is_empty() {
        let repos = repos_of(&d);
        // In a folder of several repos, every ticket names the one it changes.
        let unnamed: Vec<String> = d.tickets.iter().filter(|t| t.repo.is_empty()).map(|t| format!("\"{}\"", t.title)).collect();
        let named = d.tickets.iter().any(|t| !t.repo.is_empty()) || crate::repos::project_hint(state, &d.project).is_some();
        if named && !unnamed.is_empty() && project_dir(state, &d).is_err() {
            let (verb, them) = if unnamed.len() == 1 { ("names", "it") } else { ("name", "them") };
            return Err(format!(
                "The Delivery didn't start: {} isn't a git repo itself, so each ticket names the repo inside it that it changes, and {} {verb} none yet. Publish {them} again with `repo` set.",
                d.project.trim(),
                list_of(&unnamed)
            ));
        }
        let mut bases = vec![];
        for (r, _) in &repos {
            let dir = repo_dir(state, &d.project, r).map_err(|e| format!("The Delivery didn't start: {e}."))?;
            bases.push((r.clone(), local_branch(&dir, &d.branch).await.map_err(|e| format!("The Delivery didn't start: {e}."))?));
        }
        update(state, repo, spec, |d| {
            for (r, base) in bases {
                if r.is_empty() {
                    d.base = base;
                } else {
                    d.bases.insert(r, base);
                }
            }
        })
        .ok_or("The Delivery record couldn't be saved.")?
    } else if d.standalone && d.pr.is_none() {
        let title = d.tickets.first().map(|t| t.title.clone()).unwrap_or_default();
        crate::planning::branch_and_pr(state, repo, spec, &title, "ticket", None).await.map_err(|e| format!("The Delivery didn't start: {e}."))?;
        state.db.get_delivery(repo, spec).map_err(|e| e.to_string())?.ok_or("The Delivery record is gone.")?
    } else {
        d
    };
    let mut d = d;
    if let Some(g) = &picked {
        d.group = g.clone();
    }
    if d.branch.is_empty() {
        return Err(format!("Spec #{spec} has no spec branch yet: call publish_spec again with the same title to make it."));
    }
    // Read again as it starts: the workflows may have changed since the spec was published, or it wasn't published by Loft.
    if !d.local {
        crate::workflows::record(state, repo, spec).await;
    }
    let n = next_ticket(state, &d).map(|t| t.number);
    // Only the design holds it: the Delivery runs, and its UI tickets start once the UI grill ends (`design_settled`).
    let design = if n.is_none() { waiting_for_design(state, &d) } else { vec![] };
    if n.is_none() {
        if design.is_empty() {
            let waits: Vec<String> = d.tickets.iter().filter(|t| t.state == "open").flat_map(|t| t.waiting_on.clone()).collect();
            let by = if waits.is_empty() { String::new() } else { format!(" It waits on {}: start the Delivery that owns {} first.", list_of(&waits), if waits.len() == 1 { "it" } else { "them" }) };
            let design = if d.tickets.iter().any(|t| waits_for_design(state, &d, t)) { " Its UI tickets wait for the design (the LoftFlow's Design step): run its UI grill first." } else { "" };
            return Err(format!("Spec #{spec} has no ticket ready to start: every open ticket is blocked, or none was published.{by}{design}"));
        }
        if !can_design(state, &d) {
            let (waits, its) = if design.len() == 1 { ("waits", "its") } else { ("wait", "their") };
            return Err(format!(
                "The Delivery didn't start: {} {waits} for the design (the LoftFlow's Design step), and {} has no Designer to run {its} UI grill. Add a Designer to the team, or turn the Design step off in the LoftFlow.",
                list_of(&design),
                d.project.trim()
            ));
        }
    }
    if let Some(c) = claim {
        claim_spec(state, repo, spec, c).await.map_err(|e| format!("The Delivery didn't start: {e}."))?;
    }
    if let Some(g) = picked {
        d = update(state, repo, spec, |d| d.group = g).ok_or("The Delivery record couldn't be saved.")?;
    }
    let Some(n) = n else {
        let d = update(state, repo, spec, |d| d.state = "running".into()).ok_or("The Delivery record couldn't be saved.")?;
        if let Some(t) = delivery_task(state, &d) {
            crate::tasks::log_status(state, &t, "loft", &format!("Delivery started. {}", design_line(&design)));
        }
        log_outside_reviewers(state, &d);
        let agent = lead_of(state, &d).unwrap_or(agent);
        return Ok(Started { ticket: 0, agent, already: false, design });
    };
    if let Some(lead) = lead_of(state, &d) {
        // The Lead hands the tickets out (`assign`); the Delivery keeps the bookkeeping.
        let d = update(state, repo, spec, |d| d.state = "running".into()).ok_or("The Delivery record couldn't be saved.")?;
        log_outside_reviewers(state, &d);
        wake_lead(state, &d, &lead, "The user started this Delivery: hand out its tickets.");
        return Ok(Started { ticket: 0, agent: lead, already: false, design: vec![] });
    }
    begin(state, &d, n, &agent).await.map_err(|e| format!("The Delivery didn't start. {e}"))?;
    log_outside_reviewers(state, &d);
    Ok(Started { ticket: n, agent, already: false, design: vec![] })
}

/// Logs [`outside_reviewer_lines`] on the spec's thread, once `d` has started: a Start that fails and is tried again
/// doesn't post them twice.
fn log_outside_reviewers(state: &AppState, d: &Delivery) {
    if let Some(t) = delivery_task(state, d) {
        for line in outside_reviewer_lines(state, d) {
            crate::tasks::log_status(state, &t, "loft", &line);
        }
    }
}

/// The Lead's brief: the spec, its tickets with their state, blockers and agent, and what each Dev is doing.
fn lead_brief(state: &AppState, d: &Delivery, why: &str) -> String {
    let agents = state.db.list_agents().unwrap_or_default();
    let name = |id: &str| agents.iter().find(|a| a.id == id).map_or("someone", |a| a.name.as_str()).to_string();
    let tickets: Vec<String> = d
        .tickets
        .iter()
        .map(|t| {
            let blockers = open_blockers(d, t);
            let waits_design = waits_for_design(state, d, t);
            let state = match t.state.as_str() {
                "open" if !blockers.is_empty() => format!("blocked by {}", blockers.join(", ")),
                "open" if waits_design => "waiting for the design (its UI grill)".to_string(),
                "open" => "ready, nobody on it".to_string(),
                "elsewhere" if !t.repo.is_empty() => t.skipped.clone(),
                "elsewhere" => "built elsewhere".to_string(),
                s if !t.agent.is_empty() && s != "closed" => format!("{s}, with {}", name(&t.agent)),
                s => s.to_string(),
            };
            format!("  - {}: {state}", ticket_ref(d, t))
        })
        .collect();
    let devs: Vec<String> = agents
        .iter()
        .filter(|a| is_team_dev(&agents, d, a))
        .map(|a| {
            let mine = d.tickets.iter().filter(|t| t.agent == a.id);
            // A ticket whose Dev reported waiting (`wait_ticket`) isn't work: that Dev is free.
            let working = |t: &&DeliveryTicket| matches!(t.state.as_str(), "review" | "changes" | "closing" | "needs_human") || t.building();
            let on: Vec<String> = mine.clone().filter(working).map(|t| format!("{} ({})", tag(d, t), t.state)).collect();
            let waits: Vec<String> = mine.filter(|t| t.state == "started" && !t.wait_for.is_empty()).map(|t| format!("{} {}", tag(d, t), waiting_text(state, d, t))).collect();
            let free = if waits.is_empty() { "free".to_string() } else { format!("free ({})", waits.join(", ")) };
            format!("  - {}: {}", a.name, if on.is_empty() { free } else { format!("on {}", on.join(", ")) })
        })
        .collect();
    let order = match hand_out_order(state, d) {
        o if o.is_empty() => String::new(),
        o => format!("Ready, highest priority first: {}. Hand them out in that order, the first to a free Dev.\n", o.join(", ")),
    };
    format!(
        "[Loft Delivery: {about}] This is not a message from the user. {why}\n\
         Tickets:\n{tickets}\n\
         Devs:\n{devs}\n\
         {order}\
         - Hand out the ready tickets with `mcp__loft__assign_ticket` (ticket and the Dev's name). You may hand several ready tickets to different Devs at once; a blocked ticket is refused. A Dev whose ticket is in review can take the next one: Loft sends it any fix first, after it submits the ticket it's building. Loft wakes the Dev with its brief, takes each ticket through review and closes it, and wakes you again when a ticket closes, when the Delivery stalls and when it's done.\n\
         - Hand out only what is ready now, and do nothing else on this Delivery: Loft coordinates it.",
        about = subject(d),
        tickets = tickets.join("\n"),
        devs = devs.join("\n"),
    )
}

/// Wakes the team's Lead with the tickets to hand out. The caller holds the repo's publish lock.
fn wake_lead(state: &AppState, d: &Delivery, lead: &crate::db::Agent, why: &str) {
    let key = format!("{}#{}/lead", d.repo, d.spec);
    let step = Step::Assign;
    crate::agents::wake_on_ticket(state, &lead.id, &key, false, lead_brief(state, d, why), wake_for(d, step));
}

/// Whether Lead `me` leads `d`: it's on its team ([`on_team`]). A Delivery from before Deliveries had projects
/// matches a Lead with no main project either, so the Lead tools can say why it isn't theirs.
fn leads(agents: &[crate::db::Agent], me: &crate::db::Agent, d: &Delivery) -> bool {
    if d.project.trim().is_empty() {
        return me.project.trim().is_empty();
    }
    in_team(agents, d, me)
}

/// `assign_ticket`: the Lead hands ready ticket `ticket` to Dev `dev`; Loft wakes the Dev with its brief.
async fn assign(state: &AppState, me: &crate::db::Agent, args: &Value) -> Result<String, String> {
    if me.role != "lead" {
        return Err("Only the team's Lead hands out the tickets of a Delivery.".into());
    }
    // The Delivery of the Lead's team (any project its group works in, or any of its projects) that has the ticket.
    let want = number_of(&args["ticket"]).ok_or("ticket is required: the ticket's GitHub issue number or its Loft issue id")?;
    let has = |d: &Delivery| d.tickets.iter().any(|t| match &want {
        TicketNumber::GitHub(n) => !d.local && t.number == *n && t.repo.is_empty(),
        TicketNumber::Loft(id) => d.local && t.id == *id,
    });
    let agents = state.db.list_agents().map_err(|e| e.to_string())?;
    let mut found: Vec<Delivery> = state.db.all_deliveries().map_err(|e| e.to_string())?.into_iter().filter(|d| leads(&agents, me, d) && has(d)).collect();
    if found.len() > 1 {
        return Err("That ticket number is on more than one of your projects' Deliveries: name the ticket by its Loft issue id.".into());
    }
    let found = found.pop().ok_or("That isn't a ticket of a Delivery on your team: only tickets started with Start delivery go through assign_ticket.")?;
    if found.project.trim().is_empty() {
        // From before Deliveries had projects: it'd match any Lead whose main project is empty too.
        return Err("That ticket's Delivery has no project (it started before Deliveries had one), so Loft can't tell whose team it is: restart it with Start delivery.".into());
    }
    let _held = state.publish_locks.of(&found.repo).lock_owned().await;
    let d = state.db.get_delivery(&found.repo, found.spec).map_err(|e| e.to_string())?.ok_or("The Delivery record is gone.")?;
    refuse_paused(&d)?;
    let n = match &want {
        TicketNumber::GitHub(n) => *n,
        TicketNumber::Loft(id) => d.tickets.iter().find(|t| t.id == *id).map(|t| t.number).expect("just found"),
    };
    let t = d.ticket(n).ok_or("The ticket left the Delivery record.")?;
    let name = tag(&d, t);
    let reassign = args["reassign"].as_bool() == Some(true) && t.state == "started" && !t.agent.is_empty();
    // A stall that waits on the Lead's hand-out (its run ended without one, or Loft restarted while it was due)
    // ends with it, whichever run hands the ticket out.
    let lead_stall = d.state == "stalled" && d.resume_to == "running" && d.stalled_on.is_empty() && !crate::db::ci_stall(&d.stall_reason);
    // A stalled Delivery (the Dev's run ended without submitting) can still move its ticket to another Dev.
    if d.state != "running" && !lead_stall && !(reassign && d.state == "stalled" && d.resume_to == "running") {
        return Err(format!("{name} can't be assigned: its Delivery isn't running."));
    }
    if !reassign && (t.state != "open" || !t.agent.is_empty()) {
        return Err(format!("{name} can't be assigned: it's {}.", match (t.state.as_str(), t.agent.is_empty()) {
            (_, true) => "not open".to_string(),
            ("review", _) => "under review: reassign it once its round ends".to_string(),
            ("started", _) => "already with a Dev (pass `reassign: true` to move it to another)".to_string(),
            _ => "already with a Dev".to_string(),
        }));
    }
    let open = open_blockers(&d, t);
    if !reassign && !open.is_empty() {
        return Err(format!("{name} is blocked by {}: assign it once they close.", open.join(", ")));
    }
    if waits_for_design(state, &d, t) {
        return Err(format!("{name} waits for the design: Loft tells you when the user approves the mockup in the UI grill."));
    }
    let key = args["dev"].as_str().unwrap_or("").trim();
    let dev = agents.iter().find(|a| a.id == key || a.name.eq_ignore_ascii_case(key)).filter(|a| is_team_dev(&agents, &d, a));
    let dev = dev.ok_or_else(|| format!("{key:?} isn't a Dev on your team."))?;
    // The pipeline: a Dev builds one ticket at a time, and takes the next only with at most one in review.
    if !free(&d, &dev.id) {
        let on: Vec<String> = d.tickets.iter().filter(|t| matches!(t.state.as_str(), "started" | "review") && builder_id(&d, t) == dev.id).map(|t| format!("{} ({})", tag(&d, t), t.state)).collect();
        return Err(format!(
            "{name} can't go to {}: they're on {}, and a Dev builds one ticket at a time, with at most one more in review. Give it to a free Dev, or assign it once they submit.",
            dev.name,
            list_of(&on)
        ));
    }
    if reassign {
        // Unlike a first assignment, this skips the blocked-by check on purpose: the ticket is already started.
        let old = t.agent.clone();
        if old == dev.id {
            return Err(format!("{name} is already with {}.", dev.name));
        }
        let d = update(state, &d.repo, d.spec, |d| {
            d.clear_stall(n);
            // `d.dev` is the Dev of the ticket in `current` (the final fixes and fallbacks read it); a parallel
            // ticket's Dev is only its `agent`, so moving that one must not take `d.dev` from the current ticket.
            if d.current == Some(n) {
                d.dev = dev.id.clone();
            }
            if let Some(x) = d.ticket_mut(n) {
                x.agent = dev.id.clone();
                // The new Dev builds it: whatever the old one waited on is theirs to find out again.
                (x.wait_for, x.wait_reason) = (String::new(), String::new());
            }
        })
        .ok_or("The Delivery record couldn't be saved.")?;
        let t = d.ticket(n).ok_or("The ticket left the Delivery record.")?;
        if d.local {
            note(state, &t.id, &dev.id, &format!("Reassigned to {} by the Lead.", dev.name));
            with_dev(state, &t.id, dev);
        }
        if let Some(old) = agents.iter().find(|a| a.id == old) {
            crate::agents::fyi_from_agent(state, me, old, &format!("{name} is now with {}: the Lead moved it. Don't submit it; your commits stay on the spec branch.", dev.name));
        }
        let step = Step::Build { ticket: n, round: t.rounds };
        let mut brief = dev_brief(state, &d, t).await;
        let notes = t.notes.trim();
        if t.rounds > 0 && !notes.is_empty() {
            brief.push_str(&format!("\n\nRound {} of changes was asked:\n\n{notes}", t.rounds));
        }
        crate::agents::wake_on_ticket(state, &dev.id, &ticket_key(&d, Some(n)), true, brief, wake_for(&d, step));
        return Ok(format!("{name} moved to {}: Loft woke them with the ticket and told the previous Dev.", dev.name));
    }
    begin(state, &d, n, dev).await?;
    if lead_stall {
        update(state, &d.repo, d.spec, |d| d.unstall());
    }
    Ok(format!("{name} is with {}: Loft woke them with the ticket.", dev.name))
}

/// [`crate::repos::git`] in `dir`: its trimmed output, or what git said.
async fn git(dir: &std::path::Path, args: &[&str]) -> Result<String, String> {
    crate::repos::git(dir, args).await.map(|o| o.trim().to_string()).map_err(|e| e.to_string())
}

/// Makes the spec branch of a plan kept in Loft in the project's own repo `dir`, from the branch checked
/// out there, unless it's already there. That branch is what it merges into: returned.
async fn local_branch(dir: &std::path::Path, branch: &str) -> Result<String, String> {
    if git(dir, &["rev-parse", "--is-inside-work-tree"]).await.is_err() {
        return Err(format!("the project folder `{}` has no git repo", dir.display()));
    }
    let base = git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]).await.map_err(|e| format!("couldn't read the branch checked out in `{}`: {e}", dir.display()))?;
    if base == "HEAD" {
        return Err(format!("`{}` has no branch checked out: check out its default branch first", dir.display()));
    }
    if git(dir, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).await.is_err() {
        git(dir, &["branch", branch, &base]).await.map_err(|e| format!("couldn't create the spec branch `{branch}`: {e}"))?;
    } else if git(dir, &["rev-list", "--count", &format!("{base}..refs/heads/{branch}")]).await.map_err(|e| format!("couldn't read `{branch}`: {e}"))? != "0" {
        // Numbers start at 1 in each project: an old branch of that name isn't this Delivery's work.
        return Err(format!("`{}` already has a branch `{branch}` with commits not on `{base}`: rename or delete it, then start again", dir.display()));
    }
    Ok(base)
}

/// A plan kept in Loft: ticket `id`'s Loft issue is in progress with Dev `agent`, as a GitHub ticket labelled
/// `in-progress` is, so the Issues list and Active work show who builds it. One blocked (it needs the user) stays so.
fn with_dev(state: &AppState, id: &str, agent: &crate::db::Agent) {
    if let Ok(Some(mut x)) = state.db.get_task(id).map(|x| x.filter(|x| x.state() == "open")) {
        x.agent_id = Some(agent.id.clone());
        x.started_at.get_or_insert_with(crate::db::now);
        let status = if crate::tasks::is_active(&x) { x.status.clone() } else { "in_progress".into() };
        crate::tasks::set_status(state, &mut x, &status, &agent.id, None);
    }
}

/// Adds a note to Loft issue `id` as `author`'s.
fn note(state: &AppState, id: &str, author: &str, text: &str) {
    if let Ok(Some(t)) = state.db.get_task(id) {
        crate::tasks::log(state, &t, author, "comment", text, json!({}));
    }
}

/// Hands ticket #n of `d` to `agent`: labels it `in-progress` (in a plan kept in Loft, notes it on its
/// Loft issue), records it as the one being built, and wakes the agent with the Dev brief. The caller
/// holds the repo's publish lock.
async fn begin(state: &AppState, d: &Delivery, n: i64, agent: &crate::db::Agent) -> Result<(), String> {
    if d.local {
        let t = d.ticket(n).ok_or("The ticket left the Delivery record.")?;
        // A ticket published after Start, in a repo the plan hadn't branched in yet: its spec branch is made now.
        if !t.repo.is_empty() && !d.bases.contains_key(&t.repo) {
            let dir = repo_dir(state, &d.project, &t.repo).map_err(|e| format!("{} can't start: {e}.", tag(d, t)))?;
            let base = local_branch(&dir, &d.branch).await.map_err(|e| format!("{} can't start: {e}.", tag(d, t)))?;
            let r = t.repo.clone();
            update(state, &d.repo, d.spec, |d| {
                d.bases.insert(r, base);
            })
            .ok_or("The Delivery record couldn't be saved.")?;
        }
        note(state, &t.id, &agent.id, &format!("Started by Loft's Delivery: with {} on the {} `{}`.", agent.name, branch_name(d), d.branch));
        with_dev(state, &t.id, agent);
    } else {
        label_in_progress(state, d, n).await?;
    }
    let again = back_to_draft(state, d, n).await;
    // Done before (its final review passed): like a reopen, the next final review covers only what comes after now.
    let head = match &again {
        Some(a) if a.ok && !d.done_at.is_empty() => branch_head(state, d).await.ok(),
        _ => None,
    };
    let d = update(state, &d.repo, d.spec, |d| {
        if let Some(a) = again {
            if a.ok {
                // A draft again: Loft stops following the ready PR's CI and marks it ready the usual way.
                (d.ready_retry, d.final_ci, d.final_ci_since, d.final_ci_fix) = (false, String::new(), String::new(), String::new());
                d.final_no_ci.clear();
                if !d.done_at.is_empty() {
                    (d.done_at, d.final_rounds) = (String::new(), 0);
                    d.reviewed_to = head.unwrap_or_else(|| d.reviewed_to.clone());
                }
            }
            d.draft_again = Some(a);
        }
        d.state = "running".into();
        (d.current, d.dev) = (Some(n), agent.id.clone());
        if let Some(x) = d.ticket_mut(n) {
            (x.state, x.agent) = ("started".into(), agent.id.clone());
        }
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    let t = d.ticket(n).ok_or("The ticket left the Delivery record.")?;
    let step = Step::Build { ticket: n, round: t.rounds };
    crate::agents::wake_on_ticket(state, &agent.id, &ticket_key(&d, Some(n)), true, dev_brief(state, &d, t).await, wake_for(&d, step));
    Ok(())
}

/// What the Dev does next, once it isn't building a ticket (it submitted it, or the ticket closed or went
/// back for changes): a fix waiting in its queue first, then the next unblocked ticket while at most one
/// of its tickets is in review. Nothing while it builds or fixes one, so a run is never interrupted, and
/// no new ticket while one waits for the user. The caller holds the repo's publish lock. A line for the reply.
async fn advance(state: &AppState, repo: &str, spec: i64) -> String {
    let Some(d) = state.db.get_delivery(repo, spec).ok().flatten() else { return String::new() };
    let mut out = String::new();
    // Fixes first: each Dev's oldest, once that Dev isn't building another ticket.
    let mut fixes: Vec<(String, i64)> = vec![];
    for t in d.tickets.iter().filter(|t| t.state == "changes") {
        let dev = builder_id(&d, t).to_string();
        if !building(&d, &dev) && !fixes.iter().any(|(x, _)| *x == dev) {
            fixes.push((dev, t.number));
        }
    }
    for (_, n) in fixes {
        out += &fix(state, &d, n);
    }
    let Some(d) = state.db.get_delivery(repo, spec).ok().flatten() else { return out };
    if let Some(lead) = lead_of(state, &d) {
        let ready: Vec<String> = by_priority(state, &d, ready_tickets(state, &d)).iter().map(|t| tag(&d, t)).collect();
        if ready.is_empty() {
            return format!("{out}\nThe {} has no ticket ready to hand out.", subject(&d));
        }
        let agents = state.db.list_agents().unwrap_or_default();
        if !agents.iter().any(|a| is_team_dev(&agents, &d, a) && free(&d, &a.id)) {
            return out;
        }
        wake_lead(state, &d, &lead, &format!("Ready to hand out now: {}.", ready.join(", ")));
        return format!("{out}\nReady: {}. {} hands them out.", ready.join(", "), lead.name);
    }
    if !out.is_empty() || d.tickets.iter().any(DeliveryTicket::building) {
        return out;
    }
    if let Some(t) = d.tickets.iter().find(|t| t.state == "needs_human") {
        return format!("\n{} waits for the user, so no new ticket starts.", tag(&d, t));
    }
    // A waiting ticket counts as one in review.
    let in_review = d.tickets.iter().filter(|t| t.state == "review" || !t.wait_for.is_empty()).count();
    if in_review > 1 {
        return String::new();
    }
    let Some(t) = next_ticket(state, &d).cloned() else {
        let design: Vec<String> = d.tickets.iter().filter(|t| waits_for_design(state, &d, t)).map(|t| tag(&d, t)).collect();
        return match (design.len(), in_review) {
            (0, 0) => format!("\nThe {} has no ticket left to start.", subject(&d)),
            (0, _) => String::new(),
            (1, _) => format!("\n{} waits for the design: it starts once the user approves the mockup in the UI grill.", design[0]),
            _ => format!("\n{} wait for the design: they start once the user approves the mockup in the UI grill.", list_of(&design)),
        };
    };
    let (n, name) = (t.number, tag(&d, &t));
    let Some(agent) = builder(state, &d, &d.dev) else {
        return format!("\nNobody can build {name}: the team has no Dev and the agent that planned the spec is gone.");
    };
    match begin(state, &d, n, &agent).await {
        Ok(()) => format!("\nNext: {name} is with {}.", agent.name),
        Err(e) => {
            tracing::warn!("delivery {repo}#{spec}: {e}");
            format!("\n{name} is next, but {e}: the mirror's next poll starts it.")
        }
    }
}

/// Hands the Dev the fix waiting for ticket #n: the ticket is being built again by the Dev that built it,
/// with the changes brief queued when it went back. A line for the reply.
fn fix(state: &AppState, d: &Delivery, n: i64) -> String {
    let limit = max_rounds(state, &d);
    let mut brief = String::new();
    let Some(d) = update(state, &d.repo, d.spec, |d| {
        let Some(dev) = d.ticket(n).map(|t| builder_id(d, t).to_string()) else { return };
        (d.current, d.dev) = (Some(n), dev);
        if let Some(t) = d.ticket_mut(n) {
            t.state = "started".into();
            brief = std::mem::take(&mut t.changes);
        }
    }) else {
        return String::new();
    };
    let Some(t) = d.ticket(n) else { return String::new() };
    let step = Step::Build { ticket: n, round: t.rounds };
    crate::agents::wake_on_ticket(state, builder_id(&d, t), &ticket_key(&d, Some(n)), true, brief, wake_for(&d, step));
    format!("\nNext: the Dev fixes {} (round {} of {limit}).", tag(&d, t), t.rounds)
}

/// Changes round `rounds` on ticket `t` is the last: the ticket waits for the user, with `notes` (what a
/// reassigned Dev starts from) and `why` on its Loft issue and in its log, asked for by `by` (a role, or "ci"). The note
/// for the reply, from [`needs_human`].
async fn to_user(state: &AppState, d: &Delivery, t: &DeliveryTicket, by: &str, rounds: u32, notes: &str, why: &str) -> Result<String, String> {
    update(state, &d.repo, d.spec, |d| {
        if let Some(t) = d.ticket_mut(t.number) {
            t.logged(by, "changes", why);
            (t.rounds, t.state) = (rounds, "needs_human".into());
            t.notes = notes.into();
            t.verdicts.clear();
            t.ci_since.clear();
        }
        d.last_notes = notes.into();
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    Ok(needs_human(state, d, Some(t), rounds, why).await)
}

/// Sends ticket #n back to its Dev with `brief` and `notes` (what a reassigned Dev starts from), for changes
/// round `rounds`: at once when that Dev isn't building another ticket, otherwise once it submits that one,
/// before any new ticket. `by` (a role, or "ci") asked for it, and `why` is the line its log keeps. The line for the reply.
async fn send_back(state: &AppState, d: &Delivery, n: i64, (by, why): (&str, &str), rounds: u32, notes: &str, brief: String) -> Result<String, String> {
    let limit = max_rounds(state, &d);
    let d = update(state, &d.repo, d.spec, |d| {
        if let Some(t) = d.ticket_mut(n) {
            t.logged(by, "changes", why);
            (t.rounds, t.notes) = (rounds, notes.into());
            t.verdicts.clear();
            t.ci_since.clear();
            (t.state, t.changes) = ("changes".into(), brief);
        }
        d.last_notes = notes.into();
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    let name = d.ticket(n).map(|t| tag(&d, t)).unwrap_or_default();
    let dev = d.ticket(n).map(|t| builder_id(&d, t)).unwrap_or_default();
    if let Some(other) = d.tickets.iter().find(|t| t.state == "started" && builder_id(&d, t) == dev) {
        return Ok(format!(" The Dev is building {} now: it fixes {name} (round {rounds} of {limit}) once it submits that one, before any new ticket.", tag(&d, other)));
    }
    advance(state, &d.repo, d.spec).await;
    Ok(format!(" The Dev is fixing {name} (round {rounds} of {limit})."))
}

/// Refuses the verdict of a reviewer that isn't on `d`'s team ([`on_team`]): the same project in another group
/// reviews that group's Deliveries, not this one. It names who does: the group's own, or the agent the project lends
/// a group without the role ([`outside_reviewers`]). An agent that doesn't work in the project at all (another project
/// folder with the same GitHub origin) is left to the role's checks, which name the project.
fn refuse_outsider(state: &AppState, d: &Delivery, me: &crate::db::Agent) -> Result<(), String> {
    let agents = state.db.list_agents().map_err(|e| e.to_string())?;
    if in_team(&agents, d, me) || !works_in(me, &d.project) {
        return Ok(());
    }
    let group = team_group(&agents, d);
    let label = crate::planning::role_label(&me.role);
    let whose = if group.is_empty() { format!("{}'s team", d.project.trim()) } else { format!("the {group} group") };
    let who = if group.is_empty() || agents.iter().any(|a| a.team() == group && a.role == me.role) {
        format!("its own {label} reviews it")
    } else {
        borrowed(&agents, &d.project, &me.role, ("reviews it", "review it")).unwrap_or_else(|| format!("it goes without a {label}"))
    };
    Err(format!("The Delivery of {} is delivered by {whose}, and you aren't on it: {who}. Nothing was posted.", subject(d)))
}

/// The agents with `role` on `d`'s team ([`on_team`]), in list order: its group's, or the ones the project lends a
/// group without that reviewer role. With no group, the ones that work in the project.
fn agents_in_role(state: &AppState, d: &Delivery, role: &str) -> Vec<crate::db::Agent> {
    let agents = state.db.list_agents().unwrap_or_default();
    roles_on(&agents, &team_group(&agents, d), &d.project, role)
}

/// The agent of `role` that reviews ticket `t`: the one its reviews went to before (or, for the Designer, the one
/// whose UI grill drew its design) while it's still on the team; else a free one: not running, with the fewest
/// reviews waiting, the first in list order on a tie.
pub(crate) fn reviewer(state: &AppState, d: &Delivery, t: &DeliveryTicket, role: &str) -> Option<crate::db::Agent> {
    let all = agents_in_role(state, d, role);
    let find = |id: &String| all.iter().find(|a| &a.id == id).cloned();
    if let Some(a) = t.reviewers.get(role).and_then(find) {
        return Some(a);
    }
    if all.len() < 2 {
        return all.into_iter().next();
    }
    // Busy: running, or with a UI grill open (waiting for the user between rounds).
    let busy = |id: &str| crate::agents::is_running(state, id) || state.db.active_grill(id).ok().flatten().is_some_and(|s| s.is_ui());
    // The Designer whose UI grill drew the spec's design comes first, unless it's busy and another one isn't.
    if let Some(a) = d.design.as_ref().filter(|_| role == "designer").and_then(|x| find(&x.by)).filter(|a| !busy(&a.id) || all.iter().all(|b| busy(&b.id))) {
        return Some(a);
    }
    let deliveries = state.db.all_deliveries().unwrap_or_default();
    let waiting = |id: &str| {
        let tickets = deliveries.iter().flat_map(|d| &d.tickets);
        tickets.filter(|t| t.verdicts.get(role).is_some_and(|v| v == "pending") && t.reviewers.get(role).is_some_and(|r| r == id)).count()
    };
    all.into_iter().min_by_key(|a| (busy(&a.id), waiting(&a.id)))
}

fn short(sha: &str) -> &str {
    &sha[..sha.len().min(7)]
}

/// The ticket reviewers' role briefs (QA, Security, the Designer on UI tickets and, when the project turns it on,
/// the Code reviewer), sent with the wake that asks for a ticket's review.
pub(crate) async fn review_brief(state: &AppState, d: &Delivery, t: &DeliveryTicket, role: &str) -> String {
    let repo = &d.repo;
    let commits = t.commits.iter().map(|c| format!("`{}`", short(c))).collect::<Vec<_>>().join(", ");
    let pr = d.pr.map(|pr| format!(" ({} https://github.com/{repo}/pull/{pr})", pr_name(d))).unwrap_or_default();
    let place = if d.local { format!(" of the project's own repo `{}`", repo_shown(state, d, &t.repo)) } else { String::new() };
    let posted = if d.local { "on the ticket's Loft issue".to_string() } else { format!("on the {}", pr_name(d)) };
    let (who, job) = match role {
        "qa" => ("QA", "Test that they deliver the ticket's acceptance criteria: run the tests and try the behaviour the ticket changes."),
        "code_reviewer" => ("Code reviewer", "Review the code: correctness, edge cases, and whether it fits the code around it. You still review the whole spec PR once every ticket is closed."),
        "designer" => ("Designer", "This is a UI ticket: run the app on the branch (a web server on your own ports, or your own Simulator), screenshot each screen and state the ticket changes, and compare them with the ticket, its `## UI` section and the spec mockups when the UI grill left them: layout, states, copy and the components reused. Keep the screenshots in your workspace, never in the repo, and say in your notes what differs and where."),
        _ => ("Security", "Check them for security problems an attacker could really use, tracing each input to where it's used. No speculative findings."),
    };
    format!(
        "[Loft Delivery: {about}] This is not a message from the user. You are {who} on this Delivery: review ticket {ticket}, submitted as {commits} on the {bname} `{branch}`{place}{pr}.\n\
         - Pull the branch and read the ticket and only these commits. {job}\n\
         {design}{design_md}- Don't fix the work yourself: say what's wrong and the Dev fixes it.\n\
         - {own}\n\
         - When you're done, call `mcp__loft__review_ticket` with {arg}, `verdict` \"pass\" or \"changes\", and `notes`: what you checked and, for changes, each problem and how to see it. Loft posts it {posted}.",
        about = subject(d),
        bname = branch_name(d),
        ticket = ticket_ref(d, t),
        arg = ticket_arg(d, t),
        branch = d.branch,
        design = crate::design::brief_line(d, t.number, "check the built screens against").map(|l| format!("- {l}\n")).unwrap_or_default(),
        design_md = if role == "designer" && design_md(state, d, t).await {
            format!("- `DESIGN.md` at the root of the {} is this project's look: in your notes, also point out what in the built UI differs from it (a color, type, spacing, radius or component that isn't the file's), and never change the file.\n", branch_name(d))
        } else {
            String::new()
        },
        own = own_rules(match role {
            "qa" => "test it",
            "code_reviewer" => "review code",
            "designer" => "run the app and screenshot it",
            _ => "check its security",
        }),
    )
}

pub fn mcp_tools() -> Vec<Value> {
    vec![json!({
        "name": "assign_ticket",
        "description": "As the Lead on a Delivery: hand a ready ticket to a Dev of the team. Loft sets the ticket's agent and wakes the Dev with its brief. Hand several ready tickets to different Devs at once; a ticket still blocked by an open ticket is refused.",
        "inputSchema": { "type": "object", "properties": {
            "ticket": { "type": ["integer", "string"], "description": "The ticket's GitHub issue number, or its Loft issue id in a plan kept in Loft." },
            "dev": { "type": "string", "description": "The Dev's name." },
            "reassign": { "type": "boolean", "description": "true to move a ticket that is already started (or back with its Dev for changes) to another Dev, keeping its commits and rounds. Refused while it's under review." }
        }, "required": ["ticket", "dev"] }
    }), json!({
        "name": "submit_ticket",
        "description": "As the Dev on a Delivery: hand in the ticket Loft gave you once its commits are pushed to the spec branch and your local tests pass. Don't wait for the CI: Loft follows it. Loft wakes the project's ticket reviewers (its QA, its Security and, on a UI ticket, its Designer, unless its Project settings say otherwise) to review them, hands you the next unblocked ticket meanwhile, and closes the ticket when they pass and, unless the project's CI mode is `at the end`, the CI is green. On changes or a red CI, Loft wakes you with their notes or the failure's log, after you submit the ticket you're building: fix with new commits and submit again. Fixes asked for in the final Code Review are submitted with the spec PR's number.",
        "inputSchema": { "type": "object", "properties": {
            "number": { "type": ["integer", "string"], "description": "The ticket's GitHub issue number, or its Loft issue id in a plan kept in Loft; for final Code Review fixes, the spec PR's number, or the spec's Loft issue id." },
            "commits": { "type": "array", "items": { "type": "string" }, "description": "The SHAs of all the ticket's commits, oldest first." }
        }, "required": ["number", "commits"] }
    }), json!({
        "name": "wait_ticket",
        "description": "As the Dev on a Delivery: report that the ticket you're building can't go on until an issue closes (in any repo) or another agent answers. Commit what you have first, but don't push it: every push runs the CI, and you push once, when you submit the ticket. Loft shows the ticket as waiting, not stalled, may hand you another ready ticket meanwhile, and wakes you on this ticket when that issue closes or that agent messages you. End your run after calling it. The issue must be open and readable by Loft; if it's deleted, or the agent is, the Delivery stalls so the user can step in.",
        "inputSchema": { "type": "object", "properties": {
            "number": { "type": ["integer", "string"], "description": "The ticket's GitHub issue number, or its Loft issue id in a plan kept in Loft." },
            "on": { "type": "string", "description": "What it waits on: an issue as `owner/repo#N`, `#N` (on the ticket's repo) or its link, or an agent's name." },
            "reason": { "type": "string", "description": "Why, in one sentence: what the ticket needs from it." }
        }, "required": ["number", "on", "reason"] }
    }), json!({
        "name": "review_ticket",
        "description": "As QA, Security or the Designer (on UI tickets) on a Delivery, or the Code reviewer when the project has it review each ticket: give your verdict on the ticket Loft asked you to review. As the Code reviewer: give your verdict on the whole spec PR, once every ticket is closed. Loft posts it on the spec PR as a comment with your notes and, for a ticket, a `qa-passed`, `security:passed`, `design:passed`, `code-review:passed` or `changes-requested` label. On changes it wakes the Dev with your notes. When every reviewer passed a ticket and its CI is green, Loft closes it; when the Code reviewer passes the spec PR, Loft marks it ready to merge.",
        "inputSchema": { "type": "object", "properties": {
            "number": { "type": ["integer", "string"], "description": "The ticket's GitHub issue number, or its Loft issue id in a plan kept in Loft; for the Code reviewer, the spec PR's number, or the spec's Loft issue id." },
            "verdict": { "type": "string", "enum": ["pass", "changes"], "description": "\"changes\" for any finding; \"pass\" only when nothing is left to fix." },
            "notes": { "type": "string", "description": "What you checked; for changes, each problem and how to see it." }
        }, "required": ["number", "verdict", "notes"] }
    })]
}

/// The Delivery tools only the Lead of a project with the option "the Lead can start and resume Deliveries"
/// on gets (ADR 0006): they stay off the list of everyone else.
pub fn lead_mcp_tools() -> Vec<Value> {
    vec![json!({
        "name": "start_delivery",
        "description": "As the Lead, where the project's option \"The Lead can start and resume Deliveries\" is on: start the Delivery of a spec or standalone ticket already published, like Start delivery does. Refused, with the reason, when you aren't the project's Lead, the Delivery already started, the spec has no tickets, a ticket isn't labelled ready-for-agent, none is ready, or the project already runs its maximum of Deliveries (it lists them).",
        "inputSchema": { "type": "object", "properties": {
            "ticket": { "type": ["integer", "string"], "description": "The spec's (or standalone ticket's) GitHub issue number, or its Loft issue id." },
            "reason": { "type": "string", "description": "Why you start it now: it goes in the spec's thread." }
        }, "required": ["ticket"] }
    }), json!({
        "name": "resume_delivery",
        "description": "As the Lead, where the project's option \"The Lead can start and resume Deliveries\" is on: resume a Delivery that stalled for a transient reason (usage limit, once it frees; API error; a failed or lost run; a run that ended without a question). Does what Resume does. Refused, with the reason, for a paused Delivery, anything that waits on the user, a stall that needs someone to fix something, and a usage limit that hasn't freed yet.",
        "inputSchema": { "type": "object", "properties": {
            "ticket": { "type": ["integer", "string"], "description": "The spec's (or standalone ticket's) GitHub issue number, or its Loft issue id in a plan kept in Loft." }
        }, "required": ["ticket"] }
    })]
}

/// Whether `me` is the Lead of a project whose option lets the Lead start and resume Deliveries: one of its own, or
/// one its group's agents work in.
pub fn lead_has_tools(state: &AppState, me: &crate::db::Agent) -> bool {
    if me.role != "lead" {
        return false;
    }
    let agents = if me.team().is_empty() { vec![] } else { state.db.list_agents().unwrap_or_default() };
    let group = agents.iter().filter(|a| a.team() == me.team()).flat_map(|a| std::iter::once(&a.project).chain(&a.projects));
    std::iter::once(&me.project).chain(&me.projects).chain(group).map(|p| p.trim()).any(|p| !p.is_empty() && crate::lead_delivery::options(state, p).enabled)
}

/// Whether the Lead may resume stalled `d` at `now`, or why not, and from when for a usage limit.
#[derive(Debug, PartialEq)]
enum LeadResume {
    Now,
    After(DateTime<Utc>),
    Never(String),
}

fn lead_resume_verdict(d: &Delivery, now: DateTime<Utc>) -> LeadResume {
    let what = subject(d);
    let never = |why: String| LeadResume::Never(format!("{what} {why}"));
    if d.state == "paused" {
        return never("is paused: the user paused it, and only the user resumes it.".into());
    }
    if waits_for_user(d) {
        return never("waits for the user (too many rounds of changes): only the user resumes it.".into());
    }
    if d.state != "stalled" {
        return LeadResume::Never(not_resumable(d));
    }
    if d.stall_ask.is_some() {
        return never("stalled because an agent ended its run asking the user a question: only the user resumes it, after answering.".into());
    }
    match d.stall_reason.as_str() {
        "usage_limit" => match DateTime::parse_from_rfc3339(&d.stall_resets_at) {
            Ok(t) if t.with_timezone(&Utc) > now => LeadResume::After(t.with_timezone(&Utc)),
            Ok(_) => LeadResume::Now,
            Err(_) => never("stalled on the usage limit, and Loft doesn't know when it frees: only the user resumes it.".into()),
        },
        "api_error" | "run_failed" | "restart" => LeadResume::Now,
        "no_call" => LeadResume::Now,
        other => never(format!("stalled because {}: only the user resumes it.", stall_why_fixed(other))),
    }
}

/// What the stall wake tells the Lead about resuming `d`: when the project's option is on, whether it can and from when.
fn lead_resume_hint(state: &AppState, d: &Delivery) -> Option<String> {
    if !crate::lead_delivery::options(state, d.project.trim()).enabled {
        return None;
    }
    let arg = if d.local { format!("\"{}\"", d.spec_id) } else { d.spec.to_string() };
    Some(match lead_resume_verdict(d, Utc::now()) {
        LeadResume::Now => format!(" You can resume it now: call `mcp__loft__resume_delivery` with ticket {arg}."),
        LeadResume::After(t) => format!(" You can resume it from {}: call `mcp__loft__resume_delivery` with ticket {arg} then, not before.", when(t)),
        LeadResume::Never(why) => format!(" You can't resume it: {why}"),
    })
}

/// The Lead's resumes of `d` in the last hour and the last day before `now`.
fn lead_resume_counts(d: &Delivery, now: DateTime<Utc>) -> (u32, u32) {
    let ages: Vec<chrono::Duration> = d.lead_resumes.iter().filter_map(|r| DateTime::parse_from_rfc3339(&r.at).ok()).map(|t| now - t.with_timezone(&Utc)).collect();
    let within = |w: chrono::Duration| ages.iter().filter(|a| **a < w).count() as u32;
    (within(chrono::Duration::hours(1)), within(chrono::Duration::days(1)))
}

/// How soon after a Lead's resume the same stall counts as the resume not working.
const REPEAT_STALL_MINUTES: i64 = 10;

/// The brake that holds the Lead's resume of stalled `d` back at `now` (ADR 0006), or None: the hour's or the day's
/// resumes used up, or the Delivery stopped again for the same reason within 10 minutes of the Lead's last resume.
fn resume_brake(d: &Delivery, opts: &crate::lead_delivery::Options, now: DateTime<Utc>) -> Option<String> {
    let (hour, day) = lead_resume_counts(d, now);
    if hour >= opts.resumes_per_hour {
        return Some(format!("the Lead already resumed it {hour} time(s) in the last hour (the project allows {})", opts.resumes_per_hour));
    }
    if day >= opts.resumes_per_day {
        return Some(format!("the Lead already resumed it {day} time(s) in the last day (the project allows {})", opts.resumes_per_day));
    }
    let at = |s: &str| DateTime::parse_from_rfc3339(s).ok().map(|t| t.with_timezone(&Utc));
    let last = d.lead_resumes.iter().filter_map(|r| at(&r.at).map(|t| (t, r))).max_by_key(|(t, _)| *t)?;
    let stalled = at(&d.stalled_at)?;
    let gap = stalled - last.0;
    (last.1.reason == d.stall_reason && gap >= chrono::Duration::zero() && gap <= chrono::Duration::minutes(REPEAT_STALL_MINUTES))
        .then(|| format!("it stopped again for the same reason ({}) {} minute(s) after the Lead's resume, so resuming again would loop", d.stall_reason, gap.num_minutes()))
}

/// `resume_delivery`: the Lead resumes a Delivery stalled for a transient reason.
pub(crate) async fn resume_by_lead(state: &AppState, me: &crate::db::Agent, args: &Value, now: DateTime<Utc>) -> Result<String, String> {
    if me.role != "lead" {
        return Err("Only the team's Lead resumes a Delivery this way.".into());
    }
    let want = number_of(&args["ticket"]).ok_or("ticket is required: the spec's GitHub issue number or its Loft issue id")?;
    let agents = state.db.list_agents().map_err(|e| e.to_string())?;
    let mine = |d: &Delivery| leads(&agents, me, d);
    let mut found: Vec<Delivery> = state
        .db
        .all_deliveries()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|d| mine(d) && match &want {
            TicketNumber::GitHub(n) => !d.local && d.spec == *n,
            TicketNumber::Loft(id) => d.local && d.spec_id == *id,
        })
        .collect();
    if found.len() > 1 {
        return Err("That number is on more than one of your projects' Deliveries: name it by its Loft issue id.".into());
    }
    let d = found.pop().ok_or("That isn't the spec or standalone ticket of a Delivery on your team.")?;
    if d.project.trim().is_empty() {
        return Err("That Delivery has no project (it started before Deliveries had one), so Loft can't tell whose team it is.".into());
    }
    // Checked again on every call: turning the option off refuses the next call at once.
    if !crate::lead_delivery::options(state, d.project.trim()).enabled {
        return Err(format!("The Lead can't resume Deliveries in {}: the project's option \"The Lead can start and resume Deliveries\" is off.", d.project.trim()));
    }
    match lead_resume_verdict(&d, now) {
        LeadResume::Now => {}
        LeadResume::After(t) => return Err(format!("{} stalled on the plan's usage limit, which frees at {}: resume it then, not before.", subject(&d), when(t))),
        LeadResume::Never(why) => return Err(why),
    }
    let opts = crate::lead_delivery::options(state, d.project.trim());
    if let Some(brake) = resume_brake(&d, &opts, now) {
        // The Delivery stays stalled; the user is told which brake held it (Needs you item, push) and the thread says so.
        if d.brake != brake {
            update(state, &d.repo, d.spec, |d| d.brake = brake.clone());
            if let Some(t) = delivery_task(state, &d) {
                let text = format!("Resume by {} (Lead) refused at {}: {brake}. The Delivery stays stalled ({}) for the user to resume.", me.name, now.with_timezone(&chrono::Local).format("%b %-d, %H:%M"), d.stall_reason);
                crate::tasks::log_status(state, &t, &me.id, &text);
            }
        }
        return Err(format!("{} stays stalled: {brake}. Only the user resumes it now (Needs you → Resume); Loft told them.", subject(&d)));
    }
    let (reason, why) = (d.stall_reason.clone(), stall_why(&d.stall_reason, &d.stall_resets_at));
    let line = resume(state, &d.repo, d.spec).await?;
    let kept = |r: &&crate::db::LeadResumed| DateTime::parse_from_rfc3339(&r.at).is_ok_and(|t| now - t.with_timezone(&Utc) < chrono::Duration::days(1));
    let done = update(state, &d.repo, d.spec, |d| {
        d.lead_resumes = d.lead_resumes.iter().filter(kept).cloned().chain([crate::db::LeadResumed { at: now.to_rfc3339(), reason: reason.clone() }]).collect();
    });
    if let Some(t) = delivery_task(state, &d) {
        let (hour, day) = done.as_ref().map_or((1, 1), |d| lead_resume_counts(d, now));
        let text = format!(
            "Resumed by {} (Lead) at {}: the Delivery had stalled ({reason}) because {why}. Lead resumes on it: {hour} in the last hour, {day} in the last day.",
            me.name,
            now.with_timezone(&chrono::Local).format("%b %-d, %H:%M")
        );
        crate::tasks::log_status(state, &t, &me.id, &text);
    }
    Ok(line)
}

/// `start_delivery`: the Lead starts the Delivery of a spec or standalone ticket, as the button does, after the
/// option and the rules of ADR 0006: its project's Lead, not started yet, tickets all `ready-for-agent` with one
/// ready, and fewer Deliveries running than the project allows. Each start is a line in the thread.
async fn start_by_lead(state: &AppState, me: &crate::db::Agent, args: &Value, now: DateTime<Utc>) -> Result<String, String> {
    if me.role != "lead" {
        return Err("Only the team's Lead starts a Delivery this way.".into());
    }
    let want = number_of(&args["ticket"]).ok_or("ticket is required: the spec's GitHub issue number or its Loft issue id")?;
    // An issue of the Lead's team: its Delivery's, or for one with no Delivery yet, the group that would deliver it.
    let agents = state.db.list_agents().map_err(|e| e.to_string())?;
    let mine = |t: &crate::db::Task| {
        let project = t.project.trim();
        let recorded = match &t.github {
            Some(g) if local_of_issue(state, &t.id).is_none() => state.db.get_delivery(&g.repo, g.number).ok().flatten(),
            _ => local_of_issue(state, &t.id),
        };
        let group = match recorded.filter(|d| d.project.trim() == project) {
            Some(d) => team_group(&agents, &d),
            None => group_for(&agents, project, if t.created_by != "user" { &t.created_by } else { "" }),
        };
        // One whose group the user picks is the Lead's too when its group is one of them: refused below with why.
        !project.is_empty() && (on_team(&agents, &group, project, me) || start_choices(state, &agents, t).iter().any(|g| g == me.team()))
    };
    let mut found: Vec<crate::db::Task> = match &want {
        TicketNumber::GitHub(n) => state.db.list_tasks().map_err(|e| e.to_string())?.into_iter().filter(|t| t.github.as_ref().is_some_and(|g| g.number == *n) && mine(t)).collect(),
        TicketNumber::Loft(id) => state.db.get_task(id).map_err(|e| e.to_string())?.into_iter().filter(|t| mine(t)).collect(),
    };
    if found.len() > 1 {
        return Err("That number is on more than one of your projects' issues: name it by its Loft issue id.".into());
    }
    let t = found.pop().ok_or("That isn't a spec or ticket of a project you lead.")?;
    let project = t.project.trim().to_string();
    // Checked again on every call: turning the option off refuses the next call at once.
    let opts = crate::lead_delivery::options(state, &project);
    if !opts.enabled {
        return Err(format!("The Lead can't start Deliveries in {project}: the project's option \"The Lead can start and resume Deliveries\" is off."));
    }
    let is_spec = t.labels.iter().any(|l| l.eq_ignore_ascii_case("spec"));
    let existing = match &t.github {
        Some(g) if local_of_issue(state, &t.id).is_none() => state.db.get_delivery(&g.repo, g.number).map_err(|e| e.to_string())?,
        _ => local_of_issue(state, &t.id),
    };
    if let Some(d) = existing.as_ref().filter(|d| d.state != "planned") {
        return Err(format!("{} already started: it is {}. Nothing to start.", subject(d), d.state));
    }
    let choices = start_choices(state, &agents, &t);
    if !choices.is_empty() {
        let what = if is_spec { "this spec" } else { "this ticket" };
        return Err(format!("{} You can't start it: ask the user to pick the group with Start delivery on its page.", pick_group(what, &project, &choices)));
    }
    let not_ready = |titles: Vec<String>| format!("{} {} aren't labelled `ready-for-agent`: only a spec whose tickets all are can start.", if is_spec { "Tickets" } else { "Ticket" }, titles.join(", "));
    if !is_spec {
        if !t.labels.iter().any(|l| l == "ready-for-agent") {
            return Err(not_ready(vec![format!("\"{}\"", t.title)]));
        }
    } else if let Some(d) = existing.as_ref().filter(|d| d.local) {
        let open: Vec<&DeliveryTicket> = d.tickets.iter().filter(|k| k.state == "open").collect();
        if open.is_empty() {
            return Err(format!("{} has no tickets to deliver: publish its tickets first.", subject(d)));
        }
        let off: Vec<String> = open.iter().filter(|k| !state.db.get_task(&k.id).ok().flatten().is_some_and(|x| x.labels.iter().any(|l| l == "ready-for-agent"))).map(|k| format!("\"{}\"", k.title)).collect();
        if !off.is_empty() {
            return Err(not_ready(off));
        }
    } else if let Some(g) = t.github.as_ref().filter(|_| is_spec) {
        let subs = spec_subs(state, &g.repo, g.number).await?;
        let open: Vec<&Value> = subs.iter().filter(|x| x["state"] == "open").collect();
        if open.is_empty() {
            return Err(format!("Spec #{} has no open tickets: publish its tickets first.", g.number));
        }
        let off: Vec<String> = open.iter().filter(|x| !x["labels"].as_array().into_iter().flatten().any(|l| l["name"] == "ready-for-agent")).map(|x| format!("#{}", x["number"])).collect();
        if !off.is_empty() {
            return Err(not_ready(off));
        }
    }
    // A stalled Delivery counts: the Lead can resume it, and a usage limit stalls them all at once.
    let running: Vec<String> = state
        .db
        .all_deliveries()
        .map_err(|e| e.to_string())?
        .iter()
        .filter(|d| d.project.trim() == project && matches!(d.state.as_str(), "running" | "final_review" | "final_fixes" | "stalled"))
        .map(subject)
        .collect();
    if running.len() as u32 >= opts.running_deliveries {
        return Err(format!("{project} already runs {} of {} Deliveries at once: {}. Start this one when one of them is done.", running.len(), opts.running_deliveries, running.join(", ")));
    }
    let started = start_from_issue(State(state.clone()), Path(t.id.clone())).await.map_err(|e| e.1)?.0;
    let why = args["reason"].as_str().map(str::trim).filter(|r| !r.is_empty()).unwrap_or("the Lead judged it ready");
    let what = if is_spec { "spec" } else { "ticket" };
    let text = format!("Delivery started by {} (Lead) at {}: {why}.", me.name, now.with_timezone(&chrono::Local).format("%b %-d, %H:%M"));
    crate::tasks::log_status(state, &t, &me.id, &text);
    let agent = started["agent_name"].as_str().unwrap_or("the team");
    Ok(format!("Started the Delivery of {what} \"{}\": {agent} has its first step.", t.title))
}

/// The Loft issue of `d`'s spec (or standalone ticket): the one whose thread shows what the Lead did.
pub(crate) fn delivery_task(state: &AppState, d: &Delivery) -> Option<crate::db::Task> {
    if d.local {
        return state.db.get_task(&d.spec_id).ok().flatten();
    }
    state.db.task_of_issue(&d.repo, d.spec).ok().flatten()
}

/// Handle the Delivery tools. None when `name` isn't one of them.
pub async fn mcp_call(state: &AppState, me: &crate::db::Agent, name: &str, args: &Value) -> Option<Result<String, String>> {
    match name {
        "assign_ticket" => Some(assign(state, me, args).await),
        "submit_ticket" => Some(submit(state, me, args).await),
        "wait_ticket" => Some(wait(state, me, args).await),
        "review_ticket" => Some(review(state, me, args).await),
        "start_delivery" => Some(start_by_lead(state, me, args, Utc::now()).await),
        "resume_delivery" => Some(resume_by_lead(state, me, args, Utc::now()).await),
        _ => None,
    }
}

/// What a Delivery tool's `number` names: a GitHub issue number, given as an integer or as a string of
/// digits (`"310"`, `"#310"`), or the Loft issue id of a ticket in a plan kept in Loft.
#[derive(Debug, PartialEq)]
enum TicketNumber {
    GitHub(i64),
    Loft(String),
}

/// None when `number` is missing, empty or not a positive issue number.
fn number_of(number: &Value) -> Option<TicketNumber> {
    if let Some(n) = number.as_i64() {
        return (n > 0).then_some(TicketNumber::GitHub(n));
    }
    let s = number.as_str()?.trim();
    let digits = s.strip_prefix('#').map(str::trim);
    if digits.is_some() || s.bytes().all(|b| b.is_ascii_digit()) {
        return digits.unwrap_or(s).parse().ok().filter(|n| *n > 0).map(TicketNumber::GitHub);
    }
    Some(TicketNumber::Loft(s.to_string()))
}

/// The projects `me` works in, main first: where its Delivery tools look for a ticket, the same projects
/// `agents_with_role` wakes it for (#1073).
fn my_projects(me: &crate::db::Agent) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for p in std::iter::once(&me.project).chain(&me.projects).map(|p| p.trim()) {
        if !p.is_empty() && !out.iter().any(|o| o == p) {
            out.push(p.to_string());
        }
    }
    out
}

/// The GitHub repos of `me`'s projects, main first; none without a token.
async fn github_homes(state: &AppState, me: &crate::db::Agent) -> Vec<String> {
    if crate::github::token(state).is_none() {
        return vec![];
    }
    let mut out: Vec<String> = vec![];
    for p in my_projects(me) {
        if let Ok(slug) = crate::repos::github_repo(state, &p).await
            && !out.contains(&slug)
        {
            out.push(slug);
        }
    }
    out
}

/// What a Delivery tool's number names in one Delivery: the Delivery, the number, and whether it's the Delivery's
/// spec PR or spec (its final review) rather than one of its tickets.
type Named = (Delivery, i64, bool);

/// What `num` names in each of `repos`: at most one per repo, since a number names one thing there. A standalone
/// ticket's own number counts as its final in its final review and fixes, as its PR's does: the Dev and the Code
/// reviewer know it by that number.
fn named_in(state: &AppState, repos: &[String], num: &TicketNumber) -> Result<Vec<Named>, String> {
    let mut out = vec![];
    for repo in repos {
        let ds = state.db.deliveries(repo, false).map_err(|e| e.to_string())?;
        let fin = |d: &Delivery| match num {
            TicketNumber::GitHub(n) => {
                let n = *n;
                (d.pr == Some(n) || d.spec == n)
                    && (d.tickets.iter().all(|t| t.number != n) || d.pr == Some(n) || (d.standalone && ["final_review", "final_fixes"].contains(&d.step_state())))
            }
            TicketNumber::Loft(id) => d.spec_id == *id,
        };
        let ticket = |d: &Delivery| match num {
            TicketNumber::GitHub(n) => d.ticket(*n).map(|t| t.number),
            TicketNumber::Loft(id) => d.tickets.iter().find(|t| t.id == *id).map(|t| t.number),
        };
        if let Some(d) = ds.iter().find(|d| fin(d)) {
            out.push((d.clone(), if let TicketNumber::GitHub(n) = num { *n } else { d.spec }, true));
        } else if let Some((d, n)) = ds.iter().find_map(|d| ticket(d).map(|n| (d, n))) {
            out.push((d.clone(), n, false));
        }
    }
    Ok(out)
}

/// Whether ticket #n of `d` (or, `fin`, its final review) waits on a call now: an open ticket of a Delivery not
/// settled yet, or a final review or its fixes. A paused Delivery takes no call, so pausing one is how the user
/// picks the other of the same number (#1095).
fn waiting(d: &Delivery, n: i64, fin: bool) -> bool {
    if d.state == "paused" {
        return false;
    }
    if fin {
        return ["final_review", "final_fixes"].contains(&d.step_state());
    }
    !["ready", "settled", "merged"].contains(&d.step_state()) && d.ticket(n).is_some_and(|t| t.state != "closed")
}

/// Whether `me` is on ticket #n of `d`: its builder or one of its recorded reviewers, or a teammate of the role that
/// can take over a review whose recorded reviewer left (as `review_ticket` lets it, #1095). On a final (`fin`): one
/// of the project's Code reviewers in the final review, or the Dev in its fixes.
fn is_on(state: &AppState, d: &Delivery, n: i64, fin: bool, me: &crate::db::Agent) -> bool {
    match (fin, d.step_state()) {
        (true, "final_review") => agents_in_role(state, d, "code_reviewer").iter().any(|a| a.id == me.id),
        (true, "final_fixes") => d.dev == me.id,
        (true, _) => false,
        (false, _) => d.ticket(n).is_some_and(|t| {
            let takes_over = || {
                let team = agents_in_role(state, d, &me.role);
                t.state == "review"
                    && t.verdicts.get(&me.role).is_some_and(|v| v == "pending")
                    && team.iter().any(|a| a.id == me.id)
                    && !t.reviewers.get(&me.role).is_some_and(|r| team.iter().any(|a| &a.id == r))
            };
            builder_id(d, t) == me.id || t.reviewers.values().any(|r| *r == me.id) || takes_over()
        }),
    }
}

/// Of what a number names in `me`'s projects, the one to use: of the ones waiting on a call (else of all), the only
/// one, else the only one `me` is on. Err names them when that doesn't settle it, or says they're all paused.
fn one_of(state: &AppState, found: Vec<Named>, me: &crate::db::Agent, name: &str) -> Result<Option<Named>, String> {
    let live: Vec<&Named> = found.iter().filter(|(d, n, fin)| waiting(d, *n, *fin)).collect();
    let pool = if live.is_empty() { found.iter().collect() } else { live };
    if pool.len() < 2 {
        return Ok(pool.first().map(|x| (*x).clone()));
    }
    // All paused: say so, not "pick one" (#1095).
    if pool.iter().all(|(d, _, _)| d.state == "paused") {
        refuse_paused(&pool[0].0)?;
    }
    let mine: Vec<&&Named> = pool.iter().filter(|(d, n, fin)| is_on(state, d, *n, *fin, me)).collect();
    if let [one] = mine[..] {
        return Ok(Some((*one).clone()));
    }
    let all = pool
        .iter()
        .map(|(d, n, fin)| format!("{} of {} in project {}", if *fin { "the final review".to_string() } else { format!("ticket #{n}") }, subject(d), d.project.trim()))
        .collect::<Vec<_>>()
        .join(", and ");
    Err(format!("{name} names more than one Delivery in your projects: {all}. Loft can't tell which one you mean, so nothing was done: tell the user, who must pick one."))
}

/// The repos a Delivery tool looks in for `num`, `me`'s projects' with its main project first (their GitHub repos
/// for a GitHub issue number), then those of the Deliveries of `me`'s team ([`on_team`]) in projects it doesn't
/// have (its group delivers them, and a Dev of the group builds their tickets), and what `num` names there, chosen
/// by [`one_of`].
async fn named(state: &AppState, me: &crate::db::Agent, num: &TicketNumber, name: &str) -> Result<(Vec<String>, Option<Named>), String> {
    let local = matches!(num, TicketNumber::Loft(_));
    let mut repos = if local { my_projects(me).iter().map(|p| local_repo(p)).collect() } else { github_homes(state, me).await };
    if local || crate::github::token(state).is_some() {
        let agents = state.db.list_agents().map_err(|e| e.to_string())?;
        for d in state.db.all_deliveries().map_err(|e| e.to_string())? {
            if d.local == local && !d.project.trim().is_empty() && !repos.contains(&d.repo) && in_team(&agents, &d, me) {
                repos.push(d.repo);
            }
        }
    }
    let found = named_in(state, &repos, num)?;
    Ok((repos, one_of(state, found, me, name)?))
}

fn name_of(num: &TicketNumber) -> String {
    match num {
        TicketNumber::GitHub(n) => format!("#{n}"),
        TicketNumber::Loft(id) => format!("Loft issue {id}"),
    }
}

/// The repo, number and Delivery of the ticket a Delivery tool names, with the repo's publish lock held. Looked
/// up in every project `me` works in.
async fn ticket_of(state: &AppState, me: &crate::db::Agent, args: &Value, tool: &str) -> Result<(String, i64, Delivery, tokio::sync::OwnedMutexGuard<()>), String> {
    let num = number_of(&args["number"]).ok_or("number is required: the ticket's GitHub issue number (85), or a Loft issue id in a plan kept in Loft")?;
    let (repos, hit) = named(state, me, &num, &name_of(&num)).await?;
    // A standalone ticket in its final review is still its own ticket.
    let Some((d, n, _)) = hit.filter(|(d, _, fin)| !fin || d.standalone) else {
        let now = repos.iter().map(|r| in_progress(state, r)).collect::<Vec<_>>().join(" ");
        return Err(match &num {
            // A plan kept in Loft names its tickets by their Loft issue ids.
            TicketNumber::Loft(id) => format!("Loft issue {id} isn't a ticket of a Delivery in project {} (read as a Loft issue id: a GitHub issue number is only digits): only tickets started with Start delivery go through {tool}. {now}", my_projects(me).join(", ")),
            TicketNumber::GitHub(_) if repos.is_empty() => {
                let why = crate::planning::github_home(state, me).await.err().unwrap_or_else(|| "none of your projects is on GitHub".into());
                format!("{tool} works on tickets on GitHub, and {why}.")
            }
            TicketNumber::GitHub(n) => format!("#{n} on {} isn't a ticket of a Delivery (read as a GitHub issue number): only tickets started with Start delivery go through {tool}. {now}", repos.join(" or ")),
        });
    };
    let held = state.publish_locks.of(&d.repo).lock_owned().await;
    // Read again with the lock held.
    let d = state.db.get_delivery(&d.repo, d.spec).map_err(|e| e.to_string())?.filter(|d| d.ticket(n).is_some()).ok_or("The Delivery changed meanwhile: call again.")?;
    Ok((d.repo.clone(), n, d, held))
}

/// A paused Delivery takes no call: the user paused it, so it moves on, and wakes anyone, only once they
/// resume it. Resume then reads what was done meanwhile (commits on the branch) and wakes who it waits on.
fn refuse_paused(d: &Delivery) -> Result<(), String> {
    if d.state != "paused" {
        return Ok(());
    }
    Err(format!("The Delivery of {} is paused: the user paused it, so Loft took nothing in. Stop here: when they resume it, Loft wakes the agent its step waits on with what's already done.", subject(d)))
}

/// The PR Loft tracks for the Delivery, if it has one on GitHub.
fn tracked_pr(state: &AppState, d: &Delivery) -> Option<crate::db::PullRequest> {
    let n = d.pr.filter(|_| !d.local)?;
    state.db.pull_request_by_number(&d.repo, n).ok()?
}

/// The branch the Delivery's PR merges into, once Loft has read it.
pub(crate) fn pr_base(state: &AppState, d: &Delivery) -> Option<String> {
    tracked_pr(state, d).map(|p| p.base_ref).filter(|b| !b.is_empty())
}

/// Refuses a submission whose branch is behind the base of its PR, by GitHub's compare (Loft runs no git in
/// agents' clones), and keeps the count on the PR for its card and the Delivery's. When Loft can't tell (no
/// PR, or GitHub didn't answer) it lets the submission through.
async fn refuse_behind(state: &AppState, d: &Delivery) -> Result<(), String> {
    let Some(mut pr) = tracked_pr(state, d).filter(|p| !p.base_ref.is_empty() && !d.branch.is_empty()) else { return Ok(()) };
    let v = match crate::github::get(state, &format!("/repos/{}/compare/{}...{}", d.repo, pr.base_ref, d.branch)).await {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("delivery {}#{}: couldn't compare `{}` with `{}`: {e}", d.repo, d.spec, d.branch, pr.base_ref);
            return Ok(());
        }
    };
    let behind = v["behind_by"].as_i64().unwrap_or(0);
    if behind != pr.behind_by {
        pr.behind_by = behind;
        if state.db.save_pull_request(&pr).is_ok() {
            crate::prs::emit(state, &pr);
            changed(state, d);
        }
    }
    if behind == 0 {
        return Ok(());
    }
    let base = &pr.base_ref;
    Err(format!(
        "`{}` is {behind} commit{} behind origin/{base}, so Loft took nothing in: `git fetch origin`, `git merge origin/{base}` into it (merge, not rebase), resolve any conflicts, re-run the tests, push, then submit again.",
        d.branch,
        if behind == 1 { "" } else { "s" },
    ))
}

/// Refuses a submission whose last commit isn't on the branch on GitHub (never pushed, rebased away, or
/// mistyped): Loft would wait for its CI forever. When Loft can't tell (GitHub didn't answer) it lets it through.
async fn refuse_unpushed(state: &AppState, d: &Delivery, commits: &[String]) -> Result<(), String> {
    let Some(last) = commits.last().filter(|_| !d.local && !d.branch.is_empty()) else { return Ok(()) };
    let on = match branch_head(state, d).await {
        Ok(head) => includes(state, &d.repo, &head, last).await.map_err(|e| e.to_string()),
        Err(e) => Err(e),
    };
    match on {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!(
            "`{}` isn't on the {} `{}` on GitHub, so Loft took nothing in: push it (`git push origin {2}`), check the commits are the ones GitHub has, then submit again.",
            short(last),
            branch_name(d),
            d.branch,
        )),
        Err(e) => {
            tracing::warn!("delivery {}#{}: couldn't check `{}` is on `{}`: {e}", d.repo, d.spec, short(last), d.branch);
            Ok(())
        }
    }
}

/// The newest commit of `d`'s branch on GitHub.
async fn branch_head(state: &AppState, d: &Delivery) -> Result<String, String> {
    let head = crate::github::get(state, &format!("/repos/{}/git/ref/heads/{}", d.repo, d.branch)).await.map_err(|e| e.to_string())?;
    head["object"]["sha"].as_str().map(String::from).ok_or_else(|| format!("GitHub gave the branch `{}` no commit", d.branch))
}

/// The tickets being built or in review on `slug`, for a refusal.
fn in_progress(state: &AppState, slug: &str) -> String {
    let ds = state.db.deliveries(slug, true).unwrap_or_default();
    let names: Vec<String> = ds.iter().flat_map(|d| d.tickets.iter().filter(|t| ["started", "review"].contains(&t.state.as_str())).map(move |t| tag(d, t))).collect();
    if names.is_empty() { "No ticket is being built there now.".into() } else { format!("Being built there now: {}.", names.join(", ")) }
}

/// `submit_ticket`: the Dev hands in its commits, and Loft wakes the team's reviewers (or closes the ticket
/// when the team has none).
async fn submit(state: &AppState, me: &crate::db::Agent, args: &Value) -> Result<String, String> {
    let commits = crate::planning::commits_in(args)?;
    if let Some(out) = final_submit(state, me, args, &commits).await {
        return out;
    }
    let (slug, n, d, _held) = ticket_of(state, me, args, "submit_ticket").await?;
    refuse_paused(&d)?;
    let t = d.ticket(n).expect("of_ticket found it");
    let name = tag(&d, t);
    if t.state != "started" {
        let why = match t.state.as_str() {
            "review" => "it's already submitted and waiting for its reviewers".into(),
            "changes" => "it has changes waiting, and Loft sends them to you once you submit the ticket you're building".into(),
            "closed" | "closing" if d.step_state() == "final_fixes" => format!("it has passed review already, and it's in the final review: submit the fixes with {}", final_number(&d)),
            "closed" | "closing" => "it has passed review already".into(),
            "needs_human" => "it's waiting for the user after too many changes rounds".into(),
            _ => "it isn't the ticket being built".into(),
        };
        return Err(format!("{name} can't be submitted: {why}."));
    }
    if builder_id(&d, t) != me.id {
        let who = state.db.get_agent(builder_id(&d, t)).ok().flatten().map_or("another agent".to_string(), |a| a.name);
        return Err(format!("{name} is with {who}: only the agent building it submits it."));
    }
    refuse_behind(state, &d).await?;
    refuse_unpushed(state, &d, &commits).await?;
    // The LoftFlow's first check step that applies to it reviews it first; each next one once that one passed.
    let steps = check_steps(state, &d, t);
    let reviewers = steps.first().cloned().unwrap_or_default();
    // A plan kept in Loft has no GitHub CI to follow, and with the CI mode `at the end` it's followed once the PR is ready.
    let ci = ci_per_ticket(state, &d);
    let d = unstalled(state, d, n);
    let d = update(state, &slug, d.spec, |d| {
        if let Some(t) = d.ticket_mut(n) {
            t.state = "review".into();
            (t.wait_for, t.wait_reason) = (String::new(), String::new());
            t.commits = commits.clone();
            // A resumed ticket starts its rounds over but keeps its log: a fix answers any changes asked before.
            let fixes = t.log.iter().any(|e| e.what == "changes");
            t.logged("dev", if fixes { "fixed" } else { "built" }, "");
            t.verdicts = reviewers.iter().map(|(r, _)| (r.to_string(), "pending".to_string())).collect();
            t.step = 0;
            t.checks = steps.iter().map(|s| s.iter().map(|(r, _)| r.clone()).collect()).collect();
            t.reviewers.extend(reviewers.iter().map(|(r, a)| (r.clone(), a.id.clone())));
            if ci {
                t.verdicts.insert("ci".into(), "pending".into());
            }
            t.submitted_at = crate::db::now();
            // New commits: whether a CI runs on them is for their own CI to say.
            t.no_ci.clear();
            // With no reviewer to wait for, only its CI is left from the submit on.
            t.ci_since = if ci && reviewers.is_empty() { t.submitted_at.clone() } else { String::new() };
        }
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    if reviewers.is_empty() && !ci {
        let closed = finish(state, &d, n).await?;
        let end = if d.local { "" } else { " (the CI mode is `at the end`: Loft checks the CI once the PR is ready)" };
        return Ok(format!("Submitted {name}. No reviewer reviews each ticket here, so it passed as submitted{end}.{closed}"));
    }
    // Free of #n: the Dev moves on while it's reviewed, in a run of its own.
    let mut next = advance(state, &slug, d.spec).await;
    if !next.is_empty() && state.db.get_delivery(&slug, d.spec).ok().flatten().is_some_and(|d| d.tickets.iter().any(|t| t.state == "started")) {
        next += " Loft wakes you with it once this run ends.";
    }
    if reviewers.is_empty() {
        let followed = follow_ci_or(state, &d, " Loft closes it when the CI is green, and wakes you if it fails.").await;
        return Ok(format!("Submitted {name}. No reviewer reviews each ticket here, so only its CI is waited for.{followed}{next}"));
    }
    let t = d.ticket(n).expect("just saved");
    for (role, a) in &reviewers {
        let step = Step::Review { ticket: n, role: role.to_string(), round: t.rounds };
        crate::agents::wake_on_ticket(state, &a.id, &ticket_key(&d, Some(n)), false, review_brief(state, &d, t, role).await, wake_for(&d, step));
    }
    let names = reviewer_names(&reviewers);
    let then: String = steps[1..].iter().map(|s| format!(" Then {} review it.", s.iter().map(|(r, _)| crate::planning::role_label(r)).collect::<Vec<_>>().join(" and "))).collect();
    let (and_ci, fails, green) = if ci { (", and Loft follows its CI", " or the CI fails", " and the CI is green") } else { ("", "", "") };
    Ok(format!("Submitted {name}: {names} are reviewing it{and_ci}.{then} Loft wakes you if they ask for changes{fails}, and closes it when they pass{green}.{next}"))
}

/// `Tester (QA) and Guard (Security)`.
fn reviewer_names(reviewers: &[(String, crate::db::Agent)]) -> String {
    reviewers.iter().map(|(r, a)| format!("{} ({})", a.name, crate::planning::role_label(r))).collect::<Vec<_>>().join(" and ")
}

/// Whether ticket `t` carries `label`: `ui` as [`is_ui`] reads it, any other on its Loft issue.
pub(crate) fn has_label(state: &AppState, d: &Delivery, t: &DeliveryTicket, label: &str) -> bool {
    if label.eq_ignore_ascii_case("ui") {
        return is_ui(state, d, t);
    }
    loft_issue(state, d, Some(t)).is_some_and(|x| x.labels.iter().any(|l| l.eq_ignore_ascii_case(label)))
}

/// The project's LoftFlow check steps that apply to ticket `t`, in order, each with its roles that do: a role
/// with a label only when the ticket carries it, and only when the team has an agent in it. A step left with no
/// role is skipped.
fn check_steps(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> Vec<Vec<(String, crate::db::Agent)>> {
    crate::loftflow::checks(state, &d.project)
        .into_iter()
        .map(|roles| {
            roles
                .into_iter()
                .filter(|r| r.label.as_deref().is_none_or(|l| has_label(state, d, t, l)))
                .filter_map(|r| reviewer(state, d, t, &r.role).map(|a| (r.role, a)))
                .collect::<Vec<_>>()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

/// How a waiting ticket says what it waits on, mid-sentence: `waiting on octo/api#12: needs its field.` with
/// an agent by its name.
fn waiting_text(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> String {
    let on = if t.wait_for.contains('#') {
        t.wait_for.strip_prefix(&format!("{}#", d.repo)).map_or_else(|| t.wait_for.clone(), |n| format!("#{n}"))
    } else {
        state.db.get_agent(&t.wait_for).ok().flatten().map_or_else(|| t.wait_for.clone(), |a| a.name)
    };
    let reason = t.wait_reason.trim_end_matches('.');
    let stop = if reason.ends_with(['?', '!']) { "" } else { "." };
    format!("waiting on {on}: {reason}{stop}")
}

/// The longest reason `wait_ticket` takes: it's shown on the Delivery's state line.
const MAX_WAIT_REASON: usize = 300;

/// Whether `repo` is a plain `owner/name`: letters, digits, `_`, `.` and `-`, neither part `.` or `..`. It goes
/// into a GitHub API path.
pub(crate) fn plain_repo(repo: &str) -> bool {
    let part = |p: &str| !p.is_empty() && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    repo.split_once('/').is_some_and(|(o, n)| part(o) && part(n))
}

/// `wait_ticket`: the Dev reports the ticket it's building as waiting on an issue or an agent. Its run can end
/// without stalling the Delivery, and the Dev is free for another ticket meanwhile. An issue is read first
/// (without the lock): one that's missing, unreadable or already closed is refused.
async fn wait(state: &AppState, me: &crate::db::Agent, args: &Value) -> Result<String, String> {
    let reason = args["reason"].as_str().map(|r| r.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|r| !r.is_empty()).ok_or("reason is required: what the ticket needs from what it waits on, in one sentence")?;
    if reason.chars().count() > MAX_WAIT_REASON {
        return Err(format!("reason is too long: say it in one sentence, at most {MAX_WAIT_REASON} characters."));
    }
    let on = args["on"].as_str().map(str::trim).filter(|o| !o.is_empty()).ok_or("on is required: the issue it waits on (owner/repo#N, #N or its link) or the agent's name")?;
    // First pass under the lock: the ticket, and what `on` names.
    let (issue, slug) = {
        let (slug, n, d, _held) = ticket_of(state, me, args, "wait_ticket").await?;
        waitable(state, me, &d, n)?;
        let issue = crate::agents::message_ticket_key(on, (!d.local).then_some(d.repo.as_str())).ok().flatten().filter(|k| k.contains('#') && !k.starts_with('#'));
        if let Some(k) = &issue {
            let repo = k.rsplit_once('#').map_or("", |(r, _)| r);
            if !plain_repo(repo) {
                return Err(format!("`{on}` isn't an issue Loft can read: name it as owner/repo#N, #N or its link."));
            }
            if k.eq_ignore_ascii_case(&ticket_key(&d, Some(n))) {
                return Err(format!("{} can't wait on itself.", tag(&d, d.ticket(n).expect("of_ticket found it"))));
            }
        }
        (issue, slug)
    };
    if let Some(k) = &issue {
        let (repo, num) = k.rsplit_once('#').expect("checked above");
        match crate::github::get(state, &format!("/repos/{repo}/issues/{num}")).await {
            Ok(v) if v["state"] == "closed" => return Err(format!("{k} is already closed: carry on with the ticket.")),
            Ok(_) => {}
            Err(e) => return Err(format!("Loft can't read {k} ({e}), so it couldn't tell when it closes: check the issue, or wait on an agent instead.")),
        }
    }
    let (_, n, d, _held) = ticket_of(state, me, args, "wait_ticket").await?;
    waitable(state, me, &d, n)?;
    let name = tag(&d, d.ticket(n).expect("of_ticket found it"));
    let (wait_for, shown, when) = match issue {
        Some(k) => (k.clone(), k.clone(), format!("{k} closes")),
        None => {
            let mut all = state.db.list_agents().map_err(|e| e.to_string())?;
            // Like message_agent: the caller's own team first.
            all.sort_by_key(|a| a.team() != me.team());
            let a = all.iter().find(|a| a.id == on).or_else(|| all.iter().find(|a| a.name.eq_ignore_ascii_case(on))).ok_or_else(|| format!("`{on}` is neither an issue (owner/repo#N, #N or its link) nor an agent's name."))?;
            if a.id == me.id {
                return Err(format!("{name} can't wait on you: name the issue or the other agent it waits on."));
            }
            (a.id.clone(), a.name.clone(), format!("{} messages you", a.name))
        }
    };
    let d = unstalled(state, d, n);
    update(state, &slug, d.spec, |d| {
        if let Some(t) = d.ticket_mut(n) {
            (t.wait_for, t.wait_reason) = (wait_for.clone(), reason.clone());
        }
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    let next = advance(state, &slug, d.spec).await;
    Ok(format!("{name} is waiting on {shown}: the Delivery shows it as waiting, not stalled. End your run now: Loft wakes you on {name} when {when}.{next}"))
}

/// Refuses `wait_ticket` on ticket #n unless `me` is building it in a Delivery that isn't paused.
fn waitable(state: &AppState, me: &crate::db::Agent, d: &Delivery, n: i64) -> Result<(), String> {
    refuse_paused(d)?;
    let t = d.ticket(n).ok_or("The ticket left the Delivery record.")?;
    let name = tag(d, t);
    if t.state != "started" {
        return Err(format!("{name} can't wait: only a ticket being built can, and it's {}.", t.state));
    }
    if builder_id(d, t) != me.id {
        let who = state.db.get_agent(builder_id(d, t)).ok().flatten().map_or("another agent".to_string(), |a| a.name);
        return Err(format!("{name} is with {who}: only the agent building it reports it waiting."));
    }
    Ok(())
}

/// Clears the wait of ticket #n. The Delivery as saved, while the ticket still waited on `on`; None otherwise
/// (another call got there first, or the save failed). The caller holds the repo's publish lock.
fn clear_wait(state: &AppState, d: &Delivery, n: i64, on: &str) -> Option<Delivery> {
    let mut cleared = false;
    let d = update(state, &d.repo, d.spec, |d| {
        if let Some(t) = d.ticket_mut(n).filter(|t| t.state == "started" && t.wait_for == on) {
            (t.wait_for, t.wait_reason, cleared) = (String::new(), String::new(), true);
        }
    })?;
    cleared.then_some(d)
}

/// Wakes the Dev of ticket #n, whose wait ended because `what` happened (its issue closed, or its agent wrote).
fn wake_after_wait(state: &AppState, d: &Delivery, n: i64, what: &str) {
    let Some(t) = d.ticket(n) else { return };
    tracing::info!("delivery {}#{}: {} no longer waits: {what}", d.repo, d.spec, tag(d, t));
    let prompt = format!(
        "[Loft Delivery: {about}] This is not a message from the user. {what}, so ticket {ticket} no longer waits: carry on building it on the {branch} `{b}`. When it's done, call `mcp__loft__submit_ticket` with {arg} and all the ticket's commit SHAs, oldest first; if it has to wait again, call `mcp__loft__wait_ticket`.",
        about = subject(d),
        ticket = ticket_ref(d, t),
        branch = branch_name(d),
        b = d.branch,
        arg = ticket_arg(d, t),
    );
    let step = Step::Build { ticket: n, round: t.rounds };
    crate::agents::wake_on_ticket(state, builder_id(d, t), &ticket_key(d, Some(n)), true, prompt, wake_for(d, step));
}

/// What a tick finds a waiting ticket's wait on: closed (or answered), gone, or still open.
enum WaitNow {
    Ended(String),
    Gone(String),
    Open,
}

/// One tick, for each ticket of a running Delivery that waits: its issue closed wakes its Dev; an issue that's
/// gone (deleted, or no longer readable) or an agent that was deleted stalls the Delivery, so the user sees it.
/// GitHub is read before the lock is taken.
async fn wake_closed_waits(state: &AppState) {
    for d in state.db.deliveries_in_state("running").unwrap_or_default() {
        let waits: Vec<(i64, String)> = d.tickets.iter().filter(|t| t.state == "started" && !t.wait_for.is_empty()).map(|t| (t.number, t.wait_for.clone())).collect();
        let mut found = vec![];
        for (n, on) in waits {
            let now = match on.rsplit_once('#') {
                Some((repo, num)) => match crate::github::get(state, &format!("/repos/{repo}/issues/{num}")).await {
                    Ok(v) if v["state"] == "closed" => WaitNow::Ended(format!("{on} closed")),
                    Ok(_) => WaitNow::Open,
                    Err(e) if crate::github::is_gone(&e) => WaitNow::Gone(format!("{on} is gone or Loft can no longer read it")),
                    Err(e) => {
                        tracing::warn!("delivery {}#{}: couldn't read {on}: {e}", d.repo, d.spec);
                        WaitNow::Open
                    }
                },
                None if state.db.get_agent(&on).ok().flatten().is_none() => WaitNow::Gone("the agent it waited on was deleted".into()),
                None => WaitNow::Open,
            };
            found.push((n, on, now));
        }
        if found.iter().all(|(_, _, now)| matches!(now, WaitNow::Open)) {
            continue;
        }
        let _held = state.publish_locks.of(&d.repo).lock_owned().await;
        for (n, on, now) in found {
            let Some(d) = state.db.get_delivery(&d.repo, d.spec).ok().flatten() else { break };
            match now {
                WaitNow::Open => {}
                WaitNow::Ended(what) => {
                    if let Some(d) = clear_wait(state, &d, n, &on) {
                        wake_after_wait(state, &d, n, &what);
                    }
                }
                WaitNow::Gone(why) => {
                    if let Some(d) = clear_wait(state, &d, n, &on) {
                        tracing::info!("delivery {}#{}: #{n} stalls: {why}", d.repo, d.spec);
                        let dev = d.ticket(n).map(|t| builder_id(&d, t).to_string());
                        stall(state, &d, "wait_gone", vec![n], dev.as_deref(), None);
                    }
                }
            }
        }
    }
}

/// Whether a message's ticket `k` names ticket `t`: by its key (`owner/repo#N`), or in a plan kept in Loft by
/// its Loft issue id, whichever form the sender used.
fn names_ticket(d: &Delivery, t: &DeliveryTicket, k: &str) -> bool {
    k.eq_ignore_ascii_case(&ticket_key(d, Some(t.number))) || (!t.id.is_empty() && k.eq_ignore_ascii_case(&t.id))
}

/// Agent `from` messages `to`, about `ticket` if it names one: each ticket `to` builds that waits on `from`
/// (only that ticket, when the message names one) stops waiting, and `to` is woken on it. The message goes as
/// an FYI, read at the start of that wake, so it isn't a second run. The tickets woken, as `#7`; empty when
/// none waited on `from`, and then nothing is delivered.
pub async fn agent_wrote(state: &AppState, from: &crate::db::Agent, to: &crate::db::Agent, text: &str, ticket: Option<&str>) -> Vec<String> {
    let waits = |d: &Delivery, t: &DeliveryTicket| {
        t.state == "started" && t.wait_for == from.id && builder_id(d, t) == to.id && ticket.is_none_or(|k| names_ticket(d, t, k))
    };
    let mut woken = vec![];
    for d in state.db.deliveries_in_state("running").unwrap_or_default() {
        if !d.tickets.iter().any(|t| waits(&d, t)) {
            continue;
        }
        let _held = state.publish_locks.of(&d.repo).lock_owned().await;
        let Some(d) = state.db.get_delivery(&d.repo, d.spec).ok().flatten() else { continue };
        for n in d.tickets.iter().filter(|t| waits(&d, t)).map(|t| t.number).collect::<Vec<_>>() {
            let Some(d) = clear_wait(state, &d, n, &from.id) else { continue };
            // Before the wake, so the run it starts reads the message first.
            if woken.is_empty() {
                crate::agents::fyi_from_agent(state, from, to, text);
            }
            wake_after_wait(state, &d, n, &format!("{} messaged you (its message is above)", from.name));
            woken.push(d.ticket(n).map_or_else(|| format!("#{n}"), |t| tag(&d, t)));
        }
    }
    woken
}

/// Changes rounds after which a ticket (or the final review) waits for the user instead of going back to the Dev:
/// the project's, read anew at each round so a change counts from the next one.
fn max_rounds(state: &AppState, d: &Delivery) -> u32 {
    crate::project_settings::max_rounds(state, &d.project)
}

/// `review_ticket`: a reviewer's verdict, posted on the spec PR. Changes go back to the Dev (or, on the
/// project's last round, to the user); the last pass closes the ticket.
async fn review(state: &AppState, me: &crate::db::Agent, args: &Value) -> Result<String, String> {
    let verdict = args["verdict"].as_str().filter(|v| ["pass", "changes"].contains(v)).ok_or("verdict must be \"pass\" or \"changes\"")?;
    let notes = args["notes"].as_str().map(str::trim).unwrap_or("");
    if verdict == "changes" && notes.is_empty() {
        return Err("notes are required with changes: say what's wrong and how to see it, for the Dev.".into());
    }
    if args["tech_debt"].as_array().is_some_and(|a| !a.is_empty()) {
        return Err("tech_debt is gone: put every finding in `notes`, each with its file, line and fix, with verdict \"changes\". The Dev fixes them on the same PR.".into());
    }
    // The Code reviewer's verdict is on the whole spec PR, unless it names a ticket: then the project has it review
    // each ticket too.
    if me.role == "code_reviewer" && final_of(state, me, args).await.map_or(true, |(_, _, d, _)| d.is_some()) {
        return final_review(state, me, args, verdict, notes).await;
    }
    let (slug, n, d, _held) = ticket_of(state, me, args, "review_ticket").await?;
    refuse_paused(&d)?;
    refuse_outsider(state, &d, me)?;
    let role = me.role.as_str();
    let t = d.ticket(n).expect("of_ticket found it").clone();
    let name = tag(&d, &t);
    if role == "code_reviewer" && ["closed", "closing"].contains(&t.state.as_str()) && d.step_state() == "final_review" {
        return Err(format!("{name} can't be reviewed: it has passed review already, and it's in the final review: review the whole {} with {}.", if d.local { branch_name(&d) } else { pr_name(&d) }, final_number(&d)));
    }
    if role == "code_reviewer" && !t.verdicts.contains_key(role) {
        return Err(format!("{name} isn't waiting for your review: the Code reviewer reviews the whole spec PR once every ticket is closed, and each ticket only when the project's Project settings have it."));
    }
    if t.state != "review" {
        return Err(format!("{name} isn't waiting for a review: nothing was posted."));
    }
    match t.verdicts.get(role).map(String::as_str) {
        Some("pending") => {}
        Some(_) => return Err(format!("You already passed {name} in this round: nothing was posted.")),
        None => return Err(format!("{name} isn't waiting for a {} review: only the project's ticket reviewers review tickets.", crate::planning::role_label(role))),
    }
    // The review stays with the agent it was sent to while it's still of the role on the team; once it's gone, any
    // other agent of the role on the Delivery's project may give the verdict, and the ticket's later rounds go to
    // that one. The Delivery was found by the caller's GitHub repo, which another project folder can share.
    let team = agents_in_role(state, &d, role);
    if let Some(who) = t.reviewers.get(role).filter(|id| **id != me.id).and_then(|id| team.iter().find(|a| &a.id == id)) {
        return Err(format!("{name}'s {} review is with {}: only the agent it was sent to reviews it. Nothing was posted.", crate::planning::role_label(role), who.name));
    }
    if !team.iter().any(|a| a.id == me.id) {
        return Err(format!("{name} is reviewed by the {} agents of the project {}, and you aren't one: nothing was posted.", crate::planning::role_label(role), d.project.trim()));
    }
    // A run woken for an earlier round reviewed that round's commits: a red CI or another reviewer may have
    // sent the ticket back since, and its verdict isn't on the fixes. A run with no Delivery wake (a user's
    // nudge) may still give one.
    let rounds: Vec<u32> = {
        let rt = state.rt.lock().unwrap();
        rt.delivery_running.get(&me.id).into_iter().flatten().filter_map(|w| match &w.step {
            Step::Review { ticket, role: r, round } if w.repo == d.repo && w.spec == d.spec && *ticket == n && r == role => Some(*round),
            _ => None,
        }).collect()
    };
    if let Some(&old) = rounds.iter().max().filter(|_| !rounds.contains(&t.rounds)) {
        let commits = t.commits.iter().map(|c| format!("`{}`", short(c))).collect::<Vec<_>>().join(", ");
        return Err(format!(
            "That verdict is on round {old}'s commits of {name}, but it was sent back and resubmitted since (now {commits}): nothing was posted. Loft wakes you for round {}'s.",
            t.rounds
        ));
    }
    if t.reviewers.get(role) != Some(&me.id) {
        // A teammate of a reviewer that left takes the review over, with its later rounds.
        let record = |d: &mut Delivery| {
            if let Some(t) = d.ticket_mut(n) {
                t.reviewers.insert(role.into(), me.id.clone());
            }
        };
        update(state, &slug, d.spec, record).ok_or("The Delivery record couldn't be saved.")?;
    }
    let label = crate::planning::role_label(role);
    let sha = t.commits.last().map(|c| short(c).to_string()).unwrap_or_default();
    let (head, label_tag) = match (verdict, role) {
        ("pass", "qa") => (format!("**{label}** ({}) passed ticket {name} at `{sha}`.", me.name), "qa-passed"),
        ("pass", "code_reviewer") => (format!("**{label}** ({}) passed ticket {name} at `{sha}`.", me.name), "code-review:passed"),
        ("pass", "designer") => (format!("**{label}** ({}) passed ticket {name} at `{sha}`.", me.name), "design:passed"),
        ("pass", _) => (format!("**{label}** ({}) passed ticket {name} at `{sha}`.", me.name), "security:passed"),
        _ => (format!("**{label}** ({}) asks for changes on ticket {name} at `{sha}`.", me.name), "changes-requested"),
    };
    let body = if notes.is_empty() { head } else { format!("{head}\n\n{notes}") };
    let (on, labelled) = if d.local {
        // A plan kept in Loft: the verdict is a note on the ticket's Loft issue.
        note(state, &t.id, &me.id, &body);
        ("its Loft issue".to_string(), String::new())
    } else {
        let on = d.pr.unwrap_or(n);
        crate::github::request(state, reqwest::Method::POST, &format!("/repos/{slug}/issues/{on}/comments"), Some(json!({ "body": body })))
            .await
            .map_err(|e| format!("Couldn't post the verdict on #{on}: {e}. Call review_ticket again."))?;
        let labelled = label_issue(state, &slug, on, label_tag).await.err().map(|e| format!(" The comment is posted, but {e}.")).unwrap_or_default();
        (format!("#{on}"), labelled)
    };

    if verdict == "pass" {
        // The step's last pass hands the ticket to the next check step fixed at its submit; a role whose agent
        // left the team since is skipped, and so is a step left with none.
        let next = t.checks.iter().enumerate().skip(t.step + 1).find_map(|(i, roles)| {
            let s: Vec<(String, crate::db::Agent)> = roles.iter().filter_map(|r| reviewer(state, &d, &t, r).map(|a| (r.clone(), a))).collect();
            (!s.is_empty()).then_some((i, s))
        });
        let mut stepped = false;
        let d = update(state, &slug, d.spec, |d| {
            if let Some(t) = d.ticket_mut(n) {
                t.verdicts.insert(role.into(), "pass".into());
                t.logged(role, "pass", "");
                if let Some((i, next)) = next.as_ref().filter(|_| t.verdicts.iter().all(|(r, v)| r == "ci" || v == "pass")) {
                    t.step = *i;
                    t.verdicts.extend(next.iter().map(|(r, _)| (r.clone(), "pending".to_string())));
                    t.reviewers.extend(next.iter().map(|(r, a)| (r.clone(), a.id.clone())));
                    stepped = true;
                }
                if waiting_for_ci(t) {
                    t.ci_since = crate::db::now();
                }
            }
        })
        .ok_or("The Delivery record couldn't be saved.")?;
        if let Some((_, next)) = next.filter(|_| stepped) {
            // This step is done, so a stalled Delivery carries on with the next.
            let d = unstalled(state, d, n);
            let t = d.ticket(n).expect("just saved");
            for (r, a) in &next {
                let step = Step::Review { ticket: n, role: r.clone(), round: t.rounds };
                crate::agents::wake_on_ticket(state, &a.id, &ticket_key(&d, Some(n)), false, review_brief(state, &d, t, r).await, wake_for(&d, step));
            }
            return Ok(format!("Posted your pass on {on}.{labelled} Next on {name}: {} reviewing it.", reviewer_names(&next)));
        }
        let t = d.ticket(n).expect("just saved");
        if t.verdicts.iter().any(|(r, v)| r != "ci" && v != "pass") {
            // A stalled Delivery stays stalled: the verdict it waits on may be the other reviewer's.
            return Ok(format!("Posted your pass on {on}.{labelled} {name} waits for its other reviewers."));
        }
        // The last reviewer's verdict: the review step is done, so a stalled Delivery carries on.
        let d = unstalled(state, d, n);
        if d.ticket(n).is_some_and(|t| t.verdicts.get("ci").is_some_and(|v| v != "pass")) {
            // The CI may well be done by now, so it's read at once.
            let followed = follow_ci_or(state, &d, &format!(" {name} waits for its CI: Loft closes it when the CI is green.")).await;
            return Ok(format!("Posted your pass on {on}.{labelled}{followed}"));
        }
        let closed = finish(state, &d, n).await?;
        return Ok(format!("Posted your pass on {on}.{labelled}{closed}"));
    }

    // Changes end the review step for every reviewer: the ticket goes back to the Dev (or the user).
    let d = unstalled(state, d, n);
    let (rounds, limit) = (t.rounds + 1, max_rounds(state, &d));
    if rounds >= limit {
        let why = to_user(state, &d, &t, role, rounds, notes, notes).await?;
        return Ok(format!("Posted your changes on {on}.{labelled} That's round {rounds} of changes on {name}, so it waits for the user now{why}."));
    }
    let brief = changes_brief(state, &d, &t, rounds, &format!("{} ({label})", me.name), notes);
    let back = send_back(state, &d, n, (role, notes), rounds, notes, brief).await?;
    Ok(format!("Posted your changes on {on}.{labelled}{back}"))
}

/// The wake that sends ticket `t` back to the Dev for changes round `rounds`, asked for by `who` (a reviewer,
/// or the CI) with `notes`. It names the ticket and the commits it judged, so it stands on its own after a
/// cleared context.
fn changes_brief(state: &AppState, d: &Delivery, t: &DeliveryTicket, rounds: u32, who: &str, notes: &str) -> String {
    let limit = max_rounds(state, &d);
    let commits = t.commits.iter().map(|c| format!("`{}`", short(c))).collect::<Vec<_>>().join(", ");
    format!(
        "[Loft Delivery: {about}] This is not a message from the user. {who} asked for changes on ticket {ticket} (round {rounds} of {limit}), submitted as {commits}:\n\n{notes}\n\n\
         Fix it on the {bname} `{branch}` with new commits, each ending with `{refs}`. {push} Then call `mcp__loft__submit_ticket` again with {arg} and all the ticket's commits, oldest first.\n{own}",
        own = own_rules("build and check the work"),
        push = one_push(state, d, Some(t)),
        about = subject(d),
        bname = branch_name(d),
        ticket = if d.local { ticket_ref(d, t) } else { format!("#{} \"{}\"", t.number, t.title) },
        refs = refs(d, t),
        arg = ticket_arg(d, t),
        branch = d.branch,
    )
}

/// Labels `d`'s ticket #n `in-progress`: it's being built, so no other Loft's Start hands it out.
async fn label_in_progress(state: &AppState, d: &Delivery, n: i64) -> Result<(), String> {
    crate::github::request(state, reqwest::Method::POST, &format!("/repos/{}/issues/{n}/labels", d.repo), Some(json!({ "labels": ["in-progress"] })))
        .await
        .map(|_| ())
        .map_err(|e| format!("Couldn't label #{n} `in-progress`: {e}"))
}

/// Adds label `name` to issue or PR #n, creating it on the repo first if it's missing.
async fn label_issue(state: &AppState, slug: &str, n: i64, name: &str) -> Result<(), String> {
    let (color, about) = match name {
        "qa-passed" => ("0e8a16", "QA passed a ticket"),
        "security:passed" => ("1d76db", "Security passed a ticket"),
        "code-review:passed" => ("5319e7", "The Code reviewer passed a ticket"),
        "design:passed" => ("c5def5", "The Designer passed a UI ticket"),
        "changes-requested" => ("d93f0b", "A reviewer asked for changes"),
        _ => ("b60205", "Stuck: needs the user"),
    };
    crate::planning::ensure_label(state, slug, name, color, about).await?;
    crate::github::request(state, reqwest::Method::POST, &format!("/repos/{slug}/issues/{n}/labels"), Some(json!({ "labels": [name] })))
        .await
        .map(|_| ())
        .map_err(|e| format!("couldn't label #{n} `{name}`: {e}"))
}

/// After the last changes round on ticket `t` (or, with None, on the final Code Review): the ticket (or the
/// spec PR) gets `needs-human`, and the ticket's (or the spec's) Loft issue is blocked, which puts it in
/// Needs you and sends a push. Empty, or a note when GitHub refused the label.
async fn needs_human(state: &AppState, d: &Delivery, t: Option<&DeliveryTicket>, rounds: u32, notes: &str) -> String {
    let what = match t {
        Some(t) => tag(d, t),
        None => final_tag(d),
    };
    let blocked = |mut x: crate::db::Task| {
        x.error = format!("{rounds} rounds of changes on {what}: it needs you. Last notes: {}", notes.lines().next().unwrap_or(""));
        crate::tasks::set_status(state, &mut x, "blocked", "loft", None);
    };
    if d.local {
        let id = t.map_or(d.spec_id.as_str(), |t| t.id.as_str());
        if let Ok(Some(x)) = state.db.get_task(id) {
            blocked(x);
        }
        return String::new();
    }
    let (labelled, issue) = match t {
        Some(t) => (t.number, t.number),
        None => (d.pr.unwrap_or(d.spec), d.spec),
    };
    let labelled = label_issue(state, &d.repo, labelled, "needs-human").await.err().map(|e| format!(" (and {e})")).unwrap_or_default();
    let mut task = state.db.task_of_issue(&d.repo, issue).ok().flatten();
    if task.is_none() {
        // Not mirrored yet: bring it in now, so it reaches Needs you without waiting for the next poll.
        if let Ok(i) = crate::github::get(state, &format!("/repos/{}/issues/{issue}", d.repo)).await {
            task = crate::mirror::bring_in(state, d.project.trim(), &d.repo, &i).map(|(x, _)| x);
        }
    }
    if let Some(x) = task {
        blocked(x);
    }
    labelled
}

/// Every reviewer passed ticket #n: closes it on GitHub and starts the next one. A failed close is kept as
/// "closing" and retried on the mirror's next poll. The lines for the reply.
async fn finish(state: &AppState, d: &Delivery, n: i64) -> Result<String, String> {
    let t = d.ticket(n).ok_or("The ticket left the Delivery record.")?;
    if d.local {
        // A plan kept in Loft: its Loft issue is marked done, with the commits. A standalone ticket's is its
        // Delivery's own, done when Merge merges it.
        let by = state.db.get_agent(builder_id(d, t)).ok().flatten();
        if let Ok(Some(mut x)) = state.db.get_task(&t.id) {
            let shas = t.commits.iter().map(|c| format!("`{}`", short(c))).collect::<Vec<_>>().join(", ");
            let author = by.as_ref().map_or("loft", |a| a.id.as_str());
            let done = if d.standalone { "Passed its reviews" } else { "Done" };
            crate::tasks::log(state, &x, author, "comment", &format!("{done} in {shas}, on the {} `{}`.", branch_name(d), d.branch), json!({}));
            if !d.standalone {
                crate::tasks::set_status(state, &mut x, "done", author, Some("Closed by Loft: its reviewers passed it"));
            }
        }
        let d = update(state, &d.repo, d.spec, |d| {
            if let Some(t) = d.ticket_mut(n) {
                t.state = "closed".into();
            }
            if d.current == Some(n) {
                d.current = None;
            }
        })
        .ok_or("The Delivery record couldn't be saved.")?;
        sweep_ended(state, &d, n);
        let after = crate::planning::after_tickets(state, &d).await.unwrap_or_default().unwrap_or_default();
        if d.standalone {
            return Ok(format!("\n{} passed its reviews.{after}", tag(&d, t)));
        }
        let next = advance(state, &d.repo, d.spec).await;
        tell_closed(state, &d.repo, d.spec, n);
        return Ok(format!("\n{} is done.{after}{next}", tag(&d, t)));
    }
    if d.standalone {
        // Its PR closes it when it merges: Loft doesn't close it now.
        let d = update(state, &d.repo, d.spec, |d| {
            if let Some(t) = d.ticket_mut(n) {
                t.state = "closed".into();
            }
            if d.current == Some(n) {
                d.current = None;
            }
        })
        .ok_or("The Delivery record couldn't be saved.")?;
        sweep_ended(state, &d, n);
        unlabel_changes(state, &d, n).await;
        let after = crate::planning::after_tickets(state, &d).await.unwrap_or_else(|e| Some(format!("\nBut {e}: Loft tries again on its next poll.")));
        let pr = d.pr.map(|pr| format!(" PR #{pr}")).unwrap_or_default();
        return Ok(format!("\n#{n} passed its reviews. It stays open until its{pr} merges.{}", after.unwrap_or_default()));
    }
    let by = state.db.get_agent(builder_id(d, t)).ok().flatten().ok_or("The agent that built the ticket is gone.")?;
    update(state, &d.repo, d.spec, |d| {
        if let Some(t) = d.ticket_mut(n) {
            t.state = "closing".into();
        }
    });
    let closed = match crate::planning::close_ticket(state, &d.project, &by, &d.repo, n, &t.commits).await {
        Ok(line) => line,
        // Closed by an earlier try whose answer was lost, or by hand.
        Err(e) if e.contains("is already closed") => {
            ticket_closed(state, &d.repo, n);
            // An earlier try's close went through before it could take `in-progress` off.
            let _ = unlabel_issue(state, &d.repo, n, "in-progress").await;
            format!("#{n} was already closed.")
        }
        Err(e) => return Ok(format!("\n#{n} passed, but {e}")),
    };
    unlabel_changes(state, d, n).await;
    let next = advance(state, &d.repo, d.spec).await;
    tell_closed(state, &d.repo, d.spec, n);
    Ok(format!("\n{closed}{next}"))
}

/// Ticket #n closed: the Lead is woken with what closed and what's still open, unless `advance` just woke it
/// with tickets to hand out (it does when a Dev is free). The caller holds the repo's publish lock.
fn tell_closed(state: &AppState, repo: &str, spec: i64, n: i64) {
    let Some(d) = state.db.get_delivery(repo, spec).ok().flatten() else { return };
    let Some(lead) = lead_of(state, &d) else { return };
    if d.state != "running" {
        return;
    }
    // `advance` wakes the Lead with the ready tickets when a Dev is free to take them.
    let ready = ready_tickets(state, &d);
    let agents = state.db.list_agents().unwrap_or_default();
    if !ready.is_empty() && agents.iter().any(|a| is_team_dev(&agents, &d, a) && free(&d, &a.id)) {
        return;
    }
    let ready = match by_priority(state, &d, ready).iter().map(|t| tag(&d, t)).collect::<Vec<_>>() {
        r if r.is_empty() => "Nothing is ready to hand out yet.".to_string(),
        r => format!("Ready, but every Dev is busy: {}.", r.join(", ")),
    };
    let open: Vec<String> = d.tickets.iter().filter(|t| t.state != "closed").map(|t| tag(&d, t)).collect();
    let open = if open.is_empty() { "none".to_string() } else { open.join(", ") };
    let closed = d.ticket(n).map_or_else(|| format!("#{n}"), |t| tag(&d, t));
    wake_lead(state, &d, &lead, &format!("{closed} closed. Still open: {open}. {ready}"));
}

/// Ticket #n passed: the PR no longer waits for changes on it, so `changes-requested` comes off, unless another
/// ticket still owes changes (back with its Dev, or being fixed after a round).
async fn unlabel_changes(state: &AppState, d: &Delivery, n: i64) {
    let owed = d.tickets.iter().any(|t| t.number != n && (t.state == "changes" || t.state == "started" && t.rounds > 0));
    if let Some(pr) = d.pr.filter(|_| !owed) {
        let _ = crate::github::request(state, reqwest::Method::DELETE, &format!("/repos/{}/issues/{pr}/labels/changes-requested", d.repo), None).await;
    }
}

/// How often Loft reads the CI of the tickets waiting for it.
const CI_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// How long, in minutes, a commit with no check at all waits for one when the repo has workflows: a workflow's
/// checks show up seconds after a push, so none after this means none runs on the branch. The project's CI grace,
/// 10 minutes unless it says otherwise; a submitted commit that never reaches the branch waits as long.
fn ci_grace(state: &AppState, d: &Delivery) -> i64 {
    crate::project_settings::ci_grace_minutes(state, &d.project)
}

/// How long, in minutes, a CI job may sit queued with none running before the Delivery stalls: GitHub starts a job
/// within seconds when a runner is free, so this long means none will (no minutes left, no runner with its labels).
const CI_QUEUE_MINUTES: i64 = 30;

/// The last lines of a failed job's log a changes round carries; the whole log is at the check's link.
const LOG_LINES: usize = 300;

/// How often Loft reads the Actions minutes of a Delivery's branch.
const ACTIONS_EVERY: std::time::Duration = std::time::Duration::from_secs(300);

/// Whether `since` (RFC 3339, or nothing) is more than `grace` minutes ago.
fn past_grace(since: &str, grace: i64) -> bool {
    chrono::DateTime::parse_from_rfc3339(since).map_or(true, |t| chrono::Utc::now().signed_duration_since(t) > chrono::Duration::minutes(grace))
}

/// The latest `submitted_at` of `tickets` (RFC 3339 sorts as text), or nothing.
fn newest_submit<'a>(tickets: &[&'a DeliveryTicket]) -> &'a str {
    tickets.iter().map(|t| t.submitted_at.as_str()).max().unwrap_or_default()
}

/// Whether ticket `t` is submitted and waits for its CI.
pub(crate) fn waits_for_ci(t: &DeliveryTicket) -> bool {
    t.state == "review" && t.verdicts.get("ci").is_some_and(|v| v == "pending")
}

/// Whether ticket `t` is waiting for CI: its reviewers all passed it, so only its CI is left and no agent
/// works on it.
pub(crate) fn waiting_for_ci(t: &DeliveryTicket) -> bool {
    waits_for_ci(t) && t.verdicts.iter().all(|(r, v)| r == "ci" || v == "pass")
}

/// When ticket `t` started waiting for CI, or None when it isn't. A ticket saved before Loft kept the time
/// gives its submit.
fn ci_since(t: &DeliveryTicket) -> Option<&str> {
    waiting_for_ci(t).then(|| if t.ci_since.is_empty() { t.submitted_at.as_str() } else { t.ci_since.as_str() })
}

/// When the Delivery's earliest ticket waiting for CI started waiting, or None when none is: the elapsed time on
/// its card, for a spec and a standalone ticket alike. While that CI sits queued, since when it does.
fn delivery_ci_since(d: &Delivery) -> Option<&str> {
    if let Some(since) = ci_queued(d) {
        return Some(since);
    }
    if follows_ready_ci(d) {
        return Some(d.final_ci_since.as_str()).filter(|s| !s.is_empty());
    }
    d.tickets.iter().filter_map(ci_since).filter_map(|s| chrono::DateTime::parse_from_rfc3339(s).ok().map(|at| (at, s))).min().map(|(_, s)| s)
}

/// Since when the CI Loft follows for `d` (its tickets', or its ready PR's) has sat queued with no job running, or
/// None when it doesn't, or Loft follows none.
fn ci_queued(d: &Delivery) -> Option<&str> {
    let follows = follows_ready_ci(d) || d.state == "running" && d.tickets.iter().any(waits_for_ci);
    Some(d.ci_queued_since.as_str()).filter(|s| follows && !s.is_empty())
}

/// The page of the Delivery's CI checks on GitHub: its PR's Checks tab (the spec PR, or a standalone
/// ticket's PR). None for a plan kept in Loft, or before the PR is open.
pub(crate) fn checks_url(d: &Delivery) -> Option<String> {
    d.pr.filter(|_| !d.local).map(|pr| format!("https://github.com/{}/pull/{pr}/checks", d.repo))
}

/// What the checks of a commit say.
enum Ci {
    /// Some still run, or none showed up yet.
    Running,
    /// Some jobs are queued and none runs: since when (RFC 3339) as GitHub tells it, the later of when they queued and
    /// when the last check finished. None when GitHub gave no time.
    Queued(Option<String>),
    Green,
    /// The repo has no CI, or none runs on the branch.
    Absent,
    /// The repo has active workflows, but no check showed up on the commit within the CI grace: a workflow's
    /// `paths` filter can skip a commit, so it passes, and Loft says so on the PR and the card.
    NoneRan,
    /// The failed check runs and commit statuses, and the tails of the job logs already read, by check run id: the
    /// changes round reuses them rather than downloading them again.
    Red(Vec<Value>, Vec<Value>, std::collections::BTreeMap<i64, String>),
    /// A Billing block: GitHub refused to run the jobs (the owner's payments failed, or its spending limit was
    /// reached). The failed check runs.
    Billing(Vec<Value>),
    /// Failed for GitHub's infrastructure, not the code: each failed check run was cancelled with no newer run on the
    /// commit, didn't start (`startup_failure`), went `stale`, or is a job that failed with no log. The failed check runs.
    Infra(Vec<Value>),
}

/// Follows the CI of `d`'s tickets that wait for it, on the newest commit of its branch on GitHub. For the
/// waiting tickets that commit includes, a green CI (or none at all) is their pass, and a red one is a
/// changes round with the failure's log for the oldest open ticket it includes. The caller holds the
/// repo's publish lock. The lines for the reply, empty when nothing changed.
async fn follow_ci(state: &AppState, d: &Delivery) -> Result<String, String> {
    let waiting: Vec<&DeliveryTicket> = d.tickets.iter().filter(|t| waits_for_ci(t)).collect();
    if d.local || waiting.is_empty() {
        return Ok(String::new());
    }
    let err = |e: anyhow::Error| e.to_string();
    let head = branch_head(state, d).await?;
    let seen = head_seen(state, d, &head)?;
    // The CI first: which tickets the commit includes only matters once it's done.
    // The oldest submit (#20): a newer submit never delays a ticket that waited longer; each ticket's own grace is
    // counted below when no check ran.
    let since = waiting.iter().map(|t| t.submitted_at.as_str()).min().unwrap_or_default();
    let grace = ci_grace(state, d);
    let ci = rerun_pending(d, ci_of(state, &d.repo, &head, since, grace).await.map_err(err)?, grace);
    // Queued with no runner taking it: the card says so, and past `CI_QUEUE_MINUTES` the Delivery stalls for the user.
    if let Some(stuck) = queue_clock(state, d, &ci)? {
        return Ok(ci_queued_stall(state, d, &stuck, waiting.iter().map(|t| t.number).collect()));
    }
    if matches!(ci, Ci::Running | Ci::Queued(_)) {
        return Ok(String::new());
    }
    // A Billing block isn't the code's fault: the whole Delivery stalls for the user, with no round for the Dev.
    if let Ci::Billing(runs) = &ci {
        return billing_block(state, d, runs, waiting.iter().map(|t| t.number).collect()).await;
    }
    // Nor is GitHub's infrastructure failing the jobs: Loft re-runs them once, and stalls if they fail so again.
    if let Ci::Infra(runs) = &ci {
        return infra_failed(state, d, runs, &head, waiting.iter().map(|t| t.number).collect()).await;
    }
    // The tickets still open that the commit includes, oldest first.
    let mut included = vec![];
    for t in d.tickets.iter().filter(|t| matches!(t.state.as_str(), "started" | "review" | "changes" | "needs_human")) {
        let Some(last) = t.commits.last() else { continue };
        if includes(state, &d.repo, &head, last).await.map_err(err)? {
            included.push(t);
        }
    }
    let ready: Vec<&DeliveryTicket> = included.iter().copied().filter(|t| waits_for_ci(t)).collect();
    // Submitted a while ago and still not on the branch (rebased away, say): its CI will never show up.
    let lost: Vec<&DeliveryTicket> = d.tickets.iter().filter(|t| waits_for_ci(t) && !ready.iter().any(|r| r.number == t.number) && past_grace(&t.submitted_at, grace)).collect();
    if !lost.is_empty() {
        let names = list_of(&lost.iter().map(|t| format!("{} (`{}`)", tag(d, t), t.commits.last().map_or("", |c| short(c)))).collect::<Vec<_>>());
        stall(state, d, "ci_missing", lost.iter().map(|t| t.number).collect(), None, None);
        return Ok(format!("\nThe {} `{}` doesn't have the commits of {names}, so Loft can't follow their CI: the Delivery stalled.", branch_name(d), d.branch));
    }
    if ready.is_empty() {
        return Ok(String::new());
    }
    match ci {
        Ci::Running | Ci::Queued(_) | Ci::Billing(_) | Ci::Infra(_) => Ok(String::new()),
        ci @ (Ci::Green | Ci::Absent | Ci::NoneRan) => {
            let why = match ci {
                Ci::Green => format!("its CI is green on `{}`", short(&head)),
                Ci::NoneRan => format!("no CI ran on `{}`, though the repo has workflows", short(&head)),
                _ => "the repo runs no CI on its branch".to_string(),
            };
            let mut numbers: Vec<i64> = ready.iter().map(|t| t.number).collect();
            // No check ran: the head waits the grace from the newest submit it includes, or from when Loft first saw
            // it if later, so a head pushed seconds ago (its ticket not submitted yet) never passes on an older ticket's grace.
            if matches!(ci, Ci::NoneRan) && !past_grace(newest_submit(&ready).max(&seen), grace) {
                numbers.clear();
            }
            // Said before they pass: passing can close them and end the Delivery.
            let mut out = if matches!(ci, Ci::NoneRan) && !numbers.is_empty() { no_ci_ran(state, d, &numbers, &head, grace).await? } else { String::new() };
            for n in numbers {
                out += &ci_passed(state, &d.repo, d.spec, n, &why).await?;
            }
            Ok(out)
        }
        Ci::Red(runs, statuses, logs) => {
            // A ticket whose CI already passed on an earlier commit isn't what broke it.
            match included.iter().find(|t| t.verdicts.get("ci").is_none_or(|v| v != "pass")) {
                Some(t) if waits_for_ci(t) => {
                    let (names, log) = failure_of(state, &d.repo, &runs, &statuses, &logs).await;
                    ci_failed(state, d, t, &head, &names, &log).await
                }
                // Being fixed, waiting for its fix, or waiting for the user: its next commit runs the CI again.
                _ => Ok(String::new()),
            }
        }
    }
}

/// When Loft first saw `head` as `d`'s branch head: now, the first time; kept on `d` across polls.
fn head_seen(state: &AppState, d: &Delivery, head: &str) -> Result<String, String> {
    if d.ci_head == head && !d.ci_head_seen.is_empty() {
        return Ok(d.ci_head_seen.clone());
    }
    let now = crate::db::now();
    update(state, &d.repo, d.spec, |d| (d.ci_head, d.ci_head_seen) = (head.to_string(), now.clone())).ok_or("The Delivery record couldn't be saved.")?;
    Ok(now)
}

/// [`follow_ci`] for a reply: its lines, or `waiting` when nothing changed. A GitHub error is logged and counts
/// as nothing: the poller tries again.
async fn follow_ci_or(state: &AppState, d: &Delivery, waiting: &str) -> String {
    let followed = follow_ci(state, d).await.unwrap_or_else(|e| {
        tracing::warn!("delivery {}#{}: CI: {e}", d.repo, d.spec);
        String::new()
    });
    if followed.is_empty() { waiting.to_string() } else { followed }
}

/// Whether commit `sha` (full or short) is `head` or one of its ancestors.
async fn includes(state: &AppState, repo: &str, head: &str, sha: &str) -> anyhow::Result<bool> {
    let sha = sha.to_ascii_lowercase();
    if head.starts_with(&sha) {
        return Ok(true);
    }
    match crate::github::get(state, &format!("/repos/{repo}/compare/{sha}...{head}")).await {
        Ok(v) => Ok(matches!(v["status"].as_str(), Some("ahead" | "identical"))),
        // A commit GitHub doesn't have isn't on the branch.
        Err(e) if crate::github::is_gone(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The checks on commit `sha` of `repo`: its check runs and commit statuses. With none at all, a repo
/// with active workflows waits for them until `grace` minutes after `since`, the ticket's submit.
async fn ci_of(state: &AppState, repo: &str, sha: &str, since: &str, grace: i64) -> anyhow::Result<Ci> {
    use crate::prs::Check;
    let (runs, statuses) = crate::prs::commit_checks(state, repo, sha).await;
    let (runs, statuses) = (runs?, statuses?);
    // A job cancelled because a newer run took its place on the same commit isn't a result: the newer one is.
    let Some(runs) = without_superseded(state, repo, sha, runs).await? else { return Ok(Ci::Running) };
    if runs.is_empty() && statuses.is_empty() {
        let workflows = match crate::github::get(state, &format!("/repos/{repo}/actions/workflows")).await {
            Ok(v) => v,
            Err(e) if crate::github::is_gone(&e) => Value::Null,
            Err(e) => return Err(e),
        };
        let active = workflows["workflows"].as_array().is_some_and(|w| w.iter().any(|w| w["state"] == "active"));
        return Ok(match (active, past_grace(since, grace)) {
            (true, false) => Ci::Running,
            (true, true) => Ci::NoneRan,
            (false, _) => Ci::Absent,
        });
    }
    if runs.iter().any(|c| Check::of_run(c) == Check::Pending) || statuses.iter().any(|s| Check::of_status(s) == Check::Pending) {
        return Ok(queued(&runs, &statuses));
    }
    let failed_runs: Vec<Value> = runs.into_iter().filter(|c| Check::of_run(c) == Check::Failed).collect();
    let failed_statuses: Vec<Value> = statuses.into_iter().filter(|s| Check::of_status(s) == Check::Failed).collect();
    if failed_runs.is_empty() && failed_statuses.is_empty() {
        return Ok(Ci::Green);
    }
    if billing_blocked(state, repo, &failed_runs).await? {
        return Ok(Ci::Billing(failed_runs));
    }
    let mut logs = std::collections::BTreeMap::new();
    if failed_statuses.is_empty() && all_infra(state, repo, &failed_runs, &mut logs).await? {
        return Ok(Ci::Infra(failed_runs));
    }
    Ok(Ci::Red(failed_runs, failed_statuses, logs))
}

/// What a commit's pending checks say: `Queued` when some check run is `queued` and nothing runs (no check run
/// `in_progress`, nor another not done, nor a pending commit status), since the later of when those queued (their
/// `started_at`, which GitHub sets as a job queues) and when the last finished check did; `Running` otherwise.
fn queued(runs: &[Value], statuses: &[Value]) -> Ci {
    let waiting: Vec<&Value> = runs.iter().filter(|c| c["status"] != "completed").collect();
    if waiting.is_empty() || waiting.iter().any(|c| c["status"] != "queued") || statuses.iter().any(|s| crate::prs::Check::of_status(s) == crate::prs::Check::Pending) {
        return Ci::Running;
    }
    let at = |c: &Value, key: &str| c[key].as_str().and_then(|x| chrono::DateTime::parse_from_rfc3339(x).ok());
    let queued = waiting.iter().filter_map(|c| at(c, "started_at"));
    let finished = runs.iter().filter(|c| c["status"] == "completed").filter_map(|c| at(c, "completed_at"));
    Ci::Queued(queued.chain(finished).max().map(|t| t.to_rfc3339()))
}

/// Keeps `d`'s queue clock (`Delivery::ci_queued_since`) by its CI `ci`: set while it's queued, to the later of when
/// GitHub says it queued and when it last had one (Resume restarts it), and cleared once it isn't. The time it sits
/// queued since, once that's past `CI_QUEUE_MINUTES`; None before, or when it isn't queued.
fn queue_clock(state: &AppState, d: &Delivery, ci: &Ci) -> Result<Option<String>, String> {
    let Ci::Queued(github) = ci else {
        if !d.ci_queued_since.is_empty() {
            update(state, &d.repo, d.spec, |d| d.ci_queued_since.clear()).ok_or("The Delivery record couldn't be saved.")?;
        }
        return Ok(None);
    };
    let parse = |x: &str| chrono::DateTime::parse_from_rfc3339(x).ok();
    let since = match (parse(&d.ci_queued_since), github.as_deref().and_then(parse)) {
        (Some(kept), Some(github)) => kept.max(github).to_rfc3339(),
        (Some(kept), None) => kept.to_rfc3339(),
        (None, Some(github)) => github.to_rfc3339(),
        (None, None) => crate::db::now(),
    };
    if parse(&since) != parse(&d.ci_queued_since) {
        update(state, &d.repo, d.spec, |d| d.ci_queued_since = since.clone()).ok_or("The Delivery record couldn't be saved.")?;
    }
    Ok(past_grace(&since, CI_QUEUE_MINUTES).then_some(since))
}

/// `d`'s CI has sat queued since `since`, past `CI_QUEUE_MINUTES`, with no job running: no runner will take it (the
/// owner's minutes ran out, say, or no runner has its labels). The whole Delivery stalls for the user, with no round
/// for the Dev. `tickets` are those waiting for that CI. The lines for the reply.
fn ci_queued_stall(state: &AppState, d: &Delivery, since: &str, tickets: Vec<i64>) -> String {
    stall(state, d, "ci_queued", tickets, None, None);
    let what = if follows_ready_ci(d) { format!("the ready {}", final_tag(d)) } else { format!("the {} `{}`", branch_name(d), d.branch) };
    let minutes = chrono::DateTime::parse_from_rfc3339(since).map_or(CI_QUEUE_MINUTES, |t| chrono::Utc::now().signed_duration_since(t).num_minutes());
    format!("\nThe CI of {what} is queued and hasn't started: a job has sat queued for {minutes} minutes with none running, so the Delivery stalled until the user checks GitHub Actions and resumes it.")
}

/// `runs`, the check runs of commit `sha`, without the jobs cancelled because a newer run took their place: a newer
/// check run of the same name in the same workflow run (another workflow's job of that name is no stand-in), or a
/// newer workflow run of the same workflow on that commit. None while such a newer workflow run hasn't finished: its
/// jobs may not have check runs yet.
async fn without_superseded(state: &AppState, repo: &str, sha: &str, runs: Vec<Value>) -> anyhow::Result<Option<Vec<Value>>> {
    let id = |c: &Value| c["id"].as_i64().unwrap_or_default();
    let same_check = |o: &Value, c: &Value| o["name"] == c["name"] && o["app"]["slug"] == c["app"]["slug"] && linked_run(o) == linked_run(c);
    let newer_named = |c: &Value| runs.iter().any(|o| same_check(o, c) && id(o) > id(c));
    let (newer, cancelled): (Vec<&Value>, Vec<&Value>) = runs.iter().filter(|c| c["conclusion"] == "cancelled").partition(|c| newer_named(c));
    let mut gone: Vec<i64> = newer.iter().map(|c| id(c)).collect();
    if !cancelled.is_empty() {
        let listed = match crate::github::get(state, &format!("/repos/{repo}/actions/runs?head_sha={sha}&per_page=100")).await {
            Ok(v) => v["workflow_runs"].as_array().cloned().unwrap_or_default(),
            Err(e) if crate::github::is_gone(&e) => vec![],
            Err(e) => return Err(e),
        };
        for c in cancelled {
            let Some(own) = workflow_run_of(state, repo, c).await.and_then(|r| listed.iter().find(|w| w["id"].as_i64() == Some(r))) else { continue };
            let newer: Vec<&Value> = listed.iter().filter(|w| w["workflow_id"] == own["workflow_id"] && w["id"].as_i64() > own["id"].as_i64()).collect();
            if newer.iter().any(|w| w["status"] != "completed") {
                return Ok(None);
            }
            if !newer.is_empty() {
                gone.push(id(c));
            }
        }
    }
    Ok(Some(runs.into_iter().filter(|c| !gone.contains(&id(c))).collect()))
}

/// The conclusions of a check run GitHub's infrastructure failed: the job didn't run its steps to the end.
const INFRA_CONCLUSIONS: [&str; 3] = ["cancelled", "startup_failure", "stale"];

/// Whether every one of these failed check runs (`without_superseded`'s) failed for GitHub's infrastructure, not
/// the code: an infrastructure conclusion, or an Actions job with no log. A failure with a log stops it at once, and
/// its log's tail goes in `logs` for [`failure_of`].
async fn all_infra(state: &AppState, repo: &str, failed_runs: &[Value], logs: &mut std::collections::BTreeMap<i64, String>) -> anyhow::Result<bool> {
    for c in failed_runs {
        if c["conclusion"].as_str().is_some_and(|x| INFRA_CONCLUSIONS.contains(&x)) {
            continue;
        }
        let Some(id) = c["id"].as_i64().filter(|_| c["app"]["slug"] == "github-actions") else { return Ok(false) };
        match crate::github::get_text(state, &format!("/repos/{repo}/actions/jobs/{id}/logs")).await {
            Ok(text) if !text.trim().is_empty() => {
                logs.insert(id, log_tail(&text));
                return Ok(false);
            }
            Ok(_) => {}
            Err(e) if crate::github::is_gone(&e) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(!failed_runs.is_empty())
}

/// What GitHub's annotation on a job it refused for billing says, in lower case: "The job was not started because
/// recent account payments have failed or your spending limit needs to be increased."
const BILLING_MARKS: [&str; 2] = ["payments have failed", "spending limit"];

/// Whether GitHub refused to run any of these failed check runs for billing, as the annotations of those with some say.
async fn billing_blocked(state: &AppState, repo: &str, failed_runs: &[Value]) -> anyhow::Result<bool> {
    for c in failed_runs.iter().filter(|c| c["output"]["annotations_count"].as_i64().unwrap_or(0) > 0) {
        let Some(id) = c["id"].as_i64() else { continue };
        let notes = match crate::github::get(state, &format!("/repos/{repo}/check-runs/{id}/annotations?per_page=50")).await {
            Ok(v) => v,
            Err(e) if crate::github::is_gone(&e) => continue,
            Err(e) => return Err(e),
        };
        let blocked = |a: &Value| a["message"].as_str().map(str::to_lowercase).is_some_and(|m| BILLING_MARKS.iter().any(|x| m.contains(x)));
        if notes.as_array().is_some_and(|a| a.iter().any(blocked)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `ci` as `d` should take it: a Billing block or an infrastructure failure whose checks are all the ones Loft asked
/// GitHub to re-run is still running, until the re-run's checks take their place, or for `grace` minutes at most
/// (GitHub didn't re-run them).
fn rerun_pending(d: &Delivery, ci: Ci, grace: i64) -> Ci {
    let pending = |rerun_at: &str, checks: &[i64], runs: &[Value]| {
        !rerun_at.is_empty() && !past_grace(rerun_at, grace) && runs.iter().all(|c| c["id"].as_i64().is_some_and(|id| checks.contains(&id)))
    };
    match (ci, &d.billing, &d.infra) {
        (Ci::Billing(runs), Some(b), _) if pending(&b.rerun_at, &b.checks, &runs) => Ci::Running,
        (Ci::Infra(runs), _, Some(f)) if pending(&f.rerun_at, &f.checks, &runs) => Ci::Running,
        (ci, _, _) => ci,
    }
}

/// The workflow run of check run `c`, an Actions job: from its link, else from GitHub. None for a check that isn't one.
async fn workflow_run_of(state: &AppState, repo: &str, c: &Value) -> Option<i64> {
    let linked = linked_run(c);
    if linked.is_some() {
        return linked;
    }
    let id = c["id"].as_i64()?;
    crate::github::get(state, &format!("/repos/{repo}/actions/jobs/{id}")).await.ok()?["run_id"].as_i64()
}

/// The workflow run in check run `c`'s link, an Actions job's. None for any other check.
fn linked_run(c: &Value) -> Option<i64> {
    c["details_url"].as_str().and_then(|u| u.split("/actions/runs/").nth(1)).and_then(|r| r.split(['/', '?']).next()).and_then(|r| r.parse().ok())
}

/// The billing page on GitHub of `repo`'s owner: an org's own, or the signed-in account's.
async fn billing_url(state: &AppState, repo: &str) -> String {
    let owner = repo.split('/').next().unwrap_or_default();
    match crate::github::get(state, &format!("/repos/{repo}")).await {
        Ok(v) if v["owner"]["type"] == "Organization" => format!("https://github.com/organizations/{owner}/settings/billing"),
        _ => "https://github.com/settings/billing".to_string(),
    }
}

/// GitHub refused to run `d`'s CI jobs (`failed`) for billing: a Billing block. The whole Delivery stalls, with the
/// owner's billing page for the user and the workflow runs Resume re-runs, and with no round for the Dev: the code
/// isn't at fault. `tickets` are those waiting for that CI. The lines for the reply.
async fn billing_block(state: &AppState, d: &Delivery, failed: &[Value], tickets: Vec<i64>) -> Result<String, String> {
    let checks: Vec<i64> = failed.iter().filter_map(|c| c["id"].as_i64()).collect();
    let mut runs = vec![];
    for c in failed {
        if let Some(r) = workflow_run_of(state, &d.repo, c).await.filter(|r| !runs.contains(r)) {
            runs.push(r);
        }
    }
    let url = billing_url(state, &d.repo).await;
    let block = crate::db::BillingBlock { url: url.clone(), runs, checks, rerun_at: String::new() };
    let d = update(state, &d.repo, d.spec, |d| d.billing = Some(block.clone())).ok_or("The Delivery record couldn't be saved.")?;
    stall(state, &d, "billing", tickets, None, None);
    Ok(format!("\nGitHub refused to run the CI jobs of the {} for billing (a failed payment or the spending limit): the Delivery stalled until the user fixes it ({url}) and resumes it.", if follows_ready_ci(&d) { final_tag(&d) } else { format!("{} `{}`", branch_name(&d), d.branch) }))
}

/// Asks GitHub to re-run the failed jobs of workflow runs `runs`, or the whole run when it has none to re-run (one
/// that never started). Each run is asked, even after a refusal; the refusals, as GitHub worded them.
async fn rerun_failed(state: &AppState, repo: &str, runs: &[i64]) -> Result<(), String> {
    let mut refused = vec![];
    for r in runs {
        let failed = crate::github::request(state, reqwest::Method::POST, &format!("/repos/{repo}/actions/runs/{r}/rerun-failed-jobs"), None).await;
        if let Err(e) = failed
            && let Err(whole) = crate::github::request(state, reqwest::Method::POST, &format!("/repos/{repo}/actions/runs/{r}/rerun"), None).await
        {
            refused.push(format!("GitHub refused to re-run the failed jobs of workflow run {r}: {e}; and the whole run: {whole}"));
        }
    }
    if refused.is_empty() { Ok(()) } else { Err(refused.join("; ")) }
}

/// GitHub's infrastructure failed `d`'s CI jobs (`failed`) on commit `head`, not the code: no round for the Dev. The
/// first time on that commit Loft asks GitHub to re-run them; failed so again (or not re-run), the whole Delivery
/// stalls for the user. `tickets` are those waiting for that CI. The lines for the reply.
async fn infra_failed(state: &AppState, d: &Delivery, failed: &[Value], head: &str, tickets: Vec<i64>) -> Result<String, String> {
    let checks: Vec<i64> = failed.iter().filter_map(|c| c["id"].as_i64()).collect();
    let mut runs = vec![];
    for c in failed {
        if let Some(r) = workflow_run_of(state, &d.repo, c).await.filter(|r| !runs.contains(r)) {
            runs.push(r);
        }
    }
    let what = if follows_ready_ci(d) { format!("the ready {}", final_tag(d)) } else { format!("the {} `{}`", branch_name(d), d.branch) };
    let names = list_of(&failed.iter().map(|c| format!("`{}` ({})", c["name"].as_str().unwrap_or("a check"), c["conclusion"].as_str().unwrap_or("failed"))).collect::<Vec<_>>());
    let again = d.infra.as_ref().is_some_and(|f| f.head == head && !f.rerun_at.is_empty());
    let mut refused = String::new();
    if !again && !runs.is_empty() {
        match rerun_failed(state, &d.repo, &runs).await {
            Ok(()) => {
                let failure = crate::db::InfraFailure { head: head.into(), runs, checks, rerun_at: crate::db::now() };
                update(state, &d.repo, d.spec, |d| d.infra = Some(failure.clone())).ok_or("The Delivery record couldn't be saved.")?;
                return Ok(format!("\nThe CI of {what} failed for GitHub's infrastructure, not the code ({names}) on `{}`: Loft asked GitHub to re-run it once.", short(head)));
            }
            Err(e) => refused = format!(" ({e})"),
        }
    }
    let failure = crate::db::InfraFailure { head: head.into(), runs, checks, rerun_at: String::new() };
    let d = update(state, &d.repo, d.spec, |d| d.infra = Some(failure.clone())).ok_or("The Delivery record couldn't be saved.")?;
    stall(state, &d, "infra", tickets, None, None);
    let why = if again { "again after Loft re-ran it" } else if refused.is_empty() { "and Loft can't re-run it" } else { "and Loft couldn't re-run it" };
    Ok(format!("\nThe CI of {what} failed for GitHub's infrastructure ({names}) on `{}` {why}{refused}: the Delivery stalled until the user resumes it.", short(head)))
}

/// The names of the failed check runs and commit statuses, and each one's failure with its log: read only when
/// a ticket goes back for it, unless `logs` has it already (see [`all_infra`]).
async fn failure_of(state: &AppState, repo: &str, failed_runs: &[Value], failed_statuses: &[Value], logs: &std::collections::BTreeMap<i64, String>) -> (Vec<String>, String) {
    let (mut names, mut log) = (vec![], String::new());
    for c in failed_runs {
        let name = c["name"].as_str().unwrap_or("a check");
        names.push(name.to_string());
        log += &format!("### `{name}`: {}\n", c["conclusion"].as_str().unwrap_or("failed"));
        if let Some(url) = c["details_url"].as_str() {
            log += &format!("{url}\n");
        }
        for part in ["title", "summary", "text"] {
            if let Some(x) = c["output"][part].as_str().map(str::trim).filter(|x| !x.is_empty()) {
                log += &format!("{x}\n");
            }
        }
        if c["app"]["slug"] == "github-actions"
            && let Some(id) = c["id"].as_i64()
        {
            let read = match logs.get(&id) {
                Some(tail) => Ok(tail.clone()),
                None => crate::github::get_text(state, &format!("/repos/{repo}/actions/jobs/{id}/logs")).await.map(|text| log_tail(&text)),
            };
            match read {
                Ok(tail) => log += &format!("```\n{tail}\n```\n"),
                Err(e) => log += &format!("(Loft couldn't read its log: {e})\n"),
            }
        }
        log.push('\n');
    }
    for s in failed_statuses {
        let name = s["context"].as_str().unwrap_or("a status");
        names.push(name.to_string());
        log += &format!("### `{name}`: {}\n", s["state"].as_str().unwrap_or("failed"));
        for part in ["description", "target_url"] {
            if let Some(x) = s[part].as_str().map(str::trim).filter(|x| !x.is_empty()) {
                log += &format!("{x}\n");
            }
        }
        log.push('\n');
    }
    (names, log.trim_end().to_string())
}

/// The last `LOG_LINES` lines of a GitHub Actions job log, without the timestamp GitHub starts each with.
fn log_tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let cut = lines.len().saturating_sub(LOG_LINES);
    let strip = |l: &'_ str| -> String {
        match l.split_once(' ') {
            Some((stamp, rest)) if stamp.ends_with('Z') && chrono::DateTime::parse_from_rfc3339(stamp).is_ok() => rest.to_string(),
            _ => l.to_string(),
        }
    };
    let tail = lines[cut..].iter().map(|l| strip(l)).collect::<Vec<_>>().join("\n");
    if cut > 0 { format!("… ({cut} earlier lines cut)\n{tail}") } else { tail }
}

/// No CI ran on commit `head`, which includes `tickets`, although the repo has active workflows: none showed up within
/// `grace` minutes of their submit. They still pass (a workflow's `paths` filter can skip a commit), but each keeps
/// that commit for the card, and the PR gets a comment saying so. The lines for the reply.
/// With no `tickets`, it's the ready PR's newest commit (see [`follow_ready_ci`]).
async fn no_ci_ran(state: &AppState, d: &Delivery, tickets: &[i64], head: &str, grace: i64) -> Result<String, String> {
    let d = update(state, &d.repo, d.spec, |d| {
        for n in tickets {
            if let Some(t) = d.ticket_mut(*n) {
                t.no_ci = short(head).to_string();
            }
        }
        if tickets.is_empty() {
            d.final_no_ci = short(head).to_string();
        }
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    let names = list_of(&d.tickets.iter().filter(|t| tickets.contains(&t.number)).map(|t| tag(&d, t)).collect::<Vec<_>>());
    let Some(pr) = d.pr else { return Ok(String::new()) };
    let what = if tickets.is_empty() {
        format!("the newest commit of the ready {}", pr_name(&d))
    } else {
        format!("which includes {} {names}", if tickets.len() == 1 { "ticket" } else { "tickets" })
    };
    let body = format!(
        "**CI**: no CI ran on `{}`, {what}. The repo has active workflows, but no check showed up within {grace} minutes after Loft first saw it (a workflow's `paths` filter can skip a commit), so it passes without one.",
        short(head)
    );
    let what = if tickets.is_empty() { format!("the ready {}", final_tag(&d)) } else { format!("which includes {names}") };
    Ok(match crate::github::request(state, reqwest::Method::POST, &format!("/repos/{}/issues/{pr}/comments", d.repo), Some(json!({ "body": body }))).await {
        Ok(_) => format!("\nNo CI ran on `{}`, {what}: posted on #{pr}.", short(head)),
        Err(e) => format!("\nNo CI ran on `{}`, {what}. Couldn't post it on #{pr}: {e}.", short(head)),
    })
}

/// What a Delivery card says of its tickets whose CI passed with none run although the repo has workflows, one line each.
fn no_ci_lines(d: &Delivery) -> Vec<String> {
    let mut lines: Vec<String> = d.tickets.iter().filter(|t| !t.no_ci.is_empty()).map(|t| format!("No CI ran on {} for {}: it passed without one.", t.no_ci, tag(d, t))).collect();
    if !d.final_no_ci.is_empty() {
        lines.push(format!("No CI ran on {} of the ready {}: it passed without one.", d.final_no_ci, final_tag(d)));
    }
    lines
}

/// The CI of ticket #n passed (`why`): it closes when its reviewers passed too. The lines for the reply.
async fn ci_passed(state: &AppState, repo: &str, spec: i64, n: i64, why: &str) -> Result<String, String> {
    let d = update(state, repo, spec, |d| {
        if let Some(t) = d.ticket_mut(n) {
            t.verdicts.insert("ci".into(), "pass".into());
            t.ci_since.clear();
            t.logged("ci", "pass", "");
        }
        d.infra = None;
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    let t = d.ticket(n).ok_or("The ticket left the Delivery record.")?;
    let name = tag(&d, t);
    if t.verdicts.values().any(|v| v != "pass") {
        return Ok(format!("\n{name}: {why}. It waits for its reviewers."));
    }
    let closed = finish(state, &d, n).await?;
    Ok(format!("\n{name}: {why}.{closed}"))
}

/// The CI failed on commit `head`, which includes ticket `t`: a changes round for `t`, with the failure's
/// log for the Dev, counted against `max_rounds` like a reviewer's. The lines for the reply.
async fn ci_failed(state: &AppState, d: &Delivery, t: &DeliveryTicket, head: &str, names: &[String], log: &str) -> Result<String, String> {
    let limit = max_rounds(state, &d);
    let (n, name) = (t.number, tag(d, t));
    let checks = names.iter().map(|x| format!("`{x}`")).collect::<Vec<_>>().join(", ");
    let mut posted = String::new();
    if let Some(pr) = d.pr {
        let body = format!("**CI** failed on `{}`, which includes ticket {name}: {checks}.", short(head));
        posted = match crate::github::request(state, reqwest::Method::POST, &format!("/repos/{}/issues/{pr}/comments", d.repo), Some(json!({ "body": body }))).await {
            Ok(_) => label_issue(state, &d.repo, pr, "changes-requested").await.err().map(|e| format!(" Posted on #{pr}, but {e}.")).unwrap_or_default(),
            Err(e) => format!(" Couldn't post it on #{pr}: {e}."),
        };
    }
    let rounds = t.rounds + 1;
    let notes = format!("The CI failed on `{}`, the newest commit of the {} `{}`, which includes the ticket. Failed: {checks}.\n\n{log}", short(head), branch_name(d), d.branch);
    if rounds >= limit {
        let why = to_user(state, d, t, "ci", rounds, &notes, &format!("the CI failed: {checks}")).await?;
        return Ok(format!("\nThe CI failed on {name} ({checks}).{posted} That's round {rounds} of changes, so it waits for the user now{why}."));
    }
    let back = send_back(state, d, n, ("ci", &format!("Failed: {checks}")), rounds, &notes, changes_brief(state, d, t, rounds, "The CI", &notes)).await?;
    Ok(format!("\nThe CI failed on {name} ({checks}).{posted}{back}"))
}

/// Whether Loft follows the CI of `d`'s ready PR: its reviews passed and Loft marked the spec PR (or a
/// standalone ticket's PR) ready, so only its CI is left before the Delivery is done.
pub(crate) fn follows_ready_ci(d: &Delivery) -> bool {
    d.state == "ready" && d.final_ci == "following" && !d.local && d.pr.is_some()
}

/// The states of a Delivery on GitHub that end when its PR merges or closes: every one past planned and not ended,
/// a ready one only while Loft follows its CI (a done one waits on the user's merge, its Needs you item gone then).
const ENDS_WITH_PR: [&str; 7] = ["running", "stalled", "paused", "final_review", "final_fixes", "needs_human", "ready"];

/// "merged" or "closed" when Loft's card of `d`'s PR says it merged or closed, by what the PR poller last read:
/// no GitHub read of its own. None with no PR, a plan kept in Loft, a PR still open, or one GitHub no longer has.
/// Of several cards of one PR (one per agent), a merged one, else the one read last.
fn pr_ended<'a>(prs: &'a [crate::db::PullRequest], d: &Delivery) -> Option<&'a str> {
    let n = d.pr.filter(|_| !d.local)?;
    let p = prs.iter().filter(|p| p.slug.eq_ignore_ascii_case(&d.repo) && p.number == n && !p.gone).max_by_key(|p| (p.state == "merged", p.checked_at.clone()))?;
    matches!(p.state.as_str(), "merged" | "closed").then_some(p.state.as_str())
}

/// Settles `d` when its PR merged or closed ([`pr_ended`]), in whatever state it was: stalled, paused, running or in its
/// final review, it would stay so for ever, in Live work and Needs you. Its stall goes with it, so nothing resumes it
/// (not the user, the Lead, nor Loft after a restart), and nobody is woken: as Pause does, the runs still working on
/// its steps are stopped and its Delivery wakes still queued are dropped. The caller holds the repo's publish lock,
/// or runs at start-up before anything else. Whether it settled.
fn settle_if_pr_ended(state: &AppState, d: &Delivery, prs: &[crate::db::PullRequest]) -> bool {
    pr_ended(prs, d).is_some_and(|how| settle(state, d, how))
}

/// "merged" or "closed" when GitHub says `d`'s PR merged or closed, asked now: the card may not have been read since
/// Loft started. None while it's open, or with no PR or a plan kept in Loft.
async fn pr_ended_on_github(state: &AppState, d: &Delivery) -> Result<Option<&'static str>, String> {
    let Some(n) = d.pr.filter(|_| !d.local) else { return Ok(None) };
    let p = crate::github::get(state, &format!("/repos/{}/pulls/{n}", d.repo)).await.map_err(|e| format!("couldn't read {} #{n} on GitHub: {e}", pr_name(d)))?;
    Ok(if p["merged"] == true || p["merged_at"].is_string() { Some("merged") } else if p["state"] == "closed" { Some("closed") } else { None })
}

/// Whether `d` settles now that its PR merged or closed (`how`): in one of [`ENDS_WITH_PR`]'s states, or, when its spec
/// PR merged, in any state not ended yet, a planned one or a done one waiting on that merge too.
fn settles(d: &Delivery, how: &str) -> bool {
    let ends = ENDS_WITH_PR.contains(&d.state.as_str()) && (d.state != "ready" || follows_ready_ci(d));
    ends || how == "merged" && !d.standalone && !d.local && !matches!(d.state.as_str(), "settled" | "merged")
}

/// Settles `d`, whose PR merged or closed (`how`), as [`settle_if_pr_ended`] says. Whether it settled.
fn settle(state: &AppState, d: &Delivery, how: &str) -> bool {
    if !settles(d, how) {
        return false;
    }
    let was = d.state.clone();
    let settled = update(state, &d.repo, d.spec, |d| {
        d.state = "settled".into();
        (d.final_ci, d.final_ci_since, d.final_ci_fix) = (String::new(), String::new(), String::new());
        (d.resume_to, d.stall_reason, d.stalled_at, d.stall_resets_at) = (String::new(), String::new(), String::new(), String::new());
        (d.stalled_on, d.stall_ask, d.quiet) = (vec![], None, false);
    });
    let Some(settled) = settled else { return false };
    tracing::info!("delivery {}#{}: settled ({was}): {} #{} {how}", d.repo, d.spec, pr_name(d), d.pr.unwrap_or_default());
    // Settled first: the stopped runs' ends then find nothing to stall.
    let (stopped, _) = drop_wakes(state, &settled);
    stop_runs(state, &stopped, &format!("Run stopped: its Delivery's PR {how}."));
    true
}

/// Whether Loft still has to close what `d`'s spec PR left open when it merged ([`close_merged`]).
fn closes_on_merge(d: &Delivery) -> bool {
    !d.standalone && !d.local && !d.merge_closed
}

/// Settles every Delivery whose PR merged or closed ([`settle_if_pr_ended`]), and closes what a merged spec PR left
/// open ([`close_merged`]), even of one already settled, each under its repo's publish lock.
async fn settle_ended_prs(state: &AppState) {
    let Ok(prs) = state.db.list_pull_requests(None) else { return };
    let due = |d: &Delivery| pr_ended(&prs, d).is_some_and(|how| settles(d, how) || how == "merged" && closes_on_merge(d));
    let due: Vec<Delivery> = state.db.all_deliveries().unwrap_or_default().into_iter().filter(due).collect();
    for d in due {
        let _held = state.publish_locks.of(&d.repo).lock_owned().await;
        // Read again under the lock: a submit or a review may have changed it.
        let Some(d) = state.db.get_delivery(&d.repo, d.spec).ok().flatten() else { continue };
        settle_if_pr_ended(state, &d, &prs);
        if pr_ended(&prs, &d) == Some("merged") && closes_on_merge(&d)
            && let Some(d) = state.db.get_delivery(&d.repo, d.spec).ok().flatten()
        {
            close_merged(state, &d).await;
        }
    }
}

/// `d`'s spec PR merged, into whatever base: GitHub closes the issues a PR's `Closes #` names only on a merge into the
/// default branch, so Loft closes the spec and each of its tickets still open on GitHub as completed, with a comment
/// naming the PR, takes `in-progress` off them and marks their Loft issues done. One already closed gets no comment.
/// A ticket in another repo (a sub-issue there) is left alone, open or not: it keeps its Owner, and its number names
/// another issue in the spec's repo. Done once (`merge_closed`): a GitHub error leaves it for the next tick, which doesn't post a comment again on an
/// issue whose close failed after it. The caller holds the repo's publish lock.
async fn close_merged(state: &AppState, d: &Delivery) {
    let Some(pr) = d.pr else { return };
    let comment = format!("Closed by Loft: the spec PR #{pr} merged.");
    let mut issues = vec![d.spec];
    let here = |t: &DeliveryTicket| t.repo.trim().is_empty();
    issues.extend(d.tickets.iter().filter(|t| here(t)).map(|t| t.number).filter(|&n| n != d.spec));
    let mut failed = vec![];
    for n in issues {
        if let Err(e) = close_on_merge(state, d, n, &comment).await {
            failed.push(e);
        }
    }
    if !failed.is_empty() {
        tracing::warn!("delivery {}#{}: its spec PR #{pr} merged, but {}: the next tick tries again", d.repo, d.spec, failed.join("; "));
        return;
    }
    let open: Vec<i64> = d.tickets.iter().filter(|t| here(t) && t.state != "closed").map(|t| t.number).collect();
    let Some(closed) = update(state, &d.repo, d.spec, |d| {
        d.merge_closed = true;
        for t in d.tickets.iter_mut().filter(|t| here(t)) {
            t.state = "closed".into();
        }
        d.current = None;
    }) else {
        return;
    };
    for n in open {
        sweep_ended(state, &closed, n);
    }
    tracing::info!("delivery {}#{}: its spec PR #{pr} merged: the spec and its tickets are closed", d.repo, d.spec);
    state.emit(crate::state::Event::Issues { project: d.project.trim().to_string() });
}

/// Closes issue #n of `d`'s spec, as [`close_merged`] says, when it's still open on GitHub. One GitHub no longer has
/// is fine.
async fn close_on_merge(state: &AppState, d: &Delivery, n: i64, comment: &str) -> Result<(), String> {
    let repo = d.repo.as_str();
    let i = match crate::github::get(state, &format!("/repos/{repo}/issues/{n}")).await {
        Ok(i) => i,
        Err(e) if crate::github::is_gone(&e) => return Ok(()),
        Err(e) => return Err(format!("couldn't read #{n}: {e}")),
    };
    if i["state"] != "open" {
        return Ok(());
    }
    let note = format!("Closed by Loft: the spec PR #{} merged", d.pr.unwrap_or_default());
    match crate::planning::comment_and_close(state, &d.project, repo, n, &i, comment, "merge_comment", "loft", &note).await {
        Ok(Some(e)) => tracing::warn!("delivery {repo}#{}: #{n} is closed, but Loft {e}", d.spec),
        Ok(None) => {}
        Err(crate::planning::CloseFailed::Comment(e)) => return Err(format!("couldn't comment on #{n}: {e}")),
        Err(crate::planning::CloseFailed::Close(e)) => return Err(format!("couldn't close #{n}: {e}")),
    }
    Ok(())
}

/// Follows the CI of `d`'s ready PR, on its head commit on GitHub, once that includes the Dev's last CI fix. Green,
/// or no CI at all, and the Delivery is done: the user is told the PR can be merged. Red is a final round for the
/// Dev with the failure's log, like the final Code Review's. A PR merged or closed meanwhile leaves nothing to follow: the Delivery is settled. The caller holds the repo's publish lock. The lines for the reply, empty when
/// nothing changed.
async fn follow_ready_ci(state: &AppState, d: &Delivery) -> Result<String, String> {
    if !follows_ready_ci(d) {
        return Ok(String::new());
    }
    let (repo, spec, pr) = (d.repo.as_str(), d.spec, d.pr.unwrap_or_default());
    let p = match crate::github::get(state, &format!("/repos/{repo}/pulls/{pr}")).await {
        Ok(p) => p,
        Err(e) if crate::github::is_gone(&e) => Value::Null,
        Err(e) => return Err(e.to_string()),
    };
    if p["state"] != "open" {
        update(state, repo, spec, |d| (d.state, d.final_ci, d.final_ci_since, d.final_ci_fix) = ("settled".into(), String::new(), String::new(), String::new()));
        return Ok(format!("\nThe ready {} merged or closed: Loft stopped following its CI.", final_tag(d)));
    }
    let head = p["head"]["sha"].as_str().ok_or_else(|| format!("GitHub gave PR #{pr} no head commit"))?.to_string();
    // A fix not on the PR yet: its checks are still the red commit's. Like a ticket's (`follow_ci`), it waits for the
    // push, and past the grace it stalls the final fixes.
    if !d.final_ci_fix.is_empty() && !includes(state, repo, &head, &d.final_ci_fix).await.map_err(|e| e.to_string())? {
        if !past_grace(&d.final_ci_since, ci_grace(state, d)) {
            return Ok(String::new());
        }
        let fix = short(&d.final_ci_fix).to_string();
        let back = update(state, repo, spec, |d| {
            d.state = "final_fixes".into();
            (d.final_ci, d.final_ci_since, d.final_ci_fix) = ("fixing".into(), String::new(), String::new());
        })
        .ok_or("The Delivery record couldn't be saved.")?;
        stall(state, &back, "ci_missing", vec![], None, None);
        return Ok(format!("\nThe ready {} doesn't have the CI fix `{fix}`, so Loft can't follow its CI: the Delivery stalled.", final_tag(d)));
    }
    // Exhaustive like `follow_ci`'s: what stalls a ticket's CI stalls the ready PR's too.
    let grace = ci_grace(state, d);
    // No check yet counts from the later of the CI start and Loft's first sight of this head: a push moves the clock.
    let seen = head_seen(state, d, &head)?;
    let since = d.final_ci_since.as_str().max(seen.as_str());
    let ci = rerun_pending(d, ci_of(state, repo, &head, since, grace).await.map_err(|e| e.to_string())?, grace);
    if let Some(stuck) = queue_clock(state, d, &ci)? {
        return Ok(ci_queued_stall(state, d, &stuck, vec![]));
    }
    match ci {
        Ci::Running | Ci::Queued(_) => Ok(String::new()),
        Ci::Billing(runs) => billing_block(state, d, &runs, vec![]).await,
        Ci::Infra(runs) => infra_failed(state, d, &runs, &head, vec![]).await,
        ci @ (Ci::Green | Ci::Absent | Ci::NoneRan) => {
            let why = match ci {
                Ci::Green => format!("its CI is green on `{}`", short(&head)),
                Ci::NoneRan => format!("no CI ran on `{}`, though the repo has workflows", short(&head)),
                _ => "the repo runs no CI on its branch".to_string(),
            };
            if d.final_rounds > 0 {
                let _ = crate::github::request(state, reqwest::Method::DELETE, &format!("/repos/{repo}/issues/{}/labels/changes-requested", d.pr.unwrap_or_default()), None).await;
            }
            // Said on the PR and the card, like a ticket's: with CI mode `at the end` it's the only CI check.
            let said = if matches!(ci, Ci::NoneRan) { no_ci_ran(state, d, &[], &head, grace).await? } else { String::new() };
            // The done summary says what it spent, all of it.
            let runs = read_minutes(state, d).await;
            update(state, repo, spec, |d| {
                (d.final_ci, d.final_ci_since, d.final_ci_fix) = (String::new(), String::new(), String::new());
                d.infra = None;
                if let Some(runs) = runs {
                    d.actions_runs = runs;
                }
            })
            .ok_or("The Delivery record couldn't be saved.")?;
            done(state, repo, spec);
            Ok(format!("{said}\nThe ready {}: {why}, so the user is told it can be merged.", final_tag(d)))
        }
        Ci::Red(runs, statuses, logs) => {
            let (names, log) = failure_of(state, repo, &runs, &statuses, &logs).await;
            ready_ci_failed(state, d, &head, &names, &log).await
        }
    }
}

/// [`follow_ready_ci`] for a reply: its lines, empty when nothing changed. A GitHub error is logged and counts
/// as nothing: the poller tries again.
pub(crate) async fn follow_ready_ci_or(state: &AppState, d: &Delivery) -> String {
    follow_ready_ci(state, d).await.unwrap_or_else(|e| {
        tracing::warn!("delivery {}#{}: CI of the ready PR: {e}", d.repo, d.spec);
        String::new()
    })
}

/// The CI of `d`'s ready PR failed on commit `head`: a final round for the Dev with the failure's log, counted
/// against `max_rounds` like the final Code Review's, and the last one waits for the user. The PR stays ready,
/// and Loft follows its CI again once the Dev submits the fix. The lines for the reply.
async fn ready_ci_failed(state: &AppState, d: &Delivery, head: &str, names: &[String], log: &str) -> Result<String, String> {
    let limit = max_rounds(state, &d);
    let (pr, what) = (d.pr.unwrap_or_default(), final_tag(d));
    let checks = names.iter().map(|x| format!("`{x}`")).collect::<Vec<_>>().join(", ");
    let body = format!("**CI** failed on `{}`, the newest commit of the ready {}: {checks}.", short(head), pr_name(d));
    let posted = match crate::github::request(state, reqwest::Method::POST, &format!("/repos/{}/issues/{pr}/comments", d.repo), Some(json!({ "body": body }))).await {
        Ok(_) => label_issue(state, &d.repo, pr, "changes-requested").await.err().map(|e| format!(" Posted on #{pr}, but {e}.")).unwrap_or_default(),
        Err(e) => format!(" Couldn't post it on #{pr}: {e}."),
    };
    let dev = state.db.get_agent(&d.dev).ok().flatten().or_else(|| builder(state, d, &d.dev));
    let rounds = d.final_rounds + 1;
    let stuck = rounds >= limit || dev.is_none();
    let notes = format!("The CI failed on `{}`, the newest commit of the {} `{}`, after Loft marked the {} ready. Failed: {checks}.\n\n{log}", short(head), branch_name(d), d.branch, pr_name(d));
    let d = update(state, &d.repo, d.spec, |d| {
        d.final_rounds = rounds;
        d.state = if stuck { "needs_human" } else { "final_fixes" }.into();
        (d.final_ci, d.final_ci_since, d.final_ci_fix) = ("fixing".into(), String::new(), String::new());
        d.last_notes = notes.clone();
        if let Some(dev) = &dev {
            d.dev = dev.id.clone();
        }
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    let Some(dev) = dev.filter(|_| !stuck) else {
        let why = needs_human(state, &d, None, rounds, &notes).await;
        let because = if rounds >= limit { format!("That's round {rounds} of changes on it") } else { "Nobody can fix it: the team has no Dev and the agent that planned it is gone".to_string() };
        return Ok(format!("\nThe CI failed on the ready {what} ({checks}).{posted} {because}, so it waits for the user now{why}."));
    };
    crate::agents::wake_on_ticket(state, &dev.id, &ticket_key(&d, None), true, fixes_brief(state, &d), wake_for(&d, Step::FinalFixes { round: rounds }));
    Ok(format!("\nThe CI failed on the ready {what} ({checks}).{posted} {} is fixing it in a final round ({rounds} of {limit}), and Loft follows the CI again after.", dev.name))
}

/// Follows the CI of every running Delivery's tickets that wait for it, and of every ready PR, on a tick of its
/// own: a ticket closes, or goes back to the Dev, within a minute of its CI finishing, without waiting for the
/// PR card's poll or spending an agent's run.
pub async fn ci_poller(state: AppState) {
    let mut tick = tokio::time::interval(CI_EVERY);
    // A hosted machine wakes from sleep with ticks missed: one look then, not one per missed tick.
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    crate::github::as_source("delivery", async {
        loop {
            tick.tick().await;
            follow_all(&state).await;
        }
    })
    .await
}

/// One tick of `ci_poller`.
pub(crate) async fn follow_all(state: &AppState) {
    // First: what ended with its PR has no wait, stall or CI left to follow.
    settle_ended_prs(state).await;
    wake_closed_waits(state).await;
    // The quiet restart stalls GitHub kept from resuming at start-up.
    let quiet = state.db.deliveries_in_state("stalled").unwrap_or_default().into_iter().filter(quiet_restart).map(|d| (d.repo, d.spec)).collect();
    resume_after_restart(state, quiet).await;
    for d in state.db.deliveries_in_state("running").unwrap_or_default() {
        if d.local || !d.tickets.iter().any(waits_for_ci) {
            continue;
        }
        let _held = state.publish_locks.of(&d.repo).lock_owned().await;
        // Read again under the lock: a submit or a review may have changed it.
        let Some(d) = state.db.get_delivery(&d.repo, d.spec).ok().flatten() else { continue };
        match follow_ci(state, &d).await {
            Ok(line) if !line.is_empty() => tracing::info!("delivery {}#{}: {}", d.repo, d.spec, line.trim()),
            Ok(_) => {}
            Err(e) if e.starts_with("GitHub paused") => {}
            Err(e) => tracing::warn!("delivery {}#{}: CI: {e}", d.repo, d.spec),
        }
    }
    for d in state.db.deliveries_in_state("ready").unwrap_or_default() {
        if !follows_ready_ci(&d) {
            continue;
        }
        let _held = state.publish_locks.of(&d.repo).lock_owned().await;
        let Some(d) = state.db.get_delivery(&d.repo, d.spec).ok().flatten() else { continue };
        match follow_ready_ci(state, &d).await {
            Ok(line) if !line.is_empty() => tracing::info!("delivery {}#{}: {}", d.repo, d.spec, line.trim()),
            Ok(_) => {}
            Err(e) if e.starts_with("GitHub paused") => {}
            Err(e) => tracing::warn!("delivery {}#{}: CI of the ready PR: {e}", d.repo, d.spec),
        }
    }
    follow_minutes(state).await;
}

/// The states of a Delivery in work, besides a ready one that follows its PR's CI (see [`counts_minutes`]).
const IN_WORK: [&str; 6] = ["running", "stalled", "paused", "final_review", "final_fixes", "needs_human"];

/// Whether the poller reads the Actions minutes of `d`'s branch: a Delivery on GitHub in work. A done one stays
/// `ready` after its PR merges, so it's left out: `follow_ready_ci` made its last read when it was done.
fn counts_minutes(d: &Delivery) -> bool {
    !d.local && !d.branch.is_empty() && (IN_WORK.contains(&d.state.as_str()) || follows_ready_ci(d))
}

/// The Actions minutes of `d`'s branch now (see [`crate::actions::of_branch`]), or None when they didn't change
/// or GitHub couldn't say: the next read tries again.
async fn read_minutes(state: &AppState, d: &Delivery) -> Option<std::collections::BTreeMap<String, crate::actions::RunMinutes>> {
    state.rt.lock().unwrap().actions_read.insert(format!("{}#{}", d.repo, d.spec), std::time::Instant::now());
    match crate::actions::of_branch(state, &d.repo, &d.branch, &d.created_at, &d.actions_runs).await {
        Ok(runs) => Some(runs).filter(|r| *r != d.actions_runs),
        Err(e) => {
            tracing::warn!("delivery {}#{}: Actions minutes: {e}", d.repo, d.spec);
            None
        }
    }
}

/// Reads the Actions minutes of each Delivery that counts them and wasn't read in the last `ACTIONS_EVERY`, and
/// saves the ones that changed.
async fn follow_minutes(state: &AppState) {
    let in_work = IN_WORK.iter().chain(&["ready"]).flat_map(|s| state.db.deliveries_in_state(s).unwrap_or_default());
    for d in in_work.filter(counts_minutes) {
        let due = state.rt.lock().unwrap().actions_read.get(&format!("{}#{}", d.repo, d.spec)).is_none_or(|at| at.elapsed() >= ACTIONS_EVERY);
        if !due {
            continue;
        }
        let Some(runs) = read_minutes(state, &d).await else { continue };
        let _held = state.publish_locks.of(&d.repo).lock_owned().await;
        update(state, &d.repo, d.spec, |d| d.actions_runs = runs);
    }
}

/// The mirror's catch-up: closes the tickets whose close failed after they passed, then moves the Dev of a
/// running Delivery on when it builds nothing (a start that failed).
pub(crate) async fn retry(state: &AppState, repo: &str) {
    let _held = state.publish_locks.of(repo).lock_owned().await;
    clear_closed_blockers(state, repo).await;
    for d in state.db.deliveries_in(repo, "running").unwrap_or_default() {
        for t in d.tickets.iter().filter(|t| t.state == "closing") {
            match finish(state, &d, t.number).await {
                Ok(line) => tracing::info!("delivery {repo}#{}: {}", d.spec, line.trim()),
                Err(e) => tracing::warn!("delivery {repo}#{}: {e}", d.spec),
            }
        }
        let d = state.db.get_delivery(repo, d.spec).ok().flatten().unwrap_or(d);
        let waits = |s: &str| d.tickets.iter().any(|t| t.state == s);
        let fix_due = d.tickets.iter().any(|t| t.state == "changes" && !building(&d, builder_id(&d, t)));
        let in_review = d.tickets.iter().filter(|t| t.state == "review").count();
        let next_due = lead_of(state, &d).is_none() && !waits("started") && !waits("needs_human") && in_review <= 1 && next_ticket(state, &d).is_some();
        if fix_due || next_due {
            let line = advance(state, repo, d.spec).await;
            tracing::info!("delivery {repo}#{}: {}", d.spec, line.trim());
        }
    }
}

/// Why a Delivery that isn't stalled or paused can't be resumed.
fn not_resumable(d: &Delivery) -> String {
    let what = subject(d);
    match d.state.as_str() {
        "planned" => format!("{what} hasn't started: Start delivery starts it."),
        "running" | "final_review" | "final_fixes" => format!("{what} isn't stalled or paused: an agent is working on its step, so there's nothing to resume."),
        _ => format!("{what} is done: every review passed, so there's nothing to resume."),
    }
}

/// Resume's first look at what was done while the Delivery stalled: its tickets closed by hand (on GitHub,
/// or Loft issues done or cancelled in a plan kept in Loft) are marked closed. The Delivery as it is now,
/// and those tickets. The caller holds the repo's publish lock.
async fn reconcile(state: &AppState, d: &Delivery) -> Result<(Delivery, Vec<i64>), String> {
    let open: Vec<i64> = d.tickets.iter().filter(|t| t.state != "closed" && (d.local || t.repo.is_empty())).map(|t| t.number).collect();
    let mut closed = vec![];
    if open.is_empty() {
        return Ok((d.clone(), closed));
    }
    if d.local {
        for t in d.tickets.iter().filter(|t| open.contains(&t.number)) {
            if let Ok(Some(x)) = state.db.get_task(&t.id)
                && matches!(x.status.as_str(), "done" | "cancelled")
            {
                closed.push(t.number);
            }
        }
    } else if d.standalone {
        let i = crate::github::get(state, &format!("/repos/{}/issues/{}", d.repo, d.spec)).await.map_err(|e| format!("couldn't read #{} on GitHub: {e}", d.spec))?;
        if i["state"] == "closed" {
            closed.push(d.spec);
        }
    } else {
        let subs = crate::github::get(state, &format!("/repos/{}/issues/{}/sub_issues?per_page=100", d.repo, d.spec)).await.map_err(|e| format!("couldn't read spec #{}'s tickets on GitHub: {e}", d.spec))?;
        // A sub-issue in another repo closes through the blocker poll ([`clear_closed_blockers`]).
        let own = |x: &&Value| crate::planning::repo_of(x, &d.repo).eq_ignore_ascii_case(&d.repo);
        closed = subs.as_array().into_iter().flatten().filter(own).filter(|x| x["state"] == "closed").filter_map(|x| x["number"].as_i64()).filter(|n| open.contains(n)).collect();
    }
    if closed.is_empty() {
        return Ok((d.clone(), closed));
    }
    let d = update(state, &d.repo, d.spec, |d| {
        for n in &closed {
            if let Some(t) = d.ticket_mut(*n) {
                t.state = "closed".into();
            }
        }
        if d.current.is_some_and(|n| closed.contains(&n)) {
            d.current = None;
        }
    })
    .ok_or("the Delivery record couldn't be saved")?;
    Ok((d, closed))
}

/// Whether a commit message carries `trailer` (`Refs #41`, not `Refs #410`).
fn has_trailer(message: &str, trailer: &str) -> bool {
    message.match_indices(trailer).any(|(i, _)| !message[i + trailer.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

/// The commits on the Delivery's branch whose message carries `trailer`, pushed after the newest of `known`
/// (the last submit's commits): "`abc1234` Subject" each, oldest first. Read on GitHub, or for a plan kept
/// in Loft in the project's own repo.
async fn branch_commits(state: &AppState, d: &Delivery, trailer: &str, known: &[String]) -> Result<Vec<String>, String> {
    let list: Vec<(String, String)> = if d.local {
        // Each repo's branch in turn: its commits are newest first, and the trailer tells the tickets apart.
        let mut all = vec![];
        // A repo with no base has no spec branch yet: none of its tickets started.
        for (r, _) in repos_of(d).into_iter().filter(|(_, base)| !base.is_empty()) {
            let dir = repo_dir(state, &d.project, &r)?;
            let log = git(&dir, &["log", "-n", "200", "--format=%H%x1f%B%x1e", &format!("refs/heads/{}", d.branch)]).await?;
            all.extend(log.split('\x1e').filter_map(|c| c.trim().split_once('\x1f').map(|(sha, m)| (sha.to_string(), m.to_string()))));
        }
        all
    } else {
        let v = crate::github::get(state, &format!("/repos/{}/commits?sha={}&per_page=100", d.repo, d.branch)).await.map_err(|e| e.to_string())?;
        v.as_array().into_iter().flatten().filter_map(|c| Some((c["sha"].as_str()?.to_string(), c["commit"]["message"].as_str().unwrap_or("").to_string()))).collect()
    };
    let known = |sha: &str| {
        let sha = sha.to_lowercase();
        known.iter().any(|k| !k.is_empty() && (sha.starts_with(k.as_str()) || k.starts_with(&sha)))
    };
    // Newest first: back to the last submit.
    let mut found: Vec<String> = list.iter().take_while(|(sha, _)| !known(sha)).filter(|(_, m)| has_trailer(m, trailer)).map(|(sha, m)| format!("`{}` {}", short(sha), m.lines().next().unwrap_or("").trim())).collect();
    found.reverse();
    Ok(found)
}

/// The "this is a resume" section a Resume wake adds to the role brief: why the step stopped (`stopped`, a
/// clause), and what's already done.
fn resume_section(stopped: &str, done: &[String]) -> String {
    let done = done.iter().map(|l| format!("\n- {l}")).collect::<String>();
    format!("\n\nThis is a resume: {stopped}, and the user pressed Resume. Pick the work up where it stopped instead of starting over.{done}")
}

/// What a Resume wake to the Dev on ticket `t` says is done: its commits found on the branch, and its
/// changes rounds.
async fn build_done(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> Vec<String> {
    let mut done = vec![];
    if t.rounds > 0 {
        let at = if d.local { "its Loft issue".to_string() } else { format!("the {}", pr_name(d)) };
        let last = t.commits.iter().map(|c| format!("`{}`", short(c))).collect::<Vec<_>>().join(", ");
        done.push(format!("Its reviewers asked for changes {} time(s); their notes are on {at}. You last submitted {last}.", t.rounds));
    }
    let since = if t.commits.is_empty() { "" } else { " since then" };
    done.push(match branch_commits(state, d, &refs(d, t), &t.commits).await {
        Ok(c) if c.is_empty() => format!("No commit with `{}` is on the {} `{}`{since} yet.", refs(d, t), branch_name(d), d.branch),
        Ok(c) => format!("Already on the {} `{}`{since}, with `{}`: {}. Check them, finish what's missing, then submit all the ticket's commits.", branch_name(d), d.branch, refs(d, t), c.join(", ")),
        Err(e) => format!("Loft couldn't read the {} ({e}): check what's already on it yourself.", branch_name(d)),
    });
    done
}

/// The Dev brief for the final Code Review's fixes, for a Resume: the Code reviewer's notes are on the spec
/// PR (or the spec's Loft issue), since Loft doesn't keep them.
fn fixes_brief(state: &AppState, d: &Delivery) -> String {
    let limit = max_rounds(state, &d);
    // None yet after a Resume on a final review that waited for the user: its rounds start over.
    let rounds = if d.final_rounds > 0 { format!(" (round {} of {limit})", d.final_rounds) } else { String::new() };
    if d.final_ci == "fixing" {
        let notes = if d.last_notes.trim().is_empty() { String::new() } else { format!("\n\n{}", d.last_notes.trim()) };
        return format!(
            "[Loft Delivery: {about}] This is not a message from the user. You are the Dev on this Delivery: the CI failed on the {pname} https://github.com/{repo}/pull/{pr} after Loft marked it ready, so this is a final round of changes{rounds}, like one from the final Code Review.{notes}\n\n\
             Fix it on the {bname} `{branch}` with new commits, each ending with `Refs #{spec}`. {push} Then call `mcp__loft__submit_ticket` with {pr} and the new commits, oldest first. The PR stays ready; Loft follows its CI again until it's green.\n{own}",
            about = subject(d),
            pname = pr_name(d),
            repo = d.repo,
            pr = d.pr.unwrap_or_default(),
            bname = branch_name(d),
            branch = d.branch,
            spec = d.spec,
            own = own_rules("build and check the work"),
        push = one_push(state, d, None),
        );
    }
    if d.local {
        return format!(
            "[Loft Delivery: {about}] This is not a message from the user. You are the Dev on this Delivery: fix what the Code reviewer asked for on the spec branch `{branch}`{rounds}. Its notes are its last note on the spec's Loft issue {spec_id}.\n\
             Fix them on that branch with new commits, each ending with `Refs {spec_id}`. {push} Then call `mcp__loft__submit_ticket` with \"{spec_id}\" and the new commits, oldest first.\n{own}",
            about = subject(d),
            branch = d.branch,
            spec_id = d.spec_id,
            own = own_rules("build and check the work"),
        push = one_push(state, d, None),
        );
    }
    let pr = d.pr.unwrap_or_default();
    format!(
        "[Loft Delivery: {about}] This is not a message from the user. You are the Dev on this Delivery: fix what the Code reviewer asked for on the {pname} https://github.com/{repo}/pull/{pr}{rounds}. Its notes are its last comment there.\n\
         Fix them on the {bname} `{branch}` with new commits, each ending with `Refs #{spec}`. {push} Then call `mcp__loft__submit_ticket` with {pr} and the new commits, oldest first.\n{own}",
        about = subject(d),
        pname = pr_name(d),
        repo = d.repo,
        bname = branch_name(d),
        branch = d.branch,
        spec = d.spec,
        own = own_rules("build and check the work"),
        push = one_push(state, d, None),
    )
}

/// The agent building the Delivery's tickets: its Dev, or whoever builds them now when it's gone.
fn dev_of(state: &AppState, d: &Delivery, agent: &str) -> Result<crate::db::Agent, String> {
    state.db.get_agent(agent).ok().flatten().or_else(|| builder(state, d, &d.dev)).ok_or_else(|| "Nothing was resumed: the team has no Dev and the agent that planned the spec is gone.".to_string())
}

/// Whether a ticket of `d`, or its final review, waits for the user after too many changes rounds: Resume
/// gives it a fresh set of rounds.
pub(crate) fn waits_for_user(d: &Delivery) -> bool {
    d.state == "needs_human" || (d.state == "running" && d.tickets.iter().any(|t| t.state == "needs_human"))
}

/// Whether the Loft issue `t` is the one blocked by `d`'s ticket (or final review) waiting for the user: its
/// Needs you item offers Resume.
pub(crate) fn blocked_by_rounds(d: &Delivery, t: &crate::db::Task) -> bool {
    if !waits_for_user(d) {
        return false;
    }
    let ticket = d.tickets.iter().find(|x| x.state == "needs_human");
    if d.local {
        return t.id == if d.state == "needs_human" { d.spec_id.as_str() } else { ticket.map_or("", |x| x.id.as_str()) };
    }
    let n = if d.state == "needs_human" { Some(d.spec) } else { ticket.map(|x| x.number) };
    t.github.as_ref().is_some_and(|g| g.repo.eq_ignore_ascii_case(&d.repo) && Some(g.number) == n)
}

/// Takes label `name` off issue or PR #n; one that's gone already is fine.
pub(crate) async fn unlabel_issue(state: &AppState, slug: &str, n: i64, name: &str) -> Result<(), String> {
    match crate::github::request(state, reqwest::Method::DELETE, &format!("/repos/{slug}/issues/{n}/labels/{name}"), None).await {
        Err(e) if !crate::github::is_gone(&e) => Err(format!("couldn't take `{name}` off #{n}: {e}")),
        _ => Ok(()),
    }
}

/// The ticket's (with None the spec's, or the standalone ticket's) Loft issue goes back to in progress, if
/// `needs_human` blocked it.
fn unblock(state: &AppState, d: &Delivery, t: Option<&DeliveryTicket>) {
    let limit = max_rounds(state, &d);
    if let Some(mut x) = loft_issue(state, d, t).filter(|x| x.status == "blocked") {
        x.error.clear();
        crate::tasks::set_status(state, &mut x, "in_progress", "user", Some(&format!("Resumed by you: a fresh {limit} rounds of changes")));
    }
}

/// Resume on a ticket or final review waiting for the user after too many changes rounds, once they looked
/// at it: its rounds start over, `needs-human` comes off the ticket (or the spec PR), its Loft issue is
/// unblocked, and the Dev is woken with the last changes notes. The ticket is built again (the Delivery goes
/// back to its final fixes), and the Delivery carries on as usual. A ticket closed by hand meanwhile is
/// marked closed, and the next one starts. The line saying what it did.
async fn resume_needs_human(state: &AppState, d: Delivery) -> Result<String, String> {
    let limit = max_rounds(state, &d);
    let (d, closed) = reconcile(state, &d).await.map_err(|e| format!("Nothing was resumed: {e}."))?;
    let (repo, spec) = (d.repo.clone(), d.spec);
    // The ticket waiting for the user, or with None the final review.
    let waiting = if d.state == "needs_human" { Some(None) } else { d.tickets.iter().find(|t| t.state == "needs_human").cloned().map(Some) };
    let Some(t) = waiting else {
        // Its ticket was closed by hand meanwhile: on to the next one.
        let names = closed.iter().filter_map(|n| d.ticket(*n)).map(|t| tag(&d, t)).collect::<Vec<_>>().join(", ");
        let line = if !d.tickets.is_empty() && d.tickets.iter().all(|t| t.state == "closed") {
            crate::planning::after_tickets(state, &d).await.unwrap_or_else(|e| Some(format!("\nBut {e}: Loft tries again on its next poll."))).unwrap_or_default()
        } else {
            advance(state, &repo, spec).await
        };
        return Ok(format!("Resumed {}. Closed by hand meanwhile, so marked closed: {names}.{}", subject(&d), line.replace('\n', " ").trim_end()));
    };
    let dev = dev_of(state, &d, t.as_ref().map_or(&d.dev, |t| builder_id(&d, t)))?;
    let what = t.as_ref().map_or_else(|| final_tag(&d), |t| tag(&d, t));
    let rounds = t.as_ref().map_or(d.final_rounds, |t| t.rounds);
    // A ticket resumes with its own notes; `last_notes` is the Delivery's latest, whichever ticket it was on.
    let notes = t.as_ref().map_or(&d.last_notes, |t| &t.notes).trim().to_string();
    let saved = update(state, &repo, spec, |d| {
        match &t {
            Some(t) => {
                if let Some(t) = d.ticket_mut(t.number) {
                    (t.rounds, t.state) = (0, "started".into());
                    t.verdicts.clear();
                    t.ci_since.clear();
                }
                d.current = Some(t.number);
            }
            None => (d.final_rounds, d.state) = (0, "final_fixes".into()),
        }
        d.dev = dev.id.clone();
    })
    .ok_or("Nothing was resumed: the Delivery record couldn't be saved.")?;
    let unlabelled = if d.local {
        String::new()
    } else {
        let on = t.as_ref().map_or(d.pr.unwrap_or(d.spec), |t| t.number);
        unlabel_issue(state, &repo, on, "needs-human").await.err().map(|e| format!(" But Loft {e}.")).unwrap_or_default()
    };
    unblock(state, &d, t.as_ref());

    // The brief: the role's, the resume section, and the notes that asked for the last changes.
    let at = match (&t, d.local) {
        (Some(t), true) => format!("its Loft issue {}", t.id),
        (None, true) => format!("the spec's Loft issue {}", d.spec_id),
        _ => format!("the {} https://github.com/{repo}/pull/{}", pr_name(&d), d.pr.unwrap_or_default()),
    };
    let stopped = format!("{what} waited for the user after {rounds} rounds of changes; they looked at it, so it gets a fresh {limit} rounds");
    let notes = if t.is_none() && d.final_ci == "fixing" {
        // The CI fixes brief carries the failure and its log.
        String::new()
    } else if notes.is_empty() {
        format!("\n\nLoft doesn't have the last notes asking for changes: read them on {at}.")
    } else {
        format!("\n\nThe last notes asking for changes, also on {at}:\n\n{notes}")
    };
    let line = match &t {
        Some(t) => {
            let done = build_done(state, &d, t).await;
            let t = saved.ticket(t.number).expect("just saved");
            let brief = format!("{}{}{notes}", dev_brief(state, &saved, t).await, resume_section(&stopped, &done));
            crate::agents::resume_on_ticket(state, &dev.id, &ticket_key(&saved, Some(t.number)), brief, wake_for(&saved, Step::Build { ticket: t.number, round: 0 }));
            format!(" {} is fixing {what} again, with a fresh {limit} rounds of changes.", dev.name)
        }
        None => {
            let brief = format!("{}{}{notes}", fixes_brief(state, &saved), resume_section(&stopped, &[]));
            crate::agents::resume_on_ticket(state, &dev.id, &ticket_key(&saved, None), brief, wake_for(&saved, Step::FinalFixes { round: 0 }));
            if saved.final_ci == "fixing" {
                format!(" {} is fixing the CI of the ready PR, with a fresh {limit} rounds of changes; then Loft follows the CI again.", dev.name)
            } else {
                format!(" {} is fixing what the final Code Review found, with a fresh {limit} rounds of changes; then the Code reviewer looks again.", dev.name)
            }
        }
    };
    Ok(format!("Resumed {}.{line}{unlabelled}", subject(&saved)))
}

/// Resume on a stalled or paused Delivery. It first reconciles what was done meanwhile (tickets closed by hand), then
/// wakes only the role its step waits on, with its role brief and a "this is a resume" section: the Dev for a
/// ticket being built or the final fixes, the reviewers whose verdict is still pending, the Code reviewer for
/// the final review, or the next ticket's builder when nothing is in flight. The Delivery goes back to the
/// state it stalled or paused in, so a stall's Needs you item goes. A ticket or final review waiting for the user gets a fresh
/// set of rounds instead (`resume_needs_human`). Anything else is refused, saying why. The line saying what it
/// did.
pub async fn resume(state: &AppState, repo: &str, spec: i64) -> Result<String, String> {
    let _held = state.publish_locks.of(repo).lock_owned().await;
    let d = state.db.get_delivery(repo, spec).map_err(|e| e.to_string())?.ok_or_else(|| format!("Spec #{spec} on {repo} has no Delivery."))?;
    // The spec's Owner on GitHub, read now as Start reads it (the mirror may not have seen it yet). Someone else: their
    // Loft delivers it, until it comes back. Nobody (opened to the team): Loft's user becomes its Owner again, with its
    // open tickets, as Start does on a spec with no Owner. Only for one Resume could resume.
    let resumable = matches!(d.state.as_str(), "stalled" | "paused") || waits_for_user(&d);
    let again = |e: String| format!("Nothing was resumed: {e}. Resume tries again.");
    let owner = if resumable { owner_on_github(state, &d).await.map_err(again)? } else { Owner::Mine };
    if let Owner::Other(owner) = &owner {
        return Err(format!("Nothing was resumed: {} is delivered by @{owner}, its Owner on GitHub, so their Loft delivers it. To resume it here, take it over on the spec's page first (Take over).", subject(&d)));
    }
    let claimed = if let Owner::Nobody(login) = owner {
        let subs = spec_subs(state, repo, spec).await.map_err(again)?;
        claim_spec(state, repo, spec, &Claim { login, subs }).await.map_err(again)?;
        format!(" You are the Owner of spec #{spec} on GitHub now, so this Loft delivers it.")
    } else {
        String::new()
    };
    // Back from another Owner, or from the team: the tickets that pause freed are in play here again, so they're
    // `in-progress` again.
    let d = if d.state == "paused" && held(&d) {
        for t in d.tickets.iter().filter(|t| held_out(t)) {
            label_in_progress(state, &d, t.number).await.map_err(again)?;
        }
        update(state, repo, spec, |d| (d.taken_by, d.kept_label, d.opened) = (String::new(), vec![], false)).ok_or("Nothing was resumed: the Delivery record couldn't be saved.")?
    } else {
        d
    };
    resume_held(state, repo, spec, d, &mut vec![]).await.map(|line| line + &claimed)
}

/// [`resume`] of `d`, read under the repo's publish lock, which the caller holds. The tickets whose step it woke
/// again go in `resumed`, also when it fails part way.
async fn resume_held(state: &AppState, repo: &str, spec: i64, d: Delivery, resumed: &mut Vec<i64>) -> Result<String, String> {
    // Paused by a new Owner while stalled or waiting for the user ([`owner_lost`]): back to that, and resumed as such.
    let back = |d: &Delivery| {
        let mut b = d.clone();
        b.unstall();
        b
    };
    let d = if d.state == "paused" && (!d.stall_reason.is_empty() || waits_for_user(&back(&d))) {
        update(state, repo, spec, |d| if d.stall_reason.is_empty() { d.unstall() } else { d.state = "stalled".into() }).ok_or("Nothing was resumed: the Delivery record couldn't be saved.")?
    } else {
        d
    };
    if d.state == "stalled" && crate::db::ci_stall(&d.stall_reason) {
        return resume_ci(state, d).await;
    }
    if waits_for_user(&d) {
        return resume_needs_human(state, d).await;
    }
    let stalled = match d.state.as_str() {
        "stalled" => format!("the Delivery stalled because {}", stall_why(&d.stall_reason, &d.stall_resets_at)),
        "paused" => "the user paused the Delivery, and Loft stopped the work on its step".to_string(),
        _ => return Err(not_resumable(&d)),
    };
    let (d, closed) = reconcile(state, &d).await.map_err(|e| format!("Nothing was resumed: {e}."))?;
    let closed = match closed.as_slice() {
        [] => String::new(),
        ns => format!(" Closed by hand meanwhile, so marked closed: {}.", ns.iter().filter_map(|n| d.ticket(*n)).map(|t| tag(&d, t)).collect::<Vec<_>>().join(", ")),
    };
    let unstall = |f: &dyn Fn(&mut Delivery)| {
        update(state, repo, spec, |d| {
            d.unstall();
            f(d);
        })
        .ok_or("Nothing was resumed: the Delivery record couldn't be saved.")
    };
    let line = match d.resume_to.as_str() {
        "final_review" => {
            let cr = team_role(state, &d, "code_reviewer").ok_or("Nothing was resumed: the team has no Code reviewer any more, so nobody can do the final review.")?;
            let d = unstall(&|_| {})?;
            let brief = format!("{}{}", final_brief(state, &d), resume_section(&stalled, &[]));
            crate::agents::resume_on_ticket(state, &cr.id, &ticket_key(&d, None), brief, wake_for(&d, Step::FinalReview { round: d.final_rounds }));
            format!(" {} (Code reviewer) is doing the final review again.", cr.name)
        }
        "final_fixes" => {
            let dev = dev_of(state, &d, &d.dev)?;
            let trailer = if d.local { format!("Refs {}", d.spec_id) } else { format!("Refs #{}", d.spec) };
            let found = match branch_commits(state, &d, &trailer, &[]).await {
                Ok(c) if c.is_empty() => format!("No commit with `{trailer}` is on the {} yet.", branch_name(&d)),
                Ok(c) => format!("On the {} with `{trailer}` (this round's fixes, or earlier rounds'): {}.", branch_name(&d), c.join(", ")),
                Err(e) => format!("Loft couldn't read the {} ({e}): check what's already on it yourself.", branch_name(&d)),
            };
            let d = unstall(&|d| d.dev = dev.id.clone())?;
            let brief = format!("{}{}", fixes_brief(state, &d), resume_section(&stalled, &[found]));
            crate::agents::resume_on_ticket(state, &dev.id, &ticket_key(&d, None), brief, wake_for(&d, Step::FinalFixes { round: d.final_rounds }));
            let what = if d.final_ci == "fixing" { "the CI of the ready PR" } else { "what the final Code Review found" };
            format!(" {} is fixing {what} again.", dev.name)
        }
        _ => {
            let inflight: Vec<DeliveryTicket> = d.tickets.iter().filter(|t| matches!(t.state.as_str(), "started" | "review" | "closing")).cloned().collect();
            // A stall on named tickets resumes those: the others' steps never stopped (or were resumed already).
            let stuck: Vec<&DeliveryTicket> = inflight.iter().filter(|t| d.state != "stalled" || d.stalled_on.is_empty() || d.stalled_on.contains(&t.number)).collect();
            let mut lines = String::new();
            for t in &stuck {
                lines += &resume_ticket(state, repo, spec, t, &stalled).await?;
                resumed.push(t.number);
            }
            if stuck.is_empty() && !inflight.is_empty() {
                // The tickets it stalled on aren't in flight any more (closed by hand meanwhile): the others never stopped.
                unstall(&|_| {})?;
                lines = format!(" Nobody needed waking: {} kept going.", list_of(&inflight.iter().map(|t| tag(&d, t)).collect::<Vec<_>>()));
            }
            if !inflight.is_empty() {
                lines
            } else {
                // Nothing in flight: the next ticket, or what comes after the last one.
                let d = unstall(&|_| {})?;
                if !d.tickets.is_empty() && d.tickets.iter().all(|t| t.state == "closed") {
                    crate::planning::after_tickets(state, &d).await.unwrap_or_else(|e| Some(format!("\nBut {e}: Loft tries again on its next poll."))).unwrap_or_default()
                } else {
                    advance(state, repo, spec).await
                }
            }
        }
    };
    Ok(format!("Resumed {}.{closed}{}", subject(&d), line.replace('\n', " ").trim_end()))
}

/// Resume on a Delivery stalled on its CI for something only the user can fix (a Billing block, or GitHub's
/// infrastructure failing twice), once they fixed it: Loft asks GitHub to re-run the failed jobs of those workflow
/// runs (no new push) and follows that CI again; failed so again, it stalls again. A CI queued too long has nothing
/// to re-run: Loft follows it again, and it stalls again if it's still queued `CI_QUEUE_MINUTES` later. No agent is woken for the CI,
/// since the stall stopped none: only a ticket whose step stalled meanwhile is resumed as usual. A re-run GitHub
/// refuses (one already re-run on GitHub, or a run too old to re-run) resumes it all the same, saying so: the CI is
/// followed again, and its old failed checks staying past the grace stall it again. The caller holds the repo's
/// publish lock. The line saying what it did.
async fn resume_ci(state: &AppState, d: Delivery) -> Result<String, String> {
    let (repo, spec) = (d.repo.clone(), d.spec);
    let (billing, queued) = (d.stall_reason == "billing", d.stall_reason == "ci_queued");
    let runs = if billing { d.billing.as_ref().map(|b| b.runs.clone()) } else if queued { None } else { d.infra.as_ref().map(|f| f.runs.clone()) }.unwrap_or_default();
    let refused = if queued { None } else { rerun_failed(state, &repo, &runs).await.err() };
    let stuck: Vec<DeliveryTicket> = d.tickets.iter().filter(|t| d.stalled_on.contains(&t.number) && matches!(t.state.as_str(), "started" | "review" | "closing") && !waits_for_ci(t)).cloned().collect();
    let saved = update(state, &repo, spec, |d| {
        d.unstall();
        if queued {
            d.ci_queued_since = crate::db::now();
        }
        let rerun_at = if billing { d.billing.as_mut().map(|b| &mut b.rerun_at) } else if queued { None } else { d.infra.as_mut().map(|f| &mut f.rerun_at) };
        if let Some(at) = rerun_at {
            *at = crate::db::now();
        }
    })
    .ok_or("Nothing was resumed: the Delivery record couldn't be saved.")?;
    let again = if billing { "if GitHub still refuses them for billing" } else { "if they fail for GitHub's infrastructure again" };
    let rerun = match (runs.as_slice(), &refused) {
        _ if queued => format!(" Loft follows the CI again and gives its queued jobs another {CI_QUEUE_MINUTES} minutes to start; still queued then, it stalls again."),
        (_, Some(e)) => format!(" {e}. Loft follows the CI again all the same, in case the jobs were re-run on GitHub; {again} or nothing re-runs them, it stalls again."),
        ([], None) => " Loft found no workflow run to re-run: re-run the failed jobs on GitHub, and Loft follows the CI again.".to_string(),
        ([r], None) => format!(" Loft asked GitHub to re-run the failed jobs of workflow run {r} and follows the CI again; {again}, it stalls again."),
        (rs, None) => format!(" Loft asked GitHub to re-run the failed jobs of workflow runs {} and follows the CI again; {again}, it stalls again.", list_of(&rs.iter().map(i64::to_string).collect::<Vec<_>>())),
    };
    let mut lines = String::new();
    let stalled = if billing {
        "the Delivery stalled while GitHub Actions was blocked by billing, and this ticket's step stopped meanwhile"
    } else if queued {
        "the Delivery stalled while its CI sat queued without starting, and this ticket's step stopped meanwhile"
    } else {
        "the Delivery stalled while GitHub's infrastructure failed its CI, and this ticket's step stopped meanwhile"
    };
    for t in &stuck {
        lines += &resume_ticket(state, &repo, spec, t, stalled).await?;
    }
    let in_flight = saved.tickets.iter().any(|t| matches!(t.state.as_str(), "started" | "review" | "closing"));
    if saved.state == "running" && !in_flight {
        lines += &advance(state, &repo, spec).await;
    }
    Ok(format!("Resumed {}.{rerun}{}", subject(&saved), lines.replace('\n', " ").trim_end()))
}

/// Resume on one ticket of a stalled or paused Delivery that was in flight: wakes whoever its step waits on.
async fn resume_ticket(state: &AppState, repo: &str, spec: i64, t: &DeliveryTicket, stalled: &str) -> Result<String, String> {
    let d = state.db.get_delivery(repo, spec).map_err(|e| e.to_string())?.ok_or("Nothing was resumed: the Delivery record is gone.")?;
    let unstall = |f: &dyn Fn(&mut Delivery)| {
        update(state, repo, spec, |d| {
            d.unstall();
            f(d);
        })
        .ok_or("Nothing was resumed: the Delivery record couldn't be saved.")
    };
    let t = d.ticket(t.number).cloned().unwrap_or_else(|| t.clone());
    let line = if t.state == "started" {
                let dev = dev_of(state, &d, builder_id(&d, &t))?;
                let done = build_done(state, &d, &t).await;
                let d = unstall(&|d| d.dev = dev.id.clone())?;
                let brief = format!("{}{}", dev_brief(state, &d, &t).await, resume_section(stalled, &done));
                crate::agents::resume_on_ticket(state, &dev.id, &ticket_key(&d, Some(t.number)), brief, wake_for(&d, Step::Build { ticket: t.number, round: t.rounds }));
                format!(" {} is building {} again.", dev.name, tag(&d, &t))
    } else if t.state == "review" {
                let pending: Vec<&str> = crate::project_settings::REVIEWER_ROLES.iter().map(|(r, _)| *r).filter(|r| t.verdicts.get(*r).is_some_and(|v| v == "pending")).collect();
                let reviewers = pending
                    .iter()
                    .map(|r| reviewer(state, &d, &t, r).map(|a| (*r, a)).ok_or_else(|| format!("Nothing was resumed: {} waits for a {} verdict, and the team has no {0} any more.", tag(&d, &t), crate::planning::role_label(r))))
                    .collect::<Result<Vec<_>, _>>()?;
                let d = unstall(&|d| {
                    if let Some(t) = d.ticket_mut(t.number) {
                        t.reviewers.extend(reviewers.iter().map(|(r, a)| (r.to_string(), a.id.clone())));
                    }
                })?;
                if reviewers.is_empty() && t.verdicts.get("ci").is_some_and(|v| v != "pass") {
                    // Every reviewer passed it: its CI may be done by now, else Loft keeps following it.
                    follow_ci_or(state, &d, &format!(" {} waits for its CI.", tag(&d, &t))).await
                } else if reviewers.is_empty() {
                    // Every verdict is in: it only had to close.
                    finish(state, &d, t.number).await?
                } else {
                    let passed: Vec<&str> = t.verdicts.iter().filter(|(_, v)| *v == "pass").map(|(r, _)| crate::planning::role_label(r)).collect();
                    let done = if passed.is_empty() { vec![] } else { vec![format!("Verdicts already in: {} passed it.", passed.join(" and "))] };
                    for (role, a) in &reviewers {
                        let brief = format!("{}{}", review_brief(state, &d, &t, role).await, resume_section(stalled, &done));
                        crate::agents::resume_on_ticket(state, &a.id, &ticket_key(&d, Some(t.number)), brief, wake_for(&d, Step::Review { ticket: t.number, role: role.to_string(), round: t.rounds }));
                    }
                    let names = reviewers.iter().map(|(r, a)| format!("{} ({})", a.name, crate::planning::role_label(r))).collect::<Vec<_>>().join(" and ");
                    format!(" {names} {} reviewing {} again.", if reviewers.len() > 1 { "are" } else { "is" }, tag(&d, &t))
                }
    } else {
                let d = unstall(&|_| {})?;
                finish(state, &d, t.number).await?
    };
    Ok(line)
}

/// `POST /api/issues/{id}/resume-delivery`: Resume on the Delivery card of a spec's or standalone ticket's
/// issue (its Loft issue, in a plan kept in Loft). The Delivery as the card shows it, and what Resume did.
pub async fn resume_from_issue(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let d = delivery_of_issue(&state, &id)?;
    let message = resume(&state, &d.repo, d.spec).await.map_err(bad)?;
    card_reply(&state, &d, message)
}

/// The Delivery of a spec's or standalone ticket's issue `id` (its Loft issue, kept in Loft).
fn delivery_of_issue(state: &AppState, id: &str) -> Result<Delivery, crate::api::ApiError> {
    let t = state.db.get_task(id)?.ok_or_else(not_found)?;
    delivery_of_task(state, &t).ok_or_else(|| bad("This issue has no Delivery."))
}

/// The Delivery of issue `t`: on GitHub by its number, or kept in Loft by its Loft issue id.
/// One kept in Loft stays its Delivery after the issue is published to GitHub.
fn delivery_of_task(state: &AppState, t: &crate::db::Task) -> Option<Delivery> {
    let github = t.github.as_ref().and_then(|g| state.db.get_delivery(&g.repo, g.number).ok().flatten().filter(|d| !d.local));
    github.or_else(|| local_of_issue(state, &t.id))
}

/// A Delivery card button's answer: the Delivery as the card shows it now, and what the button did.
fn card_reply(state: &AppState, d: &Delivery, message: String) -> ApiResult<Value> {
    let mut v = delivery_json(state, &state.db.get_delivery(&d.repo, d.spec)?.ok_or_else(not_found)?);
    v["ok"] = json!(true);
    v["message"] = json!(message);
    Ok(Json(v))
}

/// Whether the user can pause `d`: an agent should be working on its step (building tickets, the final review
/// or its fixes), and no ticket waits for the user.
fn pausable(d: &Delivery) -> bool {
    matches!(d.state.as_str(), "running" | "final_review" | "final_fixes") && !waits_for_user(d)
}

/// Why a Delivery the user can't pause can't be.
fn not_pausable(d: &Delivery) -> String {
    let what = subject(d);
    match d.state.as_str() {
        "planned" => format!("{what} hasn't started, so there's nothing to pause."),
        "paused" => format!("{what} is already paused: Resume carries it on."),
        "stalled" => format!("{what} is stalled: no agent is working on it, so there's nothing to pause. Resume carries it on."),
        _ if waits_for_user(d) => format!("{what} waits for you after too many changes rounds, so no agent is working on it. Resume gives it a fresh set of rounds."),
        _ => format!("{what} is done: every review passed, so there's nothing to pause."),
    }
}

/// Pause on a running Delivery (its final review and fixes included): it's marked paused, keeping the state
/// to go back to, then each run working on one of its steps is stopped the way the agent's Stop does, and
/// its Delivery wakes still queued are dropped. That stop doesn't stall it, and while paused it starts no
/// ticket, takes no Delivery call and sends no wake, until Resume. Anything else is refused, saying why.
/// The line saying what it did.
pub async fn pause(state: &AppState, repo: &str, spec: i64) -> Result<String, String> {
    let _held = state.publish_locks.of(repo).lock_owned().await;
    let d = state.db.get_delivery(repo, spec).map_err(|e| e.to_string())?.ok_or_else(|| format!("Spec #{spec} on {repo} has no Delivery."))?;
    if !pausable(&d) {
        return Err(not_pausable(&d));
    }
    // Paused first: the stopped runs' ends then find nothing to stall.
    let d = update(state, repo, spec, |d| d.resume_to = std::mem::replace(&mut d.state, "paused".into())).ok_or("Nothing was paused: the Delivery record couldn't be saved.")?;
    tracing::info!("delivery {repo}#{spec}: paused");
    let (stopped, dropped) = drop_wakes(state, &d);
    stop_runs(state, &stopped, "Run stopped: the user paused its Delivery.");
    let names = |ids: &[String]| ids.iter().map(|id| state.db.get_agent(id).ok().flatten().map_or_else(|| id.clone(), |a| a.name)).collect::<Vec<_>>().join(" and ");
    let mut line = format!("Paused {}.", subject(&d));
    if !stopped.is_empty() {
        line += &format!(" Stopped the run of {}.", names(&stopped));
    }
    if !dropped.is_empty() {
        line += &format!(" Dropped the Delivery wake queued for {}.", names(&dropped));
    }
    Ok(format!("{line} Loft sends no more wakes until you resume it."))
}

/// The states of a Delivery under way that losing its spec's Owner pauses ([`pause_if_owner_lost`]).
const OWNER_PAUSES: [&str; 5] = ["running", "stalled", "final_review", "final_fixes", "needs_human"];

/// Why Loft's user doesn't deliver a spec any more (ADR 0008).
enum Lost {
    /// Someone else is its Owner (this login): their Loft delivers it.
    To(String),
    /// It has no Owner: it's open to the team, and whoever starts it first becomes its Owner.
    Opened,
}

/// Why Loft's user (`me`, None while it isn't known) doesn't deliver `d`'s spec any more, by its Owner as mirrored:
/// someone else's, or nobody's (open to the team; known without the user). None while it's the user's, for a plan kept
/// in Loft and a standalone ticket.
fn lost_owner(state: &AppState, d: &Delivery, me: Option<&str>) -> Option<Lost> {
    if d.local || d.standalone {
        return None;
    }
    let owner = delivery_task(state, d)?.owner.trim().to_string();
    if owner.is_empty() {
        return Some(Lost::Opened);
    }
    (!owner.eq_ignore_ascii_case(me?)).then_some(Lost::To(owner))
}

/// Whether `d` is paused because its spec lost its Owner ([`owner_lost`], [`paused_owner_lost`]): its tickets were freed.
fn held(d: &Delivery) -> bool {
    !d.taken_by.is_empty() || d.opened
}

/// On the mirror's poll of `repo`: each Delivery under way here ([`OWNER_PAUSES`]) whose spec, as mirrored, now has
/// someone else as its Owner, since their Loft delivers it (ADR 0008), or no Owner, since it's open to the team and
/// another Loft may claim it, is paused. As Pause does, the runs working on its steps stop and its Delivery wakes still
/// queued are dropped; its open tickets lose `in-progress`, so the new Owner's Start (or the team's) can hand them out;
/// and the spec's thread says who took it over, or that it was opened to the team. Its commits stay on the spec branch.
/// A stalled one, or one waiting for the user, keeps that to go back to on Resume. A planned one is left as it is (its
/// page shows the mirrored Owner). Someone else's Owner is compared only while Loft's user is known. The caller holds the
/// repo's publish lock.
/// One the user paused is held the same way ([`paused_owner_lost`]): it stays paused as it was, its tickets freed. One
/// held so earlier whose tickets kept `in-progress` (GitHub failed to take it off) tries again, while the spec still
/// isn't the user's.
pub(crate) async fn pause_if_owner_lost(state: &AppState, repo: &str) {
    let here = |d: &Delivery| !d.local && !d.standalone && d.repo.eq_ignore_ascii_case(repo);
    let ours: Vec<Delivery> = OWNER_PAUSES.iter().flat_map(|s| state.db.deliveries_in_state(s).unwrap_or_default()).filter(here).collect();
    let (fresh, kept): (Vec<Delivery>, Vec<Delivery>) = state.db.deliveries_in_state("paused").unwrap_or_default().into_iter().filter(|d| here(d) && (!held(d) || !d.kept_label.is_empty())).partition(|d| !held(d));
    // Loft's user is read (once per token) only when a Delivery here has someone as its spec's Owner to compare.
    let owned = ours.iter().chain(&fresh).chain(&kept).any(|d| delivery_task(state, d).is_some_and(|t| !t.owner.trim().is_empty()));
    let me = if owned { crate::planning::login(state).await.ok() } else { None };
    for d in ours {
        if let Some(lost) = lost_owner(state, &d, me.as_deref()) {
            owner_lost(state, d, &lost).await;
        }
    }
    for d in fresh {
        if let Some(lost) = lost_owner(state, &d, me.as_deref()) {
            paused_owner_lost(state, d, &lost).await;
        }
    }
    for d in kept {
        if let Some(lost) = lost_owner(state, &d, me.as_deref()) {
            unlabel_kept(state, d, &lost).await;
        }
    }
}

/// The tickets `d` handed out and didn't close: the ones it labelled `in-progress`.
fn held_out(t: &DeliveryTicket) -> bool {
    matches!(t.state.as_str(), "started" | "review" | "changes" | "closing" | "needs_human")
}

/// "it" or "them", for `n` tickets.
fn it_them(n: usize) -> &'static str {
    if n == 1 { "it" } else { "them" }
}

/// Takes `in-progress` off the tickets `d` freed (the spec isn't Loft's user's any more), the ones in `of`. The
/// ones GitHub failed for are kept in `kept_label`, for the next poll, with the first error.
async fn free_tickets(state: &AppState, d: &Delivery, of: &[i64]) -> (Vec<i64>, Vec<i64>, String) {
    let (mut freed, mut kept, mut why) = (vec![], vec![], String::new());
    for &n in of {
        match unlabel_issue(state, &d.repo, n, "in-progress").await {
            Ok(()) => freed.push(n),
            Err(e) => {
                tracing::warn!("delivery {}#{}: {e}", d.repo, d.spec);
                if why.is_empty() {
                    why = e;
                }
                kept.push(n);
            }
        }
    }
    let k = kept.clone();
    update(state, &d.repo, d.spec, |d| d.kept_label = k);
    (freed, kept, why)
}

/// "#41 and #42"
fn numbers(ns: &[i64]) -> String {
    list_of(&ns.iter().map(|n| format!("#{n}")).collect::<Vec<_>>())
}

/// What the spec's thread says of the tickets freed and kept by [`free_tickets`], with `who` the Lofts that can hand them
/// out now: the kept ones are named, so the user can take the label off by hand.
fn freed_line(freed: &[i64], kept: &[i64], why: &str, who: &str) -> String {
    let mut line = String::new();
    if !freed.is_empty() {
        line += &format!(" {} lost `in-progress`, so {who} can hand {} out.", numbers(freed), it_them(freed.len()));
    }
    if !kept.is_empty() {
        let has = if kept.len() == 1 { "has" } else { "have" };
        line += &format!(" {} still {has} `in-progress`: {why}. Loft tries again on its next polls, or take it off by hand so {who} can hand {} out.", numbers(kept), it_them(kept.len()));
    }
    line
}

/// [`pause_if_owner_lost`] of a held `d` whose tickets in `kept_label` kept `in-progress`: tried again, and the
/// spec's thread says so once they're all freed.
async fn unlabel_kept(state: &AppState, d: Delivery, lost: &Lost) {
    let (freed, kept, _) = free_tickets(state, &d, &d.kept_label).await;
    if freed.is_empty() || !kept.is_empty() {
        return;
    }
    let Some(t) = delivery_task(state, &d) else { return };
    let who = match lost {
        Lost::To(owner) => format!("@{owner}'s Loft"),
        Lost::Opened => "any Loft of the team".into(),
    };
    let text = format!("{} lost `in-progress` now, so {who} can hand {} out.", numbers(&freed), it_them(freed.len()));
    crate::tasks::log_status(state, &t, "loft", &text);
}

/// Why a Delivery paused because its spec lost its Owner is still held, while it is: someone else's (Resume is refused
/// until it comes back), or open to the team (Resume makes Loft's user its Owner again). Someone else's is read with
/// Loft's user as known already.
fn held_now(state: &AppState, d: &Delivery) -> Option<Lost> {
    if d.state != "paused" || !held(d) {
        return None;
    }
    lost_owner(state, d, crate::planning::known_login(state).as_deref())
}

/// What the spec's thread says first when `d`'s spec was lost so, and the stop line for the runs on its steps.
fn lost_lines(d: &Delivery, lost: &Lost) -> (String, String) {
    match lost {
        Lost::To(owner) => (
            format!("@{owner} took over {}: they are its Owner on GitHub now, so their Loft delivers it.", subject(d)),
            format!("Run stopped: @{owner} is now the Owner of spec #{}, so their Loft delivers it.", d.spec),
        ),
        Lost::Opened => (
            format!("Spec #{} was opened to the team: it has no Owner on GitHub now, so the first Loft of the team to start it becomes its Owner.", d.spec),
            format!("Run stopped: spec #{} has no Owner now, so it's open to the team.", d.spec),
        ),
    }
}

/// Who can hand out the tickets freed when `d`'s spec was lost so, and what Resume does then, for the spec's thread.
fn lost_after(lost: &Lost) -> (&'static str, &'static str) {
    match lost {
        Lost::To(_) => ("their Loft", "Resume carries it on here if the spec comes back to you."),
        Lost::Opened => ("any Loft of the team", "Resume (or Start delivery) makes you its Owner again and carries it on here."),
    }
}

/// [`pause_if_owner_lost`] of `d`, whose spec isn't Loft's user's any more (`lost`).
async fn owner_lost(state: &AppState, d: Delivery, lost: &Lost) {
    let was = d.state.clone();
    // Paused first: the stopped runs' ends then find nothing to stall. A stall keeps its reason and the state it goes
    // back to, so Resume resumes it as the stall it was.
    let paused = update(state, &d.repo, d.spec, |d| {
        if d.state == "stalled" {
            d.state = "paused".into();
        } else {
            d.resume_to = std::mem::replace(&mut d.state, "paused".into());
        }
        match lost {
            Lost::To(owner) => d.taken_by = owner.clone(),
            Lost::Opened => d.opened = true,
        }
        d.quiet = false;
    });
    let Some(d) = paused else { return };
    let (first, stop) = lost_lines(&d, lost);
    tracing::info!("delivery {}#{}: paused ({was}): {first}", d.repo, d.spec);
    let (stopped, _) = drop_wakes(state, &d);
    stop_runs(state, &stopped, &stop);
    let out: Vec<i64> = d.tickets.iter().filter(|t| held_out(t)).map(|t| t.number).collect();
    let (freed, kept, why) = free_tickets(state, &d, &out).await;
    let Some(t) = delivery_task(state, &d) else { return };
    let (who, then) = lost_after(lost);
    let freed = freed_line(&freed, &kept, &why, who);
    let text = format!("{first} Loft paused the Delivery here and stopped the work on its step; its commits stay on the {}.{freed} {then}", branch_name(&d));
    crate::tasks::log_status(state, &t, "loft", &text);
}

/// [`pause_if_owner_lost`] of `d`, which the user paused, whose spec isn't theirs any more (`lost`): it stays paused, with
/// the state it goes back to on Resume, and is held as [`owner_lost`] holds one (so Resume is refused while it's someone
/// else's, and claims it back while it's open to the team); its tickets lose `in-progress`, so another Loft can hand them out.
async fn paused_owner_lost(state: &AppState, d: Delivery, lost: &Lost) {
    let held = update(state, &d.repo, d.spec, |d| match lost {
        Lost::To(owner) => d.taken_by = owner.clone(),
        Lost::Opened => d.opened = true,
    });
    let Some(d) = held else { return };
    let (first, _) = lost_lines(&d, lost);
    tracing::info!("delivery {}#{}: held (paused): {first}", d.repo, d.spec);
    let out: Vec<i64> = d.tickets.iter().filter(|t| held_out(t)).map(|t| t.number).collect();
    let (freed, kept, why) = free_tickets(state, &d, &out).await;
    let Some(t) = delivery_task(state, &d) else { return };
    let (who, then) = lost_after(lost);
    let freed = freed_line(&freed, &kept, &why, who);
    let text = format!("{first} The Delivery here was paused already and stays paused; its commits stay on the {}.{freed} {then}", branch_name(&d));
    crate::tasks::log_status(state, &t, "loft", &text);
}

/// Stops the runs of `agents` the way the agent's Stop does, denying their pending permissions with `why`.
fn stop_runs(state: &AppState, agents: &[String], why: &str) {
    for id in agents {
        for p in state.db.list_permissions(Some(id)).unwrap_or_default().into_iter().filter(|p| p.status == "pending") {
            let _ = crate::agents::decide(state, &p.id, "deny", None, Some(why.into()), None);
        }
        crate::agents::stop(state, id);
    }
}

/// Pause's hold on the agents' runs, a settled Delivery's too: forgets the steps of `d` that runs are working on, and drops its wakes
/// still queued (their prompts too). The agents whose run to stop, and those whose queued wake was dropped.
fn drop_wakes(state: &AppState, d: &Delivery) -> (Vec<String>, Vec<String>) {
    let of_d = |w: &Wake| w.repo == d.repo && w.spec == d.spec;
    let mut rt = state.rt.lock().unwrap();
    let rt = &mut *rt;
    let mut stopped = vec![];
    for (id, ws) in rt.delivery_running.iter_mut() {
        if ws.iter().any(of_d) {
            ws.retain(|w| !of_d(w));
            stopped.push(id.clone());
        }
    }
    let mut dropped = vec![];
    for (id, ws) in rt.delivery_queued.iter_mut() {
        if !ws.iter().any(|(w, _)| of_d(w)) {
            continue;
        }
        for (_, prompt) in ws.iter().filter(|(w, _)| of_d(w)) {
            if let (Some(p), Some(q)) = (prompt, rt.queued.get_mut(id))
                && let Some(i) = q.iter().position(|x| x == p)
            {
                q.remove(i);
            }
        }
        ws.retain(|(w, _)| !of_d(w));
        if ws.is_empty() {
            // No queued wake left to start a new ticket.
            rt.fresh_before.remove(id);
        }
        dropped.push(id.clone());
    }
    rt.queued.retain(|_, q| !q.is_empty());
    rt.delivery_queued.retain(|_, ws| !ws.is_empty());
    rt.delivery_running.retain(|_, ws| !ws.is_empty());
    stopped.sort();
    dropped.sort();
    (stopped, dropped)
}

/// `POST /api/issues/{id}/pause-delivery`: Pause on the Delivery card of a spec's or standalone ticket's issue
/// (its Loft issue, in a plan kept in Loft). The Delivery as the card shows it, and what Pause did.
pub async fn pause_from_issue(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let d = delivery_of_issue(&state, &id)?;
    let message = pause(&state, &d.repo, d.spec).await.map_err(bad)?;
    card_reply(&state, &d, message)
}

/// `POST /api/deliveries/resume` with `{ repo, spec }`: the "Delivery stalled" Needs you item's Resume.
pub async fn resume_route(State(state): State<AppState>, Json(w): Json<Which>) -> ApiResult<Value> {
    let message = resume(&state, &w.repo, w.spec).await.map_err(bad)?;
    Ok(Json(json!({ "ok": true, "message": message })))
}

/// `POST /api/issues/{id}/start-delivery`: "Start delivery" on a standalone ticket's Loft issue. Makes its
/// Delivery the first time (only for an open `ready-for-agent` issue that isn't a spec's ticket), then
/// starts it like the end-of-planning card does: its branch, its draft PR with `Closes #N`, and the Dev.
pub async fn start_from_issue(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    start_issue(&state, &id, None).await
}

#[derive(serde::Deserialize)]
pub struct StartIssueQuery {
    group: Option<String>,
}

/// The route of [`start_from_issue`], with `?group=` the group the user picked to deliver it when agents of more than
/// one group work in its project and nobody planned it ([`start_choices`]).
pub async fn start_from_issue_route(State(state): State<AppState>, Path(id): Path<String>, axum::extract::Query(q): axum::extract::Query<StartIssueQuery>) -> ApiResult<Value> {
    start_issue(&state, &id, q.group.as_deref()).await
}

async fn start_issue(state: &AppState, id: &str, group: Option<&str>) -> ApiResult<Value> {
    let t = state.db.get_task(id)?.ok_or_else(not_found)?;
    // Asked before anything is made for it: the spec branch and PR, or a standalone ticket's record.
    let choices = start_choices(state, &state.db.list_agents()?, &t);
    if !choices.is_empty() && !group.is_some_and(|g| choices.iter().any(|c| c == g.trim())) {
        let what = if t.labels.iter().any(|l| l.eq_ignore_ascii_case("spec")) { "this spec" } else { "this ticket" };
        return Err(bad(match group {
            Some(g) => format!("The Delivery didn't start: {} isn't one of the groups that work in {} ({}).", g.trim(), t.project.trim(), list_of(&choices)),
            // Only a client that doesn't ask sends none: the iPhone app, or an older page.
            None => format!("{} Start it from its page in Loft on the web, which asks which one.", pick_group(what, &t.project, &choices)),
        }));
    }
    let state = state.clone();
    // A Loft issue's Delivery stays kept in Loft once the issue is published: no second one on GitHub.
    let Some(g) = t.github.clone().filter(|_| local_of_issue(&state, &t.id).is_none()) else {
        return start_loft_issue(&state, &t, group).await;
    };
    let (repo, n) = (g.repo.clone(), g.number);
    if t.labels.iter().any(|l| l.eq_ignore_ascii_case("spec")) {
        return start_spec(&state, &t, &repo, n, group).await;
    }
    if let Some(d) = of_ticket(&state, &repo, n).filter(|d| !d.standalone) {
        return Err(bad(format!("#{n} is a ticket of spec #{}: start the spec's Delivery from the spec's page.", d.spec)));
    }
    if t.parent_id.is_some() {
        return Err(bad(format!("#{n} is part of a spec: its tickets go through the spec's Delivery, not one of their own.")));
    }
    if matches!(state.db.get_delivery(&repo, n), Ok(None)) {
        let i = crate::github::get(&state, &format!("/repos/{repo}/issues/{n}")).await.map_err(|e| bad(format!("Couldn't read #{n} on {repo}: {e}")))?;
        let ticket = i.get("pull_request").is_none() && i["labels"].as_array().into_iter().flatten().any(|l| l["name"] == "ready-for-agent");
        if !ticket || i["state"] != "open" {
            return Err(bad(format!("#{n} isn't an open ticket (an issue labelled `ready-for-agent`), so it has no Delivery.")));
        }
        if i["parent_issue_url"].is_string() {
            return Err(bad(format!("#{n} is part of a spec on GitHub: its tickets go through the spec's Delivery, not one of their own.")));
        }
        let planner = if t.created_by != "user" { t.created_by.as_str() } else { "" };
        record_standalone(&state, &repo, n, i["title"].as_str().unwrap_or(&t.title), &t.project, planner);
    }
    let s = start(&state, &repo, n, "", None, group).await.map_err(bad)?;
    // The Delivery as the card shows it, like Pause and Resume answer, with who started it.
    let mut v = delivery_json(&state, &state.db.get_delivery(&repo, n)?.ok_or_else(not_found)?);
    v["ok"] = json!(true);
    v["duplicate"] = json!(s.already);
    v["ticket"] = json!(n);
    v["agent_id"] = json!(s.agent.id);
    v["agent_name"] = json!(s.agent.name);
    Ok(Json(v))
}

/// Start delivery on a Loft issue, not on GitHub: a spec kept in Loft starts its Delivery, and a standalone
/// ticket (open, `ready-for-agent`, under no spec) gets one of its own, like a plan kept in Loft: a branch in
/// the project's own repo, the team's Dev and reviewers through Loft, and Merge in Loft.
async fn start_loft_issue(state: &AppState, t: &crate::db::Task, group: Option<&str>) -> ApiResult<Value> {
    let project = t.project.trim();
    if project.is_empty() {
        return Err(bad("Pick a project first: its Delivery runs in the project's own repo."));
    }
    let fresh = local_of_issue(state, &t.id).is_none();
    if fresh {
        if t.labels.iter().any(|l| l.eq_ignore_ascii_case("spec")) {
            return Err(bad("This spec has no Delivery yet: its tickets get one when they're published with publish_tickets."));
        }
        if t.parent_id.is_some() {
            return Err(bad("This ticket is part of a spec: its tickets go through the spec's Delivery, not one of their own."));
        }
        if t.state() != "open" || !t.labels.iter().any(|l| l == "ready-for-agent") {
            return Err(bad("This isn't an open ticket (an issue labelled `ready-for-agent`), so it has no Delivery."));
        }
        let planner = if t.created_by != "user" { t.created_by.as_str() } else { "" };
        let _held = state.publish_locks.of(&local_repo(project)).lock_owned().await;
        record_local_standalone(state, project, &t.id, &t.title, planner);
    }
    let d = local_of_issue(state, &t.id).ok_or("The Delivery record couldn't be saved.").map_err(bad)?;
    let s = match start(state, &d.repo, d.spec, "", None, group).await {
        Ok(s) => s,
        Err(e) => {
            // A refused first start leaves no record, so the card offers Start again only for what can start.
            if fresh {
                forget_unstarted(state, &d.repo, d.spec).await?;
            }
            return Err(bad(e));
        }
    };
    let mut v = delivery_json(state, &state.db.get_delivery(&d.repo, d.spec)?.ok_or_else(not_found)?);
    v["ok"] = json!(true);
    v["duplicate"] = json!(s.already);
    v["ticket"] = json!(s.ticket);
    v["agent_id"] = json!(s.agent.id);
    v["agent_name"] = json!(s.agent.name);
    Ok(Json(v))
}

/// Deletes the Delivery of spec #spec on `repo` if it still hasn't started, under the repo's publish lock, so a
/// Start that got in since keeps its record.
async fn forget_unstarted(state: &AppState, repo: &str, spec: i64) -> Result<(), crate::api::ApiError> {
    let _held = state.publish_locks.of(repo).lock_owned().await;
    // Under the Delivery's own lock too: an update in flight would save it back after the delete.
    locked(repo, spec, || -> Result<(), crate::api::ApiError> {
        if state.db.get_delivery(repo, spec)?.is_some_and(|d| d.state == "planned") {
            state.db.delete_delivery(repo, spec)?;
        }
        Ok(())
    })
}

/// Start delivery on spec #spec's Loft issue, for a spec published before this build or whose end-of-planning
/// card is gone. The first time (and while it hasn't started) Loft builds the Delivery from GitHub: the
/// spec's sub-issues are its tickets, with their blocking links; closed ones are done, and one labelled
/// `in-progress` or with an open PR of its own is built elsewhere, so it's never handed out. Then the spec
/// branch and draft spec PR, reused when there (a `spec/<N>-` PR from the repo itself, never a fork's), and
/// the first unblocked ticket on the team's Dev. A spec whose Owner on GitHub is someone else is refused (their
/// Loft delivers it), and one with no Owner becomes Loft's user's, with its open tickets, before a ticket goes out.
/// One paused here when its spec was opened to the team carries on as Resume does, which claims it the same way.
async fn start_spec(state: &AppState, t: &crate::db::Task, repo: &str, spec: i64, group: Option<&str>) -> ApiResult<Value> {
    if state.db.get_delivery(repo, spec)?.is_some_and(|d| d.state == "paused" && d.opened) {
        // Boxed: Resume's future is large, and every Start (the Lead's tool too) would carry it on its stack.
        let message = Box::pin(resume(state, repo, spec)).await.map_err(bad)?;
        let d = state.db.get_delivery(repo, spec)?.ok_or_else(not_found)?;
        let mut v = delivery_json(state, &d);
        (v["ok"], v["duplicate"], v["ticket"], v["message"]) = (json!(true), json!(false), json!(d.current.unwrap_or_default()), json!(message));
        return Ok(Json(v));
    }
    let planned = |d: &Delivery| d.state == "planned" && !d.local;
    let mut claim = None;
    // Refused before it is read again from GitHub: nothing changes while the spec's UI grill runs.
    if let Some(why) = state.db.get_delivery(repo, spec)?.filter(|d| d.state == "planned").and_then(|d| ui_grill_refusal(state, &d)) {
        return Err(bad(why));
    }
    if state.db.get_delivery(repo, spec)?.is_none_or(|d| planned(&d)) {
        let read = |path: String| async move { crate::github::get(state, &format!("/repos/{repo}{path}")).await.map_err(|e| bad(format!("Couldn't read spec #{spec} on {repo}: {e}"))) };
        let i = read(format!("/issues/{spec}")).await?;
        let is_spec = issue_has_label(&i, "spec");
        if !is_spec || i["state"] != "open" || i.get("pull_request").is_some() {
            return Err(bad(format!("#{spec} isn't an open spec on GitHub (an issue labelled `spec`), so it has no Delivery.")));
        }
        let owner = owner_of(state, &i).await.map_err(bad)?;
        if let Owner::Other(who) = &owner {
            return Err(bad(owned_elsewhere(spec, who)));
        }
        let subs = spec_subs(state, repo, spec).await.map_err(bad)?;
        if !subs.iter().any(|x| x["state"] == "open") {
            return Err(bad(format!("Spec #{spec} has no open sub-issue on GitHub, so there is no ticket to deliver.")));
        }
        // A sub-issue keeps its own repo: one in another repo is never built here (see `elsewhere_in`).
        let other = |x: &Value| Some(crate::planning::repo_of(x, repo)).filter(|r| !r.eq_ignore_ascii_case(repo));
        let numbers: Vec<i64> = subs.iter().filter(|x| other(x).is_none()).filter_map(|x| x["number"].as_i64()).collect();
        let mut blockers = std::collections::HashMap::new();
        for x in subs.iter().filter(|x| other(x).is_none()).filter(|x| x["issue_dependencies_summary"]["blocked_by"].as_i64().or(x["issue_dependencies_summary"]["total_blocked_by"].as_i64()).unwrap_or(0) > 0) {
            let n = x["number"].as_i64().unwrap_or_default();
            let v = read(format!("/issues/{n}/dependencies/blocked_by?per_page=100")).await?;
            let all = v.as_array().cloned().unwrap_or_default();
            let ours = |b: &Value| crate::planning::repo_of(b, repo).eq_ignore_ascii_case(repo);
            let by: Vec<i64> = all.iter().filter(|b| ours(b)).filter_map(|b| b["number"].as_i64()).filter(|b| numbers.contains(b) && *b != n).collect();
            // An open blocker anywhere else: the Delivery waits for it to close.
            let out: Vec<String> = all.iter().filter(|b| b["state"] != "closed" && !(ours(b) && b["number"].as_i64().is_some_and(|b| numbers.contains(&b)))).filter_map(|b| Some(blocker_name(&crate::planning::repo_of(b, repo), b["number"].as_i64()?))).collect();
            blockers.insert(n, (by, out));
        }
        let prs = own_open_prs(state, repo, spec).await.map_err(bad)?;
        let spec_pr = prs.iter().find(|p| closes_issue(p["body"].as_str().unwrap_or(""), spec) && p["head"]["ref"].as_str().is_some_and(|r| r.starts_with(&format!("spec/{spec}-"))));

        let title = i["title"].as_str().unwrap_or(&t.title).to_string();
        let planner = if t.created_by != "user" { t.created_by.as_str() } else { "" };
        let _held = state.publish_locks.of(repo).lock_owned().await;
        let branch = spec_pr.and_then(|p| p["head"]["ref"].as_str()).map_or_else(|| crate::planning::spec_branch(spec, &title), String::from);
        record_spec(state, repo, spec, &t.project, planner, &branch);
        update(state, repo, spec, |d| {
            if d.pr.is_none() {
                d.pr = spec_pr.and_then(|p| p["number"].as_i64());
            }
            if d.state != "planned" {
                return;
            }
            for x in &subs {
                let n = x["number"].as_i64().unwrap_or_default();
                let elsewhere = other(x).unwrap_or_default();
                let (state, skipped) = standing_on_github(x, repo, &prs);
                // Read for the spec repo's tickets only: another repo's ticket with the same number has none here.
                let (blocked_by, waiting_on) = if elsewhere.is_empty() { blockers.remove(&n).unwrap_or_default() } else { Default::default() };
                let title = x["title"].as_str().unwrap_or_default().to_string();
                let ui = x["labels"].as_array().into_iter().flatten().any(|l| l["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("ui")));
                match d.tickets.iter_mut().find(|k| k.number == n && k.repo.eq_ignore_ascii_case(&elsewhere)) {
                    Some(k) => {
                        (k.title, k.blocked_by, k.waiting_on, k.state, k.skipped) = (title, blocked_by, waiting_on, state.into(), skipped.unwrap_or_default());
                        k.ui |= ui;
                    }
                    None => d.tickets.push(DeliveryTicket { skipped: skipped.unwrap_or_default(), waiting_on, ui, repo: elsewhere, ..DeliveryTicket::new(n, title, blocked_by, state) }),
                }
            }
            // A ticket taken off the spec on GitHub isn't the Delivery's any more.
            d.tickets.retain(|k| subs.iter().any(|x| x["number"].as_i64() == Some(k.number) && other(x).unwrap_or_default().eq_ignore_ascii_case(&k.repo)));
        });
        if state.db.get_delivery(repo, spec)?.is_some_and(|d| d.pr.is_none()) {
            crate::planning::branch_and_pr(state, repo, spec, &title, "spec", None).await.map_err(|e| bad(format!("The Delivery didn't start: {e}.")))?;
        }
        if let Owner::Nobody(login) = owner {
            claim = Some(Claim { login, subs });
        }
    }
    let s = start(state, repo, spec, "", claim.as_ref(), group).await.map_err(bad)?;
    let mut v = delivery_json(state, &state.db.get_delivery(repo, spec)?.ok_or_else(not_found)?);
    v["ok"] = json!(true);
    v["duplicate"] = json!(s.already);
    v["ticket"] = json!(s.ticket);
    Ok(Json(v))
}

/// The open PRs of `repo` made from the repo itself, read for spec #spec's Start. Only those: a public repo's fork
/// PRs are anyone's, so one must never become the spec PR (agents would build and push to its head) nor mark a
/// ticket built elsewhere.
async fn own_open_prs(state: &AppState, repo: &str, spec: i64) -> Result<Vec<Value>, String> {
    let mut prs: Vec<Value> = vec![];
    for page in 1..=10 {
        let got = crate::github::get(state, &format!("/repos/{repo}/pulls?state=open&per_page=100&page={page}")).await.map_err(|e| format!("Couldn't read spec #{spec} on {repo}: {e}"))?;
        let got = got.as_array().cloned().unwrap_or_default();
        let last = got.len() < 100;
        prs.extend(got);
        if last {
            break;
        }
    }
    prs.retain(|p| p["head"]["repo"]["full_name"].as_str().is_some_and(|r| r.eq_ignore_ascii_case(repo)));
    Ok(prs)
}

/// What sub-issue `x` of a spec in `repo` is to its Delivery as GitHub has it now, with `prs` the repo's own open
/// PRs: "closed" (done), "elsewhere" with why (in another repo, labelled `in-progress` by another Loft's Delivery,
/// or with an open PR of its own: never handed out), or "open".
fn standing_on_github(x: &Value, repo: &str, prs: &[Value]) -> (&'static str, Option<String>) {
    if x["state"] != "open" {
        return ("closed", None);
    }
    let n = x["number"].as_i64().unwrap_or_default();
    let other = crate::planning::repo_of(x, repo);
    let own_pr = || {
        prs.iter()
            .find(|p| closes_issue(p["body"].as_str().unwrap_or(""), n) || p["head"]["ref"].as_str().is_some_and(|r| r.starts_with(&format!("ticket/{n}-"))))
            .and_then(|p| p["number"].as_i64())
    };
    let skipped = if !other.eq_ignore_ascii_case(repo) {
        Some(elsewhere_in(&other, n, repo))
    } else if issue_has_label(x, "in-progress") {
        Some("is labelled in-progress".to_string())
    } else {
        own_pr().map(|pr| format!("has its own open PR #{pr}"))
    };
    (if skipped.is_some() { "elsewhere" } else { "open" }, skipped)
}

/// Who delivers `d`'s spec by its Owner on GitHub, read now (ADR 0008). A plan kept in Loft and a standalone ticket
/// have no Owner to read: this Loft delivers them (`Mine`).
async fn owner_on_github(state: &AppState, d: &Delivery) -> Result<Owner, String> {
    if d.local || d.standalone {
        return Ok(Owner::Mine);
    }
    let i = crate::github::get(state, &format!("/repos/{}/issues/{}", d.repo, d.spec)).await.map_err(|e| format!("couldn't read the Owner of spec #{} on GitHub: {e}", d.spec))?;
    owner_of(state, &i).await
}

/// Who spec issue `i`, as GitHub has it now, says delivers it (ADR 0008): its Owner, the first assignee, against
/// Loft's user.
enum Owner {
    /// Loft's user: this Loft delivers it.
    Mine,
    /// No one: open to the team, and Loft's user (this login) becomes its Owner by starting it.
    Nobody(String),
    /// Someone else (this login): their Loft delivers it, and this one doesn't start it.
    Other(String),
}

async fn owner_of(state: &AppState, i: &Value) -> Result<Owner, String> {
    let me = crate::planning::login(state).await?;
    Ok(match i["assignees"].as_array().and_then(|a| a.first()).and_then(|a| a["login"].as_str()) {
        None | Some("") => Owner::Nobody(me),
        Some(o) if o.eq_ignore_ascii_case(&me) => Owner::Mine,
        Some(o) => Owner::Other(o.to_string()),
    })
}

/// Why Start refuses spec #spec, whose Owner on GitHub is `who`: their Loft delivers it.
fn owned_elsewhere(spec: i64, who: &str) -> String {
    format!("Spec #{spec} is delivered by @{who}: they are its Owner on GitHub, so their Loft delivers it. To deliver it from this Loft, take it over on the spec's page first (Take over).")
}

/// What Start claims on a spec with no Owner: Loft's user (`login`) and the spec's sub-issues as GitHub lists them
/// (`subs`).
pub struct Claim {
    login: String,
    subs: Vec<Value>,
}

/// Start on spec #spec, which has no Owner: Loft's user becomes the Owner of its open tickets in `repo` and then
/// of the spec, once [`start`] can't refuse any more, before its first ticket goes out. The spec last, so a write
/// that fails leaves it open and the next Start claims it all again.
async fn claim_spec(state: &AppState, repo: &str, spec: i64, c: &Claim) -> Result<(), String> {
    let login = c.login.as_str();
    let open = c.subs.iter().filter(|x| x["state"] == "open" && crate::planning::repo_of(x, repo).eq_ignore_ascii_case(repo)).filter_map(|x| x["number"].as_i64());
    for n in open.chain([spec]) {
        crate::mirror::write_owner(state, repo, n, login).await.map_err(|e| format!("Couldn't make {login} the Owner of #{n} on {repo}: {e}"))?;
    }
    Ok(())
}

/// `POST /api/issues/{id}/take-over`: Take over on the page of a spec someone else owns (ADR 0008). Read again on
/// GitHub first, Loft's user becomes the Owner of its open tickets in the spec's repo and then of the spec, as
/// [`claim_spec`] does; closed tickets stay as they are. Its page then offers Start delivery (Resume, on a Delivery
/// paused here when the spec went to someone else). One that is already the user's changes nothing (`already`).
/// `previous`: who delivered it until now (null when it had no Owner). `mockups_elsewhere`: see [`mockups_elsewhere`].
/// A user endpoint (ADR 0004): no MCP tool takes a spec over.
pub async fn take_over_from_issue(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let t = state.db.get_task(&id)?.ok_or_else(not_found)?;
    let Some(g) = t.github.clone().filter(|_| t.labels.iter().any(|l| l.eq_ignore_ascii_case("spec"))) else {
        return Err(bad("Only a spec on GitHub has an Owner to take over."));
    };
    let (repo, spec, st) = (g.repo.as_str(), g.number, &state);
    let read = |path: String| async move { crate::github::get(st, &format!("/repos/{repo}{path}")).await.map_err(|e| bad(format!("Couldn't read spec #{spec} on {repo}: {e}"))) };
    let i = read(format!("/issues/{spec}")).await?;
    let is_spec = issue_has_label(&i, "spec");
    if !is_spec || i["state"] != "open" || i.get("pull_request").is_some() {
        return Err(bad(format!("#{spec} isn't an open spec on GitHub (an issue labelled `spec`), so there's nothing to take over.")));
    }
    let me = crate::planning::login(&state).await.map_err(bad)?;
    let previous = match owner_of(&state, &i).await.map_err(bad)? {
        Owner::Mine => return Ok(Json(json!({ "ok": true, "already": true, "owner": me, "previous": null, "mockups_elsewhere": false, "message": format!("Spec #{spec} is already yours: this Loft delivers it.") }))),
        Owner::Nobody(_) => None,
        Owner::Other(who) => Some(who),
    };
    let subs = spec_subs(&state, repo, spec).await.map_err(bad)?;
    let open = subs.iter().filter(|x| x["state"] == "open" && crate::planning::repo_of(x, repo).eq_ignore_ascii_case(repo)).count();
    let kept = elsewhere_open(&subs, repo);
    claim_spec(&state, repo, spec, &Claim { login: me.clone(), subs }).await.map_err(bad)?;
    let elsewhere = mockups_elsewhere(&state, repo, spec, i["body"].as_str().unwrap_or(""));
    let tickets = match open {
        0 => String::new(),
        1 => " and its open ticket".into(),
        n => format!(" and its {n} open tickets"),
    };
    let from = previous.as_ref().map_or_else(String::new, |w| format!(" from @{w}"));
    let mockups = if elsewhere { " Its spec mockups stayed in the Loft that ran its UI grill: the Designer and the Dev get its UI section as text only." } else { "" };
    let message = format!("You took over spec #{spec}{from}: you are the Owner of the spec{tickets} on GitHub now, so this Loft delivers it.{}{mockups}", kept_owner(&kept));
    if let Some(t) = state.db.get_task(&id)? {
        crate::tasks::log_status(&state, &t, "user", &message);
    }
    Ok(Json(json!({ "ok": true, "already": false, "owner": me, "previous": previous, "mockups_elsewhere": elsewhere, "message": message })))
}

/// The open tickets among a spec's sub-issues `subs` that are in another repo than the spec's `repo`, as `owner/repo#N`:
/// Take over leaves their Owner as it is, as [`claim_spec`] does.
fn elsewhere_open(subs: &[Value], repo: &str) -> Vec<String> {
    subs.iter()
        .filter(|x| x["state"] == "open")
        .filter_map(|x| {
            let r = crate::planning::repo_of(x, repo);
            (!r.eq_ignore_ascii_case(repo)).then(|| format!("{r}#{}", x["number"]))
        })
        .collect()
}

/// What Take over says about the open tickets `kept` in other repos, whose Owner it doesn't change (empty for none).
fn kept_owner(kept: &[String]) -> String {
    match kept {
        [] => String::new(),
        [one] => format!(" {one} is in another repo, so it keeps its Owner."),
        many => format!(" {} are in other repos, so they keep their Owner.", list_of(many)),
    }
}

/// Whether spec #spec on `repo`, whose body is `body`, had a UI grill (its `## UI` section) whose spec mockups this Loft
/// doesn't have: the grill ran in another Loft, so its Designer and Dev here get the section in text only. A design
/// attached here with no mockups lacks none.
fn mockups_elsewhere(state: &AppState, repo: &str, spec: i64, body: &str) -> bool {
    let here = state.db.get_delivery(repo, spec).ok().flatten().and_then(|d| d.design).is_some_and(|g| g.mockups.iter().all(|m| std::path::Path::new(&g.dir).join(m).is_file()));
    crate::design::has_section(body) && !here
}

/// The end-of-planning card's Start reads spec #spec's tickets on GitHub again first, as Start on the spec's page
/// does: one closed since it was published counts as done, and one labelled `in-progress` (another Loft builds it)
/// or with an open PR of its own is built elsewhere, so it's never handed out. Its blockers stay as published. It
/// reads the spec's Owner too: refused when it's someone else, and when it has none, what [`start`] claims. For a
/// spec on GitHub whose Delivery hasn't started; the rest start as they are.
async fn reread_tickets(state: &AppState, repo: &str, spec: i64) -> Result<Option<Claim>, String> {
    if !state.db.get_delivery(repo, spec).map_err(|e| e.to_string())?.is_some_and(|d| d.state == "planned" && !d.local && !d.standalone) {
        return Ok(None);
    }
    let i = crate::github::get(state, &format!("/repos/{repo}/issues/{spec}")).await.map_err(|e| format!("Couldn't read spec #{spec} on {repo}: {e}"))?;
    let owner = owner_of(state, &i).await?;
    if let Owner::Other(who) = &owner {
        return Err(owned_elsewhere(spec, who));
    }
    let subs = spec_subs(state, repo, spec).await?;
    let prs = own_open_prs(state, repo, spec).await?;
    let _held = state.publish_locks.of(repo).lock_owned().await;
    update(state, repo, spec, |d| {
        if d.state != "planned" {
            return;
        }
        for x in &subs {
            let other = crate::planning::repo_of(x, repo);
            let elsewhere = if other.eq_ignore_ascii_case(repo) { "" } else { other.as_str() };
            let Some(k) = d.tickets.iter_mut().find(|k| Some(k.number) == x["number"].as_i64() && k.repo.eq_ignore_ascii_case(elsewhere)) else { continue };
            let (now, skipped) = standing_on_github(x, repo, &prs);
            (k.state, k.skipped) = (now.into(), skipped.unwrap_or_default());
        }
    });
    drop(_held);
    Ok(match owner {
        Owner::Nobody(login) => Some(Claim { login, subs }),
        _ => None,
    })
}

/// Why ticket #n of `other`, a sub-issue of a spec in `repo`, is never handed out: the Delivery builds and
/// checks its tickets in the spec's repo only. It counts as done once its issue closes.
fn elsewhere_in(other: &str, n: i64, repo: &str) -> String {
    format!("{} is in {other}, not the spec's repo {repo}: a Delivery builds tickets in its spec's repo only. Build it with its own PR there, or move it, then close it.", blocker_name(other, n))
}

/// Whether a PR body closes issue #n with a GitHub closing keyword: "Closes #n", "fixes: #n" and so on.
pub(crate) fn closes_issue(body: &str, n: i64) -> bool {
    const KEYWORDS: &[&str] = &["close", "closes", "closed", "fix", "fixes", "fixed", "resolve", "resolves", "resolved"];
    let body = body.to_lowercase();
    let at = format!("#{n}");
    body.match_indices(&at).any(|(i, _)| {
        let after = body[i + at.len()..].chars().next();
        let before = body[..i].trim_end().trim_end_matches(':').trim_end();
        let word = before.rsplit(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("");
        !after.is_some_and(|c| c.is_ascii_digit()) && KEYWORDS.contains(&word)
    })
}

/// A Delivery card's state line, `{ tone, text }`, or null before it started: the web and iOS cards show it as
/// is and only map its tone (running, ci, stalled, paused, needs_you, final or done) to a colour. Waiting for the
/// user (a ticket after too many change rounds, or the final review) wins over running. A running Delivery with no
/// agent at work and tickets waiting for CI says which, with the `ci` tone.
fn state_line(state: &AppState, d: &Delivery) -> Value {
    let stalled;
    let (tone, text) = match d.state.as_str() {
        "planned" => return Value::Null,
        "stalled" => {
            stalled = format!("Stalled: {}.", stall_why(&d.stall_reason, &d.stall_resets_at));
            ("stalled", stalled.as_str())
        }
        "paused" => match held_now(state, d) {
            Some(Lost::To(owner)) => {
                stalled = format!("Paused: @{owner} is the spec's Owner now, so their Loft delivers it.");
                ("paused", stalled.as_str())
            }
            Some(Lost::Opened) => ("paused", "Paused: the spec is open to the team, with no Owner on GitHub. Resume makes you its Owner and carries it on here."),
            None => ("paused", "Paused: Loft sends no wakes until you resume it."),
        },
        "needs_human" if d.final_ci == "fixing" => ("needs_you", "Needs you: too many rounds of changes for the CI of the ready PR."),
        "needs_human" => ("needs_you", "Needs you: too many rounds of changes in the final review."),
        "final_review" => ("final", "Final review: the Code reviewer is reviewing the whole PR."),
        "final_fixes" if d.final_ci == "fixing" => ("final", "Final round: the Dev is fixing the CI that failed on the ready PR."),
        "final_fixes" => ("final", "Final review: the Dev is fixing what the Code reviewer found."),
        _ if follows_ready_ci(d) => {
            let waiting = if ci_queued(d).is_some() { "CI queued, not started" } else { "Waiting for CI" };
            stalled = format!("{waiting} on the ready {}", final_tag(d));
            ("ci", stalled.as_str())
        }
        "ready" | "settled" if d.merge_closed => ("done", "Done: its spec PR merged."),
        "ready" | "settled" if reopenable(d) => ("done", "Done, but tickets published since are open: Reopen delivery builds them."),
        "ready" | "settled" | "merged" => ("done", "Done: every review passed."),
        _ if d.tickets.iter().any(|t| t.state == "needs_human") => ("needs_you", "Needs you: a ticket had too many rounds of changes."),
        _ => {
            // Waiting tickets say what they wait on; the Delivery still runs.
            let waits: Vec<String> = d.tickets.iter().filter(|t| t.state == "started" && !t.wait_for.is_empty()).map(|t| format!("{} is {}", tag(d, t), waiting_text(state, d, t))).collect();
            // No agent at work and only CI left on some tickets: the Delivery waits for CI. Clients add how long.
            let on_ci: Vec<String> = d.tickets.iter().filter(|t| waiting_for_ci(t)).map(|t| tag(d, t)).collect();
            let at_work = d.tickets.iter().any(|t| matches!(t.state.as_str(), "started" | "review" | "changes" | "closing") && !waiting_for_ci(t));
            if !on_ci.is_empty() && !at_work {
                let waiting = if ci_queued(d).is_some() { "CI queued, not started" } else { "Waiting for CI" };
                stalled = format!("{waiting} on {}", on_ci.join(", "));
                ("ci", stalled.as_str())
            } else if waits.is_empty() {
                ("running", "Running.")
            } else {
                stalled = format!("Running. {}", waits.join(" "));
                ("running", stalled.as_str())
            }
        }
    };
    json!({ "tone": tone, "text": text })
}

/// What an issue page shows of its Delivery: its state (with why it stalled, its state line, whether Pause and Resume apply, and
/// whether a ticket or its final review waits for the user), whether it started, who has it, its PR (and its checks page),
/// since when it waits for CI, the Actions minutes its branch spent so far (null for a plan kept in Loft), the workflow check's
/// warnings while it has some and isn't done, a line per ticket whose CI passed with none run although the repo has workflows,
/// and, for a spec, its tickets. A ticket waiting for CI has no agent on it: no Dev is shown as on it.
pub(crate) fn delivery_json(state: &AppState, d: &Delivery) -> Value {
    let on_ci = d.current.and_then(|n| d.ticket(n)).is_some_and(waiting_for_ci);
    let dev = state.db.get_agent(&d.dev).ok().flatten().filter(|_| !on_ci);
    let current = d.current.and_then(|n| d.ticket(n)).filter(|t| t.state != "needs_human" && !waiting_for_ci(t));
    let mut v = json!({
        "state": d.state,
        "stall_reason": (d.state == "stalled").then_some(d.stall_reason.as_str()),
        "stall_resets_at": (d.state == "stalled" && !d.stall_resets_at.is_empty()).then_some(d.stall_resets_at.as_str()),
        "billing_url": d.billing.as_ref().filter(|_| d.state == "stalled" && d.stall_reason == "billing").map(|b| b.url.as_str()),
        "state_line": state_line(state, d),
        "can_pause": pausable(d),
        "can_resume": (matches!(d.state.as_str(), "stalled" | "paused") || waits_for_user(d)) && !matches!(held_now(state, d), Some(Lost::To(_))),
        "can_reopen": can_reopen(state, d),
        "needs_human": d.state == "needs_human" || d.tickets.iter().any(|t| t.state == "needs_human"),
        "started": d.state != "planned",
        "under_way": under_way(d),
        "agent_id": dev.as_ref().map(|a| a.id.clone()),
        "agent_name": dev.as_ref().map(|a| a.name.clone()),
        "pr": d.pr,
        "checks_url": checks_url(d),
        "ci_since": delivery_ci_since(d),
        "actions_minutes": (!d.local && d.state != "planned").then(|| crate::actions::total(&d.actions_runs)),
        "actions_weighted": (!d.local && d.state != "planned").then(|| crate::actions::weighted_total(&d.actions_runs)),
        "draft_again": d.draft_again,
        "no_ci": no_ci_lines(d),
        "behind": tracked_pr(state, d).filter(|p| p.behind_by > 0 && p.state == "open").map(|p| json!({ "count": p.behind_by, "base": p.base_ref })),
    });
    // A spec or standalone ticket whose UI grill is running can't start yet: its cards say so in place of Start delivery.
    if d.state == "planned" {
        if let Some((id, name)) = grill_blocks_start(state, d) {
            v["ui_grill"] = json!({ "agent_id": id, "agent_name": name });
        }
    }
    // UI tickets that only wait for the design (the LoftFlow's Design step): the cards say so and, until its UI grill
    // starts, offer it on the project's Designer (`/grill-ui #N` in its chat: the cards offer it only on GitHub).
    // With no Designer to run the grill, nothing is said: Start delivery says why it can't start.
    let design = waiting_for_design(state, d);
    if !design.is_empty() && can_design(state, d) {
        let designer = if ui_grill(state, d).is_some() { None } else { agents_in_role(state, d, "designer").into_iter().find(|a| a.project.trim() == d.project.trim()) };
        v["design_wait"] = json!({ "tickets": design, "designer": designer.map(|a| json!({ "agent_id": a.id, "agent_name": a.name })) });
    }
    // The workflow check warns until the Delivery is done.
    if let Some(w) = d.workflows.as_ref().filter(|_| !matches!(d.state.as_str(), "ready" | "settled" | "merged")) {
        v["workflows"] = json!(w);
    }
    if !d.standalone {
        v["spec"] = json!(true);
        v["current"] = json!(current.map(|t| json!({ "number": t.number, "title": t.title })));
        v["tickets"] = tickets_json(state, d);
        v["waits_on"] = json!(waits_on(state, d));
        // Ready tickets nobody has yet, while the Lead hands them out.
        let waiting: Vec<i64> = if d.state == "running" && lead_of(state, d).is_some() { ready_tickets(state, d).iter().map(|t| t.number).collect() } else { vec![] };
        v["waiting_for_lead"] = json!(waiting);
        // A ticket after too many changes rounds waits on the user: no agent is running it.
        v["waiting_on_you"] = json!(d.tickets.iter().filter(|t| t.state == "needs_human").map(|t| t.number).collect::<Vec<_>>());
    }
    v
}

/// The LoftFlow step ticket `t` is in, as the Delivery card and Live work name it: "Design" for a UI ticket held
/// until its mockup is approved, "Build" while its Dev builds or fixes it, and while it's reviewed the roles of its
/// check step joined with " + " ("QA + Security"). None while it waits to start, after it, or once it's done.
pub(crate) fn ticket_step(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> Option<String> {
    fn role(r: &String) -> &str {
        match r.as_str() {
            "qa" => "QA",
            "security" => "Security",
            "designer" => "Designer",
            "code_reviewer" => "Code Review",
            "dev" => "Dev",
            other => other,
        }
    }
    match t.state.as_str() {
        "started" | "changes" => Some("Build".into()),
        "review" | "closing" => t.checks.get(t.step).filter(|rs| !rs.is_empty()).map(|rs| rs.iter().map(role).collect::<Vec<_>>().join(" + ")),
        "open" if waits_for_design(state, d, t) => Some("Design".into()),
        _ => None,
    }
}

/// The roles that check ticket `t`: those its submit fixed for the round, or before one, those the LoftFlow gives it now
/// (a role with a label only on a ticket that carries it). LoftFlow Live shows the others as skipped.
fn reviewing_roles(state: &AppState, d: &Delivery, t: &DeliveryTicket) -> Vec<String> {
    if !t.checks.is_empty() {
        return t.checks.concat();
    }
    // Only whether the team has an agent in the role: picking which one is for the submit.
    crate::loftflow::checks(state, &d.project)
        .into_iter()
        .flatten()
        .filter(|r| r.label.as_deref().is_none_or(|l| has_label(state, d, t, l)))
        .filter(|r| !agents_in_role(state, d, &r.role).is_empty())
        .map(|r| r.role)
        .collect()
}

/// A Delivery's tickets as its card shows them: state, blockers, the agent at work on one in play (none while only
/// its CI is left), what a waiting one waits on, and since when one waits for CI.
fn tickets_json(state: &AppState, d: &Delivery) -> Value {
    let agent = |t: &DeliveryTicket| state.db.get_agent(builder_id(d, t)).ok().flatten().filter(|_| matches!(t.state.as_str(), "started" | "review" | "changes" | "closing") && !waiting_for_ci(t));
    json!(d.tickets.iter().map(|t| json!({ "number": t.number, "title": t.title, "state": t.state, "skipped": t.skipped, "waiting_on": t.waiting_on, "agent_id": agent(t).map(|a| a.id), "agent_name": agent(t).map(|a| a.name), "waiting": (t.state == "started" && !t.wait_for.is_empty()).then(|| waiting_text(state, d, t)), "waiting_for_ci": waiting_for_ci(t), "ci_since": ci_since(t), "step": ticket_step(state, d, t), "rounds": t.rounds, "reviewers": reviewing_roles(state, d, t), "log": t.log })).collect::<Vec<_>>())
}

/// The open blockers outside `d`'s spec that its tickets wait on, each with the Delivery it belongs to
/// (null when it has none), so the user can start that one first: its project, and the groups its Start asks the
/// user to pick from ([`start_choices`]) when it asks.
fn waits_on(state: &AppState, d: &Delivery) -> Vec<Value> {
    let mut all: Vec<&String> = d.tickets.iter().filter(|t| t.state != "closed").flat_map(|t| &t.waiting_on).collect();
    all.dedup();
    if all.is_empty() {
        return vec![];
    }
    let others = state.db.all_deliveries().unwrap_or_default();
    let agents = state.db.list_agents().unwrap_or_default();
    all.iter()
        .map(|w| {
            let of = parse_blocker(w).and_then(|(repo, n)| others.iter().find(|o| o.repo.eq_ignore_ascii_case(repo) && o.ticket(n).is_some()));
            // `issue_id`: the spec's Loft issue, to start its Delivery from here.
            let issue = of.and_then(|o| state.db.task_of_issue(&o.repo, o.spec).ok().flatten());
            let delivery = of.map(|o| {
                let mut v = json!({ "repo": o.repo, "spec": o.spec, "project": o.project, "started": o.state != "planned", "issue_id": issue.as_ref().map(|t| t.id.clone()) });
                let groups = issue.as_ref().map(|t| start_choices(state, &agents, t)).unwrap_or_default();
                if !groups.is_empty() {
                    v["groups"] = json!(groups);
                }
                v
            });
            json!({ "blocker": w, "delivery": delivery })
        })
        .collect()
}

/// `GET /api/issues/{id}/delivery`: the Delivery of a standalone ticket's or a spec's Loft issue, for its
/// page: whether it started, who has it and its PR, and a spec's tickets. `null` when it has none, or for a Loft
/// issue whose project can't hold one, `started: false` with `cannot_start` saying why. An open spec on GitHub
/// also says who delivers it ([`spec_owner`]), with or without a Delivery here.
pub async fn issue_delivery(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let t = state.db.get_task(&id)?.ok_or_else(not_found)?;
    let owner = spec_owner(&state, &t).await;
    // The groups Start delivery asks the user to pick from, when it asks.
    let groups = start_choices(&state, &state.db.list_agents()?, &t);
    let groups = (!groups.is_empty()).then(|| json!({ "groups": groups }));
    let Some(d) = delivery_of_task(&state, &t) else {
        // A Loft issue whose project can't hold its Delivery says why up front, so the card offers no Start.
        if t.github.is_none()
            && !t.project.trim().is_empty()
            && let Err(why) = own_repo(&state, &t.project)
        {
            return Ok(Json(json!({ "state": "planned", "started": false, "agent_id": null, "agent_name": null, "pr": null, "cannot_start": format!("Start delivery can't run here: {why}.") })));
        }
        if owner.is_none() && groups.is_none() {
            return Ok(Json(Value::Null));
        }
        let mut v = json!({ "state": "planned", "started": false, "under_way": false, "agent_id": null, "agent_name": null, "pr": null });
        if t.labels.iter().any(|l| l.eq_ignore_ascii_case("spec")) {
            v["spec"] = json!(true);
        }
        for more in [owner, groups].into_iter().flatten() {
            set_fields(&mut v, more);
        }
        return Ok(Json(v));
    };
    let mut v = delivery_json(&state, &d);
    for more in [owner, groups].into_iter().flatten() {
        set_fields(&mut v, more);
    }
    Ok(Json(v))
}

/// `v` with `more`'s fields set on it.
fn set_fields(v: &mut Value, more: Value) {
    if let (Some(v), Value::Object(more)) = (v.as_object_mut(), more) {
        v.extend(more);
    }
}

/// Who delivers open spec `t` on GitHub, for its page (ADR 0008): `owner`, its Owner as mirrored (null when it has
/// none: open to the team), and `owner_is_you`, whether that's Loft's user. Outside the Owner's Loft, its tickets as
/// GitHub has them now, `github_tickets` (each `closed`, `in_progress` when labelled `in-progress`, or `open`, with
/// its `repo` when that isn't the spec's: Take over leaves its Owner as it is), or
/// `github_error` when they couldn't be read, and `mockups_elsewhere` ([`mockups_elsewhere`]) for Take over's
/// confirmation. None for any other issue, or while Loft's user isn't known.
async fn spec_owner(state: &AppState, t: &crate::db::Task) -> Option<Value> {
    let g = t.github.as_ref()?;
    if g.state != "open" || !t.labels.iter().any(|l| l.eq_ignore_ascii_case("spec")) {
        return None;
    }
    let me = crate::planning::login(state).await.ok()?;
    let owner = t.owner.trim();
    let mine = owner.eq_ignore_ascii_case(&me);
    let mut v = json!({ "owner": (!owner.is_empty()).then_some(owner), "owner_is_you": mine });
    if owner.is_empty() || mine {
        return Some(v);
    }
    // For Take over's confirmation to warn before anything changes.
    v["mockups_elsewhere"] = json!(mockups_elsewhere(state, &g.repo, g.number, &t.description));
    match spec_subs(state, &g.repo, g.number).await {
        Ok(subs) => {
            let tickets: Vec<Value> = subs
                .iter()
                .map(|x| {
                    let mut t = json!({ "number": x["number"], "title": x["title"], "state": if x["state"] != "open" { "closed" } else if issue_has_label(x, "in-progress") { "in_progress" } else { "open" } });
                    // One in another repo: Take over doesn't change its Owner.
                    let r = crate::planning::repo_of(x, &g.repo);
                    if !r.eq_ignore_ascii_case(&g.repo) {
                        t["repo"] = json!(r);
                    }
                    t
                })
                .collect();
            v["github_tickets"] = json!(tickets);
        }
        Err(e) => v["github_error"] = json!(e),
    }
    Some(v)
}

/// `GET /api/deliveries/summary`: every Delivery in one read, a spec's or a standalone ticket's (`standalone`), for
/// the Issues page's board: what `issue_delivery` shows, plus `repo` and `spec` (the ticket's number for a standalone
/// one, and `spec_id` for one kept in Loft) to tell which issue it belongs to, and each ticket's review verdicts (and
/// whether it is waiting for CI, since when). A standalone ticket's sends no tickets, like its own page: its card has none.
pub async fn summary_route(State(state): State<AppState>) -> ApiResult<Value> {
    let ds = state.db.all_deliveries()?;
    let out: Vec<Value> = ds
        .iter()
        .map(|d| {
            let mut v = delivery_json(&state, d);
            v["repo"] = json!(d.repo);
            v["spec"] = json!(d.spec);
            v["spec_id"] = json!(d.spec_id);
            v["local"] = json!(d.local);
            v["standalone"] = json!(d.standalone);
            match v["tickets"].as_array_mut() {
                Some(tickets) => {
                    for (t, j) in d.tickets.iter().zip(tickets) {
                        j["id"] = json!(t.id);
                        j["verdicts"] = json!(t.verdicts);
                    }
                }
                None => v["tickets"] = json!([]),
            }
            v
        })
        .collect();
    Ok(Json(json!(out)))
}

/// Whether `d` is under way, for the Home's Live work, Active projects and the Project page: started and not done. A ready PR whose CI Loft still follows
/// (it must be green before the Delivery is done) counts.
fn under_way(d: &Delivery) -> bool {
    match d.state.as_str() {
        "planned" | "settled" | "merged" => false,
        "ready" => follows_ready_ci(d),
        _ => true,
    }
}

/// Live work's order, by the state line's tone: Stalled first, then Waiting for CI and Paused, then the rest.
fn live_rank(v: &Value) -> u8 {
    match v["state_line"]["tone"].as_str() {
        Some("stalled") => 0,
        Some("ci" | "paused") => 1,
        _ => 2,
    }
}

/// What a step's agent does, when it isn't on a ticket.
fn step_what(step: &Step) -> Option<&'static str> {
    match step {
        Step::Assign => Some("handing out tickets"),
        Step::FinalReview { .. } => Some("the final review"),
        Step::FinalFixes { .. } => Some("the final fixes"),
        Step::Build { .. } | Step::Review { .. } => None,
    }
}

/// `GET /api/deliveries/live`: the Home's Live work. `deliveries`: each Delivery under way in every project, what its
/// card shows (`delivery_json`, a standalone ticket's one ticket included) plus its `title`, its spec's Loft issue
/// (`issue_id`, which Pause and Resume take), its `project`, and `steps`: each agent whose run is on one of its steps
/// now, with the ticket (or what it does without one) and `since` when that run started. A Stalled one with no run on
/// it names the Dev of each ticket it stalled on, since it stalled. `waiting`: the Dev of each submitted ticket, when
/// it isn't running, with what it waits `on` ("review", or "ci" once its reviewers passed), its LoftFlow `step` and since when. Ordered Stalled, then Waiting for CI and Paused,
/// then the rest, oldest first in each. `outside`: the agents running with no Delivery step, with their status line;
/// `idle`: the ids of the agents not running.
pub async fn live_route(State(state): State<AppState>) -> ApiResult<Value> {
    let agents = state.db.list_agents()?;
    let (running, steps): (std::collections::HashSet<String>, std::collections::HashMap<String, Vec<Wake>>) = {
        let rt = state.rt.lock().unwrap();
        (rt.running.keys().cloned().collect(), rt.delivery_running.iter().filter(|(id, w)| rt.running.contains_key(*id) && !w.is_empty()).map(|(id, w)| (id.clone(), w.clone())).collect())
    };
    let named = |id: &str| agents.iter().find(|a| a.id == id);
    let mut ds: Vec<Delivery> = state.db.all_deliveries()?.into_iter().filter(under_way).collect();
    ds.sort_by(|a, b| a.created_at.cmp(&b.created_at));
    let mut out: Vec<Value> = ds
        .iter()
        .map(|d| {
            let mut v = delivery_json(&state, d);
            if d.standalone {
                v["tickets"] = tickets_json(&state, d);
            }
            let issue = if d.local { state.db.get_task(&d.spec_id).ok().flatten() } else { state.db.task_of_issue(&d.repo, d.spec).ok().flatten() };
            let title = issue.as_ref().map(|t| t.title.clone()).filter(|t| !t.is_empty()).or_else(|| Some(d.title.clone()).filter(|t| !t.is_empty())).or_else(|| d.standalone.then(|| d.tickets.first().map(|t| t.title.clone())).flatten()).unwrap_or_else(|| format!("#{}", d.spec));
            let project = if d.project.is_empty() { d.repo.rsplit('/').next().unwrap_or(&d.repo).to_string() } else { d.project.clone() };
            let mut on: Vec<Value> = vec![];
            for a in agents.iter().filter(|a| running.contains(&a.id)) {
                for w in steps.get(&a.id).into_iter().flatten().filter(|w| w.repo == d.repo && w.spec == d.spec) {
                    let ticket = match &w.step {
                        Step::Build { ticket, .. } | Step::Review { ticket, .. } => Some(*ticket),
                        _ => None,
                    };
                    if on.iter().any(|s| s["agent_id"] == json!(a.id) && s["ticket"] == json!(ticket)) {
                        continue;
                    }
                    on.push(json!({ "agent_id": a.id, "agent_name": a.name, "ticket": ticket, "title": ticket.and_then(|n| d.ticket(n)).map(|t| t.title.as_str()), "what": step_what(&w.step), "step": ticket.and_then(|n| d.ticket(n)).and_then(|t| ticket_step(&state, d, t)), "since": a.last_run_at }));
                }
            }
            // Stalled with nobody at work: who it stalled on, and since when.
            if on.is_empty() && d.state == "stalled" {
                for t in d.stalled_on.iter().filter_map(|n| d.ticket(*n)).filter(|t| matches!(t.state.as_str(), "started" | "changes")) {
                    if let Some(a) = named(builder_id(d, t)) {
                        on.push(json!({ "agent_id": a.id, "agent_name": a.name, "ticket": t.number, "title": t.title, "what": null, "step": ticket_step(&state, d, t), "since": (!d.stalled_at.is_empty()).then_some(d.stalled_at.as_str()) }));
                    }
                }
            }
            // A submitted ticket's Dev, not running, waits on its review or, once its reviewers passed, its CI.
            let waiting: Vec<Value> = d
                .tickets
                .iter()
                .filter(|t| t.state == "review")
                .filter_map(|t| named(builder_id(d, t)).filter(|a| !running.contains(&a.id)).map(|a| (t, a)))
                .map(|(t, a)| {
                    let ci = waiting_for_ci(t);
                    let since = if ci { ci_since(t) } else { Some(t.submitted_at.as_str()).filter(|s| !s.is_empty()) };
                    json!({ "agent_id": a.id, "agent_name": a.name, "ticket": t.number, "title": t.title, "on": if ci { "ci" } else { "review" }, "step": ticket_step(&state, d, t), "since": since })
                })
                .collect();
            v["repo"] = json!(d.repo);
            v["spec"] = json!(d.spec);
            v["standalone"] = json!(d.standalone);
            v["title"] = json!(title);
            v["waiting"] = json!(waiting);
            v["issue_id"] = json!(issue.map(|t| t.id));
            v["project"] = json!(project);
            v["created_at"] = json!(d.created_at);
            v["steps"] = json!(on);
            v
        })
        .collect();
    // Stable: oldest first within each group.
    out.sort_by_key(live_rank);
    let outside: Vec<Value> = agents
        .iter()
        .filter(|a| running.contains(&a.id) && !steps.contains_key(&a.id))
        .map(|a| json!({ "agent_id": a.id, "agent_name": a.name, "what": a.status_text, "since": a.last_run_at }))
        .collect();
    let idle: Vec<&str> = agents.iter().filter(|a| !running.contains(&a.id)).map(|a| a.id.as_str()).collect();
    Ok(Json(json!({ "deliveries": out, "outside": outside, "idle": idle })))
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
pub struct StartQuery {
    /// The user said yes to setting up git in a project folder that has none.
    init_git: bool,
    /// Which spec of a card with several, as `repo` and `spec` (two repos can each have a #1); the card's first one when absent.
    spec: Option<i64>,
    repo: Option<String>,
}

/// The project folder of a plan kept in Loft that hasn't started, when it has no git at all: a folder in
/// the projects folder, never an agent's workspace, with no `.git` (not even a file or a link) and not holding repos.
fn without_git(state: &AppState, d: &Delivery) -> Option<std::path::PathBuf> {
    if !d.local || !d.base.is_empty() {
        return None;
    }
    let dir = crate::repos::project_dir(state, &d.project)?;
    // A folder of several repos isn't set up as one: starting says why instead.
    std::fs::symlink_metadata(dir.join(".git")).is_err().then_some(dir).filter(|_| crate::repos::project_hint(state, &d.project).is_none())
}

/// `POST /api/agents/{id}/messages/{mid}/start-delivery`: the end-of-planning card's "Start delivery".
/// Starts the card's Delivery once and records on the card who got which ticket, so it shows as started
/// after a reload; a second press gets the card back without starting another ticket. A plan kept in Loft
/// whose folder has no git gets `needs_git` back instead, and `?init_git=true` sets git up first.
pub async fn start_from_card(State(state): State<AppState>, Path((id, mid)): Path<(String, i64)>, axum::extract::Query(q): axum::extract::Query<StartQuery>) -> ApiResult<Value> {
    let m = state.db.get_message(&id, mid)?.ok_or_else(not_found)?;
    // The card's first spec sits at its top, the others in `more`.
    let end = &m.meta["grill"]["end_card"];
    let is = |d: &Value| q.spec.is_none_or(|n| d["spec"].as_i64() == Some(n)) && q.repo.as_deref().is_none_or(|r| d["repo"].as_str() == Some(r));
    let entry = if is(&end["delivery"]) { None } else { end["more"].as_array().and_then(|a| a.iter().position(|e| is(&e["delivery"]))) };
    let card = &match entry {
        Some(i) => &end["more"][i],
        None => end,
    }["delivery"];
    if !is(card) {
        return Err(bad("This card has no such spec."));
    }
    let (Some(repo), Some(spec)) = (card["repo"].as_str(), card["spec"].as_i64()) else {
        return Err(bad("This card has no Delivery."));
    };
    // Refused before the git question: nothing is set up for a Delivery that can't start yet.
    if let Some(why) = state.db.get_delivery(repo, spec)?.filter(|d| d.state == "planned").and_then(|d| ui_grill_refusal(&state, &d)) {
        return Err(bad(why));
    }
    // A plan kept in Loft in a folder with no git: ask first, and set it up only on the user's yes.
    if let Some(dir) = state.db.get_delivery(repo, spec)?.and_then(|d| without_git(&state, &d)) {
        if !q.init_git {
            return Ok(Json(json!({ "ok": false, "needs_git": true, "dir": dir.display().to_string(), "message": m })));
        }
        crate::greenfield::init_folder(&dir).await.map_err(bad)?;
    }
    // Its planner gone, in a project of several groups: the spec's page asks which one delivers it.
    if let Some(d) = state.db.get_delivery(repo, spec)?.filter(|d| d.state == "planned" && d.group.is_empty()) {
        let choices = group_choices(&state.db.list_agents()?, &d.project, &d.planner);
        if !choices.is_empty() {
            return Err(bad(format!("{} Start it from its page, which asks which one.", pick_group(&subject(&d), &d.project, &choices))));
        }
    }
    let claim = reread_tickets(&state, repo, spec).await.map_err(|e| bad(format!("The Delivery didn't start: {e}")))?;
    let s = start(&state, repo, spec, &id, claim.as_ref(), None).await.map_err(bad)?;
    if s.ticket > 0 || s.agent.role == "lead" || !s.design.is_empty() {
        let title = state.db.get_delivery(repo, spec)?.and_then(|d| d.ticket(s.ticket).map(|t| t.title.clone())).unwrap_or_default();
        let mut started = json!({ "ticket": s.ticket, "title": title, "agent_id": s.agent.id, "agent_name": s.agent.name, "at": crate::db::now() });
        if !s.design.is_empty() {
            started["design"] = json!(s.design);
        }
        if card["started"].is_null() {
            state.db.mark_delivery_started(&id, mid, entry, &started)?;
        }
    }
    let m = state.db.get_message(&id, mid)?.ok_or_else(not_found)?;
    state.emit(crate::state::Event::Message { message: json!(m) });
    Ok(Json(json!({ "ok": true, "duplicate": s.already, "message": m })))
}

/// Every ticket of a Delivery Loft ran is closed: wakes the team's Code reviewer to review the whole spec
/// PR once. None when the project's LoftFlow has no final Code Review or the team has no Code reviewer (the PR is
/// then marked ready right away).
pub(crate) fn begin_final_review(state: &AppState, d: &Delivery) -> Option<String> {
    if !crate::loftflow::has_final_review(state, &d.project) {
        return None;
    }
    let cr = team_role(state, d, "code_reviewer")?;
    // A ready call that failed before is moot: the Code reviewer's pass makes it again.
    let d = update(state, &d.repo, d.spec, |d| (d.state, d.ready_retry) = ("final_review".into(), false))?;
    crate::agents::wake_on_ticket(state, &cr.id, &ticket_key(&d, None), false, final_brief(state, &d), wake_for(&d, Step::FinalReview { round: d.final_rounds }));
    let pr = if d.local { format!(" spec branch `{}`", d.branch) } else { d.pr.map(|pr| format!(" {} #{pr}", pr_name(&d))).unwrap_or_default() };
    let done = if d.standalone { "It passed its reviews" } else { "It was the spec's last open ticket" };
    Some(format!("\n{done}: {} (Code reviewer) is reviewing the whole{pr} now.", cr.name))
}

/// The Code reviewer role brief, sent with the wake that asks for the final review of the spec PR.
fn final_brief(state: &AppState, d: &Delivery) -> String {
    let repo = &d.repo;
    let pr = d.pr.unwrap_or_default();
    let tickets = d.tickets.iter().map(|t| format!("#{}", t.number)).collect::<Vec<_>>().join(", ");
    let done = if d.standalone { format!("ticket #{} passed QA and Security", d.spec) } else { format!("every ticket of spec #{} is closed ({tickets})", d.spec) };
    let again = if d.final_rounds > 0 { "\n- The Dev pushed fixes for your last notes: look again, at those fixes first." } else { "" };
    // Reopened for new tickets: what came before passed this review already.
    let scope = if d.reviewed_to.is_empty() {
        let base = pr_base(state, d).map_or_else(|| "the default branch".to_string(), |b| format!("`origin/{b}`"));
        format!("Pull the branch and review its whole diff against {base}")
    } else {
        // The spec PR's base; origin/HEAD (the default branch) until Loft has read the PR.
        let base = tracked_pr(state, d).map(|p| p.base_ref).filter(|b| !b.is_empty()).unwrap_or_else(|| "HEAD".into());
        format!(
            "The Delivery was reopened for new tickets: the commits up to `{short}` passed your review already, so review only the spec's own changes after it, `{diff}`, with the rest of the branch as context. That diff is against `{short}` merged with `origin/{base}` as it is now, so what the Devs merged in from `origin/{base}` since isn't in it, only their commits and how they resolved conflicts with it; don't review `git diff {sha}...origin/{branch}` or GitHub's compare, which include those merges",
            short = short(&d.reviewed_to),
            diff = reopen_diff(&d.reviewed_to, &base, &d.branch),
            sha = d.reviewed_to,
            branch = d.branch,
        )
    };
    if d.local {
        return format!(
            "[Loft Delivery: {about}] This is not a message from the user. You are the Code reviewer on this Delivery: {done}, and you review the whole {bname} `{branch}` once, {place}.\n\
             - Review the whole diff: correctness first (logic errors, edge cases, error handling, data loss, races), then what only shows across tickets: pieces that don't fit together, duplication, gaps in the tests.{again}\n\
             - Don't fix the work yourself.\n\
             - {own}\n\
             - When you're done, call `mcp__loft__review_ticket` with \"{spec_id}\": `verdict` \"changes\" if you found anything, however small (every finding in `notes`, each with its file, line and fix: the Dev fixes them all on this PR), otherwise \"pass\", which means nothing is left to fix, and `notes` saying what you checked.",
            about = subject(d),
            done = if d.standalone { format!("ticket \"{}\" (Loft issue {}) passed QA and Security", d.title, d.spec_id) } else { format!("every ticket of the spec (Loft issue {}) is done", d.spec_id) },
            bname = branch_name(d),
            spec_id = d.spec_id,
            branch = d.branch,
            place = {
                let each = |(r, base): &(String, String)| format!("`{}`, against `{base}` (`git diff {base}...{}`)", repo_shown(state, d, r), d.branch);
                match repos_of(d).as_slice() {
                    [one] => format!("in the project's own repo {}", each(one)),
                    all => format!("in each repo it changes: {}", all.iter().map(each).collect::<Vec<_>>().join("; ")),
                }
            },
            own = own_rules("review it"),
        );
    }
    format!(
        "[Loft Delivery: {about}] This is not a message from the user. You are the Code reviewer on this Delivery: {done}, and you review the whole {pname} https://github.com/{repo}/pull/{pr} once, on the {bname} `{branch}`.\n\
         - {scope}: correctness first (logic errors, edge cases, error handling, data loss, races), then what only shows across tickets: pieces that don't fit together, duplication, gaps in the tests.{again}\n\
         - Don't fix the work yourself.\n\
         - {own}\n\
         - When you're done, call `mcp__loft__review_ticket` with {pr}: `verdict` \"changes\" if you found anything, however small (every finding in `notes`, each with its file, line and fix: the Dev fixes them all on this PR), otherwise \"pass\", which means nothing is left to fix, and `notes` saying what you checked.",
        about = subject(d),
        pname = pr_name(d),
        bname = branch_name(d),
        branch = d.branch,
        own = own_rules("review it"),
    )
}

/// The command that shows a reopened Delivery's own changes since `reviewed_to`: the branch against `reviewed_to`
/// merged with the base as it is now, so the base's changes the Devs merged in since drop out.
fn reopen_diff(reviewed_to: &str, base: &str, branch: &str) -> String {
    format!("git fetch origin && git diff $(git merge-tree --write-tree origin/{base} {reviewed_to} | head -1) origin/{branch}")
}

/// Whether Reopen delivery applies to `d`: a spec's Delivery on GitHub that is done (its spec PR marked or found
/// ready) and has a ticket still open, published after it was done.
pub(crate) fn reopenable(d: &Delivery) -> bool {
    !d.local && !d.standalone && d.pr.is_some() && matches!(d.state.as_str(), "ready" | "settled") && d.tickets.iter().any(|t| t.state == "open")
}

/// [`reopenable`], and its spec PR isn't known to be merged or closed.
pub(crate) fn can_reopen(state: &AppState, d: &Delivery) -> bool {
    reopenable(d) && tracked_pr(state, d).is_none_or(|p| p.state == "open" && !p.gone)
}

/// Reopen delivery: a done spec Delivery with new open tickets runs again. Its spec PR goes back to draft, the
/// Lead (or, with none, the Dev) is woken with the ready tickets, and once they close, the Code reviewer's final
/// review covers only the commits after the branch's head now (`reviewed_to`) before the PR is ready again.
pub async fn reopen(state: &AppState, repo: &str, spec: i64) -> Result<String, String> {
    let _held = state.publish_locks.of(repo).lock_owned().await;
    let d = state.db.get_delivery(repo, spec).map_err(|e| e.to_string())?.ok_or("Nothing was reopened: the Delivery record is gone.")?;
    if !reopenable(&d) {
        let why = match d.state.as_str() {
            _ if d.local || d.standalone => "only a spec's Delivery on GitHub reopens",
            "ready" | "settled" => "no ticket of the spec is open",
            _ => "it isn't done",
        };
        return Err(format!("Nothing was reopened: {why}."));
    }
    let pr = d.pr.expect("reopenable");
    // Who takes the new tickets, before anything changes on GitHub.
    let lead = lead_of(state, &d);
    let next = next_ticket(state, &d).map(|t| t.number);
    let ready: Vec<String> = by_priority(state, &d, ready_tickets(state, &d)).iter().map(|t| tag(&d, t)).collect();
    let agent = builder(state, &d, &d.planner);
    if lead.is_none() && agent.is_none() {
        return Err("Nothing was reopened: nobody can build the tickets, the team has no Dev and the agent that planned the spec is gone.".into());
    }
    if ready.is_empty() || (lead.is_none() && next.is_none()) {
        return Err("Nothing was reopened: every open ticket of the spec is blocked.".into());
    }
    let p = crate::github::get(state, &format!("/repos/{repo}/pulls/{pr}")).await.map_err(|e| format!("Nothing was reopened: couldn't read spec PR #{pr}: {e}"))?;
    if p["state"] != "open" {
        let how = if p["merged"] == true { "merged" } else { "closed" };
        return Err(format!("Nothing was reopened: spec PR #{pr} is {how}, so publish the new tickets in a new spec."));
    }
    let head = branch_head(state, &d).await.map_err(|e| format!("Nothing was reopened: {e}"))?;
    if p["draft"] != true {
        to_draft(state, &p).await.map_err(|e| format!("Nothing was reopened: couldn't put spec PR #{pr} back to draft: {e}"))?;
    }
    let d = update(state, repo, spec, |d| {
        d.state = "running".into();
        (d.done_at, d.ready_retry, d.final_rounds, d.current) = (String::new(), false, 0, None);
        (d.final_ci, d.final_ci_since, d.final_ci_fix) = (String::new(), String::new(), String::new());
        d.final_no_ci.clear();
        d.reviewed_to = head.clone();
        d.draft_again = None;
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    track_pr(state, &d).await;
    tracing::info!("delivery {repo}#{spec}: reopened at {}", short(&head));
    if let Some(lead) = lead {
        wake_lead(state, &d, &lead, &format!("The user reopened this Delivery for tickets published after it was done: hand them out. Ready now: {}.", ready.join(", ")));
        return Ok(format!("Reopened: spec PR #{pr} is a draft again, and {} hands out {}.", lead.name, list_of(&ready)));
    }
    let (n, agent) = (next.expect("checked"), agent.expect("checked"));
    begin(state, &d, n, &agent).await.map_err(|e| format!("Reopened, but {e}: the mirror's next poll starts it."))?;
    Ok(format!("Reopened: spec PR #{pr} is a draft again, and {} is building #{n}.", agent.name))
}

/// Puts the PR `p` (as GitHub's pulls API gives it) back to draft. What GitHub said when it refused.
async fn to_draft(state: &AppState, p: &Value) -> Result<(), String> {
    let query = "mutation($id: ID!) { convertPullRequestToDraft(input: { pullRequestId: $id }) { pullRequest { isDraft } } }";
    let v = crate::github::request(state, reqwest::Method::POST, "/graphql", Some(json!({ "query": query, "variables": { "id": p["node_id"] } }))).await.map_err(|e| e.to_string())?;
    match v["errors"].as_array().and_then(|es| es.first()) {
        Some(e) => Err(e["message"].as_str().unwrap_or("GitHub refused").to_string()),
        None => Ok(()),
    }
}

/// Ticket #n of a spec's Delivery on GitHub starts while its spec PR is open and ready for review (tickets
/// published after the ready, started without Reopen delivery): the PR goes back to draft, as Reopen does, so
/// the workflows that skip drafts save again, and it's marked ready the usual way once the tickets close. The
/// card's line, or None when the PR is a draft already, isn't open, or Loft couldn't read it.
async fn back_to_draft(state: &AppState, d: &Delivery, n: i64) -> Option<crate::db::DraftAgain> {
    let pr = d.pr.filter(|_| !d.local && !d.standalone)?;
    let p = match crate::github::get(state, &format!("/repos/{}/pulls/{pr}", d.repo)).await {
        Ok(p) => p,
        Err(e) => {
            tracing::warn!("delivery {}#{}: couldn't read spec PR #{pr} to keep it a draft: {e}", d.repo, d.spec);
            return None;
        }
    };
    if p["state"] != "open" || p["draft"] != false {
        return None;
    }
    let again = match to_draft(state, &p).await {
        Ok(()) => crate::db::DraftAgain { ok: true, text: format!("Spec PR #{pr} is a draft again: #{n} started while it was ready for review. Loft marks it ready again once the tickets close.") },
        Err(e) => crate::db::DraftAgain {
            ok: false,
            text: format!("Spec PR #{pr} stayed ready for review when #{n} started: GitHub refused to put it back to draft ({e}). Every push runs its whole CI until you make it a draft on GitHub."),
        },
    };
    tracing::info!("delivery {}#{}: {}", d.repo, d.spec, again.text);
    Some(again)
}

/// `POST /api/issues/{id}/reopen-delivery`: Reopen delivery on a spec's Delivery card.
pub async fn reopen_from_issue(State(state): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let d = delivery_of_issue(&state, &id)?;
    let message = reopen(&state, &d.repo, d.spec).await.map_err(bad)?;
    card_reply(&state, &d, message)
}

/// `POST /api/deliveries/reopen` with `{ repo, spec }`: Reopen on the Needs you item for new tickets on a done Delivery.
pub async fn reopen_route(State(state): State<AppState>, Json(w): Json<Which>) -> ApiResult<Value> {
    let message = reopen(&state, &w.repo, w.spec).await.map_err(bad)?;
    Ok(Json(json!({ "ok": true, "message": message })))
}

/// The Delivery whose spec PR (or spec) the number names in its final review, or in a plan kept in Loft whose spec
/// is the Loft issue named, with the repo's publish lock held, and the name to use in replies. Looked up with the
/// tickets of the same number in every project `me` works in ([`one_of`]): None when it names a ticket.
async fn final_of(state: &AppState, me: &crate::db::Agent, args: &Value) -> Result<(String, String, Option<Delivery>, tokio::sync::OwnedMutexGuard<()>), String> {
    let num = number_of(&args["number"]).ok_or("number is required")?;
    let name = name_of(&num);
    let (repos, hit) = named(state, me, &num, &name).await?;
    let (slug, fin) = match hit {
        Some((d, _, fin)) => (d.repo, fin),
        None if repos.is_empty() => return Err(crate::planning::github_home(state, me).await.err().unwrap_or_else(|| "none of your projects is on GitHub".into())),
        None => (repos[0].clone(), false),
    };
    let held = state.publish_locks.of(&slug).lock_owned().await;
    // Read again with the lock held.
    let d = named_in(state, std::slice::from_ref(&slug), &num)?.into_iter().find(|h| fin && h.2).map(|(d, _, _)| d);
    Ok((slug, name, d, held))
}

/// `submit_ticket` for fixes asked for in the final Code Review: wakes the Code reviewer to look again. Fixes for
/// the CI of the ready PR go back to Loft following it instead. None when #number isn't a spec PR waiting for
/// fixes, so it's a ticket.
async fn final_submit(state: &AppState, me: &crate::db::Agent, args: &Value, commits: &[String]) -> Option<Result<String, String>> {
    let (slug, n, d, _held) = final_of(state, me, args).await.ok()?;
    let d = d.filter(|d| d.step_state() == "final_fixes")?;
    if let Err(e) = refuse_paused(&d) {
        return Some(Err(e));
    }
    if d.dev != me.id {
        return Some(Err(format!("{n}'s fixes are with another agent: only the agent fixing it submits them.")));
    }
    if let Err(e) = refuse_behind(state, &d).await {
        return Some(Err(e));
    }
    let shas = commits.iter().map(|c| format!("`{}`", short(c))).collect::<Vec<_>>().join(", ");
    // A fix for the ready PR's CI: Loft follows the CI again, with no new Code Review.
    if d.final_ci == "fixing" {
        if let Err(e) = refuse_unpushed(state, &d, commits).await {
            return Some(Err(e));
        }
        let Some(d) = update(state, &slug, d.spec, |d| {
            d.unstall();
            d.state = "ready".into();
            (d.final_ci, d.final_ci_since) = ("following".into(), crate::db::now());
            d.final_ci_fix = commits.last().cloned().unwrap_or_default();
            d.final_no_ci.clear();
        }) else {
            return Some(Err("The Delivery record couldn't be saved.".into()));
        };
        let followed = follow_ready_ci_or(state, &d).await;
        return Some(Ok(format!("Submitted the CI fixes for the ready {}: {shas}. Loft follows its CI again, and tells the user it can be merged once it's green.{followed}", final_tag(&d))));
    }
    let Some(cr) = team_role(state, &d, "code_reviewer") else {
        return Some(Err("The team has no Code reviewer any more: ask the user to look at the spec PR.".into()));
    };
    let Some(d) = update(state, &slug, d.spec, |d| {
        d.unstall();
        d.state = "final_review".into();
    }) else {
        return Some(Err("The Delivery record couldn't be saved.".into()));
    };
    let step = Step::FinalReview { round: d.final_rounds };
    crate::agents::wake_on_ticket(state, &cr.id, &ticket_key(&d, None), false, format!("{}\n- The fixes: {shas}.", final_brief(state, &d)), wake_for(&d, step));
    Some(Ok(format!("Submitted the fixes for {}: {} (Code reviewer) is looking again.", final_tag(&d), cr.name)))
}

/// `review_ticket` from the Code reviewer: its verdict on the whole spec PR. Any finding is changes, which go
/// back to the Dev (or, on the project's last round, to the user); a pass marks the
/// spec PR ready to merge.
async fn final_review(state: &AppState, me: &crate::db::Agent, args: &Value, verdict: &str, notes: &str) -> Result<String, String> {
    let (slug, n, d, _held) = final_of(state, me, args).await?;
    let d = d.filter(|d| d.step_state() == "final_review").ok_or_else(|| format!("{n} isn't a spec PR waiting for its Code Review: the Code reviewer reviews the whole spec PR once every ticket is closed."))?;
    refuse_paused(&d)?;
    refuse_outsider(state, &d, me)?;
    // The Delivery was found by the caller's GitHub repo, which another project folder can share.
    if !agents_in_role(state, &d, "code_reviewer").iter().any(|a| a.id == me.id) {
        return Err(format!("{n} is reviewed by the Code reviewer agents of the project {}, and you aren't one: nothing was posted.", d.project.trim()));
    }
    let pr = d.pr.unwrap_or_default();
    if !d.local && pr == 0 {
        return Err("The Delivery has no spec PR.".into());
    }
    let what = if d.local { "spec branch".to_string() } else { pr_name(&d).to_string() };
    let head = if verdict == "pass" {
        format!("**Code reviewer** ({}) passed the {what}.", me.name)
    } else {
        format!("**Code reviewer** ({}) asks for changes on the {what}.", me.name)
    };
    let body = format!("{head}{}", if notes.is_empty() { String::new() } else { format!("\n\n{notes}") });
    let on = if d.local {
        note(state, &d.spec_id, &me.id, &body);
        "the spec's Loft issue".to_string()
    } else {
        crate::github::request(state, reqwest::Method::POST, &format!("/repos/{slug}/issues/{pr}/comments"), Some(json!({ "body": body })))
            .await
            .map_err(|e| format!("Couldn't post the verdict on #{pr}: {e}. Call review_ticket again."))?;
        format!("#{pr}")
    };
    let d = if d.state == "stalled" { update(state, &slug, d.spec, Delivery::unstall).unwrap_or(d) } else { d };
    if verdict == "pass" {
        if d.local {
            let ready = local_ready(state, &d);
            return Ok(format!("Posted your pass on {on}.{ready}"));
        }
        let _ = crate::github::request(state, reqwest::Method::DELETE, &format!("/repos/{slug}/issues/{pr}/labels/changes-requested"), None).await;
        let what = if d.standalone { "PR" } else { "Spec PR" };
        let ready = match crate::planning::ready_if_done(state, &d).await {
            Ok(Some(_)) => format!(" {what} #{pr} is ready for review now, and the user is told it can be merged once its CI is green."),
            Ok(None) => format!(" {what} #{pr} was no longer a draft, so it was left as it is."),
            Err(e) => format!(" But {e}: Loft tries again on its next poll."),
        };
        return Ok(format!("Posted your pass on {on}.{ready}"));
    }
    let labelled = if d.local { String::new() } else { label_issue(state, &slug, pr, "changes-requested").await.err().map(|e| format!(" The comment is posted, but {e}.")).unwrap_or_default() };
    let (rounds, limit) = (d.final_rounds + 1, max_rounds(state, &d));
    let stuck = rounds >= limit;
    update(state, &slug, d.spec, |d| {
        d.final_rounds = rounds;
        d.state = if stuck { "needs_human" } else { "final_fixes" }.into();
        d.last_notes = notes.into();
    })
    .ok_or("The Delivery record couldn't be saved.")?;
    if stuck {
        let why = needs_human(state, &d, None, rounds, notes).await;
        return Ok(format!("Posted your changes on {on}.{labelled} That's round {rounds} of changes on the {what}, so it waits for the user now{why}."));
    }
    let brief = if d.local {
        format!(
            "[Loft Delivery: {about}] This is not a message from the user. {who} (Code reviewer) asked for changes on the spec branch `{branch}` (round {rounds} of {limit}):\n\n{notes}\n\n\
             Fix them on that branch with new commits, each ending with `Refs {spec_id}`. {push} Then call `mcp__loft__submit_ticket` with \"{spec_id}\" and the new commits, oldest first.\n{own}",
        own = own_rules("build and check the work"),
        push = one_push(state, &d, None),
            about = subject(&d),
            spec_id = d.spec_id,
            who = me.name,
            branch = d.branch,
        )
    } else {
        format!(
            "[Loft Delivery: {about}] This is not a message from the user. {who} (Code reviewer) asked for changes on the {pname} https://github.com/{slug}/pull/{pr} (round {rounds} of {limit}):\n\n{notes}\n\n\
             Fix them on the {bname} `{branch}` with new commits, each ending with `Refs #{spec}`. {push} Then call `mcp__loft__submit_ticket` with {pr} and the new commits, oldest first.\n{own}",
        own = own_rules("build and check the work"),
        push = one_push(state, &d, None),
            about = subject(&d),
            pname = pr_name(&d),
            bname = branch_name(&d),
            spec = d.spec,
            who = me.name,
            branch = d.branch,
        )
    };
    crate::agents::wake_on_ticket(state, &d.dev, &ticket_key(&d, None), true, brief, wake_for(&d, Step::FinalFixes { round: rounds }));
    Ok(format!("Posted your changes on {on}.{labelled} The Dev is fixing them (round {rounds} of {limit}); the {what} {}.", if d.local { "isn't merged" } else { "stays a draft" }))
}

/// A plan kept in Loft whose last review passed: ready for the user's Merge, which Needs you and the
/// end-of-planning card offer. A standalone ticket's Loft issue is ready with no agent meanwhile, so the user can
/// edit or send it and Live work doesn't list it as active; Merge marks it done. The line for the reply.
pub(crate) fn local_ready(state: &AppState, d: &Delivery) -> String {
    update(state, &d.repo, d.spec, |d| d.state = "ready".into());
    if let Some(mut x) = state.db.get_task(&d.spec_id).ok().flatten().filter(|x| d.standalone && x.state() == "open") {
        x.agent_id = None;
        crate::tasks::set_status(state, &mut x, "ready", "loft", Some("Passed its reviews: waits for your Merge"));
    }
    done(state, &d.repo, d.spec);
    format!(" The {} `{}` is ready to merge into {}: the user is offered Merge.", branch_name(d), d.branch, merge_into(d))
}

/// The Delivery is done: Loft marked its spec PR ready and its CI is green, or set a plan kept in Loft to ready. Only the first
/// time (a retried ready call finds `done_at` set): Needs you gets its Delivery done item, and the agent that
/// planned it and the team's Lead (once, when they're the same) are woken with a summary, in a run whose reply is an Unread reply.
pub(crate) fn done(state: &AppState, repo: &str, spec: i64) {
    let mut first = false;
    let Some(d) = update(state, repo, spec, |d| {
        if d.done_at.is_empty() {
            (d.done_at, first) = (crate::db::now(), true);
        }
    }) else {
        return;
    };
    if !first {
        return;
    }
    let planner = Some(d.planner.as_str()).filter(|p| !p.is_empty()).and_then(|p| state.db.get_agent(p).ok().flatten());
    let lead = team_role(state, &d, "lead");
    if planner.is_none() && lead.is_none() {
        return tracing::info!("delivery {repo}#{spec}: done, with nobody to tell but the user");
    }
    let lead_is_planner = planner.as_ref().zip(lead.as_ref()).is_some_and(|(p, l)| p.id == l.id);
    if let Some(p) = &planner {
        crate::agents::wake_with_reply(state, &p.id, done_brief(state, &d, false));
    }
    if let Some(l) = lead.filter(|_| !lead_is_planner) {
        crate::agents::wake_with_reply(state, &l.id, done_brief(state, &d, planner.is_none()));
    }
}

/// What a Delivery on GitHub spent on Actions, for its done summary: its jobs' time, and what that used up of the
/// Billing account's Included usage, in Linux minutes, when macOS or Windows jobs weigh more. None for a plan kept in Loft.
pub(crate) fn minutes_line(d: &Delivery) -> Option<String> {
    let (n, w) = (crate::actions::total(&d.actions_runs), crate::actions::weighted_total(&d.actions_runs));
    let weighted = if w > n { format!(" ({w} Linux minutes of the Billing account's Included usage: {})", crate::actions::weights_text()) } else { String::new() };
    (!d.local).then(|| format!("GitHub Actions: {n} min of jobs on its {} `{}`{weighted}.", branch_name(d), d.branch))
}

/// The summary the done wake carries: the spec, its PR (or branch), and the tickets closed.
fn done_brief(state: &AppState, d: &Delivery, lead: bool) -> String {
    let issue = delivery_task(state, d);
    let title = title_of(d, issue.as_ref().map(|t| t.title.as_str()));
    let about = subject(d);
    // A plan kept in Loft's subject is its title already.
    let named = if d.local || title == about { about.clone() } else { format!("{about} \"{title}\"") };
    let lead = if lead { " You get this as the team's Lead: the agent that planned it is gone." } else { "" };
    let ready = if d.local {
        format!("Its {} `{}` is ready to merge into {}: the user is offered Merge.", branch_name(d), d.branch, merge_into(d))
    } else {
        format!("Loft marked its {} https://github.com/{}/pull/{} ready for review: the user merges it.", pr_name(d), d.repo, d.pr.unwrap_or_default())
    };
    let closed: Vec<String> = d.tickets.iter().filter(|t| t.state == "closed").map(|t| if d.local { format!("\"{}\"", t.title) } else { format!("#{} \"{}\"", t.number, t.title) }).collect();
    let closed = if d.standalone || closed.is_empty() { String::new() } else { format!("\n- Tickets closed: {}.", closed.join(", ")) };
    let minutes = minutes_line(d).map(|m| format!("\n- {m}")).unwrap_or_default();
    format!(
        "[Loft Delivery: {about}] This is not a message from the user. The Delivery of {named} is done.{lead}\n- {ready}{closed}{minutes}\n\
         Nothing is left to build: tell the user in a line or two."
    )
}

#[derive(serde::Deserialize)]
pub struct Which {
    pub(crate) repo: String,
    pub(crate) spec: i64,
}

/// `GET /api/deliveries/state?repo=&spec=`: where a Delivery stands, for the end-of-planning card's Merge.
pub async fn state_route(State(state): State<AppState>, axum::extract::Query(w): axum::extract::Query<Which>) -> ApiResult<Value> {
    let d = state.db.get_delivery(&w.repo, w.spec)?.ok_or_else(not_found)?;
    Ok(Json(json!({ "state": d.state, "local": d.local, "branch": d.branch, "base": d.base })))
}

/// `POST /api/deliveries/merge` with `{ repo, spec }`: Merge for a plan kept in Loft.
pub async fn merge_route(State(state): State<AppState>, Json(w): Json<Which>) -> ApiResult<Value> {
    let message = merge(&state, &w.repo, w.spec).await.map_err(bad)?;
    state.emit(crate::state::Event::Issues { project: w.repo.trim_start_matches("loft:").to_string() });
    Ok(Json(json!({ "ok": true, "message": message })))
}

/// The Dev's clone of the project's own repo `project`: a checkout in its workspace (a few levels deep)
/// whose `origin` is that folder.
fn dev_clone(state: &AppState, d: &Delivery, project: &std::path::Path) -> Option<std::path::PathBuf> {
    fn walk(dir: &std::path::Path, depth: usize, project: &std::path::Path) -> Option<std::path::PathBuf> {
        let mut dirs: Vec<_> = std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        dirs.sort();
        for p in dirs {
            let hidden = p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.') || n == "node_modules" || n == "target");
            if hidden || !p.is_dir() {
                continue;
            }
            if crate::repos::own_git_dir(&p) {
                let cfg = std::fs::read_to_string(p.join(".git").join("config")).unwrap_or_default();
                let origin = cfg.split("[remote \"origin\"]").nth(1).unwrap_or("").split("\n[").next().unwrap_or("");
                let url = origin.lines().find_map(|l| l.trim().strip_prefix("url").map(|r| r.trim_start().trim_start_matches('=').trim()));
                let to = url.map(|u| std::path::PathBuf::from(u.strip_prefix("file://").unwrap_or(u)));
                if to.and_then(|t| t.canonical().ok()).is_some_and(|t| t == project) {
                    return Some(p);
                }
            } else if depth < 3
                && let Some(found) = walk(&p, depth + 1, project)
            {
                return Some(found);
            }
        }
        None
    }
    if d.dev.is_empty() {
        return None;
    }
    walk(&crate::agents::workspace(state, &d.dev), 1, &project.canonical().ok()?)
}

/// Merges a plan kept in Loft whose last review passed: its spec branch, as the Dev last pushed it, into
/// the branch it started from, in the Dev's own clone of each repo it changes. The project's folders are only
/// read from, never written to. Its spec's Loft issue is then done.
pub async fn merge(state: &AppState, repo: &str, spec: i64) -> Result<String, String> {
    let _held = state.publish_locks.of(repo).lock_owned().await;
    let d = state.db.get_delivery(repo, spec).map_err(|e| e.to_string())?.filter(|d| d.local).ok_or("There's no plan kept in Loft with that Delivery.")?;
    match d.state.as_str() {
        "ready" => {}
        "merged" => return Ok(format!("`{}` is already merged into {}.", d.branch, merge_into(&d))),
        _ => return Err(format!("{} isn't ready to merge yet: its reviews haven't all passed.", subject(&d))),
    }
    // Every repo is checked before any is merged: a conflict anywhere merges nothing, so a plan is never half merged.
    let repos = repos_of(&d);
    let one = repos.len() == 1;
    let mut ready = vec![];
    for (r, into) in &repos {
        let project = repo_dir(state, &d.project, r).map_err(|e| format!("Nothing was merged: {e}."))?;
        let at = if one { String::new() } else { format!(" in {}", if r.is_empty() { d.project.trim() } else { r }) };
        ready.push(prepare_merge(state, &d, &project, into, &at).await?);
    }
    let mut merged: Vec<String> = vec![];
    for m in &ready {
        match finish_merge(&d, m).await {
            Ok(line) => merged.push(line),
            Err(e) if !merged.is_empty() => return Err(format!("{} But then: {e}", merged.join(" "))),
            Err(e) => return Err(e),
        }
    }
    update(state, repo, spec, |d| d.state = "merged".into());
    if let Ok(Some(mut t)) = state.db.get_task(&d.spec_id) {
        crate::tasks::set_status(state, &mut t, "done", "user", Some(&format!("Merged `{}` into {}", d.branch, merge_into(&d))));
    }
    Ok(merged.join(" "))
}

/// One repo's merge, checked and ready to write: the Dev's clone, the branch merged into and both tips, and
/// the merged tree (None when the spec branch is already in the base).
struct Merge {
    dir: std::path::PathBuf,
    into: String,
    base: String,
    branch: String,
    tree: Option<String>,
}

/// Reads what merging `d`'s spec branch into `into` in the Dev's clone of the repo `project` takes, writing no
/// branch: Err when it can't, or wouldn't merge cleanly. `at` names the repo in a plan of several (" in api").
async fn prepare_merge(state: &AppState, d: &Delivery, project: &std::path::Path, into: &str, at: &str) -> Result<Merge, String> {
    let dir = dev_clone(state, d, project).ok_or_else(|| format!("Nothing was merged: the Dev has no clone of `{}` in its workspace.", project.display()))?;
    let shown = dir.display();
    let spec_ref = format!("refs/remotes/origin/{}", d.branch);
    git(&dir, &["fetch", "-q", "origin", &format!("+refs/heads/{0}:{spec_ref}", d.branch), &format!("+refs/heads/{into}:refs/remotes/origin/{into}")])
        .await
        .map_err(|e| format!("Nothing was merged: couldn't fetch `{}` into `{shown}`: {e}", d.branch))?;
    let at_dir = dir.as_path();
    let tip = |r: String| async move { git(at_dir, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]).await.ok() };
    // The clone's own base branch, or the project's when the clone has none yet.
    let base = match tip(format!("refs/heads/{into}")).await {
        Some(b) => b,
        None => tip(format!("refs/remotes/origin/{into}")).await.ok_or_else(|| format!("Nothing was merged: `{into}` isn't in `{shown}`."))?,
    };
    let branch = tip(spec_ref).await.ok_or_else(|| format!("Nothing was merged: `{}` isn't in `{shown}`.", d.branch))?;
    let tree = if git(&dir, &["merge-base", "--is-ancestor", &branch, &base]).await.is_ok() {
        None
    } else {
        let tree = git(&dir, &["merge-tree", "--write-tree", "--no-messages", &base, &branch]).await;
        let tree = tree.ok().and_then(|t| t.lines().next().map(str::to_string)).filter(|t| !t.is_empty());
        Some(tree.ok_or_else(|| format!("`{}` doesn't merge cleanly into `{into}`{at}, so nothing was merged.", d.branch))?)
    };
    Ok(Merge { dir, into: into.to_string(), base, branch, tree })
}

/// Writes a merge [`prepare_merge`] checked: the line saying so.
async fn finish_merge(d: &Delivery, m: &Merge) -> Result<String, String> {
    let (dir, into, base, branch) = (&m.dir, &m.into, &m.base, &m.branch);
    let base_ref = format!("refs/heads/{into}");
    let merged = format!("Merged `{}` into `{into}` in the Dev's clone `{}`.", d.branch, dir.display());
    let Some(tree) = &m.tree else {
        if git(dir, &["rev-parse", "--verify", "--quiet", &base_ref]).await.is_err() {
            git(dir, &["branch", into, base]).await.map_err(|e| format!("Nothing was merged: {e}"))?;
        }
        return Ok(merged);
    };
    let message = format!("Merge {}", subject(d));
    let commit = git(dir, &["commit-tree", tree, "-p", base, "-p", branch, "-m", &message]).await.map_err(|e| format!("Nothing was merged: {e}"))?;
    let on = git(dir, &["symbolic-ref", "--quiet", "HEAD"]).await.unwrap_or_default();
    if on == base_ref {
        // The Dev has the base checked out: its files follow, and git refuses rather than lose its uncommitted work.
        git(dir, &["merge", "-q", "--ff-only", &commit]).await.map_err(|e| format!("Nothing was merged: {e}"))?;
    } else {
        // Moves the branch only from the commit read above (or makes it), so a change since then fails instead of being lost.
        let old = if git(dir, &["rev-parse", "--verify", "--quiet", &base_ref]).await.is_ok() { base.as_str() } else { "" };
        git(dir, &["update-ref", "-m", &message, &base_ref, &commit, old]).await.map_err(|e| format!("Nothing was merged: {e}"))?;
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A running Delivery of spec #spec on `repo` in project "prio", its tickets open and unblocked, the spec and
    /// each ticket mirrored as a Loft issue with its priority: `tickets` are (number, priority).
    fn prioritised(st: &AppState, repo: &str, spec: (i64, &str), tickets: &[(i64, &str)]) -> Delivery {
        let mirror = |n: i64, priority: &str| {
            let github = Some(crate::db::GithubLink { repo: repo.into(), number: n, ..Default::default() });
            let t = crate::db::Task { id: uuid::Uuid::new_v4().to_string(), title: format!("#{n}"), priority: priority.into(), github, ..Default::default() };
            st.db.save_task(&t).unwrap();
        };
        mirror(spec.0, spec.1);
        record_spec(st, repo, spec.0, "prio", "", "spec/x");
        for &(n, p) in tickets {
            mirror(n, p);
        }
        update(st, repo, spec.0, |d| {
            d.state = "running".into();
            d.tickets = tickets.iter().map(|&(n, _)| DeliveryTicket::new(n, format!("T{n}"), vec![], "open")).collect();
        })
        .unwrap()
    }

    /// Turns the Design step of `project`'s LoftFlow on, as the user does in Project settings.
    pub(crate) fn design_step_on(st: &AppState, project: &str) {
        let mut f = crate::loftflow::default_flow(st, project);
        f.steps[0].on = true;
        st.db.save_loftflow(project, "user", "", "", &serde_json::to_string(&f).unwrap()).unwrap();
    }

    #[test]
    fn with_the_design_step_on_ui_tickets_wait_for_the_design_and_the_others_go() {
        let st = crate::tasks::tests::state();
        let repo = "octo/design-wait";
        prioritised(&st, repo, (10, "normal"), &[(11, "high"), (12, "normal")]);
        let d = update(&st, repo, 10, |d| d.ticket_mut(11).unwrap().ui = true).unwrap();
        let ready = |d: &Delivery| ready_tickets(&st, d).iter().map(|t| t.number).collect::<Vec<_>>();
        let waits = |d: &Delivery| tickets_json(&st, d).as_array().unwrap().iter().map(|t| t["step"] == "Design").collect::<Vec<_>>();

        // Off (the default): every ticket goes as today, the UI one first by its priority.
        assert_eq!(next_ticket(&st, &d).map(|t| t.number), Some(11));
        assert_eq!((ready(&d), waits(&d)), (vec![11, 12], vec![false, false]));
        assert!(!designable(&st, &d, None), "no UI grill once it started");

        // On, with no design yet: the UI ticket waits, the other goes, and the card, the Lead and Start say so.
        design_step_on(&st, "prio");
        assert_eq!(next_ticket(&st, &d).map(|t| t.number), Some(12));
        assert_eq!((ready(&d), waits(&d)), (vec![12], vec![true, false]));
        let brief = lead_brief(&st, &d, "Hand them out.");
        assert!(brief.contains("#11 \"T11\" (https://github.com/octo/design-wait/issues/11): waiting for the design (its UI grill)"), "{brief}");
        assert!(brief.contains("Ready, highest priority first: #12."), "{brief}");
        assert!(designable(&st, &d, None) && designable(&st, &d, Some(11)), "its UI grill can still run");
        assert!(!designable(&st, &d, Some(12)), "not on a ticket that isn't a UI one");
        assert!(grill_blocks_start(&st, &d).is_none());

        // Its UI grill attached the approved design: the UI ticket is ready like any other.
        let d = update(&st, repo, 10, |d| {
            d.design = Some(crate::db::Design { dir: "/m".into(), mockups: vec![], tickets: vec![11], by: "iris".into(), attached_at: crate::db::now(), grill: None, before: vec![], branch_made: false })
        })
        .unwrap();
        assert_eq!(next_ticket(&st, &d).map(|t| t.number), Some(11));
        assert_eq!((ready(&d), waits(&d)), (vec![11, 12], vec![false, false]));

        // A UI ticket already started never waits, and a started one keeps a new UI grill off the spec.
        let d = update(&st, repo, 10, |d| (d.design, d.ticket_mut(11).unwrap().state) = (None, "started".into())).unwrap();
        assert_eq!(waits(&d), [false, false]);
        assert!(!designable(&st, &d, None));
    }

    #[test]
    fn the_next_ticket_is_the_highest_priority_ready_one_and_ties_keep_the_published_order() {
        let st = crate::tasks::tests::state();
        let d = prioritised(&st, "octo/prio-one", (10, "normal"), &[(11, "low"), (12, "normal"), (13, "high"), (14, "urgent"), (15, "normal")]);
        assert_eq!(next_ticket(&st, &d).map(|t| t.number), Some(13), "high and urgent rank alike: the first published wins");
        let order: Vec<i64> = by_priority(&st, &d, ready_tickets(&st, &d)).iter().map(|t| t.number).collect();
        assert_eq!(order, [13, 14, 12, 15, 11]);
        // A blocked high-priority ticket waits; the next best ready one goes.
        let d = update(&st, "octo/prio-one", 10, |d| {
            d.ticket_mut(13).unwrap().blocked_by = vec![11];
            d.ticket_mut(14).unwrap().state = "started".into();
        })
        .unwrap();
        assert_eq!(next_ticket(&st, &d).map(|t| t.number), Some(12));
        // A ticket with no Loft issue counts as normal.
        let d = update(&st, "octo/prio-one", 10, |d| d.tickets.insert(0, DeliveryTicket::new(9, "T9", vec![], "open"))).unwrap();
        assert_eq!(next_ticket(&st, &d).map(|t| t.number), Some(9));
    }

    #[test]
    fn the_lead_hands_out_the_highest_priority_specs_tickets_first() {
        let st = crate::tasks::tests::state();
        let low = prioritised(&st, "octo/prio-team", (10, "low"), &[(11, "high")]);
        let first = prioritised(&st, "octo/prio-team", (20, "normal"), &[(21, "normal"), (22, "high")]);
        prioritised(&st, "octo/prio-team", (30, "normal"), &[(31, "normal")]);
        prioritised(&st, "octo/prio-team", (40, "high"), &[(41, "low"), (42, "normal")]);
        // Not running, or another project: left out.
        prioritised(&st, "octo/prio-team", (50, "high"), &[(51, "high")]);
        update(&st, "octo/prio-team", 50, |d| d.state = "planned".into());
        prioritised(&st, "octo/prio-other", (60, "high"), &[(61, "high")]);
        update(&st, "octo/prio-other", 60, |d| d.project = "other".into());

        assert_eq!(hand_out_order(&st, &first), ["#42 (spec #40)", "#41 (spec #40)", "#22", "#21", "#31 (spec #30)", "#11 (spec #10)"]);
        let brief = lead_brief(&st, &low, "A Dev is free.");
        assert!(brief.contains("Ready, highest priority first: #42 (spec #40), #41 (spec #40), #22 (spec #20), #21 (spec #20), #31 (spec #30), #11. Hand them out in that order"), "{brief}");
    }

    /// An ended Delivery keeps no design. One attached while it ended (`attach_design` waits on GitHub before it saves)
    /// loses it, and its mockups, in that save; one an older build kept loses it when the Delivery is reopened.
    #[test]
    fn an_ended_delivery_keeps_no_design() {
        let st = crate::tasks::tests::state();
        let repo = "octo/ended-design";
        record_spec(&st, repo, 40, "ended-design", "planner", "spec/40-x");
        let dir = crate::design::mockups_dir(&st, repo, 40);
        let design = || crate::db::Design { dir: dir.display().to_string(), mockups: vec!["home.png".into()], tickets: vec![41], by: "designer".into(), attached_at: crate::db::now(), grill: None, before: vec![], branch_made: false };
        let saved = || st.db.get_delivery(repo, 40).unwrap().unwrap().design;

        update(&st, repo, 40, |d| d.state = "settled".into()).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("home.png"), "png").unwrap();
        assert_eq!(update(&st, repo, 40, |d| d.design = Some(design())).unwrap().design, None);
        assert_eq!(saved(), None);
        assert!(!dir.exists(), "the mockups it was given stay behind");

        // Saved by a build before this rule, then reopened.
        let mut old = st.db.get_delivery(repo, 40).unwrap().unwrap();
        old.design = Some(design());
        st.db.save_delivery(&old).unwrap();
        assert_eq!(update(&st, repo, 40, |d| d.state = "running".into()).unwrap().design, None);
        assert_eq!(saved(), None);

        // A running Delivery keeps the design it is given.
        update(&st, repo, 40, |d| d.design = Some(design())).unwrap();
        assert!(saved().is_some());
    }

    /// An end and a design attached at the same instant: the design's change reads the Delivery first and saves it last.
    /// Both stay (the Delivery ended, with no design), whichever goes first.
    #[test]
    fn an_end_and_a_design_at_once_both_stay() {
        let st = crate::tasks::tests::state();
        let repo = "octo/end-and-design";
        record_spec(&st, repo, 40, "end-and-design", "planner", "spec/40-x");
        let design = crate::db::Design { dir: "/nowhere".into(), mockups: vec![], tickets: vec![], by: "designer".into(), attached_at: crate::db::now(), grill: None, before: vec![], branch_made: false };
        std::thread::scope(|s| {
            s.spawn(|| {
                update(&st, repo, 40, |d| {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    d.design = Some(design);
                })
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            update(&st, repo, 40, |d| d.state = "settled".into()).unwrap();
        });
        let d = st.db.get_delivery(repo, 40).unwrap().unwrap();
        assert_eq!((d.state.as_str(), d.design), ("settled", None));
    }

    /// A spec published again (it gets its branch) while a design is attached: the attach reads the Delivery first and
    /// saves it last. Both stay.
    #[test]
    fn a_spec_published_again_and_a_design_at_once_both_stay() {
        let st = crate::tasks::tests::state();
        let repo = "octo/branch-and-design";
        record_spec(&st, repo, 40, "branch-and-design", "planner", "");
        let design = crate::db::Design { dir: "/nowhere".into(), mockups: vec![], tickets: vec![], by: "designer".into(), attached_at: crate::db::now(), grill: None, before: vec![], branch_made: false };
        std::thread::scope(|s| {
            s.spawn(|| {
                update(&st, repo, 40, |d| {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    d.design = Some(design);
                })
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            record_spec(&st, repo, 40, "branch-and-design", "planner", "spec/40-x");
        });
        let d = st.db.get_delivery(repo, 40).unwrap().unwrap();
        assert_eq!((d.branch.as_str(), d.design.is_some()), ("spec/40-x", true));
    }

    /// Each update's lock goes when it ends: Deliveries that come and end leave nothing behind in UPDATING.
    #[test]
    fn update_keeps_no_lock_of_a_delivery_after_it() {
        let st = crate::tasks::tests::state();
        let repo = "octo/no-lock-left";
        for spec in 1..=20 {
            record_spec(&st, repo, spec, "no-lock-left", "planner", "spec/x");
            update(&st, repo, spec, |d| d.state = "settled".into()).unwrap();
        }
        assert!(update(&st, repo, 99, |_| ()).is_none(), "no Delivery #99");
        assert!(!UPDATING.lock().unwrap().keys().any(|(r, _)| r == repo), "{:?}", UPDATING.lock().unwrap().keys().collect::<Vec<_>>());
    }

    #[test]
    fn a_blocker_is_named_owner_repo_number_and_dot_segments_are_not_names() {
        assert_eq!(parse_blocker(" octo/ext-api#9"), Some(("octo/ext-api", 9)));
        assert_eq!(parse_blocker("Octo/Ext.api_2#12 "), Some(("Octo/Ext.api_2", 12)));
        assert_eq!(parse_blocker(&blocker_name("octo/ext-api", 9)), Some(("octo/ext-api", 9)));
        for bad in ["../..#5", "./x#5", "octo/..#5", "octo/x/y#5", "octo/x#0", "octo/x#-3", "octo/x#", "octo/x", "x#5", "#5", "octo/x y#5", "octo/x#5#6", "octo/x#5 6"] {
            assert_eq!(parse_blocker(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_reopened_review_leaves_out_what_came_from_the_base() {
        let path = std::env::temp_dir().join(format!("loft-reopen-diff-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        let dir = &path;
        let git = |args: &[&str]| {
            let out = crate::sys::command("git").args(args).current_dir(dir).env("GIT_AUTHOR_NAME", "t").env("GIT_AUTHOR_EMAIL", "t@t").env("GIT_COMMITTER_NAME", "t").env("GIT_COMMITTER_EMAIL", "t@t").output().unwrap();
            assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let commit = |file: &str, text: &str| {
            std::fs::write(dir.join(file), text).unwrap();
            git(&["add", file]);
            git(&["commit", "-qm", file]);
        };
        git(&["init", "-q", "-b", "develop"]);
        commit("base.txt", "base\n");
        git(&["switch", "-qc", "spec"]);
        commit("spec.txt", "reviewed\n");
        let reviewed_to = git(&["rev-parse", "HEAD"]);
        // After the reopen: develop moves on, the Dev merges it in, then builds the new ticket.
        git(&["switch", "-q", "develop"]);
        commit("develop.txt", "from develop\n");
        git(&["switch", "-q", "spec"]);
        git(&["merge", "-q", "--no-edit", "develop"]);
        commit("ticket.txt", "new ticket\n");
        git(&["update-ref", "refs/remotes/origin/develop", "develop"]);
        git(&["update-ref", "refs/remotes/origin/spec", "spec"]);

        let cmd = reopen_diff(&reviewed_to, "develop", "spec");
        let cmd = cmd.strip_prefix("git fetch origin && ").unwrap();
        let out = crate::sys::command("sh").args(["-c", &format!("{cmd} --name-only")]).current_dir(dir).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "ticket.txt", "only the spec's own change");
        assert!(git(&["diff", "--name-only", &format!("{reviewed_to}...origin/spec")]).contains("develop.txt"), "the old range had the merge");
        std::fs::remove_dir_all(&path).unwrap();
    }

    #[test]
    fn a_question_counts_only_at_the_end_of_the_last_runs_reply() {
        assert_eq!(asked("Done.\n\n**Keep the old route?**\n\nLet me know."), Some("Keep the old route?".into()));
        assert_eq!(asked("Is it fine? I'll check.\nA\nB\nC"), None, "a question further up isn't what it waits on");
        assert_eq!(asked("All done."), None);

        let st = crate::tasks::tests::state();
        let dev = crate::tasks::tests::agent(&st, "Dev");
        let run = |text: Option<&str>| {
            let rid = uuid::Uuid::new_v4().to_string();
            crate::agents::add_msg(&st, &dev.id, Some(&rid), "system", "run_start", "", serde_json::json!({}));
            if let Some(t) = text {
                crate::agents::add_msg(&st, &dev.id, Some(&rid), "assistant", "text", t, serde_json::json!({}));
            }
        };
        run(Some("Which branch?"));
        assert_eq!(last_ask(&st, &dev.id, Some(7)).map(|a| (a.question, a.ticket)), Some(("Which branch?".into(), Some(7))));
        // A run with no reply of its own: the question of the run before isn't this one's.
        run(None);
        assert!(last_ask(&st, &dev.id, Some(7)).is_none());
        // A subagent's text isn't the reply.
        run(Some("Pushed."));
        crate::agents::add_msg(&st, &dev.id, None, "assistant", "text", "Found it?", serde_json::json!({ "subagent": "x" }));
        assert!(last_ask(&st, &dev.id, None).is_none());
    }

    /// The messages Claude Code ends a run with: the plan's usage limit (old and current wording), a 529 and a generic failure.
    #[test]
    fn a_failed_runs_error_says_usage_limit_api_error_or_run_failed() {
        use chrono::{Local, TimeZone};
        let now = Utc.with_ymd_and_hms(2026, 11, 23, 12, 0, 0).unwrap();
        // The older wording carries the reset as Unix seconds.
        let (why, at) = classify_error_text("Claude AI usage limit reached|1795000000", now);
        assert_eq!((why, at), ("usage_limit", DateTime::from_timestamp(1795000000, 0)));
        // The current one names the hour on this Mac's clock: the next 3pm, today or tomorrow.
        let (why, at) = classify_error_text("You've hit your limit · resets 3pm (America/Sao_Paulo)", now);
        let at = at.expect("a reset time").with_timezone(&Local);
        assert_eq!((why, chrono::Timelike::hour(&at), chrono::Timelike::minute(&at)), ("usage_limit", 15, 0));
        assert!(at.with_timezone(&Utc) > now && at.with_timezone(&Utc) <= now + chrono::Duration::days(1));
        let (_, at) = classify_error_text("5-hour limit reached ∙ resets 12:30am", now);
        let at = at.unwrap().with_timezone(&Local);
        assert_eq!((chrono::Timelike::hour(&at), chrono::Timelike::minute(&at)), (0, 30));
        // No time in it: the caller falls back to the plan's window.
        assert_eq!(classify_error_text("Claude usage limit reached", now), ("usage_limit", None));

        for e in [
            r#"API Error: 529 {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
            "API Error: 500 Internal server error",
            "API Error: 503 Service Unavailable",
            "Overloaded",
        ] {
            assert_eq!(classify_error_text(e, now), ("api_error", None), "{e}");
        }
        for e in ["boom", "claude exited (exit status: 1) without a result.", "API Error: 400 invalid_request_error", ""] {
            assert_eq!(classify_error_text(e, now), ("run_failed", None), "{e}");
        }
    }

    #[test]
    fn a_job_log_keeps_its_last_lines_without_their_timestamps() {
        let log = (1..=LOG_LINES + 2).map(|i| format!("2026-11-11T10:00:00.1234567Z line {i}")).collect::<Vec<_>>().join("\n");
        let tail = log_tail(&format!("{log}\nno stamp here"));
        let lines: Vec<&str> = tail.lines().collect();
        assert_eq!(lines[0], "… (3 earlier lines cut)");
        assert_eq!((lines[1], lines[lines.len() - 2], lines[lines.len() - 1]), ("line 4", "line 302", "no stamp here"));
        assert_eq!(log_tail("short\nlog"), "short\nlog");
    }

    /// The keys an agent's message naming the same ticket gets (`agents::message_ticket_key`), so Delivery and
    /// a hand-off by message share one ticket boundary.
    #[test]
    fn ticket_keys_match_a_message_naming_the_ticket() {
        let mut d: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": 9, "state": "running", "created_at": "" })).unwrap();
        assert_eq!(ticket_key(&d, Some(12)), crate::agents::message_ticket_key("#12", Some("o/r")).unwrap().unwrap());
        assert_eq!(ticket_key(&d, None), "o/r#9/final", "the final review is its own boundary");
        d.repo = local_repo("team");
        d.local = true;
        d.tickets.push(DeliveryTicket { id: "loft-issue-1".into(), ..DeliveryTicket::new(1, "A", vec![], "open") });
        assert_eq!(ticket_key(&d, Some(1)), crate::agents::message_ticket_key("loft-issue-1", None).unwrap().unwrap());
    }

    /// One read lists every spec's Delivery with its tickets and verdicts, and leaves out a standalone ticket's.
    /// #451 security L4: a refused Start forgets its record only while it's still planned, read under the publish
    /// lock, so a Start that got in meanwhile keeps its own.
    #[tokio::test]
    async fn a_refused_start_forgets_only_an_unstarted_record() {
        let st = crate::planning::tests::state();
        record_local_spec(&st, "web", "spec-id", "Dark mode", "");
        let d = local_of(&st, "web", "spec-id").unwrap();
        let held = st.publish_locks.of(&d.repo).lock_owned().await;
        let forget = tokio::spawn({
            let (st, repo) = (st.clone(), d.repo.clone());
            async move { forget_unstarted(&st, &repo, 1).await.unwrap() }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        // Another Start won the lock first and started it.
        update(&st, &d.repo, d.spec, |d| d.state = "running".into());
        drop(held);
        forget.await.unwrap();
        assert!(st.db.get_delivery(&d.repo, d.spec).unwrap().is_some(), "a started Delivery keeps its record");

        update(&st, &d.repo, d.spec, |d| d.state = "planned".into());
        forget_unstarted(&st, &d.repo, d.spec).await.unwrap();
        assert!(st.db.get_delivery(&d.repo, d.spec).unwrap().is_none(), "an unstarted one is forgotten");
    }

    /// A refused Start forgets the planned record while an update of it is in flight (it read it first and saves it
    /// last): the record stays gone.
    #[tokio::test]
    async fn an_update_in_flight_doesnt_bring_back_a_forgotten_record() {
        let st = crate::planning::tests::state();
        record_local_spec(&st, "web", "spec-id", "Dark mode", "");
        let d = local_of(&st, "web", "spec-id").unwrap();
        let slow = std::thread::spawn({
            let (st, repo) = (st.clone(), d.repo.clone());
            move || {
                update(&st, &repo, 1, |d| {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    d.title = "Dark mode, renamed".into();
                })
            }
        });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        forget_unstarted(&st, &d.repo, d.spec).await.unwrap();
        slow.join().unwrap();
        assert!(st.db.get_delivery(&d.repo, d.spec).unwrap().is_none(), "the forgotten record came back");
    }

    #[tokio::test]
    async fn summary_lists_every_delivery_standalone_tickets_marked() {
        let st = crate::planning::tests::state();
        let mut a: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": 9, "state": "running", "created_at": "" })).unwrap();
        a.tickets = vec![ticket(10, "", "review"), ticket(11, "", "open")];
        a.tickets[0].verdicts.insert("qa".into(), "pending".into());
        a.current = Some(10);
        let mut b = a.clone();
        b.spec = 12;
        b.state = "merged".into();
        let mut one = a.clone();
        (one.spec, one.standalone, one.current) = (20, true, Some(20));
        one.tickets = vec![ticket(20, "", "review")];
        for d in [&a, &b, &one] {
            st.db.save_delivery(d).unwrap();
        }
        let dev = crate::tasks::tests::agent(&st, "Dev");
        let mut local = a.clone();
        (local.repo, local.spec, local.local, local.standalone, local.spec_id, local.dev) = ("loft:web".into(), 1, true, true, "t1".into(), dev.id.clone());
        local.tickets = vec![DeliveryTicket { agent: dev.id.clone(), ..ticket(1, "t1", "started") }];
        local.current = Some(1);
        st.db.save_delivery(&local).unwrap();
        let v = summary_route(State(st)).await.unwrap().0;
        let all: Vec<(&str, i64, &str, bool)> = v.as_array().unwrap().iter().map(|d| (d["repo"].as_str().unwrap(), d["spec"].as_i64().unwrap(), d["state"].as_str().unwrap(), d["standalone"].as_bool().unwrap())).collect();
        assert_eq!(all, vec![("o/r", 20, "running", true), ("o/r", 12, "merged", false), ("o/r", 9, "running", false), ("loft:web", 1, "running", true)]);
        assert_eq!(v[2]["current"]["number"], 10);
        assert_eq!(v[2]["tickets"][0]["verdicts"]["qa"], "pending");
        assert_eq!(v[2]["tickets"][0]["id"], "", "a ticket kept in Loft carries its issue id");
        // A standalone ticket's Delivery sends no tickets (its card has no progress), but who builds it.
        assert_eq!((v[0]["tickets"].clone(), v[3]["tickets"].clone()), (serde_json::json!([]), serde_json::json!([])));
        assert_eq!((v[3]["spec_id"].clone(), v[3]["local"].clone()), (serde_json::json!("t1"), serde_json::json!(true)));
        assert_eq!(v[3]["agent_name"], "Dev");
    }

    /// Live work lists the Deliveries under way in every project, Stalled first, then Waiting for CI and Paused, then
    /// running, oldest first in each; each with its title, its issue, and who is on which step since when. Agents
    /// running with no Delivery step are outside; the rest are idle.
    #[tokio::test]
    async fn live_lists_deliveries_under_way_by_state_with_their_steps() {
        let st = crate::planning::tests::state();
        let (dev, quiet_dev, scout, idle) = (crate::tasks::tests::agent(&st, "Dev"), crate::tasks::tests::agent(&st, "Dev 2"), crate::tasks::tests::agent(&st, "Scout"), crate::tasks::tests::agent(&st, "Idle"));
        st.db.update_agent(&dev.id, |a| a.last_run_at = Some("2026-12-03T09:00:00+00:00".into())).unwrap();
        st.db.update_agent(&scout.id, |a| (a.status_text, a.last_run_at) = ("Weekly dependency check".into(), Some("2026-12-03T09:30:00+00:00".into()))).unwrap();
        let make = |spec: i64, state: &str, created: &str, tickets: Vec<DeliveryTicket>| {
            let mut d: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": spec, "project": "web", "state": state, "created_at": created })).unwrap();
            d.tickets = tickets;
            d
        };
        let on_ci = |n: i64| {
            let mut t = ticket(n, "", "review");
            t.verdicts = [("qa".to_string(), "pass".to_string()), ("ci".to_string(), "pending".to_string())].into_iter().collect();
            t.ci_since = "2026-12-03T08:00:00+00:00".into();
            t.checks = vec![vec!["qa".into(), "security".into()]];
            t
        };
        let running = make(1, "running", "2026-12-01T10:00:00+00:00", vec![ticket(2, "", "closed"), DeliveryTicket { agent: dev.id.clone(), ..ticket(3, "", "started") }, ticket(4, "", "open")]);
        let mut standalone = make(30, "running", "2026-11-30T10:00:00+00:00", vec![DeliveryTicket { agent: dev.id.clone(), ..ticket(30, "", "review") }]);
        standalone.standalone = true;
        let mut stalled = make(20, "stalled", "2026-12-02T10:00:00+00:00", vec![DeliveryTicket { agent: quiet_dev.id.clone(), ..ticket(21, "", "started") }]);
        (stalled.resume_to, stalled.stall_reason, stalled.stalled_at, stalled.stalled_on) = ("running".into(), "no_call".into(), "2026-12-03T08:18:00+00:00".into(), vec![21]);
        let in_review = DeliveryTicket { agent: quiet_dev.id.clone(), submitted_at: "2026-12-03T07:00:00+00:00".into(), ..ticket(43, "", "review") };
        let mut paused = make(40, "paused", "2026-11-29T10:00:00+00:00", vec![ticket(41, "", "closed"), ticket(42, "", "open"), in_review]);
        paused.resume_to = "running".into();
        let ci = make(50, "running", "2026-12-02T12:00:00+00:00", vec![DeliveryTicket { agent: idle.id.clone(), ..on_ci(51) }, ticket(52, "", "open")]);
        let mut ready_ci = make(60, "ready", "2026-11-28T10:00:00+00:00", vec![ticket(61, "", "closed")]);
        (ready_ci.final_ci, ready_ci.pr) = ("following".into(), Some(7));
        let mut done = make(70, "ready", "2026-11-27T10:00:00+00:00", vec![ticket(71, "", "closed")]);
        done.pr = Some(8);
        let planned = make(80, "planned", "2026-11-26T10:00:00+00:00", vec![ticket(81, "", "open")]);
        let merged = make(90, "merged", "2026-11-25T10:00:00+00:00", vec![ticket(91, "", "closed")]);
        for d in [&running, &standalone, &stalled, &paused, &ci, &ready_ci, &done, &planned, &merged] {
            st.db.save_delivery(d).unwrap();
        }
        let (mut spec, _) = crate::tasks::create(&st, &serde_json::json!({ "title": "Search filters" }), "user").unwrap();
        spec.github = Some(crate::db::GithubLink { repo: "o/r".into(), number: 1, state: "open".into(), ..Default::default() });
        st.db.save_task(&spec).unwrap();
        {
            let mut rt = st.rt.lock().unwrap();
            for a in [&dev, &scout] {
                rt.running.insert(a.id.clone(), std::sync::Arc::new(tokio::sync::Notify::new()));
            }
            rt.delivery_running.insert(dev.id.clone(), vec![Wake { repo: "o/r".into(), spec: 1, step: Step::Build { ticket: 3, round: 0 } }]);
        }

        let v = live_route(State(st.clone())).await.unwrap().0;
        let ds = v["deliveries"].as_array().unwrap();
        let order: Vec<(i64, &str)> = ds.iter().map(|d| (d["spec"].as_i64().unwrap(), d["state_line"]["tone"].as_str().unwrap())).collect();
        assert_eq!(order, vec![(20, "stalled"), (60, "ci"), (40, "paused"), (50, "ci"), (30, "running"), (1, "running")], "planned, done and merged ones aren't under way");
        // The summaries Active projects and the Project page count by carry the same flag.
        let flags: Vec<bool> = [&running, &ready_ci, &done, &planned, &merged].iter().map(|d| delivery_json(&st, d)["under_way"].as_bool().unwrap()).collect();
        assert_eq!(flags, vec![true, true, false, false, false]);

        let run = &ds[5];
        assert_eq!((run["title"].as_str(), run["issue_id"].as_str(), run["project"].as_str()), (Some("Search filters"), Some(spec.id.as_str()), Some("web")));
        assert_eq!(run["tickets"].as_array().unwrap().iter().map(|t| t["state"].as_str().unwrap()).collect::<Vec<_>>(), vec!["closed", "started", "open"]);
        assert_eq!(run["steps"], serde_json::json!([{ "agent_id": dev.id, "agent_name": "Dev", "ticket": 3, "title": "T3", "what": null, "step": "Build", "since": "2026-12-03T09:00:00+00:00" }]));
        assert_eq!(run["can_pause"], true);
        // Stalled with nobody running: the Dev it stalled on, since it stalled.
        assert_eq!(ds[0]["steps"], serde_json::json!([{ "agent_id": quiet_dev.id, "agent_name": "Dev 2", "ticket": 21, "title": "T21", "what": null, "step": "Build", "since": "2026-12-03T08:18:00+00:00" }]));
        assert_eq!((ds[0]["can_resume"].clone(), ds[0]["title"].clone(), ds[0]["issue_id"].clone()), (serde_json::json!(true), serde_json::json!("#20"), Value::Null));
        assert_eq!((ds[2]["steps"].clone(), ds[2]["can_resume"].clone()), (serde_json::json!([]), serde_json::json!(true)), "paused: nobody on it");
        assert_eq!(ds[3]["ci_since"], "2026-12-03T08:00:00+00:00");
        // A submitted ticket's Dev waits on its review, or on its CI once its reviewers passed, in its step (none
        // without LoftFlow checks); not while it runs.
        assert_eq!(ds[2]["waiting"], serde_json::json!([{ "agent_id": quiet_dev.id, "agent_name": "Dev 2", "ticket": 43, "title": "T43", "on": "review", "step": null, "since": "2026-12-03T07:00:00+00:00" }]));
        assert_eq!(ds[3]["waiting"], serde_json::json!([{ "agent_id": idle.id, "agent_name": "Idle", "ticket": 51, "title": "T51", "on": "ci", "step": "QA + Security", "since": "2026-12-03T08:00:00+00:00" }]));
        assert_eq!((ds[4]["waiting"].clone(), ds[5]["waiting"].clone()), (serde_json::json!([]), serde_json::json!([])), "its Dev runs: on a step, not waiting");
        // A standalone ticket's Delivery shows its one ticket, named after it.
        assert_eq!((ds[4]["title"].as_str(), ds[4]["tickets"].as_array().map(Vec::len)), (Some("T30"), Some(1)));

        assert_eq!(v["outside"], serde_json::json!([{ "agent_id": scout.id, "agent_name": "Scout", "what": "Weekly dependency check", "since": "2026-12-03T09:30:00+00:00" }]));
        let mut idle_ids: Vec<&str> = v["idle"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
        idle_ids.sort();
        let mut want = vec![quiet_dev.id.as_str(), idle.id.as_str()];
        want.sort();
        assert_eq!(idle_ids, want);
    }

    /// The card's state line comes from the server, for every state and stall reason: none before it started.
    #[tokio::test]
    async fn issue_delivery_carries_the_state_line() {
        let st = crate::planning::tests::state();
        let (mut t, _) = crate::tasks::create(&st, &serde_json::json!({ "title": "Spec" }), "user").unwrap();
        t.github = Some(crate::db::GithubLink { repo: "o/r".into(), number: 9, state: "open".into(), ..Default::default() });
        st.db.save_task(&t).unwrap();
        let line = |state: &str, reason: &str, tickets: Vec<DeliveryTicket>| {
            let mut d: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": 9, "state": state, "stall_reason": reason, "created_at": "" })).unwrap();
            d.tickets = tickets;
            st.db.save_delivery(&d).unwrap();
            let st = st.clone();
            let id = t.id.clone();
            async move { issue_delivery(State(st), Path(id)).await.unwrap().0["state_line"].clone() }
        };
        let says = |tone: &str, text: &str| serde_json::json!({ "tone": tone, "text": text });
        assert_eq!(line("planned", "", vec![]).await, Value::Null);
        assert_eq!(line("running", "", vec![ticket(10, "", "review")]).await, says("running", "Running."));
        assert_eq!(line("running", "", vec![ticket(10, "", "needs_human")]).await, says("needs_you", "Needs you: a ticket had too many rounds of changes."));
        assert_eq!(line("stalled", "run_failed", vec![]).await, says("stalled", "Stalled: the run Loft woke for its step failed."));
        assert_eq!(line("stalled", "no_call", vec![]).await, says("stalled", "Stalled: the run Loft woke for its step ended without its call."));
        assert_eq!(line("stalled", "restart", vec![ticket(10, "", "needs_human")]).await, says("stalled", "Stalled: its run was lost when Loft restarted."));
        assert_eq!(line("paused", "", vec![]).await, says("paused", "Paused: Loft sends no wakes until you resume it."));
        assert_eq!(line("needs_human", "", vec![]).await, says("needs_you", "Needs you: too many rounds of changes in the final review."));
        assert_eq!(line("final_review", "", vec![]).await, says("final", "Final review: the Code reviewer is reviewing the whole PR."));
        assert_eq!(line("final_fixes", "", vec![]).await, says("final", "Final review: the Dev is fixing what the Code reviewer found."));
        for done in ["ready", "settled", "merged"] {
            assert_eq!(line(done, "", vec![]).await, says("done", "Done: every review passed."), "{done}");
        }
        // Only CI left: the Delivery waits for CI on those tickets, until an agent works on another one.
        let on_ci = |n: i64| {
            let mut t = ticket(n, "", "review");
            t.verdicts = [("qa".to_string(), "pass".to_string()), ("ci".to_string(), "pending".to_string())].into_iter().collect();
            t
        };
        assert_eq!(line("running", "", vec![on_ci(10), ticket(11, "", "open")]).await, says("ci", "Waiting for CI on #10"));
        assert_eq!(line("running", "", vec![on_ci(10), ticket(11, "", "closed"), on_ci(12)]).await, says("ci", "Waiting for CI on #10, #12"));
        assert_eq!(line("running", "", vec![on_ci(10), ticket(11, "", "started")]).await, says("running", "Running."), "an agent builds #11");
        let mut reviewing = on_ci(11);
        reviewing.verdicts.insert("qa".into(), "pending".into());
        assert_eq!(line("running", "", vec![on_ci(10), reviewing]).await, says("running", "Running."), "a reviewer is on #11");
        assert_eq!(line("paused", "", vec![on_ci(10)]).await, says("paused", "Paused: Loft sends no wakes until you resume it."));
    }

    /// The card's elapsed time comes from the Delivery's `ci_since`: its earliest ticket waiting for CI, a standalone
    /// ticket's (which sends no `tickets`) included; null while none waits.
    #[tokio::test]
    async fn a_delivery_carries_since_when_it_waits_for_ci_standalone_or_spec() {
        let st = crate::planning::tests::state();
        let on_ci = |n: i64, since: &str| {
            let mut t = ticket(n, "", "review");
            t.verdicts = [("qa".to_string(), "pass".to_string()), ("ci".to_string(), "pending".to_string())].into_iter().collect();
            t.ci_since = since.into();
            t
        };
        let mut one: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": 7, "state": "running", "created_at": "" })).unwrap();
        one.standalone = true;
        one.pr = Some(12);
        one.tickets = vec![on_ci(7, "2026-11-13T12:00:00+00:00")];
        let v = delivery_json(&st, &one);
        assert_eq!(v["state_line"], serde_json::json!({ "tone": "ci", "text": "Waiting for CI on #7" }));
        assert_eq!((v["ci_since"].clone(), v["tickets"].clone()), (serde_json::json!("2026-11-13T12:00:00+00:00"), Value::Null), "a standalone ticket sends no tickets");
        assert_eq!(v["checks_url"], "https://github.com/o/r/pull/12/checks");
        one.tickets[0].verdicts.insert("qa".into(), "pending".into());
        assert_eq!(delivery_json(&st, &one)["ci_since"], Value::Null, "QA is still on it");

        let mut spec = one.clone();
        spec.standalone = false;
        spec.tickets = vec![on_ci(10, "2026-11-13T12:10:00+00:00"), on_ci(11, "2026-11-13T11:04:00.5+00:00"), ticket(12, "", "closed")];
        spec.tickets[2].ci_since = "2026-11-13T09:00:00+00:00".into();
        assert_eq!(delivery_json(&st, &spec)["ci_since"], "2026-11-13T11:04:00.5+00:00", "the earliest ticket still waiting");
    }

    /// With two tickets in flight, a stalled Delivery's reason names both and their agents, the Merge item
    /// names the Devs who built the spec, and the summary carries every started ticket's agent.
    #[tokio::test]
    async fn parallel_tickets_name_every_ticket_and_dev() {
        let st = crate::planning::tests::state();
        let a = crate::tasks::tests::agent(&st, "Backend Dev");
        let b = crate::tasks::tests::agent(&st, "Dev 2");
        let mut d: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": 9, "state": "stalled", "stall_reason": "restart", "created_at": "" })).unwrap();
        let (mut t1, mut t2, t3) = (ticket(1, "", "started"), ticket(2, "", "started"), ticket(3, "", "open"));
        (t1.agent, t2.agent) = (a.id.clone(), b.id.clone());
        d.tickets = vec![t1, t2, t3];
        assert_eq!(stalled_reason(&st, &d), "Its run was lost when Loft restarted. Stopped at: building #1 on Backend Dev and building #2 on Dev 2.");
        assert_eq!(builders(&st, &d), vec!["Backend Dev", "Dev 2"]);
        d.tickets.truncate(1);
        d.tickets[0].state = "closed".into();
        assert_eq!(stalled_reason(&st, &d), "Its run was lost when Loft restarted. Stopped at: its next step.");
        d.tickets[0].state = "started".into();
        d.tickets.push(ticket(2, "", "started"));
        d.tickets[1].agent = b.id.clone();
        d.state = "running".into();
        st.db.save_delivery(&d).unwrap();
        let v = summary_route(State(st)).await.unwrap().0;
        let agents: Vec<&str> = v[0]["tickets"].as_array().unwrap().iter().map(|t| t["agent_name"].as_str().unwrap()).collect();
        assert_eq!(agents, vec!["Backend Dev", "Dev 2"]);
    }

    /// A ticket waiting for the user isn't running: the summary gives it no agent and lists it as waiting on
    /// the user, a closing ticket isn't called a review, and Merge names builders only when there are some.
    #[tokio::test]
    async fn needs_human_ticket_waits_on_you_and_is_not_running() {
        let st = crate::planning::tests::state();
        let a = crate::tasks::tests::agent(&st, "Backend Dev");
        let mut d: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": 9, "state": "running", "created_at": "" })).unwrap();
        let (mut t1, mut t2) = (ticket(1, "", "needs_human"), ticket(2, "", "closing"));
        (t1.agent, t2.agent) = (a.id.clone(), a.id.clone());
        d.tickets = vec![t1, t2];
        d.current = Some(1);
        st.db.save_delivery(&d).unwrap();
        let v = summary_route(State(st.clone())).await.unwrap().0;
        assert_eq!((&v[0]["waiting_on_you"], &v[0]["current"], &v[0]["tickets"][0]["agent_id"]), (&json!([1]), &json!(null), &json!(null)));
        assert_eq!(v[0]["tickets"][1]["agent_name"], "Backend Dev");
        d.state = "stalled".into();
        d.stall_reason = "restart".into();
        assert_eq!(stalled_reason(&st, &d), "Its run was lost when Loft restarted. Stopped at: closing #2.");
        // Merge: no "Built by" without builders.
        let mut r: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": 10, "state": "ready", "created_at": "", "branch": "spec/x", "base": "main" })).unwrap();
        assert_eq!(crate::needs_you::merge_reason(&st, &r), "Its reviews passed: merge `spec/x` into `main`.");
        r.tickets = vec![ticket(1, "", "closed")];
        r.tickets[0].agent = a.id.clone();
        assert_eq!(crate::needs_you::merge_reason(&st, &r), "Its reviews passed: merge `spec/x` into `main`. Built by Backend Dev.");
    }

    fn ticket(number: i64, id: &str, state: &str) -> DeliveryTicket {
        DeliveryTicket { id: id.into(), ..DeliveryTicket::new(number, format!("T{number}"), vec![], state) }
    }

    /// Agents often send a GitHub number as text ("85"): both tools take it like 85, a Loft issue id still
    /// picks a ticket of a plan kept in Loft, and a refusal names the repo, the number and what's being built.
    #[tokio::test]
    async fn ticket_number_as_integer_text_or_loft_issue_id() {
        let st = crate::planning::tests::state();
        let me = crate::planning::tests::planner_on(&st, "web", Some("https://github.com/o/r.git"));
        let mut d: Delivery = serde_json::from_value(serde_json::json!({ "repo": "o/r", "spec": 9, "state": "running", "created_at": "" })).unwrap();
        d.tickets = vec![ticket(85, "", "started"), ticket(86, "", "open")];
        st.db.save_delivery(&d).unwrap();
        let mut l: Delivery = serde_json::from_value(serde_json::json!({ "repo": local_repo("web"), "spec": 1, "state": "running", "created_at": "", "local": true })).unwrap();
        let id = "0b9c6a52-0c5e-4f43-9a8e-3f1e2b7c4d10";
        l.tickets = vec![ticket(1, id, "started")];
        st.db.save_delivery(&l).unwrap();

        for tool in ["submit_ticket", "review_ticket"] {
            for number in [serde_json::json!(85), serde_json::json!("85"), serde_json::json!(" 85 ")] {
                let (slug, n, d, _) = ticket_of(&st, &me, &serde_json::json!({ "number": number }), tool).await.unwrap();
                assert_eq!((slug.as_str(), n, d.spec), ("o/r", 85, 9), "{tool} {number}");
            }
            let (slug, n, _, _) = ticket_of(&st, &me, &serde_json::json!({ "number": id }), tool).await.unwrap();
            assert_eq!((slug, n), (local_repo("web"), 1), "{tool}: a Loft issue id");

            let no = ticket_of(&st, &me, &serde_json::json!({ "number": "87" }), tool).await.err().unwrap();
            assert!(no.contains("#87 on o/r") && no.contains(tool) && no.contains("Being built there now: #85."), "{no}");
            let no = ticket_of(&st, &me, &serde_json::json!({ "number": "not-a-ticket" }), tool).await.err().unwrap();
            assert!(no.contains("Loft issue not-a-ticket") && no.contains("project web") && no.contains("\"T1\""), "{no}");
            for empty in [serde_json::json!(""), serde_json::json!(0), serde_json::json!(null)] {
                assert!(ticket_of(&st, &me, &serde_json::json!({ "number": empty }), tool).await.err().unwrap().starts_with("number is required"));
            }
        }
    }

    /// Agents send `number` as an integer or a string; digits name a GitHub issue either way (#312).
    #[test]
    fn a_numeric_string_names_a_github_issue() {
        use serde_json::json;
        assert_eq!(number_of(&json!(310)), Some(TicketNumber::GitHub(310)));
        assert_eq!(number_of(&json!("310")), Some(TicketNumber::GitHub(310)));
        assert_eq!(number_of(&json!("#310")), Some(TicketNumber::GitHub(310)));
        assert_eq!(number_of(&json!(" # 310 ")), Some(TicketNumber::GitHub(310)));
        let id = "0b9c7a3e-5f1d-4c2b-9e8a-7d6f5e4c3b2a";
        assert_eq!(number_of(&json!(id)), Some(TicketNumber::Loft(id.into())), "a Loft issue id keeps the Loft path");
        assert_eq!(number_of(&json!("loft-issue-1")), Some(TicketNumber::Loft("loft-issue-1".into())));
        for bad in [json!(0), json!(-3), json!("0"), json!("#"), json!(""), json!("  "), json!(null), json!(true)] {
            assert_eq!(number_of(&bad), None, "{bad} names no ticket");
        }
    }
}
