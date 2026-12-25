use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::avatar::Avatar;

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

/// A Delivery: Loft running a spec's tickets from published to merged. One per spec, keyed by its repo
/// and spec number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Delivery {
    /// `owner/repo` on GitHub.
    pub repo: String,
    pub spec: i64,
    /// The Loft project whose team runs it; empty for one migrated from before Deliveries.
    #[serde(default)]
    pub project: String,
    /// The agent that published the spec: it builds the tickets when the team has no Dev.
    #[serde(default)]
    pub planner: String,
    /// The group that delivers it (its team): the planner's group or, with no planner, the only group whose agents
    /// work in the project. Empty when there's none: the team is then the project's agents. A record from before
    /// groups resolves it when read (`delivery::team_group`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub group: String,
    /// The spec branch; empty for one migrated from before Deliveries, until a GitHub read fills it in.
    #[serde(default)]
    pub branch: String,
    /// The draft spec PR, once it's open.
    #[serde(default)]
    pub pr: Option<i64>,
    /// "planned" (published, not started), "running" (building tickets), "final_review" (every ticket
    /// closed, the Code reviewer reviews the spec PR), "final_fixes" (the Dev fixes what it found),
    /// "needs_human" (too many final rounds), "stalled" (the run woken for its step ended without the
    /// step's call: see `resume_to`), "paused" (the user paused it: see `resume_to`), "ready" (Loft marked the spec PR ready; a plan kept in Loft waits for
    /// Merge), "merged" (a plan kept in Loft, merged) or "settled" (the PR was found ready, merged or closed).
    pub state: String,
    /// While stalled or paused: the state it goes back to ("running", "final_review" or "final_fixes", or "ready"
    /// for a Billing block or an infrastructure failure on the ready PR's CI).
    #[serde(default)]
    pub resume_to: String,
    /// Why it stalled: "usage_limit" (the plan's usage limit; see `stall_resets_at`), "api_error" (529, overloaded
    /// or a 5xx from the API), "run_failed" (any other error), "no_call" (the run ended without its call),
    /// "restart" (the run was lost when Loft restarted), "billing" (a Billing block: see `billing`), "infra" (its CI
    /// failed twice for GitHub's infrastructure: see `infra`) or "ci_queued" (a CI job sat queued too long: see
    /// `ci_queued_since`), among others.
    #[serde(default)]
    pub stall_reason: String,
    /// For a "usage_limit" stall: when the limit frees (RFC 3339), read from the run's error or, failing that,
    /// from the plan's 5-hour window. Empty for any other reason.
    #[serde(default)]
    pub stall_resets_at: String,
    /// When it stalled (RFC 3339): a new stall is a new Needs you item.
    #[serde(default)]
    pub stalled_at: String,
    /// The tickets whose step stalled it. Acting on another ticket leaves them stalled; empty when the stall
    /// isn't about a ticket (the Lead's wake, the final steps).
    #[serde(default)]
    pub stalled_on: Vec<i64>,
    /// The question the stalling run ended with, when its reply asked the user to decide something.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall_ask: Option<StallAsk>,
    /// The Lead's resumes of the last day (ADR 0006), for the brakes: how many in the hour and the day, and
    /// whether the same stall came right back. Kept across stalls.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lead_resumes: Vec<LeadResumed>,
    /// While stalled: the brake that held the Lead's resume back (shown in Needs you), empty when none did.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub brake: String,
    /// Loft's own resumes of the last day after a restart (RFC 3339), for its brakes: a `restart` stall soon
    /// after one, or past the hour's or the day's count, stays stalled for the user, so a crash loop doesn't resume forever.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub auto_resumes: Vec<String>,
    /// While stalled: a `restart` stall Loft resumes itself at start-up, so it's not pushed and the Lead isn't told.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
    /// While paused because its spec got another Owner (`delivery::pause_if_owner_lost`): their login. Resume puts
    /// `in-progress` back on the tickets it took it off.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub taken_by: String,
    /// The tickets that kept `in-progress` when that pause couldn't take it off: the mirror's poll tries again while
    /// the spec is someone else's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_label: Vec<i64>,
    /// While paused because its spec lost its Owner, so it's open to the team (`delivery::pause_if_owner_lost`): Resume
    /// makes Loft's user its Owner again, as Start does on a spec with no Owner, and puts `in-progress` back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub opened: bool,
    /// When Loft marked its spec PR ready, or set a plan kept in Loft to ready (RFC 3339): the Delivery done
    /// item and the planner's wake, once. Empty before.
    #[serde(default)]
    pub done_at: String,
    /// The ready-for-review call failed: the mirror retries it on its next poll.
    #[serde(default)]
    pub ready_retry: bool,
    /// Its spec PR merged and Loft closed the spec and its tickets GitHub left open (`delivery::close_merged`):
    /// done once. A close that failed leaves it false, so the next tick tries again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub merge_closed: bool,
    /// Its tickets, blockers first.
    #[serde(default)]
    pub tickets: Vec<DeliveryTicket>,
    /// The ticket being built now: one at a time.
    #[serde(default)]
    pub current: Option<i64>,
    /// The agent building the current ticket: the team's Dev, or the planner without one.
    #[serde(default)]
    pub dev: String,
    /// Changes rounds of the final Code Review of the whole spec PR, and then, once it's ready, of its CI.
    #[serde(default)]
    pub final_rounds: u32,
    /// After Loft marked the spec PR (or a standalone ticket's PR) ready: "following" while Loft follows its CI,
    /// which must be green before the Delivery is done, and "fixing" while the Dev fixes a red one (the
    /// Delivery is in its final fixes, or stalled, paused or waiting for the user in them). Empty otherwise.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub final_ci: String,
    /// Since when Loft follows the ready PR's CI (RFC 3339): a commit with no check waits for one from then.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub final_ci_since: String,
    /// The last commit of the fix the Dev submitted for a red CI on the ready PR: Loft follows the CI once the
    /// PR's head includes it. Empty before any fix.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub final_ci_fix: String,
    /// The short SHA of the ready PR's commit that passed with no CI run although the repo has workflows: a line on
    /// the card. Empty otherwise.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub final_no_ci: String,
    /// The GitHub Actions workflow runs of its branch (the spec branch, or a standalone ticket's), by run id, with
    /// the minutes each took: what the Delivery spent on Actions so far. See `crate::actions`.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub actions_runs: std::collections::BTreeMap<String, crate::actions::RunMinutes>,
    /// After Reopen delivery: the spec branch's newest commit when it reopened. Its commits passed a final
    /// review already, so the next one reviews only what came after. Empty before any reopen.
    #[serde(default)]
    pub reviewed_to: String,
    /// A ticket started while its spec PR was ready for review: whether Loft put the PR back to draft, and the
    /// card's line saying so (or why GitHub refused). Cleared when the PR is marked ready again or reopened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_again: Option<DraftAgain>,
    /// On a private repo: what the workflow check found when the spec was published or the Delivery started,
    /// while there's something to warn about. See `crate::workflows`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflows: Option<crate::workflows::Check>,
    /// The last Billing block on its CI: GitHub refused to run its jobs because the owner's payments failed or its
    /// spending limit was reached. Kept after Resume re-runs the jobs, so their old checks aren't taken for a new block.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billing: Option<BillingBlock>,
    /// The last CI failure that wasn't the code's but GitHub's infrastructure (a job cancelled with no newer run,
    /// failed to start, stale, or failed with no log), and Loft's re-run of it. A second one on the same commit stalls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub infra: Option<InfraFailure>,
    /// While a job of the CI Loft follows sits queued with none running: since when (RFC 3339), the later of when it
    /// queued and when the CI last moved, or when Resume gave it another `CI_QUEUE_MINUTES`. Empty otherwise.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ci_queued_since: String,
    /// The branch head Loft last read while following CI, and when it first saw it (RFC 3339): a head's "no CI ran"
    /// grace counts from when it showed up, not only from a submit. Empty until then.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ci_head: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ci_head_seen: String,
    /// The notes of the last changes verdict (a ticket's reviewer, or the final Code Review): Resume on a
    /// ticket or final review waiting for the user hands them to the Dev.
    #[serde(default)]
    pub last_notes: String,
    /// Made from a spec PR recorded before Deliveries: its tickets' states weren't recorded, so GitHub
    /// says whether they're closed.
    #[serde(default)]
    pub migrated: bool,
    /// A standalone ticket's Delivery: `spec` is the ticket's number, its one ticket. Its own branch and
    /// PR, and the ticket closes when the PR merges, not when it passes review.
    #[serde(default)]
    pub standalone: bool,
    /// A plan kept in Loft issues: `repo` is `loft:<project>`, `spec` a number Loft gives it in the project,
    /// `spec_id` the spec's Loft issue, and the spec branch lives in the project's own git repo.
    #[serde(default)]
    pub local: bool,
    #[serde(default)]
    pub spec_id: String,
    /// For a plan kept in Loft: the branch the spec branch started from and merges into.
    #[serde(default)]
    pub base: String,
    /// For a plan kept in Loft whose tickets name repos inside the project folder: each repo's base, by the
    /// repo's subfolder (`DeliveryTicket::repo`). `base` stays the project folder's.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub bases: std::collections::BTreeMap<String, String>,
    /// For a plan kept in Loft: the spec's title, to name it.
    #[serde(default)]
    pub title: String,
    /// The design its UI grill attached (`attach_design`): where the spec mockups are, for the briefs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub design: Option<Design>,
    pub created_at: String,
}

/// See [`Delivery::design`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Design {
    /// The spec mockups folder, in Loft's storage (`crate::design::mockups_dir`).
    pub dir: String,
    /// The mockups' file names in it.
    #[serde(default)]
    pub mockups: Vec<String>,
    /// The tickets that got a UI section: the UI tickets, by their number in the Delivery.
    #[serde(default)]
    pub tickets: Vec<i64>,
    /// The Designer that attached it.
    pub by: String,
    /// When (RFC 3339).
    pub attached_at: String,
    /// The UI grill session that attached it last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grill: Option<String>,
    /// On one ticket's design joined to its spec's (`/grill-ui #N`): the mockups the design already had before that
    /// grill, which it can't replace. Empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<String>,
    /// On a standalone ticket: a UI grill's attach made its ticket branch for the DESIGN.md, so the next UI grill reads
    /// the DESIGN.md there, not on the base branch.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub branch_made: bool,
}

impl Delivery {
    /// Ticket #n: on GitHub, the one in the spec's own repo (a ticket in another repo can have the same number).
    pub fn ticket(&self, n: i64) -> Option<&DeliveryTicket> {
        self.tickets.iter().find(|t| t.number == n && (self.local || t.repo.is_empty()))
    }

    pub fn ticket_mut(&mut self, n: i64) -> Option<&mut DeliveryTicket> {
        let local = self.local;
        self.tickets.iter_mut().find(|t| t.number == n && (local || t.repo.is_empty()))
    }

    /// The state its step is in: a stalled or paused one's is the state it goes back to.
    pub fn step_state(&self) -> &str {
        if matches!(self.state.as_str(), "stalled" | "paused") { &self.resume_to } else { &self.state }
    }

    /// Back to the state it stalled or paused in, if it did.
    pub fn unstall(&mut self) {
        if matches!(self.state.as_str(), "stalled" | "paused") {
            self.state = std::mem::take(&mut self.resume_to);
        }
        (self.resume_to, self.stall_reason, self.stalled_at, self.stall_resets_at) = (String::new(), String::new(), String::new(), String::new());
        self.stalled_on.clear();
        self.stall_ask = None;
        self.brake.clear();
        self.quiet = false;
        self.taken_by.clear();
        self.kept_label.clear();
        self.opened = false;
    }

    /// Ticket #n's step went ahead (its call came, or it moved to another Dev): a stall goes only when no
    /// other ticket still stalls it.
    pub fn clear_stall(&mut self, n: i64) {
        if self.state == "stalled" {
            self.stalled_on.retain(|t| *t != n);
            if self.stall_ask.as_ref().is_some_and(|a| a.ticket == Some(n)) {
                self.stall_ask = None;
            }
            // A Billing block or an infrastructure failure waits for the user's Resume, whatever its tickets do meanwhile.
            if self.stalled_on.is_empty() && !ci_stall(&self.stall_reason) {
                self.unstall();
            }
        }
    }
}

/// One resume of a Delivery by the Lead.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeadResumed {
    /// When the Lead resumed it (RFC 3339).
    pub at: String,
    /// The stall reason it resumed.
    pub reason: String,
}

/// See [`Delivery::draft_again`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DraftAgain {
    /// The PR is a draft again; false when GitHub refused, so it stayed ready for review.
    pub ok: bool,
    pub text: String,
}

/// Whether a Delivery stalled for `reason` stalled on its CI for something only the user can fix (a Billing block, an
/// infrastructure failure twice, or a job queued too long without starting): Resume re-runs the failed jobs, or gives
/// the queued ones more time.
pub fn ci_stall(reason: &str) -> bool {
    matches!(reason, "billing" | "infra" | "ci_queued")
}

/// See [`Delivery::infra`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InfraFailure {
    /// The commit whose CI failed.
    pub head: String,
    /// The workflow runs of the failed jobs: a re-run re-runs their failed jobs.
    pub runs: Vec<i64>,
    /// The failed check runs: a re-run gives its jobs new ones.
    pub checks: Vec<i64>,
    /// When Loft (or Resume) asked GitHub to re-run them (RFC 3339); empty while the Delivery is stalled for it.
    #[serde(default)]
    pub rerun_at: String,
}

/// See [`Delivery::billing`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BillingBlock {
    /// The owner's billing page on GitHub.
    pub url: String,
    /// The workflow runs whose jobs GitHub refused: Resume re-runs their failed jobs.
    pub runs: Vec<i64>,
    /// The refused check runs (each an Actions job): a re-run gives its jobs new ones.
    pub checks: Vec<i64>,
    /// When Resume asked GitHub to re-run them (RFC 3339); empty while the block waits for the user.
    #[serde(default)]
    pub rerun_at: String,
}

/// A project setting changed from Loft's default: its value, who changed it (an agent's id, empty for the user, and
/// the name it had then) and when (RFC 3339).
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectSetting {
    pub value: Value,
    pub changed_by: String,
    pub changed_by_name: String,
    pub changed_at: String,
}

/// What the agent whose run stalled a Delivery asked at the end of that run: Needs you shows it with the stall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StallAsk {
    pub agent: String,
    /// The ticket whose step the run was for; none for the Lead's or the final steps.
    #[serde(default)]
    pub ticket: Option<i64>,
    /// The question's line.
    pub question: String,
    /// The whole reply it ends.
    pub text: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeliveryTicket {
    pub number: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub blocked_by: Vec<i64>,
    /// Open blockers outside this spec, as `owner/repo#n`: the ticket isn't handed out until each closes.
    #[serde(default)]
    pub waiting_on: Vec<String>,
    /// "open", "started" (being built, or fixed), "review" (submitted), "changes" (sent back for changes while
    /// the Dev builds another ticket: its fix waits in `changes`), "closing" (passed, its close failed and is
    /// retried), "needs_human" (too many changes rounds), "elsewhere" (being built outside this Delivery:
    /// never handed out, and done when it closes) or "closed".
    pub state: String,
    /// Changes-requested rounds so far.
    #[serde(default)]
    pub rounds: u32,
    /// The commits last submitted, oldest first.
    #[serde(default)]
    pub commits: Vec<String>,
    /// This round's verdict per reviewing role ("qa", "security", "designer"), and "ci" for the CI Loft follows on GitHub:
    /// "pending" or "pass".
    #[serde(default)]
    pub verdicts: std::collections::BTreeMap<String, String>,
    /// The LoftFlow check step its verdicts are from this round: its place in `checks`, from 0. A submit starts it at
    /// the first.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub step: usize,
    /// The roles of each LoftFlow check step that applies to it this round, in order, fixed at its submit: a label
    /// or a flow changed during the round, or an agent that left, can't shift or drop a step still to run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Vec<String>>,
    /// When the commits were last submitted (RFC 3339): how long a commit with no check yet has waited for one.
    #[serde(default)]
    pub submitted_at: String,
    /// When it started waiting for CI (RFC 3339): its last reviewer passed while the CI was pending, or it was
    /// submitted to a team with no reviewers. Empty otherwise: cleared when the CI passes or a changes round starts.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ci_since: String,
    /// The commit its CI passed on with no CI at all although the repo has active workflows: no check showed up
    /// within the CI grace (a workflow's `paths` filter can skip a commit). Empty otherwise.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub no_ci: String,
    /// In a plan kept in Loft: the ticket's Loft issue (`number` is then its place in the plan).
    #[serde(default)]
    pub id: String,
    /// In a plan kept in Loft in a folder of several repos: the repo inside the project folder it changes, its
    /// subfolder (`api`). Its spec branch is made and merged there. Empty: the project folder itself.
    /// On GitHub: the ticket's own `owner/repo` when it isn't the spec's (a sub-issue in another repo), which the
    /// Delivery never hands out ("elsewhere"). Empty: the spec's repo.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repo: String,
    /// Why an "elsewhere" ticket is skipped: "is labelled in-progress" or "has its own open PR #12".
    #[serde(default)]
    pub skipped: String,
    /// A "changes" ticket's changes brief, sent to the Dev once it submits the ticket it's building.
    #[serde(default)]
    pub changes: String,
    /// The Dev building it: the Lead assigned it (`assign_ticket`), or Loft handed it to the team's Dev.
    #[serde(default)]
    pub agent: String,
    /// The notes of the last changes verdict on this ticket (what a reassigned Dev starts from).
    #[serde(default)]
    pub notes: String,
    /// What a "started" ticket waits on, after its Dev called `wait_ticket`: an issue as `owner/repo#N`, or an
    /// agent's id. Empty while it's being built. Loft wakes the Dev when that issue closes or that agent
    /// messages it.
    #[serde(default)]
    pub wait_for: String,
    /// Why it waits, in the Dev's words.
    #[serde(default)]
    pub wait_reason: String,
    /// A UI ticket (labelled `ui`): the team's Designer reviews it too, when the project has it review tickets.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ui: bool,
    /// What happened to it, oldest first: each submit, verdict and CI result, for the LoftFlow's Live thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<TicketEvent>,
    /// The agent each reviewing role sent its reviews to (role → agent id): its later rounds go to the same one.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub reviewers: std::collections::BTreeMap<String, String>,
}

/// A line of a ticket's [`DeliveryTicket::log`]: `by` a role ("dev", "qa", …, or "ci") did `what` ("built", "fixed",
/// "pass" or "changes") at `at` (RFC 3339). `note`: the first line of a changes verdict's notes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TicketEvent {
    pub at: String,
    pub by: String,
    pub what: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

impl DeliveryTicket {
    /// Adds a line to its log, now.
    pub fn logged(&mut self, by: &str, what: &str, note: &str) {
        let note = note.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
        let note = if note.chars().count() > 160 { format!("{}…", note.chars().take(159).collect::<String>()) } else { note.to_string() };
        self.log.push(TicketEvent { at: now(), by: by.into(), what: what.into(), note });
    }

    /// A ticket in `state` with nothing submitted, reviewed or assigned yet.
    pub fn new(number: i64, title: impl Into<String>, blocked_by: Vec<i64>, state: &str) -> Self {
        DeliveryTicket { number, title: title.into(), blocked_by, state: state.into(), ..Default::default() }
    }

    /// Being built: started, and its Dev isn't waiting on an issue or an agent.
    pub fn building(&self) -> bool {
        self.state == "started" && self.wait_for.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    /// Its main project: where its issues go by default. Always the first of `projects` ("" when it has
    /// none), so clients that only know one project keep working.
    #[serde(default)]
    pub project: String,
    /// Free-text label its team goes by (Acme); never a path. Empty: it has no team.
    #[serde(default)]
    pub group: String,
    /// The projects it works in, main first.
    #[serde(default)]
    pub projects: Vec<String>,
    pub personality: String,
    pub prompt: String,
    pub model: String,
    pub effort: String,
    /// Minutes between autonomous runs. 0 disables the heartbeat.
    pub interval_minutes: i64,
    /// Working hours: the windows when it may wake up on its own, and outside them it waits. Empty runs around the clock.
    /// (Named for when they meant the pauses.)
    #[serde(default)]
    pub quiet_hours: Vec<QuietWindow>,
    /// `/loop`: a prompt Loft sends again every interval until it's stopped.
    #[serde(default, rename = "loop")]
    pub repeat: Option<crate::loops::Loop>,
    /// `/schedule`: prompts Loft sends once, or at each due time of a repeat.
    #[serde(default)]
    pub schedules: Vec<crate::schedules::Schedule>,
    /// The smart heartbeat's probes and instructions (heartbeat.rs).
    #[serde(default)]
    pub heartbeat: crate::heartbeat::Heartbeat,
    /// Wakes the agent set itself with `schedule_wake`, soonest first.
    #[serde(default)]
    pub wakes: Vec<crate::heartbeat::Wake>,
    /// Heartbeat runs in a row that ended in a silent acknowledgement.
    #[serde(default)]
    pub acks_in_row: u32,
    /// When a heartbeat run last did something (didn't end in a silent acknowledgement).
    #[serde(default)]
    pub last_acted_at: Option<String>,
    pub allowed_tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    /// Map of MCP server name -> Claude Code MCP server config.
    pub mcp_servers: Value,
    pub permission_mode: String,
    /// Model for the subagents it spawns, Explore included. Empty uses Claude Code's default.
    #[serde(default)]
    pub subagent_model: String,
    /// Subagents allowed to run at once. None is Claude Code's default; 0 turns subagents off.
    #[serde(default)]
    pub max_subagents: Option<u32>,
    /// The grill instructions are in its Claude session's context. Cleared when the session is replaced
    /// or compacted, so the next grill run sends them again.
    #[serde(default)]
    pub grill_briefed: bool,
    /// Which grill instructions those are: empty for a planning grill's, `ui` for a UI grill's.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub grill_brief: String,
    /// The memory part of its system prompt, built when its Session starts and resent unchanged by every
    /// run of that Session, so saving a memory doesn't break the prompt cache. Clear and Compact drop it.
    #[serde(default)]
    pub memory_index: Option<String>,
    /// Memories already attached to a run of this Session (automatic recall), so each comes once per Session.
    /// Cleared with the Session, and by a compaction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recalled: Vec<i64>,
    /// This Session already had its memory flush (research/always-on/07): asked to save what matters before its
    /// context is summarised. Cleared with the Session, and by a compaction.
    #[serde(default)]
    pub memory_flushed: bool,
    /// When its memory was last consolidated (a dream, memory.rs), and when the next one may run.
    #[serde(default)]
    pub last_dream_at: Option<String>,
    #[serde(default)]
    pub next_dream_at: Option<String>,
    /// What it does in its team: "lead", "dev", "code_reviewer", "qa", "security", "designer" or "custom"
    /// (`planning::ROLES`). A team (the agents sharing a group, `Agent::team`) has at most one Lead. Set from the
    /// template it came from; agents saved before these roles get one once at startup.
    #[serde(default)]
    pub role: String,
    /// Fresh context for each Delivery ticket: "off", "above_80k" … "above_200k" (cleared before a new
    /// ticket when its context is at N thousand tokens or above) or "always". A Lead follows it only as the agent
    /// building the tickets.
    #[serde(default = "default_fresh_context")]
    pub fresh_context: String,
    /// The ticket it last worked on (`<repo>#<ticket>`, a Loft issue id in a plan kept in Loft, or
    /// `<repo>#<spec>/final` for the spec PR's final review), from a Delivery wake or an agent's message
    /// naming it: one about another ticket is a ticket boundary, where Fresh context applies.
    #[serde(default)]
    pub delivery_ticket: Option<String>,
    pub avatar: Avatar,
    pub status: String,
    pub status_text: String,
    pub session_id: Option<String>,
    /// Tokens in the Claude session's context as of its last reply. None until a run reports one.
    #[serde(default)]
    pub context_tokens: Option<u64>,
    /// The `/goal` condition active in its Claude session, as its runs last showed it: set by `/goal`, gone when
    /// the goal passes or is cleared. None when there's none.
    #[serde(default)]
    pub goal: Option<String>,
    pub last_run_at: Option<String>,
    /// When its last run ended, so the idle time survives a restart. None until a run ends.
    #[serde(default)]
    pub last_run_ended_at: Option<String>,
    pub next_run_at: Option<String>,
    pub total_cost_usd: f64,
    /// The running total Claude Code last reported for `session_id`, so a run's cost is what it added.
    #[serde(default)]
    pub session_cost_usd: f64,
    pub created_at: String,
    /// Loft's own agent: always present, and the user can't delete it.
    #[serde(default)]
    pub builtin: bool,
    /// The agent that created this one, if an agent did. None when the user did.
    #[serde(default)]
    pub created_by: Option<String>,
    /// Hosted, in an org: the member who shared it with the org (org.rs). Its memories and files are then the org's,
    /// and every member has a copy. None: it's this member's own.
    #[serde(default)]
    pub shared_by: Option<String>,
    /// When the last run the user started (by a message or a schedule) ended with a reply or an error.
    #[serde(default)]
    pub replied_at: Option<String>,
    /// The user's read mark: they have seen its chat up to here, in any client.
    #[serde(default)]
    pub read_at: Option<String>,
}

/// The Fresh context of an agent saved before the setting existed: it keeps the old default.
pub fn default_fresh_context() -> String {
    "above_80k".into()
}

/// The Fresh context a new agent starts with, from the dialog, a template or an agent: rereading the code each
/// ticket costs less than carrying ~96k tokens of context through every call (measured on a 12-ticket spec).
pub const NEW_AGENT_FRESH_CONTEXT: &str = "always";

impl Agent {
    /// Its team's name: its group. Empty: it has no team.
    pub fn team(&self) -> &str {
        self.group.trim()
    }

