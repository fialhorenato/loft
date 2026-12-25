//! Hosted mode (`LOFT_MODE=hosted`): Loft on a machine we run for a customer, which sleeps when idle.
//!
//! Loft keeps owning every schedule. It tells the machine's supervisor (`loft-gate`, in loft-hosted) two things through
//! `GET /api/hosted/idle`: whether anything is in flight that sleeping would cut short, and the earliest time it
//! must be awake again. The supervisor holds the machine awake while Loft is busy and hands `wake_at` to the
//! orchestrator, which wakes the machine in time. Overdue work runs on wake: the schedulers already catch up on
//! anything that came due while the machine slept.
//!
//! The customer's coding agent logins (`~/.claude`, `~/.codex`) are theirs: nothing here reads or reports them.

use std::sync::OnceLock;

use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;

use crate::db::Agent;
use crate::state::AppState;

/// Whether Loft runs hosted. Read once: the mode doesn't change while Loft runs.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LOFT_MODE").is_ok_and(|m| m.trim().eq_ignore_ascii_case("hosted")))
}

/// How long before a due time the machine counts as busy, so it doesn't fall asleep in the gap between the
/// orchestrator's early wake (it runs every minute and wakes up to a minute ahead, so up to two minutes early) and
/// the scheduler's next tick (every 15 s).
const DUE_SOON: Duration = Duration::minutes(3);

/// While a Delivery waits on CI, how soon to look again. Without GitHub webhooks this is how a CI result
/// reaches a sleeping machine.
const CI_POLL: Duration = Duration::minutes(10);

/// The safety net: wake at least this often with nothing scheduled, for the daily backup and sweep.
const AT_LEAST_EVERY: Duration = Duration::hours(6);

#[derive(Serialize, Debug, PartialEq)]
pub struct Idle {
    /// Nothing would be cut short by sleeping now.
    pub idle: bool,
    /// Why not, in words a support person can read: "Builder is running", "an update is waiting".
    pub why_not: Vec<String>,
    /// The earliest time something must happen (RFC 3339). Always set: the safety net when nothing is scheduled.
    pub wake_at: String,
    /// What `wake_at` is for: "heartbeat: Builder", "loop: Builder", "schedule: Builder", "ci", "safety net".
    pub wake_for: String,
}

/// The earliest due time across agents' heartbeats, loops and schedules, with what it's for.
pub fn earliest_due(agents: &[Agent]) -> Option<(DateTime<Utc>, String)> {
    let parse = |t: &str| DateTime::parse_from_rfc3339(t).ok().map(|t| t.with_timezone(&Utc));
    let mut due: Vec<(DateTime<Utc>, String)> = Vec::new();
    for a in agents {
        // A heartbeat runs only while it has an interval; a stale `next_run_at` on a stopped one is ignored.
        if a.interval_minutes > 0
            && let Some(t) = a.next_run_at.as_deref().and_then(parse)
        {
            due.push((t, format!("heartbeat: {}", a.name)));
        }
        if let Some(t) = a.repeat.as_ref().and_then(|l| parse(&l.next_at)) {
            due.push((t, format!("loop: {}", a.name)));
        }
        for w in a.wakes.iter().filter(|w| w.enabled) {
            if let Some(t) = parse(&w.at) {
                due.push((t, format!("wake: {}", a.name)));
            }
            // A watched command is checked every `MIN_WAKE` minutes.
            if w.watch.is_some() {
                let checked = w.watch_checked_at.as_deref().and_then(parse);
                if let Some(t) = checked {
                    due.push((t + Duration::minutes(crate::heartbeat::MIN_WAKE), format!("watch: {}", a.name)));
                }
            }
        }
        for s in &a.schedules {
            if let Some(t) = parse(&s.next_at) {
                due.push((t, format!("schedule: {}", a.name)));
            }
        }
        // Memory consolidation in its off hours (dream.rs).
        if let Some(t) = a.next_dream_at.as_deref().and_then(parse) {
            due.push((t, format!("dream: {}", a.name)));
        }
    }
    due.into_iter().min_by_key(|(t, _)| *t)
}