    /// Whether `project` is one it works in.
    pub fn has_project(&self, project: &str) -> bool {
        self.projects.iter().any(|p| p == project.trim())
    }

    /// An Unread reply: a run the user started ended after their read mark.
    pub fn unread_reply(&self) -> bool {
        let at = |t: &Option<String>| t.as_deref().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
        match (at(&self.replied_at), at(&self.read_at)) {
            (Some(r), Some(read)) => r > read,
            (r, _) => r.is_some(),
        }
    }
}

/// A weekly window when an agent may wake up on its own, in this Mac's local time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuietWindow {
    /// Days the window starts on, 0 = Monday … 6 = Sunday.
    pub days: Vec<u8>,
    /// "HH:MM". An end before the start runs past midnight; equal times cover the whole day.
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: i64,
    pub agent_id: String,
    pub run_id: Option<String>,
    /// user | assistant | system
    pub role: String,
    /// text | thinking | tool_use | tool_result | permission | error | run_start | run_end
    pub kind: String,
    pub content: String,
    pub meta: Value,
    pub created_at: String,
}

/// One entry in a task's thread.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskComment {
    pub id: i64,
    pub task_id: String,
    /// "user", or the id of the agent that wrote it.
    pub author: String,
    /// comment (someone wrote it) | note (an agent's progress note) | status (a change: started, done, reassigned…)
    pub kind: String,
    pub text: String,
    pub meta: Value,
    pub created_at: String,
}

/// A Lead's proposed LoftFlow (loftflow.rs): `before` is the flow when it was proposed, `after` the proposal, both JSON.
#[derive(Clone, Debug)]
pub struct LoftFlowProposal {
    pub id: i64,
    pub project: String,
    pub agent_id: String,
    pub title: String,
    pub reason: String,
    pub before: String,
    pub after: String,
    pub created_at: String,
}

/// A chat message kept in Saved: a copy of its text with where it came from.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedItem {
    pub id: i64,
    pub title: String,
    pub tag: String,
    /// The message as Markdown.
    pub content: String,
    /// The agent whose chat it was saved from, and its name then: it may be deleted since.
    pub agent_id: String,
    pub agent_name: String,
    pub message_id: i64,
    pub created_at: String,
    pub updated_at: Option<String>,
    /// The pull request of its last export to a project's docs (`pull_requests.id`), if any.
    pub export_pr: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Memory {
    pub id: i64,
    pub agent_id: String,
    /// One line, listed in the agent's system prompt.
    pub title: String,
    /// The full text, read with `recall`.
    pub content: String,
    pub tags: String,
    pub created_at: String,
    /// When `update` last rewrote it; memories never updated (or saved before this existed) have none.
    pub updated_at: Option<String>,
    /// What kind of fact it is (`memory::TYPES`): user, feedback, project, reference, episode or procedure.
    /// Empty for a memory saved before types, until a dream gives it one.
    #[serde(rename = "type", default)]
    pub kind: String,
    /// "agent": the agent's own. "team": every agent of its team (`team`) sees it.
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub team: String,
    /// The user pinned it: always in the agent's memory index.
    #[serde(default)]
    pub pinned: bool,
    /// Since when this version holds (bi-temporal: a fact's history survives its updates).
    #[serde(default)]
    pub valid_from: String,
    /// When it stopped holding: forgotten, merged, contradicted or replaced by a newer version. None: current.
    #[serde(default)]
    pub valid_to: Option<String>,
    /// The memory that replaced it (a merge or a contradiction).
    #[serde(default)]
    pub superseded_by: Option<i64>,
    /// An old version of that memory, kept when it was rewritten.
    #[serde(default)]
    pub version_of: Option<i64>,
    /// Why it ended: "updated", "forgotten", "merged", "contradicted", "edited by you"…
    #[serde(default)]
    pub end_reason: String,
    /// Where the fact came from: user, agent_run, web, github, email, agent, dream, import. Empty for older ones.
    #[serde(default)]
    pub source: String,
    /// The run (agent_run, user, web…) or agent (agent) behind `source`.
    #[serde(default)]
    pub source_ref: String,
    #[serde(default)]
    pub confidence: Option<f64>,
    #[serde(default)]
    pub last_used_at: Option<String>,
    #[serde(default)]
    pub use_count: i64,
    /// Unused for a long time (memory.rs `STALE_AFTER_DAYS`): left out of the index, never deleted.
    #[serde(default)]
    pub stale: bool,
}

/// A change to a memory; `None` keeps that part.
#[derive(Debug, Default, Clone, Deserialize)]
pub struct MemoryEdit {
    pub title: Option<String>,
    pub content: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub pinned: Option<bool>,
    pub tags: Option<String>,
    /// A new, lower-trust source for the new text (memory.rs `update`); never from the API.
    #[serde(skip)]
    pub source: Option<String>,
}

/// Why `edit_memory` or `forget_memory` couldn't change a memory.
#[derive(Debug, PartialEq)]
pub enum MemoryGone {
    /// The agent (or its team) has no memory with that id.
    Missing,
    /// It ended (forgotten, merged, or an old version); `Some` names the memory that replaced it.
    Ended(Option<i64>),
}

/// A title for a memory saved before titles existed: its first line, cut at about 80 characters.
pub fn title_from(content: &str) -> String {
    let line = content.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.chars().count() <= 80 {
        return line.to_string();
    }
    let cut: String = line.chars().take(80).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head).trim_end();
    format!("{cut}…")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub id: String,
    pub agent_id: String,
    /// prompt (blocked tool call) | request (agent asked explicitly)
    pub source: String,
    pub tool_name: String,
    pub input: Value,
    /// Loft's sentence for the ask (for `request`, the agent's own words).
    pub reason: String,
    /// The agent's own words under Loft's sentence (set_group, create_agent, set_schedule), quoted on the cards.
    #[serde(default)]
    pub said: String,
    /// Suggested rule to add to allowed_tools when granted "always".
    pub rule: String,
    /// pending | allowed_once | allowed_always | denied | expired
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct PullRequest {
    pub id: String,
    pub agent_id: String,
    /// owner/repo
    pub slug: String,
    pub number: i64,
    pub url: String,
    /// The tool call that opened it; the chat renders the card right after it.
    pub tool_use_id: Option<String>,
    pub title: String,
    /// open | closed | merged
    pub state: String,
    pub draft: bool,
    /// None while GitHub is still computing it.
    pub mergeable: Option<bool>,
    /// clean | dirty | blocked | behind | unstable | has_hooks | draft | unknown
    pub mergeable_state: String,
    pub merge_methods: Vec<String>,
    /// The method the card's Merge uses: the project's merge method, when the repo allows it (#468).
    pub merge_method: String,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub author: String,
    pub additions: i64,
    pub deletions: i64,
    pub changed_files: i64,
    pub commits: i64,
    pub comments: i64,
    /// { total, passed, failed, pending }
    pub checks: Value,
    pub merged_by: Option<String>,
    pub merged_at: Option<String>,
    pub closed_at: Option<String>,
    pub error: Option<String>,
    pub checked_at: Option<String>,
    pub created_at: String,
    /// GitHub's ETag for the PR, so an unchanged one costs a free 304.
    pub etag: Option<String>,
    /// The head commit `checks` were read for; settled checks there aren't read again.
    pub checks_sha: String,
    /// GitHub answered 404/410: the PR (or its repo) is gone, so it's no longer polled.
    pub gone: bool,
    /// The PR's label names, from the payload the poller already reads (the verdicts show from them).
    pub labels: Vec<String>,
    /// The head commit the pass labels (tests:green, qa:passed, security:passed) were set for, so a new head clears them.
    pub passes_sha: String,
    /// GitHub's node id, which marking a draft ready (GraphQL) needs.
    pub node_id: String,
    /// What the files changed at `kind_sha` make this PR: ios | ui | backend | docs (it decides the verdicts it needs).
    pub kind: String,
    pub kind_sha: String,
    /// Some head of this PR touched `.github/workflows/` or `.github/actions/` (also renamed from there): on a branch of
    /// the repo those run with its secrets on push, so the card and Needs you flag it (#701). Sticky: a later head that
    /// reverts the change, or a files read that fails, never clears it. More files than one page lists counts as
    /// touching them. None: not read yet, as for a PR stored before it existed, so its files are read once more.
    pub changes_workflows: Option<bool>,
    /// What the workflow and action changes were, last time a head had some: a hash of those files' names, status and
    /// blob shas (the head itself when there were more files than one page lists). Needs you keys its item by it, so a
    /// dismissed warning comes back when they change again, and not on every push of the same change.
    pub workflows_key: String,
    /// Commits on the base branch the head doesn't have, from GitHub's compare; 0 when up to date or unknown.
    pub behind_by: i64,
    /// The head commit Loft marked ready, so it is done once and a draft the user chose to keep isn't flipped again.
    pub ready_sha: String,
    /// The head commit the team's Lead was told is ready to merge (every verdict it needs passed), so it is told once.
    pub ready_told_sha: String,
}

/// A Loft issue (stored as a task): a personal todo, or work handed to an agent. It is shaped like a
/// GitHub issue (title, markdown description, labels, owner, open or closed) plus what Loft adds: an
/// agent, an execution status and a thread. Agents report progress on the tasks they own through MCP;
/// the user owns the rest.
///
/// Serialized by hand (below) so the API also carries `state`, derived from `status`.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct Task {
    pub id: String,
    pub title: String,
    /// Markdown.
    pub description: String,
    /// Label names, as on GitHub. Items stored before labels existed load with none.
    pub labels: Vec<String>,
    /// The GitHub login of the person who owns it, or empty. Always a person, never an agent.
    pub owner: String,
    /// The GitHub issue it mirrors, if any. None: a Loft-only issue.
    pub github: Option<GithubLink>,
    /// todo (personal; never runs by itself) | work (meant for an agent)
    pub kind: String,
    /// inbox | ready | in_progress | blocked | waiting_approval | done | failed | cancelled
    pub status: String,
    /// low | normal | high | urgent
    pub priority: String,
    pub project: String,
    pub agent_id: Option<String>,
    pub parent_id: Option<String>,
    pub depends_on: Vec<String>,
    pub due_at: Option<String>,
    /// "user", or the id of the agent that created it (a delegated subtask).
    pub created_by: String,
    /// Latest progress note from the agent working on it.
    pub note: String,
    pub summary: String,
    pub error: String,
    pub created_at: String,
    pub updated_at: String,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    /// It was linked to a GitHub issue once: it may hold text edited there, even after the link is gone.
    pub was_on_github: bool,
}

fn read_agent(c: &Connection, id: &str) -> Result<Option<Agent>> {
    let data: Option<String> = c.query_row("SELECT data FROM agents WHERE id = ?1", [id], |r| r.get(0)).optional()?;
    Ok(match data {
        Some(d) => Some(serde_json::from_str(&d)?),
        None => None,
    })
}

/// The team whose memories an agent sees (memory::ctx): its group, unless it's a shared agent.
const AGENT_TEAM: &str = "trim(COALESCE(json_extract(data, '$.group'), ''))";
const NOT_SHARED: &str = "json_extract(data, '$.shared_by') IS NULL";

fn write_agent(c: &Connection, a: &Agent) -> Result<()> {
    let was: Option<String> = c.query_row(&format!("SELECT {AGENT_TEAM} FROM agents WHERE id = ?1 AND {NOT_SHARED}"), [&a.id], |r| r.get(0)).optional()?;
    c.execute(
        "INSERT INTO agents (id, data, created_at, position)
         VALUES (?1, ?2, ?3, (SELECT COALESCE(MAX(position), 0) + 1 FROM agents))
         ON CONFLICT(id) DO UPDATE SET data = excluded.data",
        params![a.id, serde_json::to_string(a)?, a.created_at],
    )?;
    if let Some(team) = was.filter(|t| !t.is_empty() && t != a.team()) {
        let to = if a.shared_by.is_none() { a.team() } else { "" };
        if !to.is_empty() && !team_has_agents(c, &team)? {
            // The team's last agent moved: the team's memories go with it, joining the new group's when it has some.
            c.execute("UPDATE memories SET team = ?2 WHERE scope = 'team' AND team = ?1", params![team, to])?;
        } else {
            // It left its team: the team memories it wrote stay the team's, with no owner, and don't follow it.
            c.execute("UPDATE memories SET agent_id = '' WHERE agent_id = ?1 AND ?1 <> '' AND scope = 'team' AND team = ?2", params![a.id, team])?;
            forget_empty_team(c, &team)?;
        }
    }
    Ok(())
}

/// Whether a non-shared agent is in `team`.
fn team_has_agents(c: &Connection, team: &str) -> Result<bool> {
    Ok(c.query_row(&format!("SELECT EXISTS (SELECT 1 FROM agents WHERE {AGENT_TEAM} = ?1 AND {NOT_SHARED})"), [team], |r| r.get(0))?)
}

/// With no agent of its own left in `team`, nobody can see or delete its ownerless memories, and a group given that
/// name later must not inherit them: they go.
fn forget_empty_team(c: &Connection, team: &str) -> Result<()> {
    if team.is_empty() {
        return Ok(());
    }
    if !team_has_agents(c, team)? {
        c.execute("DELETE FROM memories WHERE agent_id = '' AND scope = 'team' AND team = ?1", [team])?;
    }
    Ok(())
}

/// Where a mirrored Loft issue lives on GitHub, and what Loft last read of it there.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct GithubLink {
    /// owner/name
    pub repo: String,
    pub number: i64,
    /// GitHub's database id of the issue, which sub-issue and dependency links take.
    pub id: i64,
    pub url: String,
    /// open | closed, as GitHub last said.
    pub state: String,
    /// GitHub's `updated_at` for the issue when Loft last read it.
    pub updated_at: String,
    /// GitHub's own count of its sub-issues (`sub_issues_summary`): all, and the closed ones. Zero when it has none.
    pub sub_total: i64,
    pub sub_done: i64,
    /// The login of who opened the issue on GitHub (Loft's token's user for one Loft published).
    /// Empty on a link saved before it was kept, until the issue is read again.
    pub author: String,
}

impl Task {
    /// `open` or `closed`, as on GitHub: done and cancelled are closed, everything else is open.
    pub fn state(&self) -> &'static str {
        if matches!(self.status.as_str(), "done" | "cancelled") { "closed" } else { "open" }
    }
}

impl Serialize for Task {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut m = s.serialize_struct("Task", 27)?;
        m.serialize_field("id", &self.id)?;
        m.serialize_field("title", &self.title)?;
        m.serialize_field("description", &self.description)?;
        m.serialize_field("labels", &self.labels)?;
        m.serialize_field("owner", &self.owner)?;
        m.serialize_field("state", self.state())?;
        m.serialize_field("github", &self.github)?;
        m.serialize_field("kind", &self.kind)?;
        m.serialize_field("status", &self.status)?;
        m.serialize_field("priority", &self.priority)?;
        m.serialize_field("project", &self.project)?;
        m.serialize_field("agent_id", &self.agent_id)?;
        m.serialize_field("parent_id", &self.parent_id)?;
        m.serialize_field("depends_on", &self.depends_on)?;
        m.serialize_field("due_at", &self.due_at)?;
        m.serialize_field("created_by", &self.created_by)?;
        m.serialize_field("note", &self.note)?;
        m.serialize_field("summary", &self.summary)?;
        m.serialize_field("error", &self.error)?;
        m.serialize_field("created_at", &self.created_at)?;
        m.serialize_field("updated_at", &self.updated_at)?;
        m.serialize_field("started_at", &self.started_at)?;
        m.serialize_field("completed_at", &self.completed_at)?;
        m.serialize_field("was_on_github", &self.was_on_github)?;
        m.end()
    }
}

/// How many days of run ends the run ledger keeps: enough for the previous Usage week and the Stats tab's
/// 12 calendar weeks.
pub const RUN_LEDGER_DAYS: i64 = 85;

/// How many heartbeat checks each agent's log keeps.
pub const KEEP_BEATS: i64 = 300;

pub fn now() -> String {
    Utc::now().to_rfc3339()
}

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS agents (
    id TEXT PRIMARY KEY,
    data TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL,
    run_id TEXT,
    role TEXT NOT NULL,
    kind TEXT NOT NULL,
    content TEXT NOT NULL,
    meta TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS messages_agent ON messages(agent_id, id);
CREATE TABLE IF NOT EXISTS memories (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    content TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT
);
CREATE INDEX IF NOT EXISTS memories_agent ON memories(agent_id, id);
CREATE TABLE IF NOT EXISTS handoffs (
    id TEXT PRIMARY KEY,
    data TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS permissions (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    data TEXT NOT NULL,
    created_at TEXT NOT NULL
);
-- The newest-first lists read these indexes instead of sorting (#1269). DESC keeps rows with equal keys in the
-- order they were added, as the sort did.
CREATE INDEX IF NOT EXISTS permissions_created ON permissions(created_at DESC);
CREATE TABLE IF NOT EXISTS pull_requests (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    slug TEXT NOT NULL,
    number INTEGER NOT NULL,
    data TEXT NOT NULL,
    created_at TEXT NOT NULL,
    UNIQUE(agent_id, slug, number)
);
CREATE INDEX IF NOT EXISTS pull_requests_created ON pull_requests(created_at DESC);
CREATE INDEX IF NOT EXISTS pull_requests_number ON pull_requests(slug, number, created_at DESC);
CREATE TABLE IF NOT EXISTS tasks (
    id TEXT PRIMARY KEY,
    data TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS tasks_created ON tasks(created_at DESC);
CREATE TABLE IF NOT EXISTS grill_sessions (
    id TEXT PRIMARY KEY,
    agent_id TEXT NOT NULL,
    data TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS grill_sessions_agent ON grill_sessions(agent_id, created_at);
CREATE TABLE IF NOT EXISTS push_seen (
    item_id TEXT PRIMARY KEY,
    seen_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS devices (
    token TEXT PRIMARY KEY,
    data TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS task_comments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id TEXT NOT NULL,
    author TEXT NOT NULL,
    kind TEXT NOT NULL,
    text TEXT NOT NULL,
    meta TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS task_comments_task ON task_comments(task_id, id);
CREATE TABLE IF NOT EXISTS needs_you_dismissed (
    item_id TEXT PRIMARY KEY,
    dismissed_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS needs_you_seen (
    item_id TEXT PRIMARY KEY,
    seen_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS published_issues (
    slug TEXT NOT NULL,
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    number INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY(slug, kind, key)
);
CREATE TABLE IF NOT EXISTS deliveries (
    repo TEXT NOT NULL,
    spec INTEGER NOT NULL,
    state TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY(repo, spec)
);
CREATE INDEX IF NOT EXISTS deliveries_spec ON deliveries(spec DESC);
CREATE TABLE IF NOT EXISTS pending_fyis (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL,
    prompt TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS pending_fyis_agent ON pending_fyis(agent_id, id);
-- The All-time spend: one row, added to at every run end and never lowered.
CREATE TABLE IF NOT EXISTS all_time_spend (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    runs INTEGER NOT NULL,
    cost_usd REAL NOT NULL
);
-- Each agent's port range, by slot (ports.rs); deleting the agent frees it.
CREATE TABLE IF NOT EXISTS port_ranges (
    slot INTEGER PRIMARY KEY,
    agent_id TEXT NOT NULL UNIQUE
);
-- The per-project option "the Lead can start and resume Deliveries" (lead_delivery.rs): one row once changed, else defaults.
CREATE TABLE IF NOT EXISTS lead_delivery_options (
    project TEXT PRIMARY KEY,
    data TEXT NOT NULL
);
-- Every change to it: who, when, and the values before and after.
CREATE TABLE IF NOT EXISTS lead_delivery_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT NOT NULL,
    at TEXT NOT NULL,
    by TEXT NOT NULL,
    before TEXT NOT NULL,
    after TEXT NOT NULL
);
-- Each project's LoftFlow (loftflow.rs): one row once the user changed it, else the default from its Ticket reviewers.
CREATE TABLE IF NOT EXISTS loftflows (
    project TEXT PRIMARY KEY,
    data TEXT NOT NULL
);
-- Every change to it: who, when, the flow before and after, and for an approved Lead's proposal its reason.
CREATE TABLE IF NOT EXISTS loftflow_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT NOT NULL,
    at TEXT NOT NULL,
    by TEXT NOT NULL,
    before TEXT NOT NULL,
    after TEXT NOT NULL,
    note TEXT NOT NULL DEFAULT ''
);
-- A Lead's proposed LoftFlow, waiting in Needs you until the user approves or rejects it: one per project.
CREATE TABLE IF NOT EXISTS loftflow_proposals (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    project TEXT NOT NULL UNIQUE,
    agent_id TEXT NOT NULL,
    title TEXT NOT NULL,
    reason TEXT NOT NULL,
    before TEXT NOT NULL,
    after TEXT NOT NULL,
    created_at TEXT NOT NULL
);
-- Paired clients are gone: drop the table, and the token hashes in it, where an earlier build made it.
DROP TABLE IF EXISTS paired_clients;
-- Each agent's own Simulator device (simulator.rs); deleting the agent deletes it, and its row goes once the device has.
CREATE TABLE IF NOT EXISTS agent_devices (
    agent_id TEXT PRIMARY KEY,
    udid TEXT NOT NULL
);
-- Each project's settings changed from Loft's default (project_settings.rs): the value as JSON, and who changed it
-- and when. `changed_by` is the agent's id, empty for the user.
CREATE TABLE IF NOT EXISTS project_settings (
    project TEXT NOT NULL,
    key TEXT NOT NULL,
    value TEXT NOT NULL,
    changed_by TEXT NOT NULL,
    changed_by_name TEXT NOT NULL,
    changed_at TEXT NOT NULL,
    PRIMARY KEY(project, key)
);
-- Each GitHub repo's Actions minutes in a month (actions.rs): `data` is its runs read so far and its own facts, as JSON.
-- `month` is `YYYY-MM`, in UTC.
CREATE TABLE IF NOT EXISTS actions_months (
    repo TEXT NOT NULL,
    month TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY(repo, month)
);
-- Pushes agents made from their clones, read from the clones' reflogs, and whether each changed GitHub Actions
-- workflows (workflow_pushes.rs), as JSON. Kept so a warning survives a restart until the user dismisses it.
CREATE TABLE IF NOT EXISTS workflow_pushes (
    repo TEXT NOT NULL,
    sha TEXT NOT NULL,
    at TEXT NOT NULL,
    data TEXT NOT NULL,
    PRIMARY KEY(repo, sha)
);
-- Each GitHub owner's Actions quota and warnings (actions.rs), as JSON.
CREATE TABLE IF NOT EXISTS actions_owners (
    owner TEXT PRIMARY KEY,
    data TEXT NOT NULL
);
-- Saved: chat messages kept for good (saved.rs). Independent of messages and agents: deleting either keeps them.
CREATE TABLE IF NOT EXISTS saved_items (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    tag TEXT NOT NULL,
    content TEXT NOT NULL,
    agent_id TEXT NOT NULL,
    agent_name TEXT NOT NULL,
    message_id INTEGER NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT,
    export_pr TEXT
);
-- The smart heartbeat's log (heartbeat.rs): every check, whether it woke the model or not.
CREATE TABLE IF NOT EXISTS heartbeats (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    agent_id TEXT NOT NULL,
    at TEXT NOT NULL,
    outcome TEXT NOT NULL,
    reason TEXT NOT NULL DEFAULT '',
    detail TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS heartbeats_agent ON heartbeats (agent_id, id);
"#;

/// Run ends saved before #164 hold Claude Code's running total for the session, not the run's own cost.
/// Each one becomes its difference from the previous run end of the same session, keeping the reported
/// total as `session_cost_usd`, which also marks it done; the agent's lifetime total is then recomputed.
/// Old run ends don't name their session: a Resume marker does, and a cleared or fresh session runs
/// unnamed until the next one, except the last, which is the agent's current session.
fn per_run_costs(conn: &Connection) -> Result<()> {
    let agents: Vec<(String, String)> = {
        let mut st = conn.prepare(
            "SELECT id, data FROM agents WHERE id IN (SELECT agent_id FROM messages WHERE kind = 'run_end'
               AND json_extract(meta, '$.cost_usd') IS NOT NULL AND json_extract(meta, '$.session_cost_usd') IS NULL)",
        )?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (agent_id, data) in agents {
        let current = serde_json::from_str::<Value>(&data).ok().and_then(|d| d["session_id"].as_str().map(String::from));
        let tx = conn.unchecked_transaction()?;
        let rows: Vec<(i64, String, Value)> = {
            let mut st = tx.prepare(
                "SELECT id, kind, meta FROM messages WHERE agent_id = ?1 AND kind IN ('run_start', 'run_end', 'clear', 'resume') ORDER BY id",
            )?;
            st
                .query_map([&agent_id], |r| Ok((r.get(0)?, r.get(1)?, serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or(Value::Null))))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        // The session the runs belong to (None while unnamed), its last total, and each named session's last total.
        let mut sid: Option<String> = None;
        let mut prev = 0.0;
        let mut totals: HashMap<String, f64> = HashMap::new();
        let mut unnamed: Vec<(i64, Value)> = vec![];
        for (id, kind, mut meta) in rows {
            match kind.as_str() {
                "clear" => (sid, prev, unnamed) = (None, 0.0, vec![]),
                "run_start" if meta["resumed"] == Value::Bool(false) => (sid, prev, unnamed) = (None, 0.0, vec![]),
                "resume" => {
                    sid = meta["session_id"].as_str().map(String::from);
                    prev = sid.as_ref().and_then(|s| totals.get(s)).copied().unwrap_or(0.0);
                    unnamed.clear();
                }
                "run_end" => {
                    // A stopped run reported nothing.
                    let Some(total) = meta["cost_usd"].as_f64() else { continue };
                    if let Some(total) = meta["session_cost_usd"].as_f64() {
                        prev = total;
                    } else {
                        meta["cost_usd"] = run_cost(total, prev).into();
                        meta["session_cost_usd"] = total.into();
                        match &sid {
                            Some(s) => meta["session_id"] = s.as_str().into(),
                            None => unnamed.push((id, meta.clone())),
                        }
                        tx.execute("UPDATE messages SET meta = ?1 WHERE id = ?2", params![meta.to_string(), id])?;
                        prev = total;
                    }
                    if let Some(s) = &sid {
                        totals.insert(s.clone(), prev);
                    }
                }
                _ => {}
            }
        }
        if let (None, Some(cur)) = (&sid, &current) {
            for (id, mut meta) in unnamed {
                meta["session_id"] = cur.as_str().into();
                tx.execute("UPDATE messages SET meta = ?1 WHERE id = ?2", params![meta.to_string(), id])?;
            }
        }
        tx.execute(
            "UPDATE agents SET data = json_set(data, '$.total_cost_usd',
                 (SELECT COALESCE(sum(json_extract(meta, '$.cost_usd')), 0.0) FROM messages WHERE agent_id = ?1 AND kind = 'run_end'),
                 '$.session_cost_usd', ?2)
             WHERE id = ?1",
            params![agent_id, prev],
        )?;
        tx.commit()?;
    }
    Ok(())
}

/// Count `agent_id`'s run that ended at `ended_at`, and the cost its run end's `meta` holds: one more run in the
/// All-time spend, and a row in the run ledger the Usage week figures and the Stats tab read.
fn count_run_end(c: &Connection, agent_id: &str, meta: &Value, ended_at: &str) -> Result<()> {
    let cost = meta["cost_usd"].as_f64().unwrap_or(0.0);
    c.execute("UPDATE all_time_spend SET runs = runs + 1, cost_usd = cost_usd + ?1", [cost])?;
    c.execute("INSERT INTO run_ledger (ended_at, cost_usd, agent_id) VALUES (?1, ?2, ?3)", params![ended_at, cost, agent_id])?;
    Ok(())
}

/// What a run added to its session, given the running total it reported and the one before it.
/// A total that went down is a fresh session, so all of it is this run's.
pub fn run_cost(total: f64, prev: f64) -> f64 {
    if total >= prev { total - prev } else { total }
}

fn message_from_row(r: &Row) -> rusqlite::Result<Message> {
    let meta: String = r.get(6)?;
    Ok(Message {
        id: r.get(0)?,
        agent_id: r.get(1)?,
        run_id: r.get(2)?,
        role: r.get(3)?,
        kind: r.get(4)?,
        content: r.get(5)?,
        meta: serde_json::from_str(&meta).unwrap_or(Value::Null),
        created_at: r.get(7)?,
    })
}

const SAVED_COLS: &str = "id, title, tag, content, agent_id, agent_name, message_id, created_at, updated_at, export_pr";

fn saved_from_row(r: &Row) -> rusqlite::Result<SavedItem> {
    Ok(SavedItem {
        id: r.get(0)?,
        title: r.get(1)?,
        tag: r.get(2)?,
        content: r.get(3)?,
        agent_id: r.get(4)?,
        agent_name: r.get(5)?,
        message_id: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
        export_pr: r.get(9)?,
    })
}

pub const MEM_COLS: &str = "id, agent_id, title, content, tags, created_at, updated_at, type, scope, team, pinned, valid_from, valid_to, superseded_by, version_of, end_reason, source, source_ref, confidence, last_used_at, use_count, stale";

/// The memories `agent_id` sees: its own, and its team's (`team`, empty when it has none).
const VISIBLE: &str = "((agent_id = ?1 AND ?1 <> '') OR (scope = 'team' AND team = ?2 AND ?2 <> ''))";

fn memory_from_row(r: &Row) -> rusqlite::Result<Memory> {
    Ok(Memory {
        id: r.get(0)?,
        agent_id: r.get(1)?,
        title: r.get(2)?,
        content: r.get(3)?,
        tags: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
        kind: r.get(7)?,
        scope: r.get(8)?,
        team: r.get(9)?,
        pinned: r.get(10)?,
        valid_from: r.get(11)?,
        valid_to: r.get(12)?,
        superseded_by: r.get(13)?,
        version_of: r.get(14)?,
        end_reason: r.get(15)?,
        source: r.get(16)?,
        source_ref: r.get(17)?,
        confidence: r.get(18)?,
        last_used_at: r.get(19)?,
        use_count: r.get(20)?,
        stale: r.get(21)?,
    })
}

/// Memory v2's columns, added to a database made before them (research/always-on/06), and the full-text index.
fn memory_v2(conn: &Connection) -> Result<()> {
    let cols: Vec<String> = {
        let mut st = conn.prepare("SELECT name FROM pragma_table_info('memories')")?;
        st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
    };
    let mut added_valid_from = false;
    for (name, ddl) in [
        ("type", "type TEXT NOT NULL DEFAULT ''"),
        ("scope", "scope TEXT NOT NULL DEFAULT 'agent'"),
        ("team", "team TEXT NOT NULL DEFAULT ''"),
        ("pinned", "pinned INTEGER NOT NULL DEFAULT 0"),
        ("valid_from", "valid_from TEXT NOT NULL DEFAULT ''"),
        ("valid_to", "valid_to TEXT"),
        ("superseded_by", "superseded_by INTEGER"),
        ("version_of", "version_of INTEGER"),
        ("end_reason", "end_reason TEXT NOT NULL DEFAULT ''"),
        ("source", "source TEXT NOT NULL DEFAULT ''"),
        ("source_ref", "source_ref TEXT NOT NULL DEFAULT ''"),
        ("confidence", "confidence REAL"),
        ("last_used_at", "last_used_at TEXT"),
        ("use_count", "use_count INTEGER NOT NULL DEFAULT 0"),
        ("stale", "stale INTEGER NOT NULL DEFAULT 0"),
        ("embedding", "embedding BLOB"),
        ("embed_hash", "embed_hash TEXT NOT NULL DEFAULT ''"),
    ] {
        if !cols.iter().any(|c| c == name) {
            conn.execute(&format!("ALTER TABLE memories ADD COLUMN {ddl}"), [])?;
            added_valid_from |= name == "valid_from";
        }
    }
    if added_valid_from {
        // A memory saved before holds since it was last saved.
        conn.execute("UPDATE memories SET valid_from = coalesce(updated_at, created_at) WHERE valid_from = ''", [])?;
    }
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS memories_team ON memories(team) WHERE scope = 'team';
         CREATE INDEX IF NOT EXISTS memories_version ON memories(version_of) WHERE version_of IS NOT NULL;",
    )?;
    let had_fts: bool = conn.query_row("SELECT count(*) FROM sqlite_master WHERE name = 'memories_fts'", [], |r| r.get(0))?;
    conn.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS memories_fts USING fts5(title, content, tags, content='memories', content_rowid='id', tokenize='porter unicode61');
         CREATE TRIGGER IF NOT EXISTS memories_fts_ai AFTER INSERT ON memories BEGIN
             INSERT INTO memories_fts(rowid, title, content, tags) VALUES (new.id, new.title, new.content, new.tags);
         END;
         CREATE TRIGGER IF NOT EXISTS memories_fts_ad AFTER DELETE ON memories BEGIN
             INSERT INTO memories_fts(memories_fts, rowid, title, content, tags) VALUES ('delete', old.id, old.title, old.content, old.tags);
         END;
         CREATE TRIGGER IF NOT EXISTS memories_fts_au AFTER UPDATE OF title, content, tags ON memories BEGIN
             INSERT INTO memories_fts(memories_fts, rowid, title, content, tags) VALUES ('delete', old.id, old.title, old.content, old.tags);
             INSERT INTO memories_fts(rowid, title, content, tags) VALUES (new.id, new.title, new.content, new.tags);
         END;",
    )?;
    if !had_fts {
        conn.execute("INSERT INTO memories_fts(memories_fts) VALUES ('rebuild')", [])?;
    }
    Ok(())
}

/// The words of a search, as an FTS5 query any of whose words matches. None when no word is left.
pub fn fts_query(q: &str) -> Option<String> {
    const STOP: &[&str] = &[
        "the", "and", "for", "are", "was", "were", "with", "that", "this", "what", "when", "where", "which", "who", "how",
        "you", "your", "our", "can", "did", "does", "has", "have", "had", "not", "but", "its", "it's", "from", "about",
        "into", "they", "them", "then", "than", "there", "here", "will", "would", "should", "could", "a", "an", "of", "to",
        "in", "on", "at", "is", "be", "do", "we", "i", "me", "my", "or", "if", "so", "as", "by", "it", "us", "please",
    ];
    let words: Vec<String> = q
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.chars().count() >= 2 && !STOP.contains(&w.as_str()))
        .collect();
    let mut seen = std::collections::HashSet::new();
    let words: Vec<String> = words.into_iter().filter(|w| seen.insert(w.clone())).take(24).map(|w| format!("\"{w}\"")).collect();
    (!words.is_empty()).then(|| words.join(" OR "))
}

pub fn embedding_to_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn embedding_from_bytes(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

impl Db {
    /// A database several Lofts open at once (a shared agent's memories, org.rs): each waits its turn to write.
    pub fn open_shared(path: &Path) -> Result<Self> {
        let db = Self::open(path)?;
        db.0.lock().unwrap().busy_timeout(std::time::Duration::from_secs(10))?;
        Ok(db)
    }

    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // Sorts too big for the page cache stay in memory: on disk they wrote hundreds of GB a day of temp files (#1269).
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.execute_batch(SCHEMA)?;
        // It holds chats and device tokens: owner-only, with the -wal and -shm SQLite keeps beside it.
        for ext in ["", "-wal", "-shm"] {
            let mut f = path.as_os_str().to_owned();
            f.push(ext);
            let f = Path::new(&f);
            if f.is_file() {
                crate::owner_only::file(f).with_context(|| format!("couldn't make {} owner-only", f.display()))?;
            }
        }
        // Roster order the user sets by dragging; kept out of `data` so status saves can't clobber it.
        let has_position: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('agents') WHERE name = 'position'", [], |r| r.get(0))?;
        if !has_position {
            conn.execute("ALTER TABLE agents ADD COLUMN position INTEGER NOT NULL DEFAULT 0", [])?;
        }
        // A grill's status as its own column, so finding the open ones is an indexed lookup instead of
        // parsing every session. Sessions saved before it get theirs from `data`, once.
        let has_status: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('grill_sessions') WHERE name = 'status'", [], |r| r.get(0))?;
        if !has_status {
            conn.execute("ALTER TABLE grill_sessions ADD COLUMN status TEXT NOT NULL DEFAULT ''", [])?;
            conn.execute("UPDATE grill_sessions SET status = COALESCE(json_extract(data, '$.status'), '')", [])?;
        }
        // Memories saved before titles existed get their first line as title, once; the text stays the body.
        let has_title: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('memories') WHERE name = 'title'", [], |r| r.get(0))?;
        if !has_title {
            conn.execute("ALTER TABLE memories ADD COLUMN title TEXT NOT NULL DEFAULT ''", [])?;
            let old: Vec<(i64, String)> = {
                let mut st = conn.prepare("SELECT id, content FROM memories")?;
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (id, content) in old {
                conn.execute("UPDATE memories SET title = ?1 WHERE id = ?2", params![title_from(&content), id])?;
            }
        }
        // Memories saved before updates were timed have none, so they keep their creation order.
        let has_updated: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('memories') WHERE name = 'updated_at'", [], |r| r.get(0))?;
        if !has_updated {
            conn.execute("ALTER TABLE memories ADD COLUMN updated_at TEXT", [])?;
        }
        memory_v2(&conn)?;
        // LoftFlow log lines made before a Lead could propose one have no note.
        let has_note: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('loftflow_log') WHERE name = 'note'", [], |r| r.get(0))?;
        if !has_note {
            conn.execute("ALTER TABLE loftflow_log ADD COLUMN note TEXT NOT NULL DEFAULT ''", [])?;
        }
        // Saved items made before export had no PR of their own.
        let has_export: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('saved_items') WHERE name = 'export_pr'", [], |r| r.get(0))?;
        if !has_export {
            conn.execute("ALTER TABLE saved_items ADD COLUMN export_pr TEXT", [])?;
        }
        // FYIs used to wait in the agent's `data`; move any still there to their table, once.
        conn.execute_batch(
            "BEGIN;
             INSERT INTO pending_fyis (agent_id, prompt, created_at)
                 SELECT a.id, j.value, a.created_at FROM agents a, json_each(a.data, '$.pending_fyis') j ORDER BY a.id, j.key;
             UPDATE agents SET data = json_remove(data, '$.pending_fyis') WHERE json_type(data, '$.pending_fyis') IS NOT NULL;
             COMMIT;",
        )?;
        per_run_costs(&conn)?;
        // The All-time spend starts from the run history there is, once; from then on run ends add to it.
        conn.execute(
            "INSERT OR IGNORE INTO all_time_spend (id, runs, cost_usd)
             SELECT 1, count(*), COALESCE(sum(json_extract(meta, '$.cost_usd')), 0.0) FROM messages WHERE kind = 'run_end'",
            [],
        )?;
        // The run ledger: one row per run end, kept apart from the chats so clearing one or deleting an agent
        // doesn't change the period figures. It starts from the run ends there are, once, and keeps
        // RUN_LEDGER_DAYS of them (the All-time spend has its own total).
        let has_ledger: bool = conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'run_ledger'", [], |r| r.get(0))?;
        if !has_ledger {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE run_ledger (ended_at TEXT NOT NULL, cost_usd REAL NOT NULL, agent_id TEXT);
                 CREATE INDEX run_ledger_ended ON run_ledger(ended_at);
                 INSERT INTO run_ledger (ended_at, cost_usd, agent_id)
                     SELECT created_at, COALESCE(json_extract(meta, '$.cost_usd'), 0.0), agent_id FROM messages WHERE kind = 'run_end' ORDER BY id;
                 COMMIT;",
            )?;
        } else if conn.query_row("SELECT COUNT(*) FROM pragma_table_info('run_ledger') WHERE name = 'agent_id'", [], |r| r.get::<_, i64>(0))? == 0 {
            // A ledger from before the Stats tab: each row gets the agent of its run end, and the run ends it
            // already pruned come back from the chats, so the tab's 12 weeks start full. Quiet runs have no
            // run end saved: theirs stay without an agent, and the older ones stay out. The run ends' agents go
            // through a keyed temp table: looking each row up in `messages` would read all of it once per row.
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE run_ledger ADD COLUMN agent_id TEXT;
                 CREATE TEMP TABLE run_end_agents (created_at TEXT PRIMARY KEY, agent_id TEXT) WITHOUT ROWID;
                 INSERT OR IGNORE INTO run_end_agents SELECT created_at, agent_id FROM messages WHERE kind = 'run_end' ORDER BY id;
                 UPDATE run_ledger SET agent_id = (SELECT a.agent_id FROM run_end_agents a WHERE a.created_at = run_ledger.ended_at);
                 DROP TABLE run_end_agents;
                 INSERT INTO run_ledger (ended_at, cost_usd, agent_id)
                     SELECT created_at, COALESCE(json_extract(meta, '$.cost_usd'), 0.0), agent_id FROM messages
                     WHERE kind = 'run_end' AND created_at < COALESCE((SELECT min(ended_at) FROM run_ledger), '') ORDER BY id;
                 COMMIT;",
            )?;
        }
        // Needs you seen marks are forgotten when their item leaves the list, but only while Loft watches: the marks
        // of items that went while it was off go here, at start-up, after 30 days.
        conn.execute("DELETE FROM needs_you_seen WHERE seen_at < ?1", [(Utc::now() - chrono::Duration::days(30)).to_rfc3339()])?;
        conn.execute(
            "DELETE FROM run_ledger WHERE ended_at < ?1",
            [(Utc::now() - chrono::Duration::days(RUN_LEDGER_DAYS)).to_rfc3339()],
        )?;
        conn.execute("CREATE INDEX IF NOT EXISTS grill_sessions_open ON grill_sessions(agent_id, created_at) WHERE status <> 'ended'", [])?;
        // Agents saved before groups existed get their project as group and only project, once, so every
        // team stays as it was until the user changes it. Before the roles below: they save each agent back.
        conn.execute(
            "UPDATE agents SET data = json_set(data, '$.group', COALESCE(json_extract(data, '$.project'), ''),
                 '$.projects', CASE WHEN TRIM(COALESCE(json_extract(data, '$.project'), '')) = '' THEN json('[]') ELSE json_array(TRIM(json_extract(data, '$.project'))) END)
             WHERE json_type(data, '$.projects') IS NULL",
            [],
        )?;
        // Schedule windows used to say when an agent pauses; now they say when it works. Each agent's pause
        // windows become the matching working windows, once (the database's user_version marks it).
        if conn.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? < 1 {
            let rows: Vec<(String, String)> = {
                let mut st = conn.prepare("SELECT id, data FROM agents WHERE json_array_length(data, '$.quiet_hours') > 0")?;
                st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for (id, data) in rows {
                let Ok(mut v) = serde_json::from_str::<Value>(&data) else { continue };
                let Ok(paused) = serde_json::from_value::<Vec<QuietWindow>>(v["quiet_hours"].clone()) else { continue };
                v["quiet_hours"] = serde_json::to_value(crate::schedule::pauses_to_working(&paused))?;
                conn.execute("UPDATE agents SET data = ?1 WHERE id = ?2", params![v.to_string(), id])?;
            }
            conn.pragma_update(None, "user_version", 1)?;
        }
        // Memories an agent saved as the user's during a run (a run id in source_ref) are the agent's: they stay
        // trusted and recalled, only the label changes. The ones the user wrote in the Memory tab have no run id, and
        // nothing saves a `user` memory with one any more, so this needs no user_version step another branch could take.
        conn.execute("UPDATE memories SET source = 'agent_run' WHERE source = 'user' AND source_ref <> ''", [])?;
        // Agents saved before the six roles get one, once: the `lead` flag becomes Lead, and the rest come
        // from their old role, name and title. The user can change it.
        let unroled: Vec<(Value, &str)> = {
            let mut st = conn.prepare("SELECT data FROM agents")?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            rows.into_iter().filter_map(|d| serde_json::from_str::<Value>(&d).ok()).filter_map(|v| crate::planning::migrated_role(&v).map(|r| (v, r))).collect()
        };
        // Anything left "running" from a previous backend process is stale.
        let db = Db(Arc::new(Mutex::new(conn)));
        for (v, role) in unroled {
            if let Ok(mut a) = serde_json::from_value::<Agent>(v) {
                a.role = role.into();
                db.save_agent(&a)?;
            }
        }
        db.deliveries_from_spec_prs()?;
        for mut a in db.list_agents()? {
            if a.status != "idle" {
                a.status = "idle".into();
                a.status_text = String::new();
                db.save_agent(&a)?;
            }
        }
        for mut p in db.list_permissions(None)? {
            if p.status == "pending" {
                p.status = "expired".into();
                db.save_permission(&p)?;
            }
        }
        Ok(db)
    }

    // ---- agents -------------------------------------------------------

    pub fn list_agents(&self) -> Result<Vec<Agent>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT data FROM agents ORDER BY position, created_at")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = vec![];
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    /// The first agent (in list order) with `role` in `project`.
    pub fn agent_with_role(&self, project: &str, role: &str) -> Result<Option<Agent>> {
        Ok(self.agents_with_role(project, role)?.into_iter().next())
    }

    /// The agents with `role` in `project`, in list order. `project` is compared trimmed; an empty one matches nobody.
    pub fn agents_with_role(&self, project: &str, role: &str) -> Result<Vec<Agent>> {
        let project = project.trim();
        if project.is_empty() {
            return Ok(vec![]);
        }
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            // An agent works in `project` when it's its main project or one of its projects.
            "SELECT data FROM agents a WHERE json_extract(data, '$.role') = ?1
               AND (trim(json_extract(data, '$.project')) = ?2 OR EXISTS (SELECT 1 FROM json_each(a.data, '$.projects') WHERE trim(value) = ?2))
             ORDER BY position, created_at",
        )?;
        let rows = st.query_map([role, project], |r| r.get::<_, String>(0))?;
        let mut out = vec![];
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    pub fn get_agent(&self, id: &str) -> Result<Option<Agent>> {
        read_agent(&self.0.lock().unwrap(), id)
    }

    pub fn save_agent(&self, a: &Agent) -> Result<()> {
        write_agent(&self.0.lock().unwrap(), a)
    }

    /// Read-modify-write an agent under one hold of the connection lock, so concurrent updates
    /// (a status write and a context-token write, say) can't overwrite each other. `f` must not use the db.
    pub fn update_agent(&self, id: &str, f: impl FnOnce(&mut Agent)) -> Result<Option<Agent>> {
        let c = self.0.lock().unwrap();
        let Some(mut a) = read_agent(&c, id)? else {
            return Ok(None);
        };
        f(&mut a);
        write_agent(&c, &a)?;
        Ok(Some(a))
    }

    /// The running total Claude Code last reported for one of the agent's sessions; 0 when none of its runs was recorded.
    pub fn session_total(&self, agent_id: &str, session_id: &str) -> Result<f64> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row(
            "SELECT json_extract(meta, '$.session_cost_usd') FROM messages
             WHERE agent_id = ?1 AND kind = 'run_end' AND json_extract(meta, '$.session_id') = ?2
             ORDER BY id DESC LIMIT 1",
            params![agent_id, session_id],
            |r| r.get::<_, Option<f64>>(0),
        )
        .optional()?
        .flatten()
        .unwrap_or(0.0))
    }

    /// Queue an FYI's prompt text for the agent's next run.
    pub fn add_pending_fyi(&self, agent_id: &str, prompt: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("INSERT INTO pending_fyis (agent_id, prompt, created_at) VALUES (?1, ?2, ?3)", params![agent_id, prompt, now()])?;
        Ok(())
    }

    /// Logs a heartbeat check; keeps the agent's latest `KEEP_BEATS`. Returns its id.
    pub fn add_beat(&self, agent_id: &str, outcome: &str, reason: &str, detail: &str) -> Result<i64> {
        let c = self.0.lock().unwrap();
        c.execute("INSERT INTO heartbeats (agent_id, at, outcome, reason, detail) VALUES (?1, ?2, ?3, ?4, ?5)", params![agent_id, now(), outcome, reason, detail])?;
        let id = c.last_insert_rowid();
        // Ids are shared by every agent: the 300th newest of this agent's own is the cut.
        c.execute(
            "DELETE FROM heartbeats WHERE agent_id = ?1 AND id <= (SELECT id FROM heartbeats WHERE agent_id = ?1 ORDER BY id DESC LIMIT 1 OFFSET ?2)",
            params![agent_id, KEEP_BEATS],
        )?;
        Ok(id)
    }

    /// Ends the agent's latest heartbeat that woke the model with how its run went. False when none is open.
    pub fn end_beat(&self, agent_id: &str, outcome: &str, detail: &str) -> Result<bool> {
        let c = self.0.lock().unwrap();
        let n = c.execute(
            "UPDATE heartbeats SET outcome = ?2, detail = CASE WHEN ?3 = '' THEN detail ELSE ?3 END WHERE id = (SELECT MAX(id) FROM heartbeats WHERE agent_id = ?1 AND outcome = 'woke')",
            params![agent_id, outcome, detail],
        )?;
        Ok(n > 0)
    }

    /// The agent's latest heartbeat checks, newest first.
    pub fn list_beats(&self, agent_id: &str, limit: usize) -> Result<Vec<crate::heartbeat::Beat>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT id, at, outcome, reason, detail FROM heartbeats WHERE agent_id = ?1 ORDER BY id DESC LIMIT ?2")?;
        let rows = st.query_map(params![agent_id, limit as i64], |r| {
            Ok(crate::heartbeat::Beat { id: r.get(0)?, at: r.get(1)?, outcome: r.get(2)?, reason: r.get(3)?, detail: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Remove and return the agent's pending FYIs, oldest first, as (id, prompt).
    pub fn take_pending_fyis(&self, agent_id: &str) -> Result<Vec<(i64, String)>> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        let fyis = {
            let mut st = tx.prepare("SELECT id, prompt FROM pending_fyis WHERE agent_id = ?1 ORDER BY id")?;
            let rows = st.query_map([agent_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        tx.execute("DELETE FROM pending_fyis WHERE agent_id = ?1", [agent_id])?;
        tx.commit()?;
        Ok(fyis)
    }

    /// Put taken FYIs back under their old ids, so they stay ahead of any that arrived since.
    pub fn restore_pending_fyis(&self, agent_id: &str, fyis: &[(i64, String)]) -> Result<()> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        for (id, prompt) in fyis {
            tx.execute("INSERT OR IGNORE INTO pending_fyis (id, agent_id, prompt, created_at) VALUES (?1, ?2, ?3, ?4)", params![id, agent_id, prompt, now()])?;
        }
        tx.commit()?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn count_pending_fyis(&self, agent_id: &str) -> Result<usize> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT COUNT(*) FROM pending_fyis WHERE agent_id = ?1", [agent_id], |r| r.get::<_, i64>(0))? as usize)
    }

    /// Store the roster order. Ids not listed keep their position.
    pub fn reorder_agents(&self, ids: &[String]) -> Result<()> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        for (i, id) in ids.iter().enumerate() {
            tx.execute("UPDATE agents SET position = ?1 WHERE id = ?2", params![i as i64, id])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_agent(&self, id: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        let team: Option<String> = c.query_row(&format!("SELECT {AGENT_TEAM} FROM agents WHERE id = ?1 AND {NOT_SHARED}"), [id], |r| r.get(0)).optional()?;
        c.execute("DELETE FROM agents WHERE id = ?1", [id])?;
        c.execute("DELETE FROM messages WHERE agent_id = ?1", [id])?;
        // Its team's memories are the team's: they stay, with no owner. Only its own are deleted.
        c.execute("UPDATE memories SET agent_id = '' WHERE agent_id = ?1 AND ?1 <> '' AND scope = 'team'", [id])?;
        c.execute("DELETE FROM memories WHERE agent_id = ?1 AND ?1 <> ''", [id])?;
        if let Some(team) = team {
            forget_empty_team(&c, &team)?;
        }
        c.execute("DELETE FROM permissions WHERE agent_id = ?1", [id])?;
        c.execute("DELETE FROM pull_requests WHERE agent_id = ?1", [id])?;
        c.execute("DELETE FROM pending_fyis WHERE agent_id = ?1", [id])?;
        c.execute("DELETE FROM port_ranges WHERE agent_id = ?1", [id])?;
        c.execute("DELETE FROM heartbeats WHERE agent_id = ?1", [id])?;
        // Its device's row stays until the device is gone, so Loft knows it for an orphan (simulator::tidy).
        Ok(())
    }

    /// The UDID of the agent's Simulator device, if it has one.
    pub fn agent_device(&self, agent_id: &str) -> Result<Option<String>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT udid FROM agent_devices WHERE agent_id = ?1", [agent_id], |r| r.get(0)).optional()?)
    }

    pub fn set_agent_device(&self, agent_id: &str, udid: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("INSERT OR REPLACE INTO agent_devices (agent_id, udid) VALUES (?1, ?2)", params![agent_id, udid])?;
        Ok(())
    }

    /// Forgets a deleted device.
    pub fn forget_agent_device(&self, udid: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("DELETE FROM agent_devices WHERE udid = ?1", [udid])?;
        Ok(())
    }

    /// Every agent device, deleted agents' included until their device is gone, as (UDID, agent id).
    pub fn agent_devices(&self) -> Result<Vec<(String, String)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT udid, agent_id FROM agent_devices")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    /// The agent's port range slot: the one it has while `usable` keeps it, else the lowest usable free one
    /// below `slots`, kept for it. None when every one is taken.
    pub fn port_slot(&self, agent_id: &str, usable: impl Fn(i64) -> bool, slots: i64) -> Result<Option<i64>> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        let mine: Option<i64> = tx.query_row("SELECT slot FROM port_ranges WHERE agent_id = ?1", [agent_id], |r| r.get(0)).optional()?;
        if let Some(slot) = mine.filter(|&s| usable(s)) {
            return Ok(Some(slot));
        }
        tx.execute("DELETE FROM port_ranges WHERE agent_id = ?1", [agent_id])?;
        let taken: std::collections::HashSet<i64> = {
            let mut st = tx.prepare("SELECT slot FROM port_ranges")?;
            st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let Some(slot) = (0..slots).find(|s| !taken.contains(s) && usable(*s)) else { return Ok(None) };
        tx.execute("INSERT INTO port_ranges (slot, agent_id) VALUES (?1, ?2)", params![slot, agent_id])?;
        tx.commit()?;
        Ok(Some(slot))
    }

    // ---- tasks --------------------------------------------------------

    pub fn list_tasks(&self) -> Result<Vec<Task>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT data FROM tasks ORDER BY created_at DESC")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = vec![];
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    /// An agent's grill sessions, newest first.
    pub fn list_grills(&self, agent_id: &str) -> Result<Vec<crate::grill::Session>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT data FROM grill_sessions WHERE agent_id = ?1 ORDER BY created_at DESC LIMIT 20")?;
        let rows = st.query_map([agent_id], |r| r.get::<_, String>(0))?;
        let mut out = vec![];
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    /// An agent's newest grill session that hasn't ended.
    pub fn active_grill(&self, agent_id: &str) -> Result<Option<crate::grill::Session>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c
            .query_row("SELECT data FROM grill_sessions WHERE agent_id = ?1 AND status <> 'ended' ORDER BY created_at DESC LIMIT 1", [agent_id], |r| r.get(0))
            .optional()?;
        Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    /// Grill sessions that haven't ended, for the idle timeouts.
    pub fn open_grills(&self) -> Result<Vec<crate::grill::Session>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT data FROM grill_sessions WHERE status <> 'ended'")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = vec![];
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    pub fn get_grill(&self, id: &str) -> Result<Option<crate::grill::Session>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c.query_row("SELECT data FROM grill_sessions WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    pub fn save_grill(&self, s: &crate::grill::Session) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT INTO grill_sessions (id, agent_id, data, created_at, status) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data, status = excluded.status",
            params![s.id, s.agent_id, serde_json::to_string(s)?, s.created_at, s.status],
        )?;
        Ok(())
    }

    /// The issue Loft already published on `slug` for this kind (`spec`, …) and key, if any.
    pub fn published_issue(&self, slug: &str, kind: &str, key: &str) -> Result<Option<i64>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT number FROM published_issues WHERE slug = ?1 AND kind = ?2 AND key = ?3", params![slug, kind, key], |r| r.get(0)).optional()?)
    }

    pub fn record_published_issue(&self, slug: &str, kind: &str, key: &str, number: i64) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT OR REPLACE INTO published_issues (slug, kind, key, number, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![slug, kind, key, number, now()],
        )?;
        Ok(())
    }

    /// When Loft recorded this kind and key on `slug`, if it did.
    pub fn published_issue_at(&self, slug: &str, kind: &str, key: &str) -> Result<Option<String>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT created_at FROM published_issues WHERE slug = ?1 AND kind = ?2 AND key = ?3", params![slug, kind, key], |r| r.get(0)).optional()?)
    }

    /// Drops every record of this kind on `slug` that points at issue `number`, whatever its key.
    pub fn forget_published_issues_of(&self, slug: &str, kind: &str, number: i64) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("DELETE FROM published_issues WHERE slug = ?1 AND kind = ?2 AND number = ?3", params![slug, kind, number])?;
        Ok(())
    }

    pub fn get_task(&self, id: &str) -> Result<Option<Task>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c.query_row("SELECT data FROM tasks WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    /// The Loft issue that mirrors issue #n of `repo` (any case), the newest if more than one does.
    pub fn task_of_issue(&self, repo: &str, n: i64) -> Result<Option<Task>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c
            .query_row(
                "SELECT data FROM tasks WHERE json_extract(data, '$.github.number') = ?2 AND lower(json_extract(data, '$.github.repo')) = lower(?1) ORDER BY created_at DESC LIMIT 1",
                params![repo, n],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    /// A task row exactly as given, for tests that start from data an older Loft wrote.
    #[cfg(test)]
    pub(crate) fn insert_raw_task(&self, id: &str, data: &str, created_at: &str) {
        let c = self.0.lock().unwrap();
        c.execute("INSERT INTO tasks (id, data, created_at) VALUES (?1, ?2, ?3)", params![id, data, created_at]).unwrap();
    }

    pub fn save_task(&self, t: &Task) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT INTO tasks (id, data, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            params![t.id, serde_json::to_string(t)?, t.created_at],
        )?;
        Ok(())
    }

    pub fn delete_task(&self, id: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("DELETE FROM tasks WHERE id = ?1", [id])?;
        c.execute("DELETE FROM task_comments WHERE task_id = ?1", [id])?;
        Ok(())
    }

    pub fn add_task_comment(&self, task_id: &str, author: &str, kind: &str, text: &str, meta: Value) -> Result<TaskComment> {
        let c = self.0.lock().unwrap();
        let created_at = now();
        c.execute(
            "INSERT INTO task_comments (task_id, author, kind, text, meta, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![task_id, author, kind, text, meta.to_string(), created_at],
        )?;
        Ok(TaskComment { id: c.last_insert_rowid(), task_id: task_id.into(), author: author.into(), kind: kind.into(), text: text.into(), meta, created_at })
    }

    /// Thread entries by a query on their columns: `WHERE {filter}` with `args`, oldest first.
    fn task_comments_where(&self, filter: &str, args: &[&dyn rusqlite::ToSql]) -> Result<Vec<TaskComment>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(&format!("SELECT id, task_id, author, kind, text, meta, created_at FROM task_comments WHERE {filter} ORDER BY id"))?;
        let rows = st
            .query_map(args, |r| {
                let meta: String = r.get(5)?;
                Ok(TaskComment { id: r.get(0)?, task_id: r.get(1)?, author: r.get(2)?, kind: r.get(3)?, text: r.get(4)?, meta: serde_json::from_str(&meta).unwrap_or(Value::Null), created_at: r.get(6)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_task_comment(&self, id: i64) -> Result<Option<TaskComment>> {
        Ok(self.task_comments_where("id = ?1", &[&id])?.pop())
    }

    /// Comments whose GitHub state (`meta.github.state`) is this, across every thread: one read.
    pub fn task_comments_on_github(&self, github_state: &str) -> Result<Vec<TaskComment>> {
        self.task_comments_where("json_extract(meta, '$.github.state') = ?1", &[&github_state])
    }

    /// GitHub comment ids already in a thread, so a GitHub comment is added once and Loft's own aren't echoed.
    pub fn github_comment_ids(&self, task_id: &str) -> Result<Vec<i64>> {
        Ok(self.task_comments_where("task_id = ?1 AND json_extract(meta, '$.github.comment_id') IS NOT NULL", &[&task_id])?.iter().filter_map(|c| c.meta["github"]["comment_id"].as_i64()).collect())
    }

    pub fn update_task_comment(&self, id: i64, text: &str, meta: &Value) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("UPDATE task_comments SET text = ?2, meta = ?3 WHERE id = ?1", params![id, text, meta.to_string()])?;
        Ok(())
    }

    /// The newest `limit` entries (older than `before`, an id, when paging), oldest first.
    pub fn list_task_comments(&self, task_id: &str, limit: i64, before: Option<i64>) -> Result<Vec<TaskComment>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            "SELECT id, task_id, author, kind, text, meta, created_at FROM task_comments
             WHERE task_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let mut rows = st
            .query_map(params![task_id, before.unwrap_or(i64::MAX), limit], |r| {
                let meta: String = r.get(5)?;
                Ok(TaskComment {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    author: r.get(2)?,
                    kind: r.get(3)?,
                    text: r.get(4)?,
                    meta: serde_json::from_str(&meta).unwrap_or(Value::Null),
                    created_at: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.reverse();
        Ok(rows)
    }

    /// Which of these "needs you" item ids were already considered for push.
    pub fn push_seen_among(&self, ids: &[&str]) -> Result<std::collections::HashSet<String>> {
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let c = self.0.lock().unwrap();
        let marks = vec!["?"; ids.len()].join(",");
        let mut st = c.prepare(&format!("SELECT item_id FROM push_seen WHERE item_id IN ({marks})"))?;
        let rows = st.query_map(rusqlite::params_from_iter(ids), |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows.into_iter().collect())
    }

    /// Forgets push marks older than 30 days; returns how many.
    pub fn prune_push_seen(&self) -> Result<usize> {
        let c = self.0.lock().unwrap();
        let cutoff = (Utc::now() - chrono::Duration::days(30)).to_rfc3339();
        Ok(c.execute("DELETE FROM push_seen WHERE seen_at < ?1", [&cutoff])?)
    }

    /// The database file, for backups (backup.rs), which read it through a connection of their own.
    pub fn path(&self) -> Option<std::path::PathBuf> {
        self.0.lock().unwrap().path().filter(|p| !p.is_empty()).map(Into::into)
    }

    /// A copy of the whole database at `to`, a file that mustn't exist yet (`VACUUM INTO`).
    pub fn copy_to(&self, to: &Path) -> Result<()> {
        self.0.lock().unwrap().execute("VACUUM INTO ?1", [to.to_string_lossy()])?;
        Ok(())
    }

    /// Replaces `from` with `to` in every text value of every table, whatever its column's declared type, in one
    /// transaction: the absolute paths stored in chats, memories, tasks and the rest, when the agents' workspaces
    /// move (storage.rs). Returns the number of values changed.
    pub fn replace_everywhere(&self, from: &str, to: &str) -> Result<usize> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        let tables: Vec<String> = tx
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut n = 0;
        for t in tables {
            let cols: Vec<String> = tx
                .prepare("SELECT name FROM pragma_table_info(?1)")?
                .query_map([&t], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for col in cols {
                let sql = format!("UPDATE \"{t}\" SET \"{col}\" = replace(\"{col}\", ?1, ?2) WHERE typeof(\"{col}\") = 'text' AND instr(\"{col}\", ?1) > 0");
                n += tx.execute(&sql, params![from, to])?;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// Raw access for tests elsewhere in the crate that need to set up rows directly.
    #[cfg(test)]
    pub(crate) fn conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.0.lock().unwrap()
    }

    pub fn mark_push_seen(&self, item_id: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("INSERT OR IGNORE INTO push_seen (item_id, seen_at) VALUES (?1, ?2)", params![item_id, now()])?;
        Ok(())
    }

    pub fn list_devices(&self) -> Result<Vec<crate::apns::Device>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT data FROM devices ORDER BY created_at")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().filter_map(|d| serde_json::from_str(&d).ok()).collect())
    }

    pub fn get_device(&self, token: &str) -> Result<Option<crate::apns::Device>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c.query_row("SELECT data FROM devices WHERE token = ?1", [token], |r| r.get(0)).optional()?;
        Ok(data.and_then(|d| serde_json::from_str(&d).ok()))
    }

    pub fn save_device(&self, d: &crate::apns::Device) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT INTO devices (token, data, created_at) VALUES (?1, ?2, ?3) ON CONFLICT(token) DO UPDATE SET data = excluded.data",
            params![d.token, serde_json::to_string(d)?, d.created_at],
        )?;
        Ok(())
    }

    pub fn delete_device(&self, token: &str) -> Result<bool> {
        let c = self.0.lock().unwrap();
        Ok(c.execute("DELETE FROM devices WHERE token = ?1", [token])? > 0)
    }


    /// "Needs you" items the user dismissed in the last 30 days (older ones are forgotten). A flagged push
    /// (workflow_pushes.rs) is kept until then, so it goes with the dismissal that hid it, of its own
    /// `push_workflows:{repo}:{key}` item or of the `pr_workflows:{id}:{key}` one of a PR in its repo; else it would show
    /// again (#1069). The key has no repo, so a PR's dismissal is matched through the stored PR's repo (#1071).
    pub fn dismissed_needs_you(&self) -> Result<Vec<String>> {
        let c = self.0.lock().unwrap();
        let cutoff = (Utc::now() - chrono::Duration::days(30)).to_rfc3339();
        c.execute(
            "DELETE FROM workflow_pushes AS w WHERE EXISTS (SELECT 1 FROM needs_you_dismissed AS d WHERE d.dismissed_at < ?1 AND (
                d.item_id = 'push_workflows:' || w.repo || ':' || json_extract(w.data, '$.key')
                OR d.item_id IN (SELECT 'pr_workflows:' || p.id || ':' || json_extract(w.data, '$.key') FROM pull_requests AS p WHERE lower(p.slug) = lower(w.repo))))
             AND json_extract(w.data, '$.key') != ''",
            [&cutoff],
        )?;
        c.execute("DELETE FROM needs_you_dismissed WHERE dismissed_at < ?1", [&cutoff])?;
        let mut st = c.prepare("SELECT item_id FROM needs_you_dismissed")?;
        let rows = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows)
    }

    /// Whether the user dismissed Needs you item `item_id`.
    pub fn needs_you_dismissed(&self, item_id: &str) -> Result<bool> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT 1 FROM needs_you_dismissed WHERE item_id = ?1", [item_id], |_| Ok(())).optional()?.is_some())
    }

    pub fn dismiss_needs_you(&self, item_id: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("INSERT OR REPLACE INTO needs_you_dismissed (item_id, dismissed_at) VALUES (?1, ?2)", params![item_id, now()])?;
        Ok(())
    }

    /// Forgets that the user dismissed `item_id`: the next time it shows, it shows again.
    pub fn undismiss_needs_you(&self, item_id: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("DELETE FROM needs_you_dismissed WHERE item_id = ?1", [item_id])?;
        Ok(())
    }

    /// The Needs you items the user has seen (on any client). A read only: a mark goes when its item leaves the list
    /// (`forget_needs_you_seen`), or at start-up after 30 days (`open`), so one that waits longer stays seen.
    pub fn seen_needs_you(&self) -> Result<Vec<String>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT item_id FROM needs_you_seen")?;
        let rows = st.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(rows)
    }

    /// Marks these items seen; one already seen keeps its first time.
    pub fn mark_needs_you_seen(&self, item_ids: &[String]) -> Result<()> {
        let c = self.0.lock().unwrap();
        let at = now();
        for id in item_ids {
            c.execute("INSERT OR IGNORE INTO needs_you_seen (item_id, seen_at) VALUES (?1, ?2)", params![id, at])?;
        }
        Ok(())
    }

    /// Forgets that these items were seen: they left the list, so if one comes back with the same id it is new again.
    pub fn forget_needs_you_seen(&self, item_ids: &[String]) -> Result<()> {
        let c = self.0.lock().unwrap();
        for id in item_ids {
            c.execute("DELETE FROM needs_you_seen WHERE item_id = ?1", [id])?;
        }
        Ok(())
    }

    /// A comment previously posted with this client id, so a retried post isn't added twice.
    pub fn find_task_comment_by_client(&self, task_id: &str, client_id: &str) -> Result<Option<i64>> {
        let c = self.0.lock().unwrap();
        Ok(c
            .query_row(
                "SELECT id FROM task_comments WHERE task_id = ?1 AND json_extract(meta, '$.client_id') = ?2",
                params![task_id, client_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// A user message (or a line Loft added for one, like `/grill-ui`'s sent to the Designer) previously sent with
    /// this client id, so a retried send isn't delivered twice.
    pub fn find_client_message(&self, agent_id: &str, client_id: &str) -> Result<Option<Message>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row(
            "SELECT id, agent_id, run_id, role, kind, content, meta, created_at FROM messages
             WHERE agent_id = ?1 AND role IN ('user', 'system') AND json_extract(meta, '$.client_id') = ?2 LIMIT 1",
            params![agent_id, client_id],
            message_from_row,
        )
        .optional()?)
    }

    /// Messages across all agents that make up the activity feed, newest first.
    pub fn activity_messages(&self, limit: i64, before: Option<&str>) -> Result<Vec<Message>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            "SELECT id, agent_id, run_id, role, kind, content, meta, created_at FROM messages
             WHERE created_at < ?1
               AND (kind IN ('run_start', 'run_end', 'error', 'permission')
                    OR (role = 'user' AND kind = 'text' AND json_extract(meta, '$.from_agent') IS NOT NULL))
             ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = st.query_map(params![before.unwrap_or("9999"), limit], message_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // ---- messages -----------------------------------------------------

    pub fn add_message(
        &self,
        agent_id: &str,
        run_id: Option<&str>,
        role: &str,
        kind: &str,
        content: &str,
        meta: Value,
    ) -> Result<Message> {
        let c = self.0.lock().unwrap();
        let created_at = now();
        c.execute(
            "INSERT INTO messages (agent_id, run_id, role, kind, content, meta, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![agent_id, run_id, role, kind, content, meta.to_string(), created_at],
        )?;
        let id = c.last_insert_rowid();
        if kind == "run_end" {
            count_run_end(&c, agent_id, &meta, &created_at)?;
        }
        Ok(Message {
            id,
            agent_id: agent_id.into(),
            run_id: run_id.map(Into::into),
            role: role.into(),
            kind: kind.into(),
            content: content.into(),
            meta,
            created_at,
        })
    }

    pub fn get_message(&self, agent_id: &str, id: i64) -> Result<Option<Message>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row(
            "SELECT id, agent_id, run_id, role, kind, content, meta, created_at FROM messages WHERE agent_id = ?1 AND id = ?2",
            params![agent_id, id],
            message_from_row,
        )
        .optional()?)
    }

    /// The `run_start` marker of run `run_id`, before message `before`: its meta says what started the run.
    /// Walks back from `before`, so it costs the run's length, not the agent's history.
    pub fn run_start(&self, agent_id: &str, run_id: &str, before: i64) -> Result<Option<Message>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row(
            "SELECT id, agent_id, run_id, role, kind, content, meta, created_at FROM messages
             WHERE agent_id = ?1 AND id < ?3 AND run_id = ?2 AND kind = 'run_start' ORDER BY id DESC LIMIT 1",
            params![agent_id, run_id, before],
            message_from_row,
        )
        .optional()?)
    }

    /// Spec PRs recorded before Deliveries become Delivery records, once: the PR from `spec_pr`, the state
    /// from `spec_pr_settled` and `spec_pr_retry`, and the tickets and their blockers from the sub-issue and
    /// blocker links. The branch wasn't recorded, so it's read from GitHub when it's first needed.
    fn deliveries_from_spec_prs(&self) -> Result<()> {
        let c = self.0.lock().unwrap();
        let rows = |kind: &str| -> Result<Vec<(String, String, i64)>> {
            let mut q = c.prepare("SELECT slug, key, number FROM published_issues WHERE kind = ?1 ORDER BY slug, number")?;
            let r = q.query_map([kind], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(r)
        };
        let (prs, settled, retry, subs, blocks) = (rows("spec_pr")?, rows("spec_pr_settled")?, rows("spec_pr_retry")?, rows("sub_issue")?, rows("blocked_by")?);
        if prs.is_empty() {
            return Ok(());
        }
        let tx = c.unchecked_transaction()?;
        for (repo, spec, pr) in prs {
            let Ok(spec) = spec.parse::<i64>() else { continue };
            let has = |list: &[(String, String, i64)]| list.iter().any(|(r, _, p)| *r == repo && *p == pr);
            let tickets = subs
                .iter()
                .filter(|(r, k, _)| *r == repo && k.split_once('/').is_some_and(|(s, _)| s == spec.to_string()))
                .map(|(_, _, n)| {
                    let blocked_by = blocks.iter().filter(|(r, k, _)| *r == repo && k.split_once('/').is_some_and(|(t, _)| t == n.to_string())).map(|(_, _, b)| *b).collect();
                    DeliveryTicket::new(*n, "", blocked_by, "open")
                })
                .collect();
            let d = Delivery {
                repo: repo.clone(),
                spec,
                project: String::new(),
                planner: String::new(),
                group: String::new(),
                branch: String::new(),
                pr: Some(pr),
                state: if has(&settled) { "settled" } else { "planned" }.into(),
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
                ready_retry: has(&retry),
                merge_closed: false,
                tickets,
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
                migrated: true,
                standalone: false,
                local: false,
                spec_id: String::new(),
                base: String::new(),
                bases: Default::default(),
                title: String::new(),
                design: None,
                created_at: now(),
            };
            tx.execute("INSERT OR IGNORE INTO deliveries (repo, spec, state, data) VALUES (?1, ?2, ?3, ?4)", params![d.repo, d.spec, d.state, serde_json::to_string(&d)?])?;
        }
        tx.execute("DELETE FROM published_issues WHERE kind IN ('spec_pr', 'spec_pr_settled', 'spec_pr_retry')", [])?;
        tx.commit()?;
        Ok(())
    }

    /// The saved options of a project as JSON text, if it was ever changed.
    pub fn lead_delivery_options(&self, project: &str) -> Result<Option<String>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT data FROM lead_delivery_options WHERE project = ?1", params![project], |r| r.get(0)).optional()?)
    }

    /// Save a project's options and the log line for the change, together.
    pub fn save_lead_delivery_options(&self, project: &str, by: &str, before: &str, after: &str) -> Result<()> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        tx.execute("INSERT OR REPLACE INTO lead_delivery_options (project, data) VALUES (?1, ?2)", params![project, after])?;
        tx.execute(
            "INSERT INTO lead_delivery_log (project, at, by, before, after) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project, now(), by, before, after],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The latest changes to a project's options, newest first: (at, by, before, after) as stored.
    pub fn lead_delivery_log(&self, project: &str, limit: usize) -> Result<Vec<(String, String, String, String)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT at, by, before, after FROM lead_delivery_log WHERE project = ?1 ORDER BY id DESC LIMIT ?2")?;
        let rows = st.query_map(params![project, limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// A project's saved LoftFlow as JSON text, if the user ever changed it.
    pub fn loftflow(&self, project: &str) -> Result<Option<String>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT data FROM loftflows WHERE project = ?1", params![project], |r| r.get(0)).optional()?)
    }

    /// Save a project's LoftFlow and the log line for the change, together; `note` is an approved proposal's reason.
    pub fn save_loftflow(&self, project: &str, by: &str, note: &str, before: &str, after: &str) -> Result<()> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        tx.execute("INSERT OR REPLACE INTO loftflows (project, data) VALUES (?1, ?2)", params![project, after])?;
        tx.execute("INSERT INTO loftflow_log (project, at, by, before, after, note) VALUES (?1, ?2, ?3, ?4, ?5, ?6)", params![project, now(), by, before, after, note])?;
        tx.commit()?;
        Ok(())
    }

    /// The latest changes to a project's LoftFlow, newest first: (at, by, before, after, note) as stored.
    pub fn loftflow_log(&self, project: &str, limit: usize) -> Result<Vec<(String, String, String, String, String)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT at, by, before, after, note FROM loftflow_log WHERE project = ?1 ORDER BY id DESC LIMIT ?2")?;
        let rows = st.query_map(params![project, limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Save a Lead's proposal for a project, replacing the one it had waiting. Returns its id.
    pub fn propose_loftflow(&self, p: &LoftFlowProposal) -> Result<i64> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT OR REPLACE INTO loftflow_proposals (project, agent_id, title, reason, before, after, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![p.project, p.agent_id, p.title, p.reason, p.before, p.after, p.created_at],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// The proposals waiting for the user, oldest first.
    pub fn loftflow_proposals(&self) -> Result<Vec<LoftFlowProposal>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT id, project, agent_id, title, reason, before, after, created_at FROM loftflow_proposals ORDER BY id")?;
        let rows = st.query_map([], |r| {
            Ok(LoftFlowProposal { id: r.get(0)?, project: r.get(1)?, agent_id: r.get(2)?, title: r.get(3)?, reason: r.get(4)?, before: r.get(5)?, after: r.get(6)?, created_at: r.get(7)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Take a proposal off the list. Whether it was there.
    pub fn delete_loftflow_proposal(&self, id: i64) -> Result<bool> {
        let c = self.0.lock().unwrap();
        Ok(c.execute("DELETE FROM loftflow_proposals WHERE id = ?1", params![id])? > 0)
    }

    pub fn get_delivery(&self, repo: &str, spec: i64) -> Result<Option<Delivery>> {
        let c = self.0.lock().unwrap();
        let d: Option<String> = c.query_row("SELECT data FROM deliveries WHERE repo = ?1 AND spec = ?2", params![repo, spec], |r| r.get(0)).optional()?;
        Ok(d.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    pub fn save_delivery(&self, d: &Delivery) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT OR REPLACE INTO deliveries (repo, spec, state, data) VALUES (?1, ?2, ?3, ?4)",
            params![d.repo, d.spec, d.state, serde_json::to_string(d)?],
        )?;
        Ok(())
    }

    // ---- project settings ----------------------------------------------

    /// The settings `project` changed from Loft's default, by key.
    pub fn project_settings(&self, project: &str) -> Result<HashMap<String, ProjectSetting>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT key, value, changed_by, changed_by_name, changed_at FROM project_settings WHERE project = ?1")?;
        let rows = st.query_map([project.trim()], |r| {
            let value: String = r.get(1)?;
            Ok((r.get::<_, String>(0)?, ProjectSetting { value: serde_json::from_str(&value).unwrap_or(Value::Null), changed_by: r.get(2)?, changed_by_name: r.get(3)?, changed_at: r.get(4)? }))
        })?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// The projects whose `key` is saved as `value`.
    pub fn projects_with_setting(&self, key: &str, value: &Value) -> Result<Vec<String>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT project FROM project_settings WHERE key = ?1 AND value = ?2")?;
        let rows = st.query_map(params![key, serde_json::to_string(value)?], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    }

    pub fn set_project_setting(&self, project: &str, key: &str, s: &ProjectSetting) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT OR REPLACE INTO project_settings (project, key, value, changed_by, changed_by_name, changed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![project.trim(), key, serde_json::to_string(&s.value)?, s.changed_by, s.changed_by_name, s.changed_at],
        )?;
        Ok(())
    }

    // ---- Pushes that change workflows ------------------------------

    /// Whether push `sha` to `repo` was checked already.
    pub fn has_workflow_push(&self, repo: &str, sha: &str) -> Result<bool> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT 1 FROM workflow_pushes WHERE repo = ?1 AND sha = ?2", params![repo, sha], |_| Ok(())).optional()?.is_some())
    }

    /// Every checked push: (repo, sha, data as JSON), oldest first.
    pub fn workflow_pushes(&self) -> Result<Vec<(String, String, String)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT repo, sha, data FROM workflow_pushes ORDER BY at, repo, sha")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn save_workflow_push(&self, repo: &str, sha: &str, at: &str, data: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("INSERT OR REPLACE INTO workflow_pushes (repo, sha, at, data) VALUES (?1, ?2, ?3, ?4)", params![repo, sha, at, data])?;
        Ok(())
    }

    /// Forgets the pushes made before `at` that changed no workflow.
    pub fn forget_plain_pushes(&self, at: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("DELETE FROM workflow_pushes WHERE at < ?1 AND json_extract(data, '$.key') = ''", [at])?;
        Ok(())
    }

    // ---- Actions minutes per owner ----------------------------------

    /// What was read of `repo`'s Actions minutes in `month`, as JSON.
    pub fn actions_month(&self, repo: &str, month: &str) -> Result<Option<String>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT data FROM actions_months WHERE repo = ?1 AND month = ?2", params![repo, month], |r| r.get(0)).optional()?)
    }

    /// Every repo read in `month`: (repo, data as JSON), by repo.
    pub fn actions_months(&self, month: &str) -> Result<Vec<(String, String)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT repo, data FROM actions_months WHERE month = ?1 ORDER BY repo")?;
        let rows = st.query_map([month], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Saves `repo`'s month, and forgets its months before it.
    pub fn save_actions_month(&self, repo: &str, month: &str, data: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("INSERT OR REPLACE INTO actions_months (repo, month, data) VALUES (?1, ?2, ?3)", params![repo, month, data])?;
        c.execute("DELETE FROM actions_months WHERE repo = ?1 AND month < ?2", params![repo, month])?;
        Ok(())
    }

    /// Every owner's quota and warnings: (owner, data as JSON), by owner.
    pub fn actions_owners(&self) -> Result<Vec<(String, String)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT owner, data FROM actions_owners ORDER BY owner")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn save_actions_owner(&self, owner: &str, data: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("INSERT OR REPLACE INTO actions_owners (owner, data) VALUES (?1, ?2)", params![owner, data])?;
        Ok(())
    }

    pub fn delete_delivery(&self, repo: &str, spec: i64) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("DELETE FROM deliveries WHERE repo = ?1 AND spec = ?2", params![repo, spec])?;
        Ok(())
    }

    /// The Deliveries on `repo`, oldest spec first; only the ones not settled yet with `unsettled`.
    pub fn deliveries(&self, repo: &str, unsettled: bool) -> Result<Vec<Delivery>> {
        let c = self.0.lock().unwrap();
        let mut q = c.prepare("SELECT data FROM deliveries WHERE repo = ?1 AND (?2 = 0 OR state NOT IN ('ready', 'settled', 'merged')) ORDER BY spec")?;
        let rows = q.query_map(params![repo, unsettled], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.iter().map(|d| serde_json::from_str(d)).collect::<serde_json::Result<_>>()?)
    }

    /// Every spec's Delivery on any repo, newest spec first: one read for a list that shows them all.
    pub fn all_deliveries(&self) -> Result<Vec<Delivery>> {
        let c = self.0.lock().unwrap();
        let mut q = c.prepare("SELECT data FROM deliveries ORDER BY spec DESC")?;
        let rows = q.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.iter().map(|d| serde_json::from_str(d)).collect::<serde_json::Result<_>>()?)
    }

    /// The repo's Deliveries in `state`, picked by the state column so the others aren't decoded.
    pub fn deliveries_in(&self, repo: &str, state: &str) -> Result<Vec<Delivery>> {
        let c = self.0.lock().unwrap();
        let mut q = c.prepare("SELECT data FROM deliveries WHERE repo = ?1 AND state = ?2 ORDER BY spec")?;
        let rows = q.query_map(params![repo, state], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.iter().map(|d| serde_json::from_str(d)).collect::<serde_json::Result<_>>()?)
    }

    /// Every Delivery in `state`, on any repo.
    pub fn deliveries_in_state(&self, state: &str) -> Result<Vec<Delivery>> {
        let c = self.0.lock().unwrap();
        let mut q = c.prepare("SELECT data FROM deliveries WHERE state = ?1 ORDER BY repo, spec")?;
        let rows = q.query_map(params![state], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.iter().map(|d| serde_json::from_str(d)).collect::<serde_json::Result<_>>()?)
    }

    /// Marks the agent's open `ask_user` questions answered: the user just sent a message, `by` when it's saved
    /// in the chat. Their ids.
    pub fn answer_questions(&self, agent_id: &str, by: Option<i64>) -> Result<Vec<i64>> {
        let c = self.0.lock().unwrap();
        let mut q = c.prepare(
            "UPDATE messages SET meta = json_set(meta, '$.question.answered', json('true'), '$.question.answered_by', ?2) \
             WHERE agent_id = ?1 AND json_extract(meta, '$.question.answered') = 0 RETURNING id",
        )?;
        let ids = q.query_map(params![agent_id, by], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids)
    }

    /// Opens again the agent's `ask_user` questions message `by` answered (taken back out of the queue). Their ids.
    pub fn reopen_questions(&self, agent_id: &str, by: i64) -> Result<Vec<i64>> {
        let c = self.0.lock().unwrap();
        let mut q = c.prepare(
            "UPDATE messages SET meta = json_remove(json_set(meta, '$.question.answered', json('false')), '$.question.answered_by') \
             WHERE agent_id = ?1 AND json_extract(meta, '$.question.answered_by') = ?2 RETURNING id",
        )?;
        let ids = q.query_map(params![agent_id, by], |r| r.get::<_, i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids)
    }

    /// Marks a message cancelled (an agent message taken back out of a queue).
    pub fn mark_cancelled(&self, agent_id: &str, id: i64) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("UPDATE messages SET meta = json_set(meta, '$.cancelled', json('true')) WHERE agent_id = ?1 AND id = ?2", params![agent_id, id])?;
        Ok(())
    }

    /// Marks a queued message as sent into the run in progress (Send now), or not any more when it went back to the queue.
    pub fn mark_sent_now(&self, agent_id: &str, id: i64, sent: bool) -> Result<()> {
        let c = self.0.lock().unwrap();
        let sql = if sent {
            "UPDATE messages SET meta = json_set(meta, '$.sent_now', json('true')) WHERE agent_id = ?1 AND id = ?2"
        } else {
            "UPDATE messages SET meta = json_remove(meta, '$.sent_now') WHERE agent_id = ?1 AND id = ?2"
        };
        c.execute(sql, params![agent_id, id])?;
        Ok(())
    }

    /// Records on an end-of-planning card that its Delivery started: who got which ticket.
    pub fn mark_delivery_started(&self, agent_id: &str, id: i64, entry: Option<usize>, started: &Value) -> Result<()> {
        let c = self.0.lock().unwrap();
        // The card's first spec sits at its top; the others in `more`.
        let at = entry.map_or("$.grill.end_card".to_string(), |i| format!("$.grill.end_card.more[{i}]"));
        c.execute(
            "UPDATE messages SET meta = json_set(meta, ?3 || '.delivery.started', json(?4))
             WHERE agent_id = ?1 AND id = ?2 AND json_type(meta, ?3 || '.delivery') = 'object'",
            params![agent_id, id, at, started.to_string()],
        )?;
        Ok(())
    }

    /// Marks a team setup (`at`: the end-of-planning card's, or a UI grill line's) as sent, once: false when the
    /// message has no setup there or it was already sent, so two clicks can't both send it.
    pub fn mark_team_setup_sent(&self, agent_id: &str, id: i64, at: &str) -> Result<bool> {
        let c = self.0.lock().unwrap();
        let n = c.execute(
            "UPDATE messages SET meta = json_set(meta, ?4 || '.sent_at', ?3)
             WHERE agent_id = ?1 AND id = ?2 AND json_type(meta, ?4) = 'object'
               AND json_extract(meta, ?4 || '.sent_at') IS NULL",
            params![agent_id, id, now(), at],
        )?;
        Ok(n == 1)
    }

    /// Marks the UI grill of an end-of-planning card's spec (`entry` in `more`, or the top one) as started, once:
    /// false when that spec has no UI grill or it was already started, so two clicks can't both start it.
    pub fn mark_ui_grill_sent(&self, agent_id: &str, id: i64, entry: Option<usize>) -> Result<bool> {
        let c = self.0.lock().unwrap();
        let at = entry.map_or("$.grill.end_card".to_string(), |i| format!("$.grill.end_card.more[{i}]"));
        let n = c.execute(
            "UPDATE messages SET meta = json_set(meta, ?3 || '.ui_grill.sent_at', ?4)
             WHERE agent_id = ?1 AND id = ?2 AND json_type(meta, ?3 || '.ui_grill') = 'object'
               AND json_extract(meta, ?3 || '.ui_grill.sent_at') IS NULL",
            params![agent_id, id, at, now()],
        )?;
        Ok(n == 1)
    }

    /// Takes back `mark_ui_grill_sent` when the UI grill couldn't start, so the button works again.
    pub fn unmark_ui_grill_sent(&self, agent_id: &str, id: i64, entry: Option<usize>) -> Result<()> {
        let c = self.0.lock().unwrap();
        let at = entry.map_or("$.grill.end_card".to_string(), |i| format!("$.grill.end_card.more[{i}]"));
        c.execute("UPDATE messages SET meta = json_remove(meta, ?3 || '.ui_grill.sent_at') WHERE agent_id = ?1 AND id = ?2", params![agent_id, id, at])?;
        Ok(())
    }

    /// Most recent `limit` messages, returned oldest-first. `before` pages backwards.
    pub fn list_messages(&self, agent_id: &str, limit: i64, before: Option<i64>) -> Result<Vec<Message>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            "SELECT id, agent_id, run_id, role, kind, content, meta, created_at FROM messages
             WHERE agent_id = ?1 AND id < ?2 ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = st.query_map(params![agent_id, before.unwrap_or(i64::MAX), limit], message_from_row)?;
        let mut out: Vec<Message> = rows.collect::<Result<_, _>>()?;
        out.reverse();
        Ok(out)
    }

    pub fn clear_messages(&self, agent_id: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("DELETE FROM messages WHERE agent_id = ?1", [agent_id])?;
        Ok(())
    }

    // ---- memories -----------------------------------------------------

    /// Saves a new project memory, the agent's own.
    pub fn add_memory(&self, agent_id: &str, title: &str, content: &str, tags: &str) -> Result<Memory> {
        self.add_memory_with(&Memory {
            agent_id: agent_id.into(),
            title: title.into(),
            content: content.into(),
            tags: tags.into(),
            kind: "project".into(),
            ..Default::default()
        })
    }

    /// Saves `m` as a new current memory: its id, dates, history and use are Loft's.
    pub fn add_memory_with(&self, m: &Memory) -> Result<Memory> {
        let c = self.0.lock().unwrap();
        insert_memory(&c, m)
    }

    /// `add_memory_with` for a team memory, only while its writer is still one of the team's own (not shared) agents,
    /// checked under the same lock: None when it left. One saved after the team's last agent left would outlive the
    /// team and reach the next group given its name.
    pub fn add_team_memory(&self, m: &Memory) -> Result<Option<Memory>> {
        let c = self.0.lock().unwrap();
        let sql = format!("SELECT EXISTS (SELECT 1 FROM agents WHERE id = ?1 AND {AGENT_TEAM} = ?2 AND ?2 <> '' AND {NOT_SHARED})");
        if !c.query_row(&sql, params![m.agent_id, m.team], |r| r.get::<_, bool>(0))? {
            return Ok(None);
        }
        insert_memory(&c, m).map(Some)
    }
}

fn insert_memory(c: &Connection, m: &Memory) -> Result<Memory> {
    let created_at = now();
    let scope = if m.scope == "team" && !m.team.is_empty() { "team" } else { "agent" };
    let team = if scope == "team" { m.team.as_str() } else { "" };
    c.execute(
        "INSERT INTO memories (agent_id, title, content, tags, created_at, type, scope, team, pinned, valid_from, source, source_ref, confidence)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?5, ?10, ?11, ?12)",
        params![m.agent_id, m.title, m.content, m.tags, created_at, m.kind, scope, team, m.pinned, m.source, m.source_ref, m.confidence],
    )?;
    let id = c.last_insert_rowid();
    Ok(c.query_row(&format!("SELECT {MEM_COLS} FROM memories WHERE id = ?1"), [id], memory_from_row)?)
}

impl Db {
    /// The agent's own current memories, oldest first by when each was last saved or updated, so an updated memory
    /// counts as new.
    pub fn list_memories(&self, agent_id: &str) -> Result<Vec<Memory>> {
        self.list_visible(agent_id, "")
    }

    /// The current memories `agent_id` sees: its own and its team's (`team`), ordered as `list_memories`.
    pub fn list_visible(&self, agent_id: &str, team: &str) -> Result<Vec<Memory>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(&format!(
            "SELECT {MEM_COLS} FROM memories WHERE {VISIBLE} AND valid_to IS NULL ORDER BY coalesce(updated_at, created_at), id"
        ))?;
        let rows = st.query_map(params![agent_id, team], memory_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// What the agent knew at `t` (RFC 3339): every version that held then, old versions included.
    pub fn visible_as_of(&self, agent_id: &str, team: &str, t: &str) -> Result<Vec<Memory>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(&format!(
            "SELECT {MEM_COLS} FROM memories WHERE {VISIBLE} AND valid_from <= ?3 AND (valid_to IS NULL OR valid_to > ?3)
             ORDER BY valid_from, id"
        ))?;
        let rows = st.query_map(params![agent_id, team, t], memory_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// One memory, current or not, if `agent_id` sees it.
    pub fn get_memory(&self, agent_id: &str, team: &str, id: i64) -> Result<Option<Memory>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row(&format!("SELECT {MEM_COLS} FROM memories WHERE {VISIBLE} AND id = ?3"), params![agent_id, team, id], memory_from_row)
            .optional()?)
    }

    /// Full-text (BM25) matches for `query` among the memories `agent_id` sees that hold now, or at `as_of`, best
    /// first, with their bm25 score (lower is better). Titles weigh most, then tags.
    pub fn fts_ranks(&self, agent_id: &str, team: &str, query: &str, as_of: Option<&str>) -> Result<Vec<(i64, f64)>> {
        let Some(q) = fts_query(query) else { return Ok(vec![]) };
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(&format!(
            "SELECT memories.id, bm25(memories_fts, 5.0, 1.0, 2.0) FROM memories_fts JOIN memories ON memories.id = memories_fts.rowid
             WHERE memories_fts MATCH ?3 AND {VISIBLE}
                 AND (CASE WHEN ?4 IS NULL THEN valid_to IS NULL ELSE valid_from <= ?4 AND (valid_to IS NULL OR valid_to > ?4) END)
             ORDER BY 2 LIMIT 500"
        ))?;
        let rows = st.query_map(params![agent_id, team, q, as_of], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Moves the team memories of the group `from` to the group `to`, when the group is renamed.
    pub fn rename_team_memories(&self, from: &str, to: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("UPDATE memories SET team = ?2 WHERE scope = 'team' AND team = ?1", params![from, to])?;
        Ok(())
    }

    /// The agent's own current memories that match `query` in their words (stemmed) or as a substring.
    #[cfg(test)]
    pub fn search_memories(&self, agent_id: &str, query: &str) -> Result<Vec<Memory>> {
        let fts: std::collections::HashSet<i64> = self.fts_ranks(agent_id, "", query, None)?.into_iter().map(|(id, _)| id).collect();
        let like = query.to_lowercase();
        Ok(self
            .list_memories(agent_id)?
            .into_iter()
            .filter(|m| fts.contains(&m.id) || [&m.title, &m.content, &m.tags].iter().any(|f| f.to_lowercase().contains(&like)))
            .collect())
    }

    /// Rewrites the title and/or body of one of the agent's memories; `None` keeps that part. The old text is kept
    /// as a version in its history. Returns `None` when the agent has no current memory with that id.
    #[cfg(test)]
    pub fn update_memory(&self, agent_id: &str, id: i64, title: Option<&str>, content: Option<&str>) -> Result<Option<Memory>> {
        let e = MemoryEdit { title: title.map(String::from), content: content.map(String::from), ..Default::default() };
        Ok(self.edit_memory(agent_id, "", id, &e, "updated")?.ok())
    }

    /// Changes a current memory `agent_id` sees. A new title or body keeps the old one as a version of it
    /// (`version_of`), ended now for `reason`; its id stays, so the agent's references hold.
    pub fn edit_memory(&self, agent_id: &str, team: &str, id: i64, e: &MemoryEdit, reason: &str) -> Result<Result<Memory, MemoryGone>> {
        let mut c = self.0.lock().unwrap();
        let tx = c.transaction()?;
        let Some(cur) = tx
            .query_row(&format!("SELECT {MEM_COLS} FROM memories WHERE {VISIBLE} AND id = ?3"), params![agent_id, team, id], memory_from_row)
            .optional()?
        else {
            return Ok(Err(MemoryGone::Missing));
        };
        if cur.valid_to.is_some() {
            return Ok(Err(MemoryGone::Ended(cur.superseded_by.or(cur.version_of))));
        }
        let title = e.title.as_deref().unwrap_or(&cur.title);
        let content = e.content.as_deref().unwrap_or(&cur.content);
        let rewritten = title != cur.title || content != cur.content;
        let t = now();
        if rewritten {
            tx.execute(
                "INSERT INTO memories (agent_id, title, content, tags, created_at, updated_at, type, scope, team, pinned, valid_from, valid_to,
                     version_of, end_reason, source, source_ref, confidence, last_used_at, use_count, stale, embedding, embed_hash)
                 SELECT agent_id, title, content, tags, created_at, updated_at, type, scope, team, pinned, valid_from, ?2,
                     id, ?3, source, source_ref, confidence, last_used_at, use_count, stale, embedding, embed_hash
                 FROM memories WHERE id = ?1",
                params![id, t, reason],
            )?;
        }
        tx.execute(
            "UPDATE memories SET title = ?2, content = ?3, tags = coalesce(?4, tags), type = coalesce(?5, type), pinned = coalesce(?6, pinned),
                 updated_at = ?7, valid_from = CASE WHEN ?8 THEN ?7 ELSE valid_from END, stale = CASE WHEN ?8 THEN 0 ELSE stale END,
                 source = coalesce(?9, source)
             WHERE id = ?1",
            params![id, title, content, e.tags, e.kind, e.pinned, t, rewritten, e.source],
        )?;
        let m = tx.query_row(&format!("SELECT {MEM_COLS} FROM memories WHERE id = ?1"), [id], memory_from_row)?;
        tx.commit()?;
        Ok(Ok(m))
    }

    /// Ends a current memory `agent_id` sees, for `reason`, and replaced by `by` when another memory took its place.
    /// Nothing is deleted: it stays in the agent's history and can be restored.
    pub fn forget_memory(&self, agent_id: &str, team: &str, id: i64, reason: &str, by: Option<i64>) -> Result<Result<(), MemoryGone>> {
        let c = self.0.lock().unwrap();
        let cur: Option<(Option<String>, Option<i64>, Option<i64>)> = c
            .query_row(&format!("SELECT valid_to, superseded_by, version_of FROM memories WHERE {VISIBLE} AND id = ?3"), params![agent_id, team, id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        match cur {
            None => Ok(Err(MemoryGone::Missing)),
            Some((Some(_), sup, ver)) => Ok(Err(MemoryGone::Ended(sup.or(ver)))),
            Some((None, ..)) => {
                c.execute("UPDATE memories SET valid_to = ?2, end_reason = ?3, superseded_by = ?4 WHERE id = ?1", params![id, now(), reason, by])?;
                Ok(Ok(()))
            }
        }
    }

    /// Forgets one of the agent's own memories (it stays in the history). False when it has no current one with that id.
    pub fn delete_memory(&self, agent_id: &str, id: i64) -> Result<bool> {
        Ok(self.forget_memory(agent_id, "", id, "forgotten", None)?.is_ok())
    }

    /// Brings back an ended memory: a forgotten, merged or contradicted one becomes current again; an old version
    /// becomes its memory's text again (the text it replaces is kept as a version in turn).
    pub fn restore_memory(&self, agent_id: &str, team: &str, id: i64, reason: &str) -> Result<Option<Memory>> {
        let Some(m) = self.get_memory(agent_id, team, id)? else { return Ok(None) };
        if m.valid_to.is_none() {
            return Ok(Some(m));
        }
        if let Some(of) = m.version_of {
            let e = MemoryEdit { title: Some(m.title), content: Some(m.content), ..Default::default() };
            return Ok(self.edit_memory(agent_id, team, of, &e, reason)?.ok());
        }
        let c = self.0.lock().unwrap();
        c.execute("UPDATE memories SET valid_to = NULL, end_reason = '', superseded_by = NULL, updated_at = ?2, stale = 0 WHERE id = ?1", params![id, now()])?;
        Ok(Some(c.query_row(&format!("SELECT {MEM_COLS} FROM memories WHERE id = ?1"), [id], memory_from_row)?))
    }

    /// A memory's history, newest first: its old versions, and the memories merged into it or replaced by it.
    pub fn memory_history(&self, agent_id: &str, team: &str, id: i64) -> Result<Vec<Memory>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(&format!(
            "SELECT {MEM_COLS} FROM memories WHERE {VISIBLE} AND (version_of = ?3 OR (superseded_by = ?3 AND version_of IS NULL))
             ORDER BY valid_to DESC, id DESC"
        ))?;
        let rows = st.query_map(params![agent_id, team, id], memory_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Memories that ended as a whole (forgotten, merged or contradicted, not old versions), last ended first.
    pub fn ended_memories(&self, agent_id: &str, team: &str, limit: i64) -> Result<Vec<Memory>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(&format!(
            "SELECT {MEM_COLS} FROM memories WHERE {VISIBLE} AND valid_to IS NOT NULL AND version_of IS NULL ORDER BY valid_to DESC, id DESC LIMIT ?3"
        ))?;
        let rows = st.query_map(params![agent_id, team, limit], memory_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Counts a use of each memory (recalled, or attached to a run): it is fresh again.
    pub fn touch_memories(&self, ids: &[i64]) -> Result<()> {
        let c = self.0.lock().unwrap();
        let t = now();
        for id in ids {
            c.execute("UPDATE memories SET last_used_at = ?2, use_count = use_count + 1, stale = 0 WHERE id = ?1", params![id, t])?;
        }
        Ok(())
    }

    /// Marks stale the current memories `agent_id` sees that weren't used or saved since `before`. Pinned memories and
    /// the user's own facts and feedback never go stale. Returns how many it marked.
    pub fn mark_stale(&self, agent_id: &str, team: &str, before: &str) -> Result<usize> {
        let c = self.0.lock().unwrap();
        Ok(c.execute(
            &format!(
                "UPDATE memories SET stale = 1 WHERE {VISIBLE} AND valid_to IS NULL AND stale = 0 AND pinned = 0 AND type NOT IN ('user', 'feedback')
                 AND coalesce(last_used_at, valid_from) < ?3 AND valid_from < ?3"
            ),
            params![agent_id, team, before],
        )?)
    }

    /// How many memories `agent_id` sees changed (saved, rewritten or ended) after `t`; all of them when `t` is None.
    pub fn memories_changed_since(&self, agent_id: &str, team: &str, t: Option<&str>) -> Result<i64> {
        let c = self.0.lock().unwrap();
        let t = t.unwrap_or("");
        Ok(c.query_row(
            &format!("SELECT count(*) FROM memories WHERE {VISIBLE} AND version_of IS NULL AND (valid_from > ?3 OR coalesce(valid_to, '') > ?3)"),
            params![agent_id, team, t],
            |r| r.get(0),
        )?)
    }

    /// Current memories whose embedding is missing or older than their text: (id, title, body, stored hash).
    pub fn memories_to_embed(&self) -> Result<Vec<(i64, String, String, String)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT id, title, content, embed_hash FROM memories WHERE valid_to IS NULL")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_memory_embedding(&self, id: i64, hash: &str, v: &[f32]) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("UPDATE memories SET embedding = ?2, embed_hash = ?3 WHERE id = ?1", params![id, embedding_to_bytes(v), hash])?;
        Ok(())
    }

    /// The embeddings of the given memories that have one.
    pub fn memory_embeddings(&self, ids: &[i64]) -> Result<HashMap<i64, Vec<f32>>> {
        let c = self.0.lock().unwrap();
        let mut out = HashMap::new();
        let mut st = c.prepare("SELECT embedding FROM memories WHERE id = ?1 AND embedding IS NOT NULL")?;
        for id in ids {
            if let Some(b) = st.query_row([id], |r| r.get::<_, Vec<u8>>(0)).optional()? {
                out.insert(*id, embedding_from_bytes(&b));
            }
        }
        Ok(out)
    }

    /// The chat's words (the user's messages and the agent's replies, no tools) after `since`, oldest first, the latest
    /// `limit` of them: what a dream reads as the run journal. Each is (who wrote it: `user`, `agent` for the agent's
    /// own replies, `Loft` for what Loft wrote (a task's brief, unless the user wrote and sent it, a notice, a schedule's prompt), `another agent` or
    /// `an org member`; its text; when).
    pub fn chat_text_since(&self, agent_id: &str, since: &str, limit: i64) -> Result<Vec<(String, String, String)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            "SELECT CASE WHEN role != 'user' THEN 'agent'
                     WHEN json_extract(meta, '$.from_agent.id') = ?4 OR json_extract(meta, '$.from_loft')
                          OR json_extract(meta, '$.scheduled') THEN 'Loft'
                     WHEN json_extract(meta, '$.from_agent') IS NOT NULL THEN 'another agent'
                     WHEN json_extract(meta, '$.task_role') = 'brief' AND json_extract(meta, '$.user_wrote') IS NOT 1 THEN 'Loft'
                     WHEN json_extract(meta, '$.from_member') IS NOT NULL THEN 'an org member'
                     ELSE 'user' END, content, created_at FROM (
                 SELECT id, role, content, created_at, meta FROM messages
                 WHERE agent_id = ?1 AND kind = 'text' AND created_at > ?2 AND json_extract(meta, '$.subagent') IS NULL
                 ORDER BY id DESC LIMIT ?3
             ) ORDER BY id",
        )?;
        let rows = st.query_map(params![agent_id, since, limit, crate::agents::LOFT_SENDER], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The run's first message in the agent's chat, so a memory can link to the run it came from.
    pub fn run_first_message(&self, agent_id: &str, run_id: &str) -> Result<Option<i64>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT min(id) FROM messages WHERE agent_id = ?1 AND run_id = ?2", params![agent_id, run_id], |r| r.get(0))?)
    }

    // ---- hand-offs (org.rs) ---------------------------------------------

    pub fn save_handoff(&self, h: &crate::org::Handoff) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT INTO handoffs (id, data, created_at) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            params![h.id, serde_json::to_string(h)?, h.created_at],
        )?;
        Ok(())
    }

    pub fn get_handoff(&self, id: &str) -> Result<Option<crate::org::Handoff>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c.query_row("SELECT data FROM handoffs WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        Ok(match data {
            Some(d) => Some(serde_json::from_str(&d)?),
            None => None,
        })
    }

    /// Newest first.
    pub fn list_handoffs(&self) -> Result<Vec<crate::org::Handoff>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT data FROM handoffs ORDER BY created_at DESC LIMIT 200")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).filter_map(|d| serde_json::from_str(&d).ok()).collect())
    }

    // ---- saved --------------------------------------------------------

    pub fn add_saved(&self, title: &str, tag: &str, content: &str, agent_id: &str, agent_name: &str, message_id: i64) -> Result<SavedItem> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT INTO saved_items (title, tag, content, agent_id, agent_name, message_id, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![title, tag, content, agent_id, agent_name, message_id, now()],
        )?;
        let id = c.last_insert_rowid();
        Ok(c.query_row(&format!("SELECT {SAVED_COLS} FROM saved_items WHERE id = ?1"), [id], saved_from_row)?)
    }

    /// Newest first. `query` matches the title or content, ignoring case; `tag` matches exactly, ignoring case.
    pub fn list_saved(&self, query: &str, tag: &str) -> Result<Vec<SavedItem>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(&format!(
            "SELECT {SAVED_COLS} FROM saved_items
             WHERE (?1 = '' OR instr(lower(title), lower(?1)) > 0 OR instr(lower(content), lower(?1)) > 0)
               AND (?2 = '' OR lower(tag) = lower(?2))
             ORDER BY created_at DESC, id DESC"
        ))?;
        let rows = st.query_map(params![query, tag], saved_from_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Every tag in use, sorted.
    pub fn saved_tags(&self) -> Result<Vec<String>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT DISTINCT tag FROM saved_items WHERE tag != '' ORDER BY lower(tag)")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn get_saved(&self, id: i64) -> Result<Option<SavedItem>> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row(&format!("SELECT {SAVED_COLS} FROM saved_items WHERE id = ?1"), [id], saved_from_row).optional()?)
    }

    /// Sets the title, tag and content and stamps `updated_at`; None when there's no such item.
    pub fn update_saved(&self, id: i64, title: &str, tag: &str, content: &str) -> Result<Option<SavedItem>> {
        let c = self.0.lock().unwrap();
        if c.execute("UPDATE saved_items SET title = ?2, tag = ?3, content = ?4, updated_at = ?5 WHERE id = ?1", params![id, title, tag, content, now()])? == 0 {
            return Ok(None);
        }
        Ok(Some(c.query_row(&format!("SELECT {SAVED_COLS} FROM saved_items WHERE id = ?1"), [id], saved_from_row)?))
    }

    /// Records the pull request of the item's latest export.
    pub fn set_saved_export(&self, id: i64, pr_id: &str) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute("UPDATE saved_items SET export_pr = ?2 WHERE id = ?1", params![id, pr_id])?;
        Ok(())
    }

    /// False when there was no such item.
    pub fn delete_saved(&self, id: i64) -> Result<bool> {
        let c = self.0.lock().unwrap();
        Ok(c.execute("DELETE FROM saved_items WHERE id = ?1", [id])? > 0)
    }

    // ---- permissions --------------------------------------------------

    pub fn save_permission(&self, p: &PermissionRequest) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT INTO permissions (id, agent_id, data, created_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            params![p.id, p.agent_id, serde_json::to_string(p)?, p.created_at],
        )?;
        Ok(())
    }

    pub fn get_permission(&self, id: &str) -> Result<Option<PermissionRequest>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c
            .query_row("SELECT data FROM permissions WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        Ok(match data {
            Some(d) => Some(serde_json::from_str(&d)?),
            None => None,
        })
    }

    pub fn list_permissions(&self, agent_id: Option<&str>) -> Result<Vec<PermissionRequest>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            "SELECT data FROM permissions WHERE (?1 IS NULL OR agent_id = ?1) ORDER BY created_at DESC LIMIT 200",
        )?;
        let rows = st.query_map([agent_id], |r| r.get::<_, String>(0))?;
        let mut out = vec![];
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    // ---- pull requests ------------------------------------------------

    pub fn save_pull_request(&self, p: &PullRequest) -> Result<()> {
        let c = self.0.lock().unwrap();
        c.execute(
            "INSERT INTO pull_requests (id, agent_id, slug, number, data, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            params![p.id, p.agent_id, p.slug, p.number, serde_json::to_string(p)?, p.created_at],
        )?;
        Ok(())
    }

    pub fn get_pull_request(&self, id: &str) -> Result<Option<PullRequest>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c
            .query_row("SELECT data FROM pull_requests WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    pub fn find_pull_request(&self, agent_id: &str, slug: &str, number: i64) -> Result<Option<PullRequest>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c
            .query_row(
                "SELECT data FROM pull_requests WHERE agent_id = ?1 AND slug = ?2 AND number = ?3",
                params![agent_id, slug, number],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    /// The newest PR card of `slug`#`number`, whichever agent tracks it.
    pub fn pull_request_by_number(&self, slug: &str, number: i64) -> Result<Option<PullRequest>> {
        let c = self.0.lock().unwrap();
        let data: Option<String> = c
            .query_row(
                "SELECT data FROM pull_requests WHERE slug = ?1 AND number = ?2 ORDER BY created_at DESC LIMIT 1",
                params![slug, number],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.map(|d| serde_json::from_str(&d)).transpose()?)
    }

    pub fn list_pull_requests(&self, agent_id: Option<&str>) -> Result<Vec<PullRequest>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            "SELECT data FROM pull_requests WHERE (?1 IS NULL OR agent_id = ?1) ORDER BY created_at DESC",
        )?;
        let rows = st.query_map([agent_id], |r| r.get::<_, String>(0))?;
        let mut out = vec![];
        for r in rows {
            out.push(serde_json::from_str(&r?)?);
        }
        Ok(out)
    }

    /// Tool calls that may have opened a PR, paired with their results.
    pub fn pr_tool_uses(&self) -> Result<Vec<(Message, Message)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare(
            "SELECT u.id, u.agent_id, u.run_id, u.role, u.kind, u.content, u.meta, u.created_at,
                    r.id, r.agent_id, r.run_id, r.role, r.kind, r.content, r.meta, r.created_at
             FROM messages u JOIN messages r
               ON r.agent_id = u.agent_id AND r.kind = 'tool_result'
              AND json_extract(r.meta, '$.tool_use_id') = json_extract(u.meta, '$.id')
             WHERE u.kind = 'tool_use'
               AND (u.meta LIKE '%gh pr create%' OR u.meta LIKE '%/pulls%' OR u.meta LIKE '%pull_request%')
             ORDER BY u.id",
        )?;
        let rows = st.query_map([], |r| {
            let m = |o: usize| -> rusqlite::Result<Message> {
                let meta: String = r.get(o + 6)?;
                Ok(Message {
                    id: r.get(o)?,
                    agent_id: r.get(o + 1)?,
                    run_id: r.get(o + 2)?,
                    role: r.get(o + 3)?,
                    kind: r.get(o + 4)?,
                    content: r.get(o + 5)?,
                    meta: serde_json::from_str(&meta).unwrap_or(Value::Null),
                    created_at: r.get(o + 7)?,
                })
            };
            Ok((m(0)?, m(8)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }


    // ---- activity summary ---------------------------------------------

    /// Count a run whose run end isn't saved (a quiet run's) in the All-time spend and the run ledger;
    /// saved run ends count themselves.
    pub fn add_unsaved_run_end(&self, agent_id: &str, meta: &Value) -> Result<()> {
        count_run_end(&self.0.lock().unwrap(), agent_id, meta, &now())
    }

    /// The All-time spend: (runs, estimated cost in USD).
    pub fn all_time_spend(&self) -> Result<(i64, f64)> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row("SELECT runs, cost_usd FROM all_time_spend WHERE id = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .unwrap_or((0, 0.0)))
    }

    /// Runs and estimated cost in USD of every run that ended from `since` until before `until`
    /// (RFC 3339; no `until` means up to now), all agents together, from the run ledger
    /// (so only the last `RUN_LEDGER_DAYS` days).
    pub fn spend_between(&self, since: &str, until: Option<&str>) -> Result<(i64, f64)> {
        let c = self.0.lock().unwrap();
        Ok(c.query_row(
            "SELECT count(*), COALESCE(sum(cost_usd), 0) FROM run_ledger WHERE ended_at >= ?1 AND (?2 IS NULL OR ended_at < ?2)",
            params![since, until],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Every run in the run ledger that ended from `since` until before `until` (RFC 3339): (ended at, agent, cost).
    /// The agent is None for a quiet run counted before the ledger kept agents.
    pub fn ledger_runs(&self, since: &str, until: &str) -> Result<Vec<(String, Option<String>, f64)>> {
        let c = self.0.lock().unwrap();
        let mut st = c.prepare("SELECT ended_at, agent_id, cost_usd FROM run_ledger WHERE ended_at >= ?1 AND ended_at < ?2 ORDER BY ended_at")?;
        let rows = st.query_map(params![since, until], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Raw activity for one agent since `since` (RFC 3339), for the dashboard.
    pub fn agent_activity(&self, agent_id: &str, since: &str) -> Result<Value> {
        let c = self.0.lock().unwrap();
        let mut runs = vec![];
        {
            let mut st = c.prepare(
                "SELECT created_at, COALESCE(json_extract(meta, '$.trigger'), 'user') FROM messages
                 WHERE agent_id = ?1 AND kind = 'run_start' AND created_at >= ?2",
            )?;
            for r in st.query_map(params![agent_id, since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
                let (at, trigger) = r?;
                runs.push(serde_json::json!({ "at": at, "trigger": trigger }));
            }
        }
        let count = |kind: &str| -> rusqlite::Result<i64> {
            c.query_row(
                "SELECT count(*) FROM messages WHERE agent_id = ?1 AND kind = ?2 AND created_at >= ?3",
                params![agent_id, kind, since],
                |r| r.get(0),
            )
        };
        let tool_calls = count("tool_use")?;
        let user_messages: i64 = c.query_row(
            "SELECT count(*) FROM messages WHERE agent_id = ?1 AND role = 'user' AND json_extract(meta, '$.from_agent') IS NULL AND created_at >= ?2",
            params![agent_id, since],
            |r| r.get(0),
        )?;
        let cost: f64 = c.query_row(
            "SELECT COALESCE(sum(json_extract(meta, '$.cost_usd')), 0) FROM messages
             WHERE agent_id = ?1 AND kind = 'run_end' AND created_at >= ?2",
            params![agent_id, since],
            |r| r.get(0),
        )?;
        let mut top_tools = vec![];
        {
            let mut st = c.prepare(
                "SELECT json_extract(meta, '$.name') AS n, count(*) AS k FROM messages
                 WHERE agent_id = ?1 AND kind = 'tool_use' AND created_at >= ?2
                   AND n IS NOT NULL AND n != 'ToolSearch'
                 GROUP BY n ORDER BY k DESC LIMIT 4",
            )?;
            for r in st.query_map(params![agent_id, since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
                let (n, k) = r?;
                top_tools.push(serde_json::json!([n, k]));
            }
        }
        let last_reply: Option<(String, String)> = c
            .query_row(
                "SELECT content, created_at FROM messages
                 WHERE agent_id = ?1 AND role = 'assistant' AND kind = 'text'
                 ORDER BY id DESC LIMIT 1",
                [agent_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        // The latest message (ignoring run bookkeeping), if it was an error.
        let last_error: Option<String> = c
            .query_row(
                "SELECT kind, content FROM messages
                 WHERE agent_id = ?1 AND kind NOT IN ('run_start', 'run_end')
                 ORDER BY id DESC LIMIT 1",
                [agent_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .and_then(|(kind, content)| (kind == "error").then_some(content));
        let memories: i64 = c.query_row("SELECT count(*) FROM memories WHERE agent_id = ?1 AND valid_to IS NULL", [agent_id], |r| r.get(0))?;
        Ok(serde_json::json!({
            "runs": runs,
            "tool_calls": tool_calls,
            "last_error": last_error,
            "user_messages": user_messages,
            "cost_usd": cost,
            "top_tools": top_tools,
            "last_reply": last_reply.map(|(text, at)| serde_json::json!({ "text": text, "at": at })),
            "memories": memories,
        }))
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(id: &str) -> Agent {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": id, "title": "", "personality": "", "prompt": "", "model": "sonnet", "effort": "",
            "interval_minutes": 0, "allowed_tools": [], "disallowed_tools": [], "mcp_servers": {},
            "permission_mode": "auto", "avatar": { "svg": "" }, "status": "idle", "status_text": "",
            "session_id": null, "last_run_at": null, "last_run_ended_at": null, "next_run_at": null, "total_cost_usd": 0.0, "created_at": now(),
        }))
        .unwrap()
    }

    #[test]
    fn big_lists_sort_by_index_and_temp_stays_in_memory_on_an_older_database() {
        let path = crate::testdir::for_this_test("sort-indexes").join("sort-indexes.db");
        {
            // A database from before the indexes: opening it adds them.
            let db = Db::open(&path).unwrap();
            db.0.lock()
                .unwrap()
                .execute_batch("DROP INDEX IF EXISTS pull_requests_created; DROP INDEX IF EXISTS pull_requests_number; DROP INDEX IF EXISTS tasks_created; DROP INDEX IF EXISTS deliveries_spec; DROP INDEX IF EXISTS permissions_created;")
                .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let c = db.0.lock().unwrap();
        let plan = |sql: &str| {
            let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            st.query_map([], |r| r.get::<_, String>(3)).unwrap().map(|r| r.unwrap()).collect::<Vec<_>>().join("; ")
        };
        for sql in [
            "SELECT data FROM pull_requests WHERE (NULL IS NULL OR agent_id = NULL) ORDER BY created_at DESC",
            "SELECT data FROM pull_requests WHERE ('a' IS NULL OR agent_id = 'a') ORDER BY created_at DESC",
            "SELECT data FROM pull_requests WHERE slug = 'o/r' AND number = 1 ORDER BY created_at DESC LIMIT 1",
            "SELECT data FROM tasks ORDER BY created_at DESC",
            "SELECT data FROM deliveries ORDER BY spec DESC",
            "SELECT data FROM permissions WHERE (NULL IS NULL OR agent_id = NULL) ORDER BY created_at DESC LIMIT 200",
        ] {
            let p = plan(sql);
            assert!(p.contains("USING INDEX") && !p.contains("TEMP B-TREE"), "{sql}: {p}");
        }
        // 2 = MEMORY: a sort or index too big for the page cache never goes to an etilqs_* file.
        assert_eq!(c.pragma_query_value(None, "temp_store", |r| r.get::<_, i64>(0)).unwrap(), 2);
        drop(c);
        drop(db);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_pr_by_number_is_the_newest_card_of_that_repo_and_number() {
        let path = crate::testdir::for_this_test("pr-by-number").join("pr-by-number.db");
        let db = Db::open(&path).unwrap();
        let pr = |id: &str, agent: &str, slug: &str, number: i64, at: &str| PullRequest { id: id.into(), agent_id: agent.into(), slug: slug.into(), number, created_at: at.into(), ..Default::default() };
        for p in [
            pr("old", "a", "o/r", 7, "2026-12-01T00:00:00Z"),
            pr("new", "b", "o/r", 7, "2026-12-02T00:00:00Z"),
            pr("other-number", "a", "o/r", 8, "2026-12-03T00:00:00Z"),
            pr("other-repo", "a", "o/x", 7, "2026-12-04T00:00:00Z"),
        ] {
            db.save_pull_request(&p).unwrap();
        }
        assert_eq!(db.pull_request_by_number("o/r", 7).unwrap().map(|p| p.id).as_deref(), Some("new"));
        assert_eq!(db.pull_request_by_number("o/x", 7).unwrap().map(|p| p.id).as_deref(), Some("other-repo"));
        assert!(db.pull_request_by_number("o/r", 9).unwrap().is_none());
        assert!(db.pull_request_by_number("o/y", 7).unwrap().is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_loft_issue_of_a_github_issue_is_found_by_repo_in_any_case_and_number() {
        let db = Db::open(&crate::testdir::for_this_test("task-of-issue").join("d.db")).unwrap();
        let task = |id: &str, repo: &str, number: i64, at: &str| Task { id: id.into(), created_at: at.into(), github: Some(GithubLink { repo: repo.into(), number, ..Default::default() }), ..Default::default() };
        db.save_task(&Task { id: "loft-only".into(), created_at: "2026-01-01T00:00:00Z".into(), ..Default::default() }).unwrap();
        db.save_task(&task("old", "octo/api", 7, "2026-01-02T00:00:00Z")).unwrap();
        db.save_task(&task("new", "Octo/API", 7, "2026-01-03T00:00:00Z")).unwrap();
        db.save_task(&task("other", "octo/web", 7, "2026-01-04T00:00:00Z")).unwrap();
        let found = |repo: &str, n: i64| db.task_of_issue(repo, n).unwrap().map(|t| t.id);
        assert_eq!(found("OCTO/api", 7).as_deref(), Some("new"), "the newest, whatever the case");
        assert_eq!(found("octo/web", 7).as_deref(), Some("other"));
        assert_eq!(found("octo/api", 8), None);
        assert_eq!(found("octo/ap", 7), None);
    }

    #[test]
    fn a_stored_delivery_with_a_key_we_no_longer_have_still_loads() {
        let db = Db::open(&crate::testdir::for_this_test("delivery-old-key").join("d.db")).unwrap();
        // A Delivery saved when it had `tech_debt` (the field is gone): the key is ignored, not an error.
        let json = serde_json::json!({ "repo": "o/r", "spec": 5, "state": "running", "created_at": "2026-01-01T00:00:00Z", "tech_debt": ["#77"] });
        db.0.lock().unwrap().execute("INSERT INTO deliveries (repo, spec, state, data) VALUES ('o/r', 5, 'running', ?1)", params![json.to_string()]).unwrap();
        let d = db.get_delivery("o/r", 5).unwrap().unwrap();
        assert_eq!((d.spec, d.state.as_str()), (5, "running"));
    }

    #[test]
    fn a_seen_mark_outlives_30_days_while_loft_runs_and_goes_at_the_next_start() {
        let path = crate::testdir::for_this_test("seen").join("seen.db");
        let db = Db::open(&path).unwrap();
        db.mark_needs_you_seen(&["task:t:blocked".to_string(), "disk_low".to_string()]).unwrap();
        let old = (Utc::now() - chrono::Duration::days(31)).to_rfc3339();
        db.0.lock().unwrap().execute("UPDATE needs_you_seen SET seen_at = ?1 WHERE item_id = 'task:t:blocked'", [&old]).unwrap();
        assert_eq!(db.seen_needs_you().unwrap().len(), 2, "a look prunes nothing");
        drop(db);
        assert_eq!(Db::open(&path).unwrap().seen_needs_you().unwrap(), vec!["disk_low".to_string()]);
    }

    #[test]
    fn stored_running_totals_become_per_run_costs_once() {
        let path = crate::testdir::for_this_test("costs").join("costs.db");
        {
            let db = Db::open(&path).unwrap();
            let mut a = agent("a");
            a.session_id = Some("Z".into());
            db.save_agent(&a).unwrap();
            // As runs before #164 stored them: each run end holds the session's running total.
            let run = |resumed: bool, cost: Option<f64>| {
                db.add_message("a", None, "system", "run_start", "user", serde_json::json!({ "resumed": resumed })).unwrap();
                let end = cost.map_or(serde_json::json!({ "stopped": true }), |c| serde_json::json!({ "cost_usd": c }));
                db.add_message("a", None, "system", "run_end", "", end).unwrap();
            };
            let marker = |kind: &str, sid: Option<&str>| {
                db.add_message("a", None, "system", kind, "", serde_json::json!({ "session_id": sid })).unwrap();
            };
            run(false, Some(0.005));
            run(true, Some(0.006));
            run(true, None);
            run(true, Some(0.007));
            run(false, Some(0.002)); // a fresh session
            marker("clear", None);
            run(false, Some(0.004));
            marker("resume", Some("X")); // never run here: its whole total counts
            run(true, Some(0.010));
            run(true, Some(0.012));
            marker("resume", Some("Y"));
            run(true, Some(0.003));
            marker("resume", Some("X")); // back to X: from its last total
            run(true, Some(0.015));
            marker("clear", None);
            run(false, Some(0.002)); // the agent's current session, Z
        }
        let costs = |db: &Db| -> Vec<f64> {
            let mut m = db.list_messages("a", 100, None).unwrap();
            m.sort_by_key(|m| m.id);
            m.iter().filter_map(|m| (m.kind == "run_end").then(|| m.meta["cost_usd"].as_f64()).flatten()).map(|c| (c * 1e6).round() / 1e6).collect()
        };
        let want = vec![0.005, 0.001, 0.001, 0.002, 0.004, 0.010, 0.002, 0.003, 0.003, 0.002];
        let db = Db::open(&path).unwrap();
        assert_eq!(costs(&db), want);
        let a = db.get_agent("a").unwrap().unwrap();
        assert!((a.total_cost_usd - 0.033).abs() < 1e-9, "{}", a.total_cost_usd);
        assert_eq!(a.session_cost_usd, 0.002, "the next run of the session counts from its last total");
        // Named sessions keep their last total for a later Resume.
        assert_eq!(db.session_total("a", "X").unwrap(), 0.015);
        assert_eq!(db.session_total("a", "Z").unwrap(), 0.002);
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(costs(&db), want, "running it again changes nothing");
        assert!((db.get_agent("a").unwrap().unwrap().total_cost_usd - 0.033).abs() < 1e-9);
    }

    #[test]
    fn fyis_kept_in_agent_data_move_to_their_table_in_order() {
        let path = crate::testdir::for_this_test("fyis").join("fyis.db");
        {
            let db = Db::open(&path).unwrap();
            db.save_agent(&agent("a")).unwrap();
            db.save_agent(&agent("b")).unwrap();
            // As the branch before #117 stored them.
            let c = db.0.lock().unwrap();
            c.execute("UPDATE agents SET data = json_set(data, '$.pending_fyis', json('[\"first\",\"second\"]')) WHERE id = 'a'", []).unwrap();
        }
        let db = Db::open(&path).unwrap();
        db.add_pending_fyi("a", "third").unwrap();
        let prompts = |v: Vec<(i64, String)>| v.into_iter().map(|(_, p)| p).collect::<Vec<_>>();
        assert_eq!(prompts(db.take_pending_fyis("a").unwrap()), ["first", "second", "third"]);
        assert!(db.take_pending_fyis("b").unwrap().is_empty());
        let data: String = db.0.lock().unwrap().query_row("SELECT data FROM agents WHERE id = 'a'", [], |r| r.get(0)).unwrap();
        assert!(!data.contains("pending_fyis"), "{data}");
        // Opening again moves nothing twice.
        drop(db);
        assert_eq!(Db::open(&path).unwrap().count_pending_fyis("a").unwrap(), 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn agents_saved_before_groups_get_their_project_as_group_and_only_project_once() {
        let path = crate::testdir::for_this_test("groups").join("groups.db");
        {
            let db = Db::open(&path).unwrap();
            for (id, project) in [("a", "api"), ("b", " api "), ("c", "")] {
                db.save_agent(&agent(id)).unwrap();
                // As agents were stored before groups: a project and nothing else.
                let c = db.0.lock().unwrap();
                c.execute("UPDATE agents SET data = json_remove(json_set(data, '$.project', ?1), '$.group', '$.projects') WHERE id = ?2", params![project, id]).unwrap();
            }
        }
        let db = Db::open(&path).unwrap();
        let got = |id: &str| { let a = db.get_agent(id).unwrap().unwrap(); (a.group.trim().to_string(), a.projects.clone(), a.team().to_string()) };
        assert_eq!(got("a"), ("api".into(), vec!["api".to_string()], "api".into()));
        assert_eq!(got("b"), ("api".into(), vec!["api".to_string()], "api".into()), "same team as before");
        assert_eq!(got("c"), ("".into(), vec![], "".into()));
        // An edit after the migration stays.
        db.update_agent("a", |a| a.group = "Acme".into()).unwrap();
        drop(db);
        assert_eq!(Db::open(&path).unwrap().get_agent("a").unwrap().unwrap().group, "Acme", "migrated once");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn pause_windows_become_working_windows_once() {
        let path = crate::testdir::for_this_test("working-hours").join("working-hours.db");
        let paused = vec![QuietWindow { days: vec![0, 1, 2, 3, 4], start: "09:00".into(), end: "17:00".into() }];
        {
            let db = Db::open(&path).unwrap();
            let mut a = agent("a");
            a.quiet_hours = paused.clone();
            db.save_agent(&a).unwrap();
            db.save_agent(&agent("b")).unwrap();
            db.0.lock().unwrap().pragma_update(None, "user_version", 0).unwrap();
        }
        let db = Db::open(&path).unwrap();
        let working = db.get_agent("a").unwrap().unwrap().quiet_hours;
        assert_eq!(working, crate::schedule::pauses_to_working(&paused));
        assert!(db.get_agent("b").unwrap().unwrap().quiet_hours.is_empty(), "no windows still means any time");
        drop(db);
        assert_eq!(Db::open(&path).unwrap().get_agent("a").unwrap().unwrap().quiet_hours, working, "migrated once");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn memories_an_agent_saved_as_the_users_become_its_own_whatever_the_user_version() {
        let path = crate::testdir::for_this_test("user-memories").join("user-memories.db");
        let mem = |source: &str, run: &str| Memory { agent_id: "a".into(), title: format!("{source} {run}"), content: "c".into(), kind: "feedback".into(), source: source.into(), source_ref: run.into(), ..Default::default() };
        let ids = {
            let db = Db::open(&path).unwrap();
            let ids = [mem("user", "run-1"), mem("user", ""), mem("agent_run", "run-2"), mem("web", "run-3")].map(|m| db.add_memory_with(&m).unwrap().id);
            // Another branch's migration may have taken any user_version step: it doesn't skip this one.
            db.0.lock().unwrap().pragma_update(None, "user_version", 2).unwrap();
            ids
        };
        let sources = |db: &Db| ids.map(|id| db.get_memory("a", "", id).unwrap().unwrap().source);
        let db = Db::open(&path).unwrap();
        assert_eq!(sources(&db), ["agent_run", "user", "agent_run", "web"], "only the run-id user memory changes");
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(sources(&db), ["agent_run", "user", "agent_run", "web"], "the next open changes nothing more");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn restored_fyis_go_back_ahead_of_newer_ones_and_leave_with_their_agent() {
        let path = crate::testdir::for_this_test("fyis").join("fyis.db");
        let db = Db::open(&path).unwrap();
        db.save_agent(&agent("a")).unwrap();
        db.add_pending_fyi("a", "first").unwrap();
        db.add_pending_fyi("a", "second").unwrap();
        let taken = db.take_pending_fyis("a").unwrap();
        // One arrives while the run that took them fails.
        db.add_pending_fyi("a", "third").unwrap();
        db.restore_pending_fyis("a", &taken).unwrap();
        let prompts = |v: Vec<(i64, String)>| v.into_iter().map(|(_, p)| p).collect::<Vec<_>>();
        assert_eq!(prompts(db.take_pending_fyis("a").unwrap()), ["first", "second", "third"]);

        db.add_pending_fyi("a", "fourth").unwrap();
        db.delete_agent("a").unwrap();
        assert_eq!(db.count_pending_fyis("a").unwrap(), 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn grill_status_is_its_own_column_and_older_sessions_get_theirs() {
        let path = crate::testdir::for_this_test("grills").join("grills.db");
        let session = |id: &str, agent: &str, status: &str, at: &str| {
            serde_json::json!({ "id": id, "agent_id": agent, "topic": id, "status": status, "created_at": at, "updated_at": at })
        };
        // A database from before the column: sessions only have their status in `data`.
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE grill_sessions (id TEXT PRIMARY KEY, agent_id TEXT NOT NULL, data TEXT NOT NULL, created_at TEXT NOT NULL);").unwrap();
            for (id, agent, status, at) in [("old", "a", "paused", "2026-01-01"), ("done", "a", "ended", "2026-01-02"), ("b1", "b", "active", "2026-01-01"), ("b0", "b", "ended", "2026-01-03")] {
                c.execute("INSERT INTO grill_sessions (id, agent_id, data, created_at) VALUES (?1, ?2, ?3, ?4)", params![id, agent, session(id, agent, status, at).to_string(), at]).unwrap();
            }
        }
        let db = Db::open(&path).unwrap();
        let statuses: Vec<(String, String)> = {
            let c = db.0.lock().unwrap();
            let mut st = c.prepare("SELECT id, status FROM grill_sessions ORDER BY id").unwrap();
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        let pairs = |v: &[(&str, &str)]| v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(statuses, pairs(&[("b0", "ended"), ("b1", "active"), ("done", "ended"), ("old", "paused")]));
        // The newest session that hasn't ended, even behind a newer ended one.
        assert_eq!(db.active_grill("a").unwrap().unwrap().id, "old");
        assert_eq!(db.active_grill("b").unwrap().unwrap().id, "b1");
        assert!(db.active_grill("nobody").unwrap().is_none());
        let mut open: Vec<String> = db.open_grills().unwrap().into_iter().map(|s| s.id).collect();
        open.sort();
        assert_eq!(open, ["b1", "old"]);
        // Saving keeps the column in step with `data`; opening again changes nothing.
        let mut s = db.active_grill("a").unwrap().unwrap();
        s.status = "ended".into();
        db.save_grill(&s).unwrap();
        assert!(db.active_grill("a").unwrap().is_none());
        let new: crate::grill::Session = serde_json::from_value(session("new", "a", "preparing", "2026-02-01")).unwrap();
        db.save_grill(&new).unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.active_grill("a").unwrap().unwrap().id, "new");
        assert_eq!(db.open_grills().unwrap().len(), 2);
        drop(db);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }

    #[test]
    fn older_memories_get_their_first_line_as_title_and_keep_their_text() {
        let path = crate::testdir::for_this_test("memories").join("memories.db");
        let long = "Deploys go through staging first and only then to production, after the smoke tests pass on it\nmore";
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE memories (id INTEGER PRIMARY KEY AUTOINCREMENT, agent_id TEXT NOT NULL, content TEXT NOT NULL, tags TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL);").unwrap();
            for content in ["User prefers short replies", "\n  Two lines  \nThe second one", long] {
                c.execute("INSERT INTO memories (agent_id, content, created_at) VALUES ('a', ?1, '2026-01-01')", [content]).unwrap();
            }
        }
        let db = Db::open(&path).unwrap();
        let ms = db.list_memories("a").unwrap();
        let titles: Vec<&str> = ms.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(titles, ["User prefers short replies", "Two lines", "Deploys go through staging first and only then to production, after the smoke…"]);
        assert!(titles[2].chars().count() <= 81);
        assert_eq!(ms[2].content, long, "the whole text stays the body");
        assert!(ms.iter().all(|m| m.updated_at.is_none()), "never updated, so they keep their creation order");
        // Opening again changes nothing; new memories keep the title they were given.
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.list_memories("a").unwrap()[1].title, "Two lines");
        let m = db.add_memory("a", "Release on Fridays", "Releases ship on Friday mornings.", "").unwrap();
        assert_eq!(db.search_memories("a", "release").unwrap()[0].id, m.id, "matches the title");
        assert_eq!(db.search_memories("a", "MORNINGS").unwrap()[0].id, m.id, "matches the body");
        drop(db);
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
        }
    }

    #[test]
    fn roster_order() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        for id in ["a", "b", "c"] {
            db.save_agent(&agent(id)).unwrap();
        }
        let ids = |db: &Db| db.list_agents().unwrap().into_iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(ids(&db), ["a", "b", "c"]);
        db.reorder_agents(&["c".into(), "a".into(), "b".into()]).unwrap();
        // A later save (e.g. a status change) keeps the order.
        db.save_agent(&agent("a")).unwrap();
        assert_eq!(ids(&db), ["c", "a", "b"]);
        // New agents land at the bottom.
        db.save_agent(&agent("d")).unwrap();
        assert_eq!(ids(&db), ["c", "a", "b", "d"]);
    }

    #[test]
    fn push_marks_are_looked_up_by_id_and_pruned_after_30_days() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        for id in ["a", "b", "old"] {
            db.mark_push_seen(id).unwrap();
        }
        let old = (Utc::now() - chrono::Duration::days(31)).to_rfc3339();
        db.0.lock().unwrap().execute("UPDATE push_seen SET seen_at = ?1 WHERE item_id = 'old'", [&old]).unwrap();
        let among = |ids: &[&str]| { let mut v: Vec<String> = db.push_seen_among(ids).unwrap().into_iter().collect(); v.sort(); v };
        assert_eq!(among(&["a", "c", "old"]), ["a", "old"], "only the ids asked about");
        assert!(among(&[]).is_empty());
        // Marking again keeps the first time seen.
        db.mark_push_seen("a").unwrap();
        assert_eq!(db.prune_push_seen().unwrap(), 1);
        assert_eq!(among(&["a", "b", "old"]), ["a", "b"]);
        assert_eq!(db.prune_push_seen().unwrap(), 0);
    }

    #[test]
    fn all_time_spend_starts_from_history_once_and_never_goes_down() {
        let path = crate::testdir::for_this_test("all-time").join("all-time.db");
        let end = |db: &Db, agent: &str, cost: Option<f64>| {
            let meta = cost.map_or(serde_json::json!({ "stopped": true }), |c| serde_json::json!({ "cost_usd": c, "session_cost_usd": c }));
            db.add_message(agent, None, "system", "run_end", "", meta).unwrap();
        };
        let near = |db: &Db, runs: i64, cost: f64| {
            let (r, c) = db.all_time_spend().unwrap();
            assert_eq!(r, runs);
            assert!((c - cost).abs() < 1e-9, "{c} != {cost}");
        };
        {
            let db = Db::open(&path).unwrap();
            for id in ["a", "b"] {
                db.save_agent(&agent(id)).unwrap();
            }
            end(&db, "a", Some(0.5));
            end(&db, "a", None);
            end(&db, "b", Some(1.25));
            db.add_message("a", None, "assistant", "text", "hi", serde_json::json!({})).unwrap();
        }
        // A database from before the All-time spend existed: the history is all there is.
        Connection::open(&path).unwrap().execute("DROP TABLE all_time_spend", []).unwrap();
        let db = Db::open(&path).unwrap();
        near(&db, 3, 1.75);
        drop(db);
        let db = Db::open(&path).unwrap();
        near(&db, 3, 1.75);

        // A finished run adds one run and its cost.
        end(&db, "b", Some(0.25));
        near(&db, 4, 2.0);

        // Clearing an agent's messages or deleting it leaves the total alone, also after a restart.
        db.clear_messages("a").unwrap();
        db.delete_agent("b").unwrap();
        near(&db, 4, 2.0);
        drop(db);
        near(&Db::open(&path).unwrap(), 4, 2.0);
    }

    #[test]
    fn the_run_ledger_starts_from_the_run_ends_there_are_once() {
        use chrono::Duration;
        let path = crate::testdir::for_this_test("ledger").join("ledger.db");
        let now = Utc::now();
        let ago = |d: i64| (now - Duration::days(d)).to_rfc3339();
        // What the period figures read before the ledger, straight from the run ends.
        let from_messages = |c: &Connection, since: &str| -> (i64, f64) {
            c.query_row(
                "SELECT count(*), COALESCE(sum(json_extract(meta, '$.cost_usd')), 0) FROM messages WHERE kind = 'run_end' AND created_at >= ?1",
                [since],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
        };
        {
            let db = Db::open(&path).unwrap();
            db.save_agent(&agent("a")).unwrap();
            // Today, 3 and 10 days ago, a stopped run 2 days ago, and one past what the ledger keeps.
            for (d, meta) in [
                (0, serde_json::json!({ "cost_usd": 0.5, "session_cost_usd": 0.5 })),
                (3, serde_json::json!({ "cost_usd": 1.0, "session_cost_usd": 1.0 })),
                (10, serde_json::json!({ "cost_usd": 2.0, "session_cost_usd": 2.0 })),
                (2, serde_json::json!({ "stopped": true })),
                (RUN_LEDGER_DAYS + 1, serde_json::json!({ "cost_usd": 4.0, "session_cost_usd": 4.0 })),
            ] {
                let m = db.add_message("a", None, "system", "run_end", "", meta).unwrap();
                db.conn().execute("UPDATE messages SET created_at = ?1 WHERE id = ?2", params![ago(d), m.id]).unwrap();
            }
        }
        // A database from before the ledger existed.
        Connection::open(&path).unwrap().execute("DROP TABLE run_ledger", []).unwrap();
        let db = Db::open(&path).unwrap();
        for since in [ago(7), ago(14)] {
            let before = from_messages(&db.conn(), &since);
            assert_eq!(db.spend_between(&since, None).unwrap(), before, "since {since}");
        }
        assert_eq!(db.spend_between(&ago(7), None).unwrap(), (3, 1.5));
        let rows = |db: &Db| db.conn().query_row("SELECT count(*) FROM run_ledger", [], |r| r.get::<_, i64>(0)).unwrap();
        assert_eq!(rows(&db), 4, "the run end past what the ledger keeps is pruned");
        drop(db);
        // Opened again, the ledger isn't filled a second time.
        let db = Db::open(&path).unwrap();
        assert_eq!(rows(&db), 4);
        assert_eq!(db.spend_between(&ago(14), None).unwrap(), (4, 3.5));
    }

    #[test]
    fn a_ledger_from_before_agents_gets_them_and_its_pruned_runs_back() {
        use chrono::Duration;
        let path = crate::testdir::for_this_test("ledger-agents").join("ledger.db");
        let now = Utc::now();
        let ago = |d: i64| (now - Duration::days(d)).to_rfc3339();
        {
            let db = Db::open(&path).unwrap();
            db.save_agent(&agent("a")).unwrap();
            db.save_agent(&agent("b")).unwrap();
            for (who, d, cost) in [("a", 1, 1.0), ("b", 5, 2.0), ("a", 30, 4.0), ("b", RUN_LEDGER_DAYS + 1, 8.0)] {
                let m = db.add_message(who, None, "system", "run_end", "", serde_json::json!({ "cost_usd": cost, "session_cost_usd": cost })).unwrap();
                db.conn().execute("UPDATE messages SET created_at = ?1 WHERE id = ?2", params![ago(d), m.id]).unwrap();
            }
            db.add_unsaved_run_end("a", &serde_json::json!({ "cost_usd": 0.5 })).unwrap();
        }
        // The ledger as 15-day builds left it: no agents, and only the runs of the last 15 days (a quiet one among them).
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(&format!(
                "DROP TABLE run_ledger;
                 CREATE TABLE run_ledger (ended_at TEXT NOT NULL, cost_usd REAL NOT NULL);
                 INSERT INTO run_ledger VALUES ('{}', 1.0), ('{}', 2.0), ('{}', 0.5);",
                ago(1), ago(5), now.to_rfc3339()
            ))
            .unwrap();
        }
        let db = Db::open(&path).unwrap();
        let runs: Vec<(Option<String>, f64)> = db.ledger_runs(&ago(400), &(now + Duration::days(1)).to_rfc3339()).unwrap().into_iter().map(|(_, a, c)| (a, c)).collect();
        assert_eq!(
            runs,
            [(Some("a".into()), 4.0), (Some("b".into()), 2.0), (Some("a".into()), 1.0), (None, 0.5)],
            "the run from 30 days ago comes back from its chat; the quiet run has no agent; the run past what the ledger keeps stays out"
        );
        drop(db);
        assert_eq!(Db::open(&path).unwrap().ledger_runs(&ago(400), &(now + Duration::days(1)).to_rfc3339()).unwrap().len(), 4, "only once");
    }

    #[test]
    fn deleting_an_agent_keeps_its_team_memories_with_no_owner() {
        // A database made before memory v2: its rows are migrated, then the agent is deleted.
        let path = crate::testdir::for_this_test("delete-team-memories").join("m.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch("CREATE TABLE memories (id INTEGER PRIMARY KEY AUTOINCREMENT, agent_id TEXT NOT NULL, content TEXT NOT NULL, tags TEXT NOT NULL DEFAULT '', created_at TEXT NOT NULL);").unwrap();
            c.execute("INSERT INTO memories (agent_id, content, created_at) VALUES ('a', 'An old note of a', '2026-01-01')", []).unwrap();
        }
        let db = Db::open(&path).unwrap();
        let team = |agent: &str, title: &str| {
            let m = Memory { agent_id: agent.into(), title: title.into(), content: title.into(), kind: "project".into(), scope: "team".into(), team: "Home".into(), ..Default::default() };
            db.add_memory_with(&m).unwrap()
        };
        let shared = team("a", "Deploys go through staging");
        let e = MemoryEdit { content: Some("Every deploy goes through staging.".into()), ..Default::default() };
        db.edit_memory("a", "Home", shared.id, &e, "updated").unwrap().unwrap();
        team("b", "Releases on Friday");
        db.add_memory("a", "Own note", "Only a's.", "").unwrap();

        db.delete_agent("a").unwrap();
        let seen: Vec<(String, String)> = db.list_visible("b", "Home").unwrap().into_iter().map(|m| (m.agent_id, m.title)).collect();
        assert_eq!(seen, [(String::new(), "Deploys go through staging".into()), ("b".into(), "Releases on Friday".into())], "the team keeps it, with no owner");
        assert_eq!(db.memory_history("b", "Home", shared.id).unwrap().len(), 1, "with its history");
        let left: i64 = db.0.lock().unwrap().query_row("SELECT count(*) FROM memories WHERE agent_id = 'a'", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "its own memories are gone");
        // A teammate can still change it.
        assert!(db.edit_memory("b", "Home", shared.id, &MemoryEdit { pinned: Some(true), ..Default::default() }, "").unwrap().is_ok());
    }

    #[test]
    fn the_last_agent_of_a_team_takes_its_ownerless_memories_along() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        for (id, group) in [("a", "Home"), ("b", " Home "), ("c", "Garden")] {
            db.save_agent(&Agent { group: group.into(), ..agent(id) }).unwrap();
        }
        let team = |agent: &str, team: &str, title: &str| {
            let m = Memory { agent_id: agent.into(), title: title.into(), content: title.into(), kind: "project".into(), scope: "team".into(), team: team.into(), ..Default::default() };
            db.add_memory_with(&m).unwrap().id
        };
        let (home_a, home_b, garden) = (team("a", "Home", "Deploys go through staging"), team("b", "Home", "Releases on Friday"), team("c", "Garden", "Water daily"));
        let ids = |agent: &str, team: &str| db.list_visible(agent, team).unwrap().into_iter().map(|m| m.id).collect::<Vec<_>>();
        // b is still in Home: a's team memory stays with it.
        db.delete_agent("a").unwrap();
        assert_eq!(ids("b", "Home"), [home_a, home_b]);
        // Home's last agent: its ownerless memories go, and a new group called Home starts empty. Garden's stay.
        db.delete_agent("b").unwrap();
        db.save_agent(&Agent { group: "Home".into(), ..agent("d") }).unwrap();
        assert!(ids("d", "Home").is_empty());
        let rows: i64 = db.0.lock().unwrap().query_row("SELECT count(*) FROM memories WHERE team = 'Home'", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "with their history");
        assert_eq!(ids("c", "Garden"), [garden]);
    }

    fn team_memory(db: &Db, agent: &str, team: &str, title: &str) -> i64 {
        let m = Memory { agent_id: agent.into(), title: title.into(), content: title.into(), kind: "project".into(), scope: "team".into(), team: team.into(), ..Default::default() };
        db.add_memory_with(&m).unwrap().id
    }

    fn team_ids(db: &Db, agent: &str, team: &str) -> Vec<i64> {
        db.list_visible(agent, team).unwrap().into_iter().map(|m| m.id).collect::<std::collections::BTreeSet<_>>().into_iter().collect()
    }

    fn regroup(db: &Db, id: &str, group: &str) {
        db.update_agent(id, |a| a.group = group.into()).unwrap().unwrap();
    }

    fn team_rows(db: &Db, team: &str) -> i64 {
        db.0.lock().unwrap().query_row("SELECT count(*) FROM memories WHERE team = ?1", [team], |r| r.get(0)).unwrap()
    }

    #[test]
    fn a_team_s_memories_move_with_its_last_agent_to_a_new_group() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        for id in ["a", "b"] {
            db.save_agent(&Agent { group: "Acme".into(), ..agent(id) }).unwrap();
        }
        // Its own team memory (with an old version) and one an agent that's gone left ownerless.
        let (mine, theirs) = (team_memory(&db, "a", "Acme", "Deploys go through staging"), team_memory(&db, "b", "Acme", "Releases on Friday"));
        db.edit_memory("a", "Acme", mine, &MemoryEdit { content: Some("Every deploy goes through staging.".into()), ..Default::default() }, "updated").unwrap().unwrap();
        db.delete_agent("b").unwrap();
        regroup(&db, "a", "Acme Inc");
        assert_eq!(team_ids(&db, "a", "Acme Inc"), [mine, theirs]);
        assert_eq!(db.get_memory("a", "Acme Inc", mine).unwrap().unwrap().agent_id, "a", "still its own");
        assert_eq!(db.memory_history("a", "Acme Inc", mine).unwrap().len(), 1, "with its history");
        assert_eq!(team_rows(&db, "Acme"), 0);
    }

    #[test]
    fn a_team_s_memories_move_when_only_the_group_s_case_changes() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.save_agent(&Agent { group: "beta".into(), ..agent("c") }).unwrap();
        let m = team_memory(&db, "c", "beta", "Ship on green");
        regroup(&db, "c", "Beta");
        assert_eq!(team_ids(&db, "c", "Beta"), [m]);
    }

    #[test]
    fn a_team_s_last_agent_moving_into_a_group_with_agents_merges_their_memories() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.save_agent(&Agent { group: "Beta".into(), ..agent("c") }).unwrap();
        db.save_agent(&Agent { group: "Ops".into(), ..agent("d") }).unwrap();
        let (beta, ops) = (team_memory(&db, "c", "Beta", "Ship on green"), team_memory(&db, "d", "Ops", "Pager on weekends"));
        regroup(&db, "c", "Ops");
        assert_eq!(team_ids(&db, "d", "Ops"), [beta, ops]);
        assert_eq!(team_ids(&db, "c", "Ops"), [beta, ops]);
    }

    #[test]
    fn a_team_s_memories_stay_or_go_as_before_when_no_last_agent_moves_to_a_group() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        for (id, group) in [("a", "Ops"), ("d", "Ops"), ("e", "Lab")] {
            db.save_agent(&Agent { group: group.into(), ..agent(id) }).unwrap();
        }
        let ops = team_memory(&db, "d", "Ops", "Pager on weekends");
        // Leaving while a teammate stays: its team memories stay, ownerless, and don't follow it.
        regroup(&db, "d", "Solo");
        assert_eq!(team_ids(&db, "a", "Ops"), [ops]);
        assert!(team_ids(&db, "d", "Solo").is_empty());
        assert_eq!(db.get_memory("a", "Ops", ops).unwrap().unwrap().agent_id, "");
        // Out of every group: no team to go to, so they're cleaned up.
        team_memory(&db, "e", "Lab", "Gloves on");
        regroup(&db, "e", "");
        assert_eq!(team_rows(&db, "Lab"), 0);
        // Deleting the last agent still deletes them.
        db.delete_agent("a").unwrap();
        assert_eq!(team_rows(&db, "Ops"), 0);
    }

    #[test]
    fn an_empty_agent_id_sees_and_deletes_no_ownerless_memory() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        db.save_agent(&Agent { group: "Home".into(), ..agent("b") }).unwrap();
        let m = Memory { agent_id: "a".into(), title: "t".into(), content: "c".into(), kind: "project".into(), scope: "team".into(), team: "Home".into(), ..Default::default() };
        let id = db.add_memory_with(&m).unwrap().id;
        db.delete_agent("a").unwrap();
        assert!(db.list_visible("", "").unwrap().is_empty());
        assert!(db.get_memory("", "", id).unwrap().is_none());
        db.delete_agent("").unwrap();
        assert_eq!(db.list_visible("b", "Home").unwrap().into_iter().map(|m| m.id).collect::<Vec<_>>(), [id]);
    }
}