/// The report, from what Loft is doing (`busy`), its agents, whether anything waits on CI, and `now`.
pub fn report(busy: Vec<String>, agents: &[Agent], waits_for_ci: bool, now: DateTime<Utc>) -> Idle {
    let mut candidates = vec![(now + AT_LEAST_EVERY, "safety net".to_string())];
    if let Some(d) = earliest_due(agents) {
        candidates.push(d);
    }
    if waits_for_ci {
        candidates.push((now + CI_POLL, "ci".into()));
    }
    let (at, wake_for) = candidates.into_iter().min_by_key(|(t, _)| *t).unwrap();
    let mut why_not = busy;
    // Overdue or about to come due: stay up for the scheduler to send it.
    if at <= now + DUE_SOON {
        why_not.push(format!("{wake_for} is due"));
    }
    // Never ask for a wake in the past: overdue work runs while the machine is up.
    let at = at.max(now);
    Idle { idle: why_not.is_empty(), why_not, wake_at: at.to_rfc3339(), wake_for }
}

/// What's in flight that sleeping would cut short.
fn busy(state: &AppState, agents: &[Agent]) -> Vec<String> {
    let name = |id: &str| agents.iter().find(|a| a.id == id).map_or_else(|| id.to_string(), |a| a.name.clone());
    let mut why = Vec::new();
    let rt = state.rt.lock().unwrap();
    let mut running: Vec<String> = rt.running.keys().map(|id| name(id)).collect();
    running.sort();
    why.extend(running.into_iter().map(|n| format!("{n} is running")));
    let mut queued: Vec<String> = rt
        .queued
        .iter()
        .filter(|(_, q)| !q.is_empty())
        .map(|(id, _)| id)
        .chain(rt.queued_messages.iter().filter(|(_, q)| !q.is_empty()).map(|(id, _)| id))
        .chain(rt.grill_queued.iter().filter(|(_, q)| !q.is_empty()).map(|(id, _)| id))
        .filter(|id| !rt.running.contains_key(*id))
        .map(|id| name(id))
        .collect();
    queued.sort();
    queued.dedup();
    why.extend(queued.into_iter().map(|n| format!("{n} has work queued")));
    let mut probing: Vec<String> = rt.probing.iter().filter(|id| !id.starts_with("watch:")).map(|id| name(id)).collect();
    probing.sort();
    why.extend(probing.into_iter().map(|n| format!("{n}'s heartbeat probes are running")));
    if rt.probing.iter().any(|id| id.starts_with("watch:")) {
        why.push("a watched command is running".into());
    }
    let mut dreaming: Vec<String> = rt.dreaming.iter().map(|id| name(id)).collect();
    dreaming.sort();
    why.extend(dreaming.into_iter().map(|n| format!("{n}'s memory is being tidied")));
    if rt.clean.running || rt.sweep.running {
        why.push("a clean of agents' build output is running".into());
    }
    drop(rt);
    if crate::updater::pending(state) {
        why.push("an update is waiting".into());
    }
    why
}

fn waits_for_ci(state: &AppState) -> bool {
    state.db.deliveries_in_state("running").unwrap_or_default().iter().any(|d| !d.local && d.tickets.iter().any(crate::delivery::waits_for_ci))
}

/// `GET /api/hosted/idle`: for the supervisor on the machine (reached on localhost, never from outside).
pub async fn idle(State(state): State<AppState>) -> Json<Idle> {
    let agents = state.db.list_agents().unwrap_or_default();
    Json(report(busy(&state, &agents), &agents, waits_for_ci(&state), Utc::now()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tasks::tests::{agent, state};

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    #[test]
    fn wakes_for_the_earliest_heartbeat_loop_or_schedule() {
        let st = state();
        let now = at("2026-11-27T10:00:00Z");
        let mut a = agent(&st, "Builder");
        a.interval_minutes = 60;
        a.next_run_at = Some("2026-11-27T11:00:00Z".into());
        let mut b = agent(&st, "Tester");
        b.repeat = Some(crate::loops::Loop { prompt: "check".into(), interval_minutes: 30, next_at: "2026-11-27T10:30:00Z".into() });
        b.schedules.push(crate::schedules::Schedule { id: "s".into(), prompt: "p".into(), every: None, time: None, next_at: "2026-11-27T10:45:00Z".into() });
        let r = report(vec![], &[a.clone(), b], false, now);
        assert_eq!((r.idle, r.wake_at.as_str(), r.wake_for.as_str()), (true, "2026-11-27T10:30:00+00:00", "loop: Tester"));

        // A stopped heartbeat's leftover time doesn't count; the safety net does.
        a.interval_minutes = 0;
        let r = report(vec![], &[a], false, now);
        assert_eq!((r.wake_at.as_str(), r.wake_for.as_str()), ("2026-11-27T16:00:00+00:00", "safety net"));
    }

    #[test]
    fn wakes_for_an_agents_own_wake_and_its_watched_command() {
        let st = state();
        let now = at("2026-11-27T10:00:00Z");
        let mut a = agent(&st, "Watcher");
        let wake = |at: &str, watch: Option<&str>, checked: Option<&str>| crate::heartbeat::Wake {
            id: "w".into(), at: at.into(), reason: "look at CI".into(), created_at: "2026-11-27T09:00:00Z".into(), enabled: true,
            watch: watch.map(String::from), approved: true, refused: None, watch_fingerprint: None, watch_output: None, watch_checked_at: checked.map(String::from),
        };
        a.wakes.push(wake("2026-11-27T12:00:00Z", None, None));
        let r = report(vec![], std::slice::from_ref(&a), false, now);
        assert_eq!((r.wake_at.as_str(), r.wake_for.as_str()), ("2026-11-27T12:00:00+00:00", "wake: Watcher"));
        // A watched command is looked at again `MIN_WAKE` (5) minutes after its last check.
        a.wakes[0] = wake("2026-11-27T12:00:00Z", Some("gh pr checks 4"), Some("2026-11-27T09:58:00Z"));
        let r = report(vec![], std::slice::from_ref(&a), false, now);
        assert_eq!((r.wake_at.as_str(), r.wake_for.as_str()), ("2026-11-27T10:03:00+00:00", "watch: Watcher"));
        // One the user turned off doesn't wake the machine.
        a.wakes[0].enabled = false;
        assert_eq!(report(vec![], &[a], false, now).wake_for, "safety net");
    }

    #[test]
    fn stays_up_for_work_in_flight_and_work_about_to_come_due() {
        let st = state();
        let now = at("2026-11-27T10:00:00Z");
        let r = report(vec!["Builder is running".into()], &[], false, now);
        assert_eq!((r.idle, r.why_not), (false, vec!["Builder is running".to_string()]));

        let mut a = agent(&st, "Builder");
        a.interval_minutes = 60;
        a.next_run_at = Some("2026-11-27T10:02:30Z".into());
        let r = report(vec![], std::slice::from_ref(&a), false, now);
        assert_eq!((r.idle, r.why_not), (false, vec!["heartbeat: Builder is due".to_string()]));

        // Overdue (the machine just woke): busy until it's sent, and the wake time is never in the past.
        a.next_run_at = Some("2026-11-27T09:00:00Z".into());
        let r = report(vec![], &[a], false, now);
        assert_eq!((r.idle, r.wake_at.as_str()), (false, "2026-11-27T10:00:00+00:00"));
    }

    #[test]
    fn a_delivery_waiting_on_ci_looks_again_in_ten_minutes() {
        let r = report(vec![], &[], true, at("2026-11-27T10:00:00Z"));
        assert_eq!((r.idle, r.wake_at.as_str(), r.wake_for.as_str()), (true, "2026-11-27T10:10:00+00:00", "ci"));
    }

    #[tokio::test]
    async fn the_endpoint_reports_running_and_queued_agents_by_name() {
        let st = state();
        let a = agent(&st, "Builder");
        let b = agent(&st, "Tester");
        {
            let mut rt = st.rt.lock().unwrap();
            rt.running.insert(a.id.clone(), Default::default());
            rt.queued.insert(a.id.clone(), vec!["more".into()]);
            rt.queued.insert(b.id.clone(), vec!["hi".into()]);
        }
        let Json(r) = idle(State(st)).await;
        assert_eq!(r.why_not, vec!["Builder is running".to_string(), "Tester has work queued".to_string()]);
        assert!(!r.idle);
    }
}
