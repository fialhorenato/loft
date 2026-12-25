//! "Needs you": everything waiting on the user, gathered from permissions, tasks, chats, grills, pull
//! requests and runs, for the apps' inbox and badge (`GET /api/needs-you`).
//!
//! The server only collects and orders, by fixed urgency and then newest first; any ranking or summarising with
//! a model happens on the phone. Item text is plain text (it may contain markdown characters; clients
//! must not render it as HTML), clipped, with anything that looks like a secret redacted.

use std::collections::HashSet;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::api::{ApiError, not_found};
use crate::db::{Agent, Message, PermissionRequest, Task};
use crate::state::{AppState, Event};

/// A run quiet this long counts as possibly stuck (the clients' watchdog uses the same).
const QUIET_MINUTES: i64 = 10;
/// How long finished tasks you created stay here for review, and how far back unanswered questions go.
const REVIEW_HOURS: i64 = 24;
const QUESTION_DAYS: i64 = 7;
const MAX_TITLE: usize = 120;
const MAX_REASON: usize = 160;
/// A permission's reason is Loft's whole sentence (a probe's says it won't ask again) and the agent's words under it,
/// each kept short where it's made: cut here, the card would lose the agent's words.
const MAX_PERMISSION_REASON: usize = 400;
const MAX_TEXT: usize = 2000;
/// A command or tool input Needs you can't show exactly: allowed from the chat, so the card keeps a few lines.
const MAX_INEXACT: usize = 300;

pub(crate) struct Item {
    id: String,
    pub(crate) kind: &'static str,
    /// 3 blocks an agent now · 2 waiting for your answer · 1 worth a look · 0 to review
    urgency: u8,
    agent: Option<(String, String)>,
    pub(crate) task_id: Option<String>,
    title: String,
    reason: String,
    text: String,
    created_at: String,
    links: Vec<Value>,
    actions: Vec<Value>,
    /// What a push says: names and titles only, never tool input or message text.
    push: (String, String),
    /// Grouping key: the GitHub repo's name for PR items, else the task's or agent's project.
    project: Option<String>,
    /// For PR items: repo, number, title, draft, checks, as separate fields.
    pr: Option<Value>,
    /// For a Lead's LoftFlow proposal: the flow now and the proposed one (loftflow.rs `proposal_view`).
    loftflow: Option<Value>,
    /// Permission items for a shell command: the command, and the agent's description of it, as separate fields, so
    /// text the agent wrote never reads as part of what runs.
    command: Option<(String, Option<String>)>,
    /// Permission items: the tool asked about, apart from the title, which is clipped.
    tool: Option<String>,
}

fn age_secs(ts: &str) -> i64 {
    DateTime::parse_from_rfc3339(ts).map(|t| (Utc::now() - t.with_timezone(&Utc)).num_seconds().max(0)).unwrap_or(0)
}

fn within(ts: &str, d: chrono::Duration) -> bool {
    DateTime::parse_from_rfc3339(ts).is_ok_and(|t| Utc::now() - t.with_timezone(&Utc) <= d)
}

pub(crate) fn clip(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}…", s.chars().take(max - 1).collect::<String>().trim_end())
}

/// The first line, without markdown emphasis or heading marks.
fn first_line(s: &str) -> String {
    let line = s.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    line.trim_start_matches(['#', '>', '-', '*', ' ']).replace("**", "").replace('`', "")
}

/// Hides values that look like credentials: known token prefixes, long JWTs, `Bearer <token>`, and
/// `password=…` / `token: …` style pairs. Deliberately broad: a hidden word costs little here.
pub fn redact(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut hide_next = false;
    for piece in s.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end();
        let ws = &piece[word.len()..];
        let (w, hide) = redact_word(word, hide_next);
        out.push_str(&w);
        out.push_str(ws);
        hide_next = hide;
    }
    out
}

const PREFIXES: &[&str] = &["ghp_", "gho_", "ghu_", "ghs_", "github_pat_", "glpat-", "sk-", "sk_live_", "sk_test_", "rk_live_", "xoxb-", "xoxp-", "xoxa-", "AKIA", "ASIA", "AIza"];
const KEYS: &[&str] = &["password", "passwd", "secret", "token", "api_key", "apikey", "api-key", "access_key", "private_key", "authorization"];

/// Known token prefixes anywhere in a word (`GH=ghp_…`, `https://x:ghp_…@github.com`): the token
/// (letters, digits, `_`, `-`) is replaced when it's long enough to be one.
fn redact_embedded(word: &str) -> String {
    let mut out = String::new();
    let mut rest = word;
    'scan: while !rest.is_empty() {
        for (i, _) in rest.char_indices() {
            let at_boundary = i == 0 || !rest[..i].chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
            if at_boundary && let Some(p) = PREFIXES.iter().find(|p| rest[i..].starts_with(**p)) {
                let len = rest[i..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(rest.len() - i);
                if len >= 16 && len > p.len() {
                    out.push_str(&rest[..i]);
                    out.push_str("[redacted]");
                    rest = &rest[i + len..];
                    continue 'scan;
                }
            }
        }
        out.push_str(rest);
        break;
    }
    out
}

/// One word; `hide` says the previous word announced a value ("Bearer", "password:"). Returns the
/// word as shown and whether the next word is a value to hide.
fn redact_word(word: &str, hide: bool) -> (String, bool) {
    let bare = word.trim_matches(|c: char| "\"'`()[]{}<>,;".contains(c));
    let lower = bare.to_lowercase();
    if bare.is_empty() {
        return (word.to_string(), hide);
    }
    // "Authorization: Bearer abc": the scheme word is kept and the value after it hidden.
    if lower == "bearer" || lower == "basic" || lower == "token" {
        return (word.to_string(), true);
    }
    if hide {
        return ("[redacted]".into(), false);
    }
    if bare.starts_with("eyJ") && bare.len() >= 30 && bare.matches('.').count() == 2 {
        return ("[redacted]".into(), false);
    }
    if let Some((k, _)) = bare.split_once(['=', ':']).filter(|(k, v)| !v.is_empty() && !v.starts_with("//") && KEYS.iter().any(|key| k.to_lowercase().trim_start_matches('-').ends_with(key))) {
        return (format!("{k}{}[redacted]", &bare[k.len()..k.len() + 1]), false);
    }
    let next = KEYS.iter().any(|k| lower == format!("{k}:") || lower == format!("{k}="));
    (redact_embedded(word), next)
}

/// "620 MB", "1.2 GB": as the web app's fmtBytes says a size, from MB up.
fn size_text(bytes: u64) -> String {
    let (mut n, mut unit) = (bytes as f64 / 1e6, "MB");
    for u in ["GB", "TB"] {
        if n < 1000.0 {
            break;
        }
        (n, unit) = (n / 1000.0, u);
    }
    if n < 10.0 { format!("{n:.1} {unit}") } else { format!("{} {unit}", n.round()) }
}

fn text(s: &str, max: usize) -> String {
    clip(&redact(s), max)
}

/// The older build item's text: the fix first, so neither a phone's box nor the clip to `MAX_TEXT` cuts it.
fn older_build_text(o: &crate::updater::OlderBuild) -> String {
    text(&format!("{}\n\n{}", o.fix, o.error), MAX_TEXT)
}

fn action(kind: &str, label: &str, method: &str, path: String, body: Value) -> Value {
    json!({ "kind": kind, "label": label, "method": method, "path": path, "body": body })
}

fn open_chat(agent_id: &str) -> Value {
    json!({ "kind": "open", "label": "Open chat", "target": { "screen": "chat", "agent_id": agent_id } })
}

fn open_task(task_id: &str) -> Value {
    json!({ "kind": "open", "label": "Open issue", "target": { "screen": "task", "task_id": task_id } })
}

/// Opens a Delivery's spec (or standalone ticket): its Loft issue, else its issue on GitHub.
fn open_delivery(d: &crate::db::Delivery, issue: Option<&Task>) -> Value {
    match issue {
        Some(t) => open_task(&t.id),
        None if !d.local => json!({ "kind": "open", "label": "Open issue", "target": { "url": format!("https://github.com/{}/issues/{}", d.repo, d.spec) } }),
        None => json!({ "kind": "open", "label": "Open Needs you", "target": { "screen": "needs_you" } }),
    }
}

/// Why a spec branch waits for Merge: "Built by A, B." only when the Delivery has builders.
pub(crate) fn merge_reason(state: &AppState, d: &crate::db::Delivery) -> String {
    let built = crate::delivery::builders(state, d);
    let by = if built.is_empty() { String::new() } else { format!(" Built by {}.", built.join(", ")) };
    format!("Its reviews passed: merge `{}` into {}.{by}", d.branch, crate::delivery::merge_into(d))
}

fn dismiss(id: &str) -> Value {
    action("dismiss", "Done", "POST", format!("/api/needs-you/{}/dismiss", urlencode(id)), json!({}))
}

/// Percent-encodes the UTF-8 bytes, so a non-ASCII branch in an id (`café`) decodes back to the same id (#1071).
fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// What a flagged push changed against the branch it was compared with, as GitHub shows it; just the commit for a
/// push checked before its base was kept.
fn change_url(repo: &str, f: &crate::workflow_pushes::Flagged) -> String {
    if f.checked.base.is_empty() {
        format!("https://github.com/{repo}/commit/{}", f.sha)
    } else {
        format!("https://github.com/{repo}/compare/{}...{}", f.checked.base, f.sha)
    }
}

/// What a permission prompt is asking to run, in words a person can check. A command comes before the agent's own
/// description of it, so a long description can't push it out of sight or past MAX_TEXT.
fn permission_text(tool: &str, input: &Value) -> String {
    let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
    match tool {
        "Bash" | crate::heartbeat::PROBE_TOOL => {
            let d = s("description");
            if d.is_empty() { format!("$ {}", s("command")) } else { format!("$ {}\n{d}", s("command")) }
        }
        // The processes a kill would stop, as Loft read them, under the command.
        "Kill" => {
            let p = s("processes");
            if p.is_empty() { format!("$ {}", s("command")) } else { format!("$ {}\n{p}", s("command")) }
        }
        "Edit" | "Write" | "MultiEdit" | "Read" => s("file_path"),
        "WebFetch" => s("url"),
        crate::agents::ASK_TOOL => question_texts(input).join("\n"),
        _ => serde_json::to_string_pretty(input).unwrap_or_default(),
    }
}

/// A permission item's reason: Loft's sentence, and the agent's own words quoted on the line under it.
/// A `request_permission` reason is all the agent's words, so it's quoted too, as on the web card.
fn permission_reason(p: &PermissionRequest) -> String {
    let reason = if p.reason.trim().is_empty() {
        "Waiting for your approval.".to_string()
    } else if p.source == "request" {
        format!("“{}”", p.reason.trim())
    } else {
        p.reason.clone()
    };
    if p.said.trim().is_empty() { reason.to_string() } else { format!("{reason}\n“{}”", p.said.trim()) }
}

/// The reason as a permission's Needs you card shows it, at most `max` characters: a quote it cuts still closes, "…”".
fn permission_reason_shown(p: &PermissionRequest, max: usize) -> String {
    let full = permission_reason(p);
    let shown = text(&full, max);
    let cut_quote = shown.ends_with('…') && shown.rsplit('\n').next().is_some_and(|l| l.starts_with('“'));
    if cut_quote { format!("{}”", text(&full, max - 1)) } else { shown }
}

/// A Bash, Probe or Kill request's command, on its own, and the line under it: the agent's description of a Bash one,
/// Loft's reading of the processes a Kill stops. A Probe's description is Loft's own label, which its reason already says.
pub(crate) fn permission_command(p: &PermissionRequest) -> Option<(String, Option<String>)> {
    let s = |k: &str| text(p.input[k].as_str().unwrap_or(""), MAX_TEXT);
    match p.tool_name.as_str() {
        "Bash" => Some((s("command"), Some(s("description")).filter(|d| !d.is_empty()))),
        crate::heartbeat::PROBE_TOOL => Some((s("command"), None)),
        // A kill is decided by what it stops: Loft's reading of the processes is its description line.
        "Kill" => Some((s("command"), Some(s("processes")).filter(|p| !p.is_empty()))),
        // A change to the user's checkout: the sentence names the folder, so the box holds the command alone.
        "Checkout" => Some((s("command"), None)),
        _ => None,
    }
}

/// What a `Probe` ask is, in the user's words: a watch (its `description` is heartbeat's "watch, every …") or a
/// heartbeat probe. The tool name means nothing to the user; any other ask keeps "wants to use <tool>". Only Loft's
/// own ask counts: an agent's request_permission names its tool freely ("Probe" too), and must not get Loft's title.
fn permission_asks(p: &PermissionRequest) -> Option<&'static str> {
    (p.tool_name == crate::heartbeat::PROBE_TOOL && p.source == "prompt" && p.input["command"].is_string())
        .then(|| if p.input["description"].as_str().is_some_and(|d| d.starts_with("watch")) { "watch a command" } else { "add a heartbeat probe" })
}

/// A permission card's title: "Dev wants to watch a command", or "Dev wants to use Bash".
fn permission_title(agent: &str, p: &PermissionRequest) -> String {
    match permission_asks(p) {
        Some(what) => format!("{agent} wants to {what}"),
        None => format!("{agent} wants to use {}", p.tool_name),
    }
}

/// A permission as the clients get it (list, events, a decision), with Loft's `title` when the tool name alone
/// wouldn't say what's asked, so the cards show it as is.
pub(crate) fn permission_json(state: &AppState, p: &PermissionRequest) -> Value {
    let mut v = json!(p);
    if permission_asks(p).is_some() {
        let agent = state.db.get_agent(&p.agent_id).ok().flatten().map_or("An agent".to_string(), |a| a.name);
        v["title"] = json!(permission_title(&agent, p));
    }
    v
}

/// What an `AskUserQuestion` call asks, one line per question.
fn question_texts(input: &Value) -> Vec<String> {
    input["questions"].as_array().into_iter().flatten().filter_map(|q| q["question"].as_str().map(String::from)).collect()
}

/// An agent's multiple-choice questions, once it may ask them: answered on its chat, where the options show.
fn questions_item(p: &PermissionRequest, who: Option<(String, String)>, project: Option<String>) -> Item {
    let asked = question_texts(&p.input);
    let name = who.as_ref().map_or("An agent", |w| w.1.as_str()).to_string();
    Item {
        id: format!("permission:{}", p.id),
        kind: "permission",
        urgency: 3,
        title: text(&format!("{name} has questions for you"), MAX_TITLE),
        reason: text("Answer them in the chat.", MAX_REASON),
        text: text(&asked.join("\n"), MAX_TEXT),
        agent: who,
        task_id: None,
        created_at: p.created_at.clone(),
        links: vec![],
        actions: vec![open_chat(&p.agent_id), action("deny", "Skip", "POST", format!("/api/permissions/{}", p.id), json!({ "decision": "deny" }))],
        // Fixed text: the questions can hold anything the agent read, and a push leaves the machine.
        push: (format!("{name} has questions for you"), "Open the chat to answer".into()),
        project,
        pr: None,
        loftflow: None,
        command: None,
        tool: None,
    }
}

pub(crate) fn collect(state: &AppState) -> Result<Vec<Item>, String> {
    let e = |e: anyhow::Error| e.to_string();
    let agents: Vec<Agent> = state.db.list_agents().map_err(e)?;
    let name = |id: &str| agents.iter().find(|a| a.id == id).map(|a| (a.id.clone(), a.name.clone()));
    let agent_project = |id: &str| agents.iter().find(|a| a.id == id).map(|a| a.project.clone()).filter(|p| !p.is_empty());
    let who_name = |id: &str| name(id).map_or_else(|| "An agent".to_string(), |n| n.1);
    let tasks: Vec<Task> = state.db.list_tasks().map_err(e)?;
    let mut items = vec![];
    // Hosted, in an org: a colleague's copy of a shared agent asks to run something here, riskier than this member
    // lets run by itself (org.rs).
    for h in crate::org::pending(state) {
        let who = crate::org::member_label(&h.member);
        let agent = who_name(&h.agent_id);
        let risk = h.risk.clone().unwrap_or_else(|| "high".into());
        let base = format!("/api/hosted/handoffs/{}", h.id);
        items.push(Item {
            id: format!("handoff:{}", h.id),
            kind: "handoff",
            urgency: 2,
            title: text(&format!("{who} asks {agent} to run something on your loft"), MAX_TITLE),
            reason: text(&format!("{}{} risk. {}", risk[..1].to_uppercase(), &risk[1..], h.reason), MAX_REASON),
            text: text(&h.text, MAX_TEXT),
            agent: name(&h.agent_id),
            task_id: None,
            created_at: h.created_at.clone(),
            links: vec![],
            actions: vec![
                action("approve", "Run it", "POST", base.clone(), json!({ "decision": "approve" })),
                action("deny", "Decline", "POST", base, json!({ "decision": "decline" })),
                open_chat(&h.agent_id),
            ],
            // Fixed text: the request can hold anything, and a push leaves the machine.
            push: (format!("{who} asks {agent} to run something"), "Approve or decline it in Needs you".into()),
            project: agent_project(&h.agent_id),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
        });
    }

    // A Lead's proposed LoftFlow: it changes nothing until you approve it (ADR 0009).
    for p in state.db.loftflow_proposals().map_err(e)? {
        let who = who_name(&p.agent_id);
        // What's approved is the step list, which only the web card draws: a client that shows just the title and reason
        // gets a link there, never an Approve (ADR 0009). The card posts to /api/projects/loftflow/proposals/{id}.
        let review = crate::tailnet::web_url(state.cfg.port).map_or_else(|| "/needs-you".to_string(), |web| format!("{web}/needs-you"));
        items.push(Item {
            id: format!("loftflow:{}", p.id),
            kind: "loftflow",
            urgency: 2,
            title: text(&p.title, MAX_TITLE),
            reason: text(&p.reason, MAX_REASON),
            text: text(&p.reason, MAX_TEXT),
            agent: name(&p.agent_id),
            task_id: None,
            created_at: p.created_at.clone(),
            links: vec![],
            actions: vec![json!({ "kind": "open", "label": "Review in Loft", "target": { "url": review } })],
            // Fixed text: the reason is the agent's own words, and a push leaves the machine.
            push: (format!("{who} proposes a LoftFlow change"), "Review it in Needs you in Loft on the web".into()),
            project: Some(p.project.clone()),
            pr: None,
            loftflow: Some(crate::loftflow::proposal_view(state, &p)),
            command: None,
            tool: None,
        });
    }

    // Permission prompts: an agent is blocked until you decide.
    for p in state.db.list_permissions(None).map_err(e)?.into_iter().filter(|p| p.status == "pending") {
        let who = name(&p.agent_id);
        let base = format!("/api/permissions/{}", p.id);
        if p.source == crate::agents::QUESTIONS {
            items.push(questions_item(&p, who, agent_project(&p.agent_id)));
            continue;
        }
        // A kill with no program to name has no rule to save, so no Always; a change to the user's checkout is only
        // ever allowed once.
        let always = match p.tool_name.as_str() {
            "Kill" => crate::processes::kill_spec(&p.rule).is_some(),
            "Checkout" | crate::heartbeat::PROBE_TOOL => false,
            _ => true,
        };
        // Allow only allows what the card shows: a command cut or with a part redacted is allowed from the chat,
        // where it shows whole.
        let command = permission_command(&p);
        let asked = permission_text(&p.tool_name, &p.input);
        let shown = text(&asked, MAX_TEXT);
        // Both are trimmed: whitespace around the command or the input isn't something to hide.
        let exact = match &command {
            Some((c, _)) => p.input["command"].as_str().map(str::trim) == Some(c.as_str()),
            None => shown == asked.trim(),
        };
        let mut actions = Vec::new();
        if exact {
            // A probe or watch command allowed is remembered (heartbeat::approve), so it isn't "once".
            let label = if p.tool_name == crate::heartbeat::PROBE_TOOL && p.source == "prompt" { "Allow" } else { "Allow once" };
            actions.push(action("approve", label, "POST", base.clone(), json!({ "decision": "allow_once" })));
        }
        if exact && always {
            actions.push(action("approve_always", "Always allow", "POST", base.clone(), json!({ "decision": "allow_always", "rule": p.rule })));
        }
        actions.push(action("deny", "Deny", "POST", base, json!({ "decision": "deny" })));
        actions.push(open_chat(&p.agent_id));
        let mut reason = permission_reason_shown(&p, MAX_PERMISSION_REASON);
        // Not allowed here, the box only points to the chat: a few lines, not screens of it.
        let (command, shown) = if exact { (command, shown) } else { (command.map(|(c, d)| (clip(&c, MAX_INEXACT), d)), clip(&shown, MAX_INEXACT)) };
        if !exact {
            reason.push_str(if command.is_some() { "\nThe command isn't shown here exactly: open the chat to allow it." } else { "\nWhat it asks isn't shown here exactly: open the chat to allow it." });
        }
        items.push(Item {
            id: format!("permission:{}", p.id),
            kind: "permission",
            urgency: 3,
            title: text(&permission_title(who.as_ref().map_or("An agent", |w| w.1.as_str()), &p), MAX_TITLE),
            reason,
            text: shown,
            agent: who,
            task_id: None,
            created_at: p.created_at.clone(),
            links: vec![],
            actions,
            push: (format!("{} needs your approval", who_name(&p.agent_id)), permission_asks(&p).map_or(format!("Wants to use {}", p.tool_name), |what| format!("Wants to {what}"))),
            project: agent_project(&p.agent_id),
            pr: None,
            loftflow: None,
            command,
            tool: Some(p.tool_name.clone()),
        });
    }

    // Deliveries whose ticket (or final review) waits for the user after too many changes rounds: the Loft
    // issue it blocked offers Resume.
    let mut by_rounds = state.db.deliveries_in_state("running").map_err(e)?;
    by_rounds.extend(state.db.deliveries_in_state("needs_human").map_err(e)?);
    by_rounds.retain(crate::delivery::waits_for_user);

    // Tasks waiting for you, blocked or failed. A blocked or failed one whose GitHub issue was closed is settled
    // there: it waits on nobody.
    let closed_on_github = |t: &Task| t.github.as_ref().is_some_and(|g| g.state == "closed");
    for t in &tasks {
        if matches!(t.status.as_str(), "blocked" | "failed") && closed_on_github(t) {
            continue;
        }
        let (urgency, reason) = match t.status.as_str() {
            "waiting_approval" => (3, if t.note.is_empty() { "Waiting for your approval.".to_string() } else { t.note.clone() }),
            "blocked" => (2, if t.error.is_empty() { "Blocked: needs your input.".to_string() } else { format!("Blocked: {}", first_line(&t.error)) }),
            "failed" => (1, if t.error.is_empty() { "Failed.".to_string() } else { format!("Failed: {}", first_line(&t.error)) }),
            _ => continue,
        };
        let body = [&t.error, &t.note, &t.summary].iter().find(|s| !s.trim().is_empty()).map(|s| s.to_string()).unwrap_or_default();
        // The answer goes to the issue's agent (a failed issue runs again with it); with nobody on it, the client
        // asks for one (`agent_id`) or says it's kept as a note.
        let mut actions = vec![];
        if t.status == "blocked"
            && let Some(d) = by_rounds.iter().find(|d| crate::delivery::blocked_by_rounds(d, t))
        {
            actions.push(action("resume", "Resume", "POST", "/api/deliveries/resume".into(), json!({ "repo": d.repo, "spec": d.spec })));
        }
        actions.push(action("answer", "Reply on the issue", "POST", format!("/api/tasks/{}/comments", t.id), json!({ "text": "", "send": true })));
        if t.status == "failed" && t.agent_id.is_some() {
            actions.push(action("retry", "Reopen and send", "POST", format!("/api/tasks/{}/comments", t.id), json!({ "text": "", "send": true, "reopen": true })));
        }
        actions.push(open_task(&t.id));
        actions.push(dismiss(&format!("task:{}:{}", t.id, t.status)));
        items.push(Item {
            id: format!("task:{}:{}", t.id, t.status),
            kind: match t.status.as_str() { "waiting_approval" => "task_approval", "blocked" => "task_blocked", _ => "task_failed" },
            urgency,
            agent: t.agent_id.as_deref().and_then(name),
            task_id: Some(t.id.clone()),
            title: text(&t.title, MAX_TITLE),
            reason: text(&reason, MAX_REASON),
            text: text(&body, MAX_TEXT),
            created_at: t.updated_at.clone(),
            links: vec![json!({ "label": "Issue", "path": format!("/issues/{}", t.id) })],
            actions,
            push: (
                match t.status.as_str() {
                    "waiting_approval" => format!("{} needs your approval", t.agent_id.as_deref().map_or("An issue".to_string(), who_name)),
                    "blocked" => format!("{} is blocked", t.agent_id.as_deref().map_or("An issue".to_string(), who_name)),
                    _ => "An issue failed".to_string(),
                },
                t.title.clone(),
            ),
            project: (!t.project.is_empty()).then(|| t.project.clone()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
        });
    }

    // Closed on GitHub while an agent works on it: the user decides. Not a blocked one: nobody works on it.
    for t in tasks.iter().filter(|t| t.state() == "open" && crate::tasks::is_active(t) && t.status != "blocked" && closed_on_github(t)) {
        let g = t.github.as_ref().unwrap();
        let base = format!("/api/issues/{}", t.id);
        items.push(Item {
            id: format!("closed_on_github:{}:{}", t.id, g.updated_at),
            kind: "closed_on_github",
            urgency: 2,
            agent: t.agent_id.as_deref().and_then(name),
            task_id: Some(t.id.clone()),
            title: text(&t.title, MAX_TITLE),
            reason: text(&format!("#{} was closed on GitHub while it's being worked on.", g.number), MAX_REASON),
            text: String::new(),
            created_at: t.updated_at.clone(),
            links: vec![json!({ "label": "Issue", "path": format!("/issues/{}", t.id) })],
            actions: vec![
                action("deny", "Cancel issue", "POST", format!("{base}/cancel"), json!({})),
                action("approve", &format!("Keep working (reopens #{})", g.number), "POST", format!("{base}/keep-working"), json!({})),
                open_task(&t.id),
            ],
            push: (format!("#{} was closed on GitHub", g.number), t.title.clone()),
            project: (!t.project.is_empty()).then(|| t.project.clone()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
        });
    }

    // Comments on mirrored issues waiting to go to GitHub. Nobody is blocked, so it's worth a look, not urgent.
    // Auto-approved ones are on their way and need nobody.
    for c in state.db.task_comments_on_github("pending").map_err(e)?.into_iter().filter(|c| c.meta["github"]["auto"] != true) {
        let Some(t) = tasks.iter().find(|t| t.id == c.task_id) else { continue };
        let Some(g) = &t.github else { continue };
        let who = if c.author == "user" { "Your".to_string() } else { format!("{}'s", c.meta["author_name"].as_str().unwrap_or("An agent")) };
        let base = format!("/api/issues/{}/comments/{}", t.id, c.id);
        items.push(Item {
            id: format!("comment:{}", c.id),
            kind: "comment_approval",
            urgency: 1,
            agent: (c.author != "user").then(|| name(&c.author)).flatten(),
            task_id: Some(t.id.clone()),
            title: text(&format!("{who} comment on {}", t.title), MAX_TITLE),
            reason: text(&format!("Not on GitHub yet: approve to post it on {}#{}.", g.repo, g.number), MAX_REASON),
            text: text(&c.text, MAX_TEXT),
            created_at: c.created_at.clone(),
            links: vec![json!({ "label": "Issue", "path": format!("/issues/{}", t.id) })],
            actions: vec![
                action("approve", "Approve", "POST", format!("{base}/approve"), json!({})),
                action("answer", "Edit and approve", "POST", format!("{base}/approve"), json!({ "text": c.text })),
                action("deny", "Keep in Loft", "POST", format!("{base}/keep"), json!({})),
                open_task(&t.id),
            ],
            push: ("A comment waits for your approval".to_string(), t.title.clone()),
            project: (!t.project.is_empty()).then(|| t.project.clone()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
        });
    }

    // Tasks you created that finished recently: a result to look at, until you open the issue (`issue_opened`).
    for t in &tasks {
        let Some((id, done_at)) = done_item(t) else { continue };
        items.push(Item {
            kind: "task_done",
            urgency: 0,
            agent: t.agent_id.as_deref().and_then(name),
            task_id: Some(t.id.clone()),
            title: text(&t.title, MAX_TITLE),
            reason: text(&if t.summary.is_empty() { "Done.".to_string() } else { format!("Done: {}", first_line(&t.summary)) }, MAX_REASON),
            text: text(&t.summary, MAX_TEXT),
            created_at: done_at,
            links: vec![json!({ "label": "Issue", "path": format!("/issues/{}", t.id) })],
            actions: vec![
                action("answer", "Follow up", "POST", format!("/api/tasks/{}/comments", t.id), json!({ "text": "", "send": true, "reopen": true })),
                open_task(&t.id),
                dismiss(&id),
            ],
            push: ("Issue done".to_string(), t.title.clone()),
            project: (!t.project.is_empty()).then(|| t.project.clone()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    for a in &agents {
        let mut run = json!({});
        crate::agents::run_fields(state, &a.id, &mut run);
        let running = run["running"].as_bool().unwrap_or(false);

        // A grill round waiting for the user's answers.
        if let Some(s) = crate::grill::active(state, &a.id)
            && let Some(r) = crate::grill::open_round(&s)
        {
            let paused = s.status == "paused";
            let answered = r.questions.iter().filter(|q| q.state != "open").count();
            items.push(Item {
                id: format!("grill:{}:{}", s.id, r.index),
                kind: "grill_round",
                urgency: if paused { 1 } else { 2 },
                agent: Some((a.id.clone(), a.name.clone())),
                task_id: None,
                title: text(&format!("{} is interviewing you: {}", a.name, s.topic), MAX_TITLE),
                reason: text(&format!("Round {}: {answered} of {} answered{}", r.index, r.questions.len(), if paused { " (interview paused)" } else { "" }), MAX_REASON),
                text: text(&r.questions.iter().map(|q| format!("• {}", q.text)).collect::<Vec<_>>().join("\n"), MAX_TEXT),
                created_at: r.posted_at.clone(),
                links: vec![],
                actions: vec![open_chat(&a.id)],
                push: (format!("{}: round {}", a.name, r.index), format!("Interview: {}", s.topic)),
                project: agent_project(&a.id),
                pr: None,
                loftflow: None,
                command: None,
                tool: None,
            });
        }

        // A run that's stuck: waiting on background work, or quiet for a while.
        if running {
            let waiting: Vec<String> = run["waiting_on"].as_array().map(|w| w.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let last = run["last_output_at"].as_str().unwrap_or("").to_string();
            let quiet = age_secs(&last) / 60;
            let since = run["waiting_since"].as_str().map(String::from).unwrap_or(last.clone());
            let reason = if !waiting.is_empty() && age_secs(&since) / 60 >= QUIET_MINUTES {
                Some(format!("Waiting on a background task for {} min: {}", age_secs(&since) / 60, waiting.join(", ")))
            } else if waiting.is_empty() && !last.is_empty() && quiet >= QUIET_MINUTES {
                let restarts = state.rt.lock().unwrap().auto_restarts.get(&a.id).copied().unwrap_or(0);
                Some(if restarts >= crate::agents::MAX_AUTO_RESTARTS {
                    format!("No activity for {quiet} min, after {restarts} automatic restarts. Loft won't restart it again.")
                } else {
                    format!("No activity for {quiet} min.")
                })
            } else {
                None
            };
            if let Some(reason) = reason {
                let id = format!("stuck:{}:{}", a.id, a.last_run_at.clone().unwrap_or_default());
                items.push(Item {
                    kind: "stuck",
                    urgency: 2,
                    agent: Some((a.id.clone(), a.name.clone())),
                    task_id: None,
                    title: text(&format!("{} may be stuck", a.name), MAX_TITLE),
                    reason: text(&reason, MAX_REASON),
                    text: text(&a.status_text, MAX_TEXT),
                    created_at: since,
                    links: vec![],
                    actions: vec![
                        action("restart", "Restart (keeps queued messages)", "POST", format!("/api/agents/{}/restart", a.id), json!({})),
                        open_chat(&a.id),
                        dismiss(&id),
                    ],
                    push: (
                        format!("{} may be stuck", a.name),
                        if waiting.is_empty() { format!("No activity for {quiet} min") } else { "Waiting on a background task".to_string() },
                    ),
                    project: agent_project(&a.id),
                    pr: None,
                    loftflow: None,
                    command: None,
                    tool: None,
                    id,
                });
            }
            continue;
        }

        // An agent that ended its reply to you with a question (and nobody has written since): like an Unread
        // reply, only a run you started (a message or a schedule) counts. Your message answers it, and so does
        // another agent's that needs action (the Lead deciding for you); an FYI doesn't.
        let msgs = state.db.list_messages(&a.id, 30, None).map_err(e)?;
        let answers = |m: &Message| m.role == "user" && m.kind == "text" && (m.meta["from_agent"].is_null() || m.meta["fyi"] != json!(true));
        let last_turn = msgs.iter().rev().find(|m| m.meta["subagent"].is_null() && m.meta.get("grill").is_none() && ((m.role == "assistant" && m.kind == "text") || answers(m)));
        // The reply's run marker is usually among the messages already loaded.
        let for_user = |m: &Message| {
            let Some(r) = m.run_id.as_deref() else { return false };
            let loaded = msgs.iter().find(|s| s.kind == "run_start" && s.run_id.as_deref() == Some(r)).cloned();
            loaded.or_else(|| state.db.run_start(&a.id, r, m.id).ok().flatten()).is_some_and(|s| s.meta["for_user"] == json!(true))
        };
        if let Some(m) = last_turn.filter(|m| m.role == "assistant" && within(&m.created_at, chrono::Duration::days(QUESTION_DAYS)) && for_user(m)) {
            let ends_with_question = m.content.trim_end().trim_end_matches(['*', '_', ')']).ends_with('?');
            if ends_with_question {
                let last_q = m.content.lines().rev().map(str::trim).find(|l| l.ends_with('?') || l.ends_with("?**")).unwrap_or("");
                let id = format!("question:{}", m.id);
                items.push(Item {
                    kind: "question",
                    urgency: 2,
                    agent: Some((a.id.clone(), a.name.clone())),
                    task_id: m.meta["task_id"].as_str().map(String::from),
                    title: text(&format!("{} asked you something", a.name), MAX_TITLE),
                    reason: text(&first_line(last_q), MAX_REASON),
                    text: text(&m.content, MAX_TEXT),
                    created_at: m.created_at.clone(),
                    links: vec![],
                    actions: vec![
                        action("answer", "Reply", "POST", format!("/api/agents/{}/messages", a.id), json!({ "text": "" })),
                        open_chat(&a.id),
                        dismiss(&id),
                    ],
                    push: (format!("{} asked you something", a.name), "Open the chat to answer".to_string()),
                    project: agent_project(&a.id),
                    pr: None,
                    loftflow: None,
                    command: None,
                    tool: None,
                    id,
                });
            }
        }
    }

    // Deliveries waiting on a step no agent is working on: only the user can bring them back.
    for d in state.db.deliveries_in_state("stalled").map_err(e)? {
        let id = crate::delivery::stalled_item_id(&d);
        let issue = crate::delivery::delivery_task(state, &d);
        let title = crate::delivery::title_of(&d, issue.as_ref().map(|t| t.title.as_str()));
        let open = open_delivery(&d, issue.as_ref());
        // The run that stalled it ended asking the user something: the question leads, and Reply answers the agent
        // (its call carries the Delivery on); Resume still wakes it afresh.
        let ask = d.stall_ask.as_ref().and_then(|a| name(&a.agent).map(|who| (who, a)));
        let (reason, body, push) = match &ask {
            Some(((_, who), a)) => (
                format!("{who} asks: {}", a.question),
                format!("{}\n\n{}", crate::delivery::stalled_reason(state, &d), a.text),
                format!("{who} asks you something"),
            ),
            // A Billing block's (or an infrastructure failure's) reason is long: the item says what to do, and its text
            // has where it stopped too.
            None if crate::db::ci_stall(&d.stall_reason) => {
                let all = crate::delivery::stalled_reason(state, &d);
                (all.split(" Stopped at:").next().unwrap_or_default().to_string(), all, title.clone())
            }
            None => (crate::delivery::stalled_reason(state, &d), String::new(), title.clone()),
        };
        // A brake held the Lead's resume back: it leads, and the push says which.
        let (reason, push) = if d.brake.is_empty() { (reason, push) } else { (format!("The Lead's resume was held back: {}. {reason}", d.brake), format!("The Lead can't resume it: {}", d.brake)) };
        let mut actions = vec![action("resume", "Resume", "POST", "/api/deliveries/resume".into(), json!({ "repo": d.repo, "spec": d.spec }))];
        if let Some(((agent_id, _), _)) = &ask {
            actions.push(action("answer", "Reply", "POST", format!("/api/agents/{agent_id}/messages"), json!({ "text": "" })));
            actions.push(open_chat(agent_id));
        }
        let mut links: Vec<Value> = issue.as_ref().map(|t| vec![json!({ "label": "Issue", "path": format!("/issues/{}", t.id) })]).unwrap_or_default();
        // A Billing block: the owner's billing page comes first, and tapping the push opens it.
        let billing = d.billing.as_ref().filter(|_| d.stall_reason == "billing");
        if let Some(b) = billing {
            actions.push(json!({ "kind": "open", "label": "Open billing", "target": { "url": b.url } }));
            links.push(json!({ "label": "Billing on GitHub", "url": b.url }));
        }
        // An infrastructure failure, or a CI queued too long: the CI checks on GitHub, where the user sees what failed or
        // waits, and can re-run it too.
        let infra = d.stall_reason == "infra";
        let queued = d.stall_reason == "ci_queued";
        if let Some(url) = crate::delivery::checks_url(&d).filter(|_| infra || queued) {
            links.push(json!({ "label": "Checks on GitHub", "url": url }));
        }
        actions.extend([open, dismiss(&id)]);
        let (title, push) = match billing {
            Some(_) => (format!("GitHub Actions blocked by billing: {title}"), ("GitHub Actions blocked by billing".to_string(), title)),
            None if infra => (format!("CI failed for GitHub's infrastructure: {title}"), ("CI failed for GitHub's infrastructure".to_string(), title)),
            None if queued => (format!("CI queued, not started: {title}"), ("CI queued, not started".to_string(), title)),
            None => (format!("Delivery stalled: {title}"), ("Delivery stalled".to_string(), push)),
        };
        items.push(Item {
            kind: "delivery_stalled",
            urgency: 2,
            agent: ask.as_ref().map(|(who, _)| who.clone()),
            task_id: issue.map(|t| t.id.clone()),
            title: text(&title, MAX_TITLE),
            reason: text(&reason, MAX_REASON),
            text: text(&body, MAX_TEXT),
            created_at: if d.stalled_at.is_empty() { d.created_at.clone() } else { d.stalled_at.clone() },
            links,
            actions,
            push,
            project: Some(d.project.clone()).filter(|p| !p.is_empty()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // Deliveries Loft marked done (the spec PR ready, or a plan kept in Loft ready to Merge), until the PR
    // merges or closes, or the plan is merged.
    let prs = state.db.list_pull_requests(None).map_err(e)?;
    for d in state.db.deliveries_in_state("ready").map_err(e)?.into_iter().filter(|d| !d.done_at.is_empty()) {
        let tracked = d.pr.and_then(|n| prs.iter().find(|p| p.slug.eq_ignore_ascii_case(&d.repo) && p.number == n));
        // Tickets published since it was done: the Reopen item below says so instead.
        if !d.local && tracked.is_some_and(|p| p.state != "open" || p.gone) || crate::delivery::can_reopen(state, &d) {
            continue;
        }
        let id = format!("done:{}:{}", d.repo, d.spec);
        let issue = crate::delivery::delivery_task(state, &d);
        let title = crate::delivery::title_of(&d, issue.as_ref().map(|t| t.title.as_str()));
        let pr_url = d.pr.map(|n| tracked.map_or_else(|| format!("https://github.com/{}/pull/{n}", d.repo), |p| p.url.clone()));
        let (reason, act, link) = match &pr_url {
            Some(url) if !d.local => (
                format!("Every ticket is closed and its reviews passed: {} #{} is ready for review.", if d.standalone { "PR" } else { "spec PR" }, d.pr.unwrap_or_default()),
                json!({ "kind": "open", "label": "Open PR", "target": { "url": url } }),
                json!({ "label": "Pull request", "url": url }),
            ),
            _ => (
                format!("Every ticket is done and its reviews passed: merge `{}` into {}.", d.branch, crate::delivery::merge_into(&d)),
                action("merge", "Merge", "POST", "/api/deliveries/merge".into(), json!({ "repo": d.repo, "spec": d.spec })),
                Value::Null,
            ),
        };
        let reason = match crate::delivery::minutes_line(&d) {
            Some(m) => format!("{reason} {m}"),
            None => reason,
        };
        let mut links: Vec<Value> = issue.as_ref().map(|t| vec![json!({ "label": "Issue", "path": format!("/issues/{}", t.id) })]).unwrap_or_default();
        links.extend(Some(link).filter(|l| !l.is_null()));
        items.push(Item {
            kind: "delivery_done",
            urgency: 1,
            agent: None,
            task_id: issue.as_ref().map(|t| t.id.clone()),
            title: text(&format!("Delivery done: {title}"), MAX_TITLE),
            reason: text(&reason, MAX_REASON),
            text: String::new(),
            created_at: d.done_at.clone(),
            links,
            // The issue first: it's where the push opens.
            actions: vec![open_delivery(&d, issue.as_ref()), act, dismiss(&id)],
            push: ("Delivery done".to_string(), title),
            project: Some(d.project.clone()).filter(|p| !p.is_empty()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // A done spec Delivery with tickets published since: Reopen delivery builds them (its spec PR goes back to draft).
    // A new ticket is a new item.
    let mut done = state.db.deliveries_in_state("ready").map_err(e)?;
    done.extend(state.db.deliveries_in_state("settled").map_err(e)?);
    for d in done.into_iter().filter(|d| crate::delivery::can_reopen(state, d)) {
        let open: Vec<&crate::db::DeliveryTicket> = d.tickets.iter().filter(|t| t.state == "open").collect();
        let id = format!("reopen:{}:{}:{}", d.repo, d.spec, open.iter().map(|t| t.number.to_string()).collect::<Vec<_>>().join(","));
        let issue = crate::delivery::delivery_task(state, &d);
        let title = crate::delivery::title_of(&d, issue.as_ref().map(|t| t.title.as_str()));
        let names = open.iter().map(|t| format!("#{}", t.number)).collect::<Vec<_>>();
        let (pr, many) = (d.pr.unwrap_or_default(), open.len() > 1);
        items.push(Item {
            kind: "delivery_reopen",
            urgency: 1,
            agent: None,
            task_id: issue.as_ref().map(|t| t.id.clone()),
            title: text(&format!("New tickets on a done Delivery: {title}"), MAX_TITLE),
            reason: text(&format!("{} {} open, published after the Delivery was done. Reopen delivery builds {}; spec PR #{pr} goes back to draft until the final review passes again.", names.join(", "), if many { "are" } else { "is" }, if many { "them" } else { "it" }), MAX_REASON),
            text: open.iter().map(|t| format!("#{} {}", t.number, t.title)).collect::<Vec<_>>().join("\n"),
            created_at: if d.done_at.is_empty() { d.created_at.clone() } else { d.done_at.clone() },
            links: issue.as_ref().map(|t| vec![json!({ "label": "Issue", "path": format!("/issues/{}", t.id) })]).unwrap_or_default(),
            actions: vec![
                action("reopen", "Reopen delivery", "POST", "/api/deliveries/reopen".into(), json!({ "repo": d.repo, "spec": d.spec })),
                open_delivery(&d, issue.as_ref()),
                dismiss(&id),
            ],
            push: ("New tickets on a done Delivery".to_string(), title),
            project: Some(d.project.clone()).filter(|p| !p.is_empty()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // Plans kept in Loft whose reviews all passed: Merge merges the spec branch into the project's own repo.
    for d in state.db.deliveries_in_state("ready").map_err(e)?.into_iter().filter(|d| d.local) {
        let id = format!("merge:{}:{}", d.repo, d.spec);
        let spec_task = tasks.iter().find(|t| t.id == d.spec_id);
        items.push(Item {
            kind: "delivery_merge",
            urgency: 1,
            agent: name(&d.dev),
            task_id: spec_task.map(|t| t.id.clone()),
            title: text(&format!("Merge \"{}\"", d.title), MAX_TITLE),
            reason: text(&merge_reason(state, &d), MAX_REASON),
            text: String::new(),
            created_at: spec_task.map_or_else(|| d.created_at.clone(), |t| t.updated_at.clone()),
            links: spec_task.map(|t| vec![json!({ "label": "Spec", "path": format!("/issues/{}", t.id) })]).unwrap_or_default(),
            actions: vec![
                action("merge", "Merge", "POST", "/api/deliveries/merge".into(), json!({ "repo": d.repo, "spec": d.spec })),
                dismiss(&id),
            ],
            push: ("Ready to merge".to_string(), d.title.clone()),
            project: Some(d.project.clone()).filter(|p| !p.is_empty()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // Pull requests ready to merge: open, not a draft, mergeable, checks green. First the ones agents
    // opened here (they can be merged from the app), then the user's other ready PRs and review
    // requests found on GitHub (github_inbox).
    let mut seen_prs: HashSet<(String, i64)> = HashSet::new();
    for p in &prs {
        let checks = &p.checks;
        let n = |k: &str| checks[k].as_i64().unwrap_or(0);
        let ready = p.state == "open" && !p.draft && p.mergeable == Some(true) && ["clean", "unstable", "has_hooks"].contains(&p.mergeable_state.as_str()) && n("failed") == 0 && n("pending") == 0;
        if !ready {
            continue;
        }
        seen_prs.insert((p.slug.to_lowercase(), p.number));
        let id = format!("pr:{}:{}", p.id, p.head_sha);
        let who = name(&p.agent_id);
        // The project's merge method (#468), as the PR's last read set it.
        let method = Some(p.merge_method.clone()).filter(|m| !m.is_empty()).or_else(|| p.merge_methods.first().cloned()).unwrap_or_else(|| "squash".into());
        let repo_name = p.slug.rsplit('/').next().unwrap_or(&p.slug).to_string();
        items.push(Item {
            kind: "pr_ready",
            urgency: 1,
            title: text(&format!("{}#{}: {}", p.slug, p.number, p.title), MAX_TITLE),
            reason: text(&format!("{}Ready to merge{}.", if p.ready_sha == p.head_sha && !p.head_sha.is_empty() { "Loft marked it ready: its verdicts are in. " } else { "" }, if n("total") > 0 { format!(", {} checks passed", n("passed")) } else { String::new() }), MAX_REASON),
            text: text(&format!("{} → {} · +{} −{} in {} files", p.head_ref, p.base_ref, p.additions, p.deletions, p.changed_files), MAX_TEXT),
            agent: who,
            task_id: None,
            created_at: p.created_at.clone(),
            links: vec![json!({ "label": "Pull request", "url": p.url })],
            actions: vec![
                action("merge", "Merge", "POST", format!("/api/pull-requests/{}/merge", p.id), json!({ "method": method })),
                json!({ "kind": "open", "label": "Open pull request", "target": { "url": p.url } }),
                dismiss(&id),
            ],
            push: ("Ready to merge".to_string(), format!("{}#{}: {}", p.slug, p.number, p.title)),
            project: Some(repo_name.clone()),
            pr: Some(pr_fields(&p.slug, &repo_name, p.number, &p.title, &p.url, &p.author, if n("total") > 0 { "passing" } else { "none" }, false)),
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }
    // Open PRs that changed a GitHub Actions workflow or action: pushed to a branch of the repo, it runs with the repo's
    // secrets, so the user checks it (#701). One item per PR and change: a later revert doesn't hide it, and a dismissed
    // one comes back when the workflows change again.
    let dismissed: HashSet<String> = state.db.dismissed_needs_you().map_err(e)?.into_iter().collect();
    let pushed = crate::workflow_pushes::flagged(state);
    // A push's commit and Actions run (#708): read from the pushes Loft checked, since the PR's files only show its
    // current head.
    let commit_and_run = |repo: &str, f: &crate::workflow_pushes::Flagged| {
        let run = if f.checked.run_url.is_empty() {
            json!({ "label": "Actions runs", "url": format!("https://github.com/{repo}/actions?query={}", urlencode(&format!("branch:{}", f.checked.branch))) })
        } else {
            json!({ "label": "Actions run", "url": f.checked.run_url })
        };
        [json!({ "label": "Commit", "url": change_url(repo, f) }), run]
    };
    let open_prs: Vec<_> = prs.iter().filter(|p| p.state == "open" && !p.gone && p.changes_workflows == Some(true)).collect();
    for p in &open_prs {
        let id = format!("pr_workflows:{}:{}", p.id, p.workflows_key);
        let mut links = vec![json!({ "label": "Pull request", "url": p.url })];
        if let Some(f) = pushed.iter().find(|f| f.repo.eq_ignore_ascii_case(&p.slug) && f.checked.key == p.workflows_key) {
            links.extend(commit_and_run(&p.slug, f));
        }
        items.push(Item {
            kind: "pr_workflows",
            urgency: 2,
            title: text(&format!("{}#{}: {}", p.slug, p.number, p.title), MAX_TITLE),
            reason: text("It changed .github/workflows/ or .github/actions/: its CI may already have run with the repo's secrets.", MAX_REASON),
            text: text("A workflow or action changed on a branch of the repo runs with the repo's secrets as soon as it's pushed. Read the change and its Actions runs on GitHub; if it shouldn't run, cancel the runs and close the PR.", MAX_TEXT),
            agent: name(&p.agent_id),
            task_id: None,
            created_at: p.created_at.clone(),
            links,
            actions: vec![json!({ "kind": "open", "label": "See changed files", "target": { "url": format!("{}/files", p.url) } }), dismiss(&id)],
            push: ("A PR changes workflows".to_string(), format!("{}#{}: {}", p.slug, p.number, p.title)),
            project: Some(p.slug.rsplit('/').next().unwrap_or(&p.slug).to_string()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }
    // Pushes by agents that changed a workflow or action, on a branch with no PR or on a head since replaced (#708):
    // one item per repo and change, unless an open PR's item shows that change or the user dismissed a PR's item for
    // it. A PR that closed or merged before the user saw its item leaves the push's item showing (#1069).
    let shown_by_pr = |f: &crate::workflow_pushes::Flagged| {
        prs.iter().filter(|p| p.slug.eq_ignore_ascii_case(&f.repo) && p.workflows_key == f.checked.key).any(|p| {
            open_prs.iter().any(|o| o.id == p.id) || dismissed.contains(&format!("pr_workflows:{}:{}", p.id, p.workflows_key))
        })
    };
    for f in pushed.iter().filter(|f| !shown_by_pr(f)) {
        let id = format!("push_workflows:{}:{}", f.repo, f.checked.key);
        let changed = f.checked.files.join(", ");
        let commit = change_url(&f.repo, f);
        items.push(Item {
            kind: "push_workflows",
            urgency: 2,
            title: text(&format!("{}: {}", f.repo, f.checked.branch), MAX_TITLE),
            reason: text(&match (f.checked.many, changed.is_empty()) {
                (true, true) => "A push changed more files than GitHub lists, so a workflow or action may have changed unseen: it may already have run with the repo's secrets.".to_string(),
                (true, false) => format!("A push changed {changed} and more files than GitHub lists: it may already have run with the repo's secrets."),
                (false, _) => format!("A push changed {changed}: it may already have run with the repo's secrets."),
            }, MAX_REASON),
            text: text("A workflow or action changed on a branch of the repo runs with the repo's secrets as soon as it's pushed, with or without a PR. Read the commit and its Actions run on GitHub; if it shouldn't run, cancel the runs and fix the branch.", MAX_TEXT),
            agent: None,
            task_id: None,
            created_at: f.checked.at.clone(),
            links: commit_and_run(&f.repo, f).to_vec(),
            actions: vec![json!({ "kind": "open", "label": "See the commit", "target": { "url": commit } }), dismiss(&id)],
            push: ("A push changes workflows".to_string(), format!("{}: {}", f.repo, f.checked.branch)),
            project: Some(f.repo.rsplit('/').next().unwrap_or(&f.repo).to_string()),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }
    let inbox = state.rt.lock().unwrap().github_inbox.clone();
    for g in inbox.into_iter().filter(|g| !seen_prs.contains(&(g.repo.to_lowercase(), g.number))) {
        let id = format!("{}:{}#{}:{}", if g.review_requested { "review" } else { "ghpr" }, g.repo, g.number, g.head_sha);
        let repo_name = g.repo.rsplit('/').next().unwrap_or(&g.repo).to_string();
        let checks = if g.checks.is_empty() { "none" } else { "passing" };
        items.push(Item {
            kind: if g.review_requested { "pr_review" } else { "pr_ready" },
            urgency: 1,
            title: text(&format!("{}#{}: {}", g.repo, g.number, g.title), MAX_TITLE),
            reason: text(if g.review_requested { "Your review is requested." } else if checks == "passing" { "Ready to merge, checks passed." } else { "Ready to merge." }, MAX_REASON),
            text: text(&format!("by {}", g.author), MAX_TEXT),
            agent: None,
            task_id: None,
            created_at: g.created_at.clone(),
            links: vec![json!({ "label": "Pull request", "url": g.url })],
            actions: vec![json!({ "kind": "open", "label": "Open pull request", "target": { "url": g.url } }), dismiss(&id)],
            push: (if g.review_requested { "Review requested" } else { "Ready to merge" }.to_string(), format!("{}#{}: {}", g.repo, g.number, g.title)),
            project: Some(repo_name.clone()),
            pr: Some(pr_fields(&g.repo, &repo_name, g.number, &g.title, &g.url, &g.author, checks, g.review_requested)),
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // macOS asking on a Mac nobody's looking at: an agent's file read waits until someone answers.
    let asking = state.rt.lock().unwrap().tcc.asking(std::time::Instant::now());
    let host = crate::tailnet::host();
    let mac = host.as_deref().and_then(|h| h.split('.').next()).unwrap_or("this Mac").to_string();
    for a in asking {
        let id = format!("mac_access:{}:{}", a.service, a.since);
        let mut actions = vec![];
        if let Some(web) = crate::tailnet::web_url(state.cfg.port) {
            actions.push(json!({ "kind": "open", "label": "Open Mac access", "target": { "url": format!("{web}/settings#mac-access") } }));
        }
        if let Some(h) = &host {
            actions.push(json!({ "kind": "open", "label": "Screen Sharing", "target": { "url": format!("vnc://{h}") } }));
        }
        actions.push(action("check", "Check again", "POST", "/api/system/mac-access".into(), json!({})));
        actions.push(dismiss(&id));
        items.push(Item {
            kind: "mac_access",
            urgency: 3,
            agent: None,
            task_id: None,
            title: text(&format!("macOS is asking for access to {} on {mac}", a.folder), MAX_TITLE),
            reason: text("A prompt is up on the Mac's screen; an agent's work waits until someone answers it.", MAX_REASON),
            text: text("Answer it over Screen Sharing, or give Loft Full Disk Access (Settings → Mac access) so macOS stops asking.", MAX_TEXT),
            created_at: a.since,
            links: vec![],
            actions,
            push: ("macOS is asking for access".to_string(), format!("{} on {mac}", a.folder)),
            project: None,
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // Backups failing, with no good one for two days. One item until a good backup.
    let backup = state.rt.lock().unwrap().backup.clone();
    if let Some(err) = &backup.error
        && backup.last.as_ref().is_none_or(|l| chrono::Local::now() - l.at >= chrono::Duration::hours(crate::backup::ALERT_AFTER_HOURS))
    {
        let id = format!("backup:{}", backup.last.as_ref().map(|l| l.at.to_rfc3339()).unwrap_or_default());
        let since = match &backup.last {
            Some(l) => format!("The last good one is from {}.", l.at.format("%b %-d, %H:%M")),
            None => "There is no good backup yet.".into(),
        };
        let mut actions = vec![action("retry", "Back up now", "POST", "/api/backups".into(), json!({}))];
        if let Some(web) = crate::tailnet::web_url(state.cfg.port) {
            actions.push(json!({ "kind": "open", "label": "Open Settings", "target": { "url": format!("{web}/settings#backups") } }));
        }
        actions.push(dismiss(&id));
        items.push(Item {
            kind: "backup_failed",
            urgency: 1,
            agent: None,
            task_id: None,
            title: text("Loft's backups are failing", MAX_TITLE),
            reason: text(&format!("{since} {}", first_line(&err.message)), MAX_REASON),
            text: text(&format!("{}

Backups folder: {}", err.message, backup.dir.display()), MAX_TEXT),
            created_at: err.at.with_timezone(&Utc).to_rfc3339(),
            links: vec![],
            actions,
            push: ("Loft's backups are failing".to_string(), since),
            project: None,
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // Phones are paired but push is off (no APNs key, no relay key): every alert is dropped, so the web says so.
    let phones = state.db.list_devices().map_err(e)?.len();
    let off_since = {
        let mut rt = state.rt.lock().unwrap();
        if phones > 0 && crate::apns::route(state) == crate::apns::Route::Off {
            Some(rt.push_off_since.get_or_insert_with(|| Utc::now().to_rfc3339()).clone())
        } else {
            rt.push_off_since = None;
            None
        }
    };
    if let Some(since) = off_since {
        let id = format!("push_off:{since}");
        let mut actions = vec![];
        if let Some(web) = crate::tailnet::web_url(state.cfg.port) {
            actions.push(json!({ "kind": "open", "label": "Open Settings", "target": { "url": format!("{web}/settings#push") } }));
        }
        actions.push(dismiss(&id));
        let phones = if phones == 1 { "your phone".to_string() } else { format!("your {phones} phones") };
        items.push(Item {
            kind: "push_off",
            urgency: 1,
            agent: None,
            task_id: None,
            title: text("Push is off", MAX_TITLE),
            reason: text(&format!("No APNs key and no relay key: Loft drops every alert for {phones}."), MAX_REASON),
            text: text("Settings → Push notifications: Sign in for push (the Loft relay, no Apple developer account needed), or add your own APNs key.", MAX_TEXT),
            created_at: since,
            links: vec![json!({ "label": "Settings → Push notifications", "path": "/settings#push" })],
            actions,
            push: ("Push is off".to_string(), String::new()),
            project: None,
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // A Billing account with a private repo reached 70%, 90% or 100% of its GitHub Actions Included usage, its plan
    // picked or presumed: one item a line, a month. A higher line takes the lower one's place, and the item goes if the
    // minutes fall under it (a bigger plan). Its billing page on GitHub comes first, and tapping the push opens it. When
    // its minutes or plan are an estimate, the command that lets Loft read the real ones ends its text.
    for w in crate::actions::warnings(state, Utc::now()) {
        let id = format!("actions_quota:{}:{}:{}", w.account, w.month, w.line);
        let pct = u64::from(w.minutes) * 100 / u64::from(w.included.max(1));
        let mut actions = vec![json!({ "kind": "open", "label": "Open billing", "target": { "url": w.billing_url } })];
        if let Some(web) = crate::tailnet::web_url(state.cfg.port) {
            actions.push(json!({ "kind": "open", "label": "Open Settings", "target": { "url": format!("{web}/settings#github") } }));
        }
        actions.push(dismiss(&id));
        let source = if w.billed { "as GitHub bills the org" } else { "summed over its private repos Loft knows" };
        let estimate = if w.estimate { format!(" An estimate: to let Loft read the real minutes and plan, run `{}`.", crate::actions::ESTIMATE_COMMAND) } else { String::new() };
        let out = w.line >= 100;
        // What its Actions budget on GitHub says happens past the Included usage, when Loft could read one.
        let limit = match w.budget {
            Some(b) if b.stops => "the CI stops, as its Actions budget blocks further usage".to_string(),
            Some(b) => format!("GitHub charges up to ${}, its Actions budget", b.dollars),
            None => "the CI may stop or start charging".to_string(),
        };
        let (title, reason, push) = if out {
            (
                format!("{} used up its GitHub Actions Included usage", w.account),
                format!("Included usage used up: {limit}. {} of {} minutes this month.", w.minutes, w.included),
                format!("GitHub Actions: {} used up its Included usage", w.account),
            )
        } else {
            (
                format!("{} used {pct}% of its GitHub Actions Included usage", w.account),
                format!("{} of {} minutes this month, past {}% of the Included usage.", w.minutes, w.included, w.line),
                format!("GitHub Actions: {} at {}% of its Included usage", w.account, w.line),
            )
        };
        let what = match (out, w.budget) {
            (true, Some(b)) if b.stops => "It ran out: GitHub stops running its jobs, as its Actions budget blocks further usage.".to_string(),
            (true, Some(b)) => format!("It ran out: GitHub charges for its jobs, up to its Actions budget of ${}.", b.dollars),
            (true, None) => "It ran out: GitHub stops running its jobs or starts charging, as its billing on GitHub says.".to_string(),
            (false, Some(b)) if b.stops => "When the Included usage runs out GitHub stops running its jobs: its Actions budget blocks further usage.".to_string(),
            (false, Some(b)) => format!("When the Included usage runs out GitHub charges for its jobs, up to its Actions budget of ${}.", b.dollars),
            (false, None) => "When the Included usage runs out GitHub stops running its jobs or starts charging.".to_string(),
        };
        items.push(Item {
            kind: "actions_quota",
            urgency: 1,
            agent: None,
            task_id: None,
            title: text(&title, MAX_TITLE),
            reason: text(&reason, MAX_REASON),
            text: text(&format!("{} of {} minutes this month ({source}). {what} Settings → Accounts shows each repo's minutes and changes the plan; a project's CI mode `at the end` (Project settings) runs the CI only when the spec PR is ready.{estimate}", w.minutes, w.included), MAX_TEXT),
            created_at: w.at.clone(),
            links: vec![json!({ "label": "Billing on GitHub", "url": w.billing_url }), json!({ "label": "Settings → Accounts", "path": "/settings/accounts#github" })],
            actions,
            push: (push, format!("{} of {} minutes this month", w.minutes, w.included)),
            project: None,
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // Under 20 GB free on the disk agents' workspaces live on. One item while it stays low, and until 2 GB more are
    // free: near the line it would come and go, new each time.
    let free = crate::sweep::free_bytes(&state.cfg.storage_dir);
    let disk_low = {
        let mut rt = state.rt.lock().unwrap();
        let line = crate::sweep::LOW_DISK + if rt.disk_low { crate::sweep::LOW_DISK_MARGIN } else { 0 };
        rt.disk_low = free.is_some_and(|f| f < line);
        rt.disk_low
    };
    if let Some(free) = free
        && disk_low
    {
        let id = "disk_low".to_string();
        let gb = free as f64 / 1e9;
        // Nothing is removed blind: Settings previews what a clean removes.
        let mut actions = vec![];
        if let Some(web) = crate::tailnet::web_url(state.cfg.port) {
            actions.push(json!({ "kind": "open", "label": "Open Settings", "target": { "url": format!("{web}/settings#workspaces") } }));
        }
        actions.push(dismiss(&id));
        items.push(Item {
            kind: "disk_low",
            urgency: 1,
            agent: None,
            task_id: None,
            title: text("Disk almost full", MAX_TITLE),
            reason: text(&format!("{gb:.1} GB are free where agents' workspaces live."), MAX_REASON),
            text: text("Settings → Disk shows each workspace's size and cleans build output after a preview. Deleting an agent deletes its workspace by default.", MAX_TEXT),
            created_at: Utc::now().to_rfc3339(),
            links: vec![],
            actions,
            push: ("Disk almost full".to_string(), format!("{gb:.1} GB free")),
            project: None,
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    // An agent's notes/ + scratch/ past Settings → Disk's warning, as last measured (sweep::measure_notes): one item per
    // agent while it stays over, leading to Clean with that agent picked. Nothing is removed for it.
    let warn = crate::sweep::notes_warn(&state.settings.get());
    let mut over: Vec<(String, u64)> = state.rt.lock().unwrap().notes_bytes.iter().filter(|(_, b)| **b > warn).map(|(id, b)| (id.clone(), *b)).collect();
    over.sort();
    for (id, bytes) in over {
        let Some((agent_id, agent_name)) = name(&id) else { continue };
        let item_id = format!("notes_big:{agent_id}");
        let (size, limit) = (size_text(bytes), size_text(warn));
        // The web app's Clean, with this agent picked; a path of its own where Loft has no Tailscale address to give.
        let clean = format!("/settings/clean?agent={}", urlencode(&agent_id));
        let url = crate::tailnet::web_url(state.cfg.port).map_or_else(|| clean.clone(), |web| format!("{web}{clean}"));
        let actions = vec![json!({ "kind": "open", "label": "Open Clean", "target": { "url": url } }), dismiss(&item_id)];
        items.push(Item {
            kind: "notes_big",
            urgency: 1,
            task_id: None,
            title: text(&format!("{agent_name}'s notes and scratch take {size}"), MAX_TITLE),
            reason: text(&format!("notes/ + scratch/ passed the {limit} warning in Settings → Disk."), MAX_REASON),
            text: text("Clean lists what's in them, with this agent picked: tick what to delete. Nothing is deleted for this warning; it goes once they're back under.", MAX_TEXT),
            created_at: Utc::now().to_rfc3339(),
            links: vec![],
            actions,
            push: (format!("{agent_name}'s notes and scratch take {size}"), format!("Over the {limit} warning")),
            project: agent_project(&agent_id),
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            agent: Some((agent_id, agent_name)),
            id: item_id,
        });
    }

    // The agents' workspaces stayed in the checkout on start (storage.rs): until a start moves them. Not dismissible:
    // the guard asks about commands in a workspace with no clone until they move.
    let not_moved = state.rt.lock().unwrap().workspaces_not_moved.clone();
    if let Some(why) = not_moved {
        items.push(Item {
            kind: "workspaces_not_moved",
            urgency: 1,
            agent: None,
            task_id: None,
            title: text("Agents' workspaces didn't move", MAX_TITLE),
            reason: text("They stay in Loft's checkout, where Loft keeps using them.", MAX_REASON),
            text: text(&format!("{why}.\n\nAgents work as before. Fix that, then restart Loft to move them (docs/adr/0005)."), MAX_TEXT),
            created_at: Utc::now().to_rfc3339(),
            links: vec![],
            actions: vec![],
            push: ("Agents' workspaces didn't move".to_string(), String::new()),
            project: None,
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id: "workspaces_not_moved".to_string(),
        });
    }

    // The old storage folder came back in the checkout after the move (storage.rs), with files: Loft doesn't use it.
    if let Some(old) = crate::storage::reappeared(&state.cfg.root, &state.cfg.storage_dir) {
        items.push(Item {
            kind: "old_workspaces_reappeared",
            urgency: 1,
            agent: None,
            task_id: None,
            title: text("An old workspaces folder reappeared", MAX_TITLE),
            reason: text("Loft doesn't use it; the agents work in their real workspaces.", MAX_REASON),
            text: text(&format!("{} reappeared inside your checkout; look at it and delete it. Loft keeps the agents' workspaces in {} (docs/adr/0005).", old.display(), state.cfg.storage_dir.display()), MAX_TEXT),
            created_at: Utc::now().to_rfc3339(),
            links: vec![],
            actions: vec![],
            push: ("An old workspaces folder reappeared".to_string(), String::new()),
            project: None,
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id: "old_workspaces_reappeared".to_string(),
        });
    }

    // start.sh's build failed and Loft runs the older build on disk (updater.rs): one item until a build that works starts.
    if let Some(o) = crate::updater::older_build() {
        let id = format!("older_build:{}:{}", o.running, o.head);
        let mut actions = vec![];
        if let Some(web) = crate::tailnet::web_url(state.cfg.port) {
            actions.push(json!({ "kind": "open", "label": "Open Settings", "target": { "url": format!("{web}/settings/updates") } }));
        }
        actions.push(dismiss(&id));
        let title = "Loft is running an older build: the last build failed";
        let reason = format!("It runs {}; the checkout is at {}.", o.running, o.head);
        items.push(Item {
            kind: "older_build",
            urgency: 1,
            agent: None,
            task_id: None,
            title: text(title, MAX_TITLE),
            reason: text(&reason, MAX_REASON),
            text: older_build_text(o),
            created_at: o.since.clone(),
            links: vec![json!({ "label": "Settings → Updates & backups", "path": "/settings/updates" })],
            actions,
            push: (title.to_string(), reason),
            project: None,
            pr: None,
            loftflow: None,
            command: None,
            tool: None,
            id,
        });
    }

    items.retain(|i| !dismissed.contains(&i.id));
    // Most urgent first; within the same urgency, the newest first.
    items.sort_by(|a, b| b.urgency.cmp(&a.urgency).then_with(|| b.created_at.cmp(&a.created_at)));
    Ok(items)
}

/// The separate PR fields on a PR item. Only ready PRs are listed, so `draft` is always false and
/// `checks` is "passing" or "none" (no checks configured).
#[allow(clippy::too_many_arguments)]
fn pr_fields(repo: &str, project: &str, number: i64, title: &str, url: &str, author: &str, checks: &str, review_requested: bool) -> Value {
    json!({
        "repo": repo, "project": project, "number": number, "title": text(title, MAX_TITLE), "url": url, "author": author,
        "draft": false, "checks": checks, "checks_green": true, "review_requested": review_requested,
    })
}

fn to_json(i: &Item) -> Value {
    json!({
        "id": i.id,
        "type": i.kind,
        "urgency": i.urgency,
        "agent": i.agent.as_ref().map(|(id, name)| json!({ "id": id, "name": name })),
        "task_id": i.task_id,
        "title": i.title,
        "reason": i.reason,
        "text": i.text,
        "created_at": i.created_at,
        "age_seconds": age_secs(&i.created_at),
        "links": i.links,
        "actions": i.actions,
        "project": i.project,
        // PR items: the GitHub slug at the top level too, so clients can group without opening `pr`.
        "repo": i.pr.as_ref().map(|p| p["repo"].clone()),
        "pr": i.pr,
        "loftflow": i.loftflow,
        "command": i.command.as_ref().map(|c| &c.0),
        "description": i.command.as_ref().and_then(|c| c.1.as_ref()),
        "tool": i.tool,
    })
}

/// An item as a push notification sees it: names and titles only.
pub struct PushItem {
    pub id: String,
    pub kind: &'static str,
    pub urgency: u8,
    pub agent_id: Option<String>,
    pub task_id: Option<String>,
    pub title: String,
    pub body: String,
    /// Where tapping it goes: the same shape as an `open` action's target.
    pub target: Value,
}

pub(crate) fn to_push(i: &Item) -> PushItem {
    let target = i.actions.iter().find(|a| a["kind"] == "open").map(|a| a["target"].clone()).unwrap_or(Value::Null);
    PushItem {
        id: i.id.clone(),
        // Phones choose which kinds they get; macOS asking blocks an agent, so it goes with "stuck", and an owner's
        // Actions quota running out stops its Deliveries' CI, so it goes with "delivery_stalled", like a PR changing workflows.
        kind: match i.kind {
            "mac_access" => "stuck",
            "actions_quota" | "pr_workflows" | "push_workflows" => "delivery_stalled",
            k => k,
        },
        urgency: i.urgency,
        agent_id: i.agent.as_ref().map(|a| a.0.clone()),
        task_id: i.task_id.clone(),
        title: text(&i.push.0, MAX_TITLE),
        body: text(&i.push.1, MAX_REASON),
        target,
    }
}

/// What Needs you last listed and last told clients: every read goes through it, so seen marks follow the list and a
/// change is emitted once.
#[derive(Default)]
pub struct Watch(std::sync::Mutex<Last>);

#[derive(Default)]
struct Last {
    /// The ids last listed.
    ids: HashSet<String>,
    /// The fingerprint last emitted.
    sent: String,
}

/// The whole list, as `GET /api/needs-you` returns it.
pub fn snapshot(state: &AppState) -> Result<Value, String> {
    look(state, &collect(state)?)
}

/// The snapshot of these items. An item keeps its id while it lasts (`task:{id}:blocked`, `disk_low`), so the seen
/// marks of items that left the list since the last look are forgotten first: one that comes back (an issue blocked
/// again with a new question) is new again. Only what left while Loft watched: at startup nothing has left, and lists
/// filled later (the GitHub inbox) don't lose their marks.
fn look(state: &AppState, items: &[Item]) -> Result<Value, String> {
    let ids: HashSet<String> = items.iter().map(|i| i.id.clone()).collect();
    {
        let mut last = state.needs_you.0.lock().unwrap();
        let gone: Vec<String> = last.ids.difference(&ids).cloned().collect();
        if !gone.is_empty() {
            state.db.forget_needs_you_seen(&gone).map_err(|e| e.to_string())?;
        }
        last.ids = ids;
    }
    Ok(snapshot_of(items, &seen(state)?))
}

/// The items the user has seen, on any client.
fn seen(state: &AppState) -> Result<HashSet<String>, String> {
    Ok(state.db.seen_needs_you().map_err(|e| e.to_string())?.into_iter().collect())
}

/// `count` and `urgent` are the whole list; `new` and `new_urgent` only what the user hasn't seen (the counter).
fn snapshot_of(items: &[Item], seen: &HashSet<String>) -> Value {
    let new: Vec<&Item> = items.iter().filter(|i| !seen.contains(&i.id)).collect();
    json!({
        "version": 1,
        "count": items.len(),
        "urgent": items.iter().filter(|i| i.urgency >= 2).count(),
        "new": new.len(),
        "new_urgent": new.iter().filter(|i| i.urgency >= 2).count(),
        "generated_at": crate::db::now(),
        "items": items.iter().map(|i| {
            let mut v = to_json(i);
            v["seen"] = json!(seen.contains(&i.id));
            v
        }).collect::<Vec<_>>(),
    })
}

/// This holds conversation text, so unlike other reads it is refused to other websites: CORS is
/// permissive, so without this a page open in the user's browser could read it. The iOS app and
/// other non-browser clients don't send `Sec-Fetch-Site`.
fn same_site(headers: &HeaderMap) -> Result<(), ApiError> {
    match headers.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        None | Some("same-origin" | "none") => Ok(()),
        Some(_) => Err(ApiError(StatusCode::FORBIDDEN, "cross-site request refused".into())),
    }
}

/// `GET /api/needs-you`
pub async fn list(State(state): State<AppState>, headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    same_site(&headers)?;
    snapshot(&state).map(Json).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// `POST /api/needs-you/{id}/dismiss`: hide an item until it changes (a changed item gets a new id).
/// Permission prompts and open grill rounds can't be dismissed: they block an agent until answered. Nor can a LoftFlow
/// proposal: Reject is how it goes.
pub async fn dismiss_item(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    if id.starts_with("permission:") || id.starts_with("grill:") || id.starts_with("loftflow:") {
        return Err(ApiError(StatusCode::BAD_REQUEST, "This one needs an answer; it can't be dismissed.".into()));
    }
    if id == "workspaces_not_moved" {
        return Err(ApiError(StatusCode::BAD_REQUEST, "This one goes once a start moves the workspaces; it can't be dismissed.".into()));
    }
    let mut items = collect(&state).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if !items.iter().any(|i| i.id == id) {
        return Err(not_found());
    }
    state.db.dismiss_needs_you(&id)?;
    items.retain(|i| i.id != id);
    if let Ok(v) = look(&state, &items) {
        emit_if_changed(&state, &v);
    }
    Ok(Json(json!({ "ok": true })))
}

/// `POST /api/needs-you/dismiss-all` with `{ "ids": [...] }`: Done on those of the items the client showed that still
/// offer it, in one call. An item that arrived since, or that is an ask without Done, stays. Returns how many it cleared.
pub async fn dismiss_all(State(state): State<AppState>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let shown: HashSet<&str> = body["ids"].as_array().ok_or_else(|| crate::api::bad("ids is required."))?.iter().filter_map(Value::as_str).collect();
    let mut items = collect(&state).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let clearable = |i: &Item| shown.contains(i.id.as_str()) && i.actions.iter().any(|a| a["kind"] == "dismiss");
    let cleared = items.iter().filter(|i| clearable(i)).count();
    for i in items.iter().filter(|i| clearable(i)) {
        state.db.dismiss_needs_you(&i.id)?;
    }
    items.retain(|i| !clearable(i));
    if let Ok(v) = look(&state, &items) {
        emit_if_changed(&state, &v);
    }
    Ok(Json(json!({ "ok": true, "cleared": cleared })))
}

/// The `task_done` item of `t`, its id and when it finished: an issue the user created that finished in the last
/// `REVIEW_HOURS`.
fn done_item(t: &Task) -> Option<(String, String)> {
    if t.status != "done" || t.created_by != "user" {
        return None;
    }
    let done_at = t.completed_at.clone().unwrap_or_else(|| t.updated_at.clone());
    within(&done_at, chrono::Duration::hours(REVIEW_HOURS)).then(|| (format!("done:{}:{}", t.id, done_at), done_at))
}

/// `POST /api/issues/{id}/opened`: the user opened the issue on some client. A finished issue's result was there to
/// look at, so its `task_done` item goes, everywhere. Clients call it on every view of a done issue, so it reads the
/// whole list only when that item is there to clear.
pub async fn issue_opened(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    let t = state.db.get_task(&id)?.ok_or_else(not_found)?;
    let Some((item, _)) = done_item(&t) else { return Ok(Json(json!({ "ok": true, "cleared": 0 }))) };
    if state.db.needs_you_dismissed(&item)? {
        return Ok(Json(json!({ "ok": true, "cleared": 0 })));
    }
    state.db.dismiss_needs_you(&item)?;
    if let Ok(v) = collect(&state).and_then(|items| look(&state, &items)) {
        emit_if_changed(&state, &v);
    }
    Ok(Json(json!({ "ok": true, "cleared": 1 })))
}

/// `POST /api/needs-you/seen` with `{ "ids": [...] }`: the user saw these items (the list was opened on some client),
/// so the counter stops counting them everywhere. Ids not in the list are ignored. Answers with the new counts.
pub async fn mark_seen(State(state): State<AppState>, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let ids: HashSet<&str> = body["ids"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect()).unwrap_or_default();
    let items = collect(&state).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let shown: Vec<String> = items.iter().filter(|i| ids.contains(i.id.as_str())).map(|i| i.id.clone()).collect();
    state.db.mark_needs_you_seen(&shown)?;
    let v = look(&state, &items).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    emit_if_changed(&state, &v);
    Ok(Json(json!({ "ok": true, "new": v["new"], "new_urgent": v["new_urgent"] })))
}

/// The ids, and which are seen, last sent, so the watcher only emits on a change.
fn fingerprint(v: &Value) -> String {
    v["items"]
        .as_array()
        .map(|a| a.iter().filter_map(|i| Some(format!("{}{}", i["id"].as_str()?, if i["seen"] == true { "+" } else { "" }))).collect::<Vec<_>>().join("|"))
        .unwrap_or_default()
}

fn emit(state: &AppState, v: &Value) {
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    state.emit(Event::NeedsYou {
        count: n("count"),
        urgent: n("urgent"),
        new: n("new"),
        new_urgent: n("new_urgent"),
        ids: v["items"].as_array().map(|a| a.iter().map(|i| i["id"].clone()).collect()).unwrap_or_default(),
    });
}

/// An item changed in place (its ids are the same): tells clients anyway, so a page that draws more than the ids (a
/// LoftFlow proposal's Now and its out-of-date line) reloads.
pub(crate) fn changed(state: &AppState) {
    if let Ok(v) = snapshot(state) {
        state.needs_you.0.lock().unwrap().sent = fingerprint(&v);
        emit(state, &v);
    }
}

/// Emits this snapshot unless clients already have it: a seen mark or a Done emits at once, and the next tick doesn't
/// send it again.
fn emit_if_changed(state: &AppState, v: &Value) {
    let fp = fingerprint(v);
    let mut last = state.needs_you.0.lock().unwrap();
    if last.sent != fp {
        last.sent = fp;
        emit(state, v);
    }
}

/// One tick's push items and snapshot, from a single read of everything.
fn tick_lists(state: &AppState) -> Result<(Vec<PushItem>, Value), String> {
    let items = collect(state)?;
    Ok((items.iter().map(to_push).collect(), look(state, &items)?))
}

/// Tells clients when the list changes (`needs_you` event with the count and ids). Checks every few
/// seconds instead of on every event: messages stream fast, and the list rarely changes. The list is
/// built once per tick; push and the event both come from it.
pub async fn watcher(state: AppState) {
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    let mut pusher = crate::push::Pusher::default();
    loop {
        tick.tick().await;
        let Ok((push, v)) = tick_lists(&state) else { continue };
        pusher.tick(&state, &push, v["new"].as_u64().unwrap_or(0)).await;
        emit_if_changed(&state, &v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{PermissionRequest, PullRequest, now};
    use crate::tasks::tests::{agent, state};

    /// The older build item leads with the fix: ten long error lines can't push it out of the clipped text.
    #[test]
    fn the_older_build_item_puts_the_fix_before_the_error() {
        let fix = "Fix what the error says, then start Loft again with ./start.sh.";
        let error = (0..10).map(|n| format!("error {n}: {}", "x".repeat(400))).collect::<Vec<_>>().join("\n");
        let o = crate::updater::OlderBuild { running: "aaaaaaa".into(), head: "bbbbbbb".into(), error, fix: fix.into(), since: now() };
        let t = older_build_text(&o);
        assert!(t.starts_with(&format!("{fix}\n\nerror 0: ")), "{t}");
        assert_eq!(t.chars().count(), MAX_TEXT, "clipped, after the fix");
    }

    fn ids(v: &Value) -> Vec<String> {
        v["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap().to_string()).collect()
    }

    fn item<'a>(v: &'a Value, kind: &str) -> &'a Value {
        v["items"].as_array().unwrap().iter().find(|i| i["type"] == kind).unwrap_or_else(|| panic!("no {kind} item in {v:#}"))
    }

    /// A run's reply as the chat records it: a `run_start` marker saying whether the user started the run, then the text.
    fn reply(st: &AppState, agent_id: &str, for_user: bool, text: &str) {
        let rid = uuid::Uuid::new_v4().to_string();
        crate::agents::add_msg(st, agent_id, Some(&rid), "system", "run_start", "user", json!({ "trigger": "user", "for_user": for_user }));
        crate::agents::add_msg(st, agent_id, Some(&rid), "assistant", "text", text, json!({}));
    }

    #[test]
    fn redacts_things_that_look_like_secrets() {
        let s = "export GH=ghp_abcdefghijklmnopqrstuvwxyz123456 then curl -H 'Authorization: Bearer abc.def-123' \
                 password=hunter2 token: s3cr3tvalue --api-key=XYZ123 api_key=k1 and sk-ant-REDACTED_EXAMPLE_KEY_1234 ok";
        let r = redact(s);
        for leaked in ["ghp_abcdef", "abc.def-123", "hunter2", "s3cr3tvalue", "XYZ123", "k1 ", "sk-ant-"] {
            assert!(!r.contains(leaked), "{leaked:?} leaked: {r}");
        }
        assert!(r.contains("password=[redacted]") && r.contains("--api-key=[redacted]") && r.ends_with(" ok"), "{r}");
        assert_eq!(redact("Monthly pricing, 8 dollars? Yes."), "Monthly pricing, 8 dollars? Yes.");
    }

    #[tokio::test]
    async fn a_kill_with_no_rule_a_change_to_a_checkout_or_a_probe_offers_no_always_allow() {
        let st = state();
        let dev = agent(&st, "Dev");
        for (id, tool, rule) in [("k1", "Kill", "Kill(/d/*/App)"), ("k2", "Kill", ""), ("c1", "Checkout", ""), ("c2", "Checkout", "Checkout(/d/loft)"), ("p1", crate::heartbeat::PROBE_TOOL, "")] {
            st.db.save_permission(&PermissionRequest {
                id: id.into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: tool.into(), input: json!({ "command": "pkill sleep" }),
                reason: String::new(), said: String::new(), rule: rule.into(), status: "pending".into(), created_at: now(),
            }).unwrap();
        }
        let items = collect(&st).unwrap();
        let kinds = |id: &str| items.iter().find(|i| i.id == format!("permission:{id}")).unwrap().actions.iter().map(|a| a["kind"].as_str().unwrap()).collect::<Vec<_>>();
        assert!(kinds("k1").contains(&"approve_always"));
        assert_eq!(kinds("k2"), vec!["approve", "deny", "open"]);
        assert_eq!(kinds("c1"), vec!["approve", "deny", "open"]);
        assert_eq!(kinds("c2"), vec!["approve", "deny", "open"]);
        assert_eq!(kinds("p1"), vec!["approve", "deny", "open"]);
        let p1 = items.iter().find(|i| i.id == "permission:p1").unwrap();
        assert!(p1.text.starts_with("$ pkill sleep"), "the exact command shows: {}", p1.text);
    }

    #[tokio::test]
    async fn a_watch_or_probe_card_names_what_it_is_not_probe() {
        let st = state();
        let dev = agent(&st, "Dev");
        // `description` as heartbeat writes it for each.
        for (id, tool, what) in [("w", crate::heartbeat::PROBE_TOOL, "watch, every 5 min until its wake"), ("w2", crate::heartbeat::PROBE_TOOL, "watch, every 5 min until its wake (set before Loft asked about each command)"),
                                 ("p", crate::heartbeat::PROBE_TOOL, "heartbeat probe, at every heartbeat check"), ("b", "Bash", "watch the logs")] {
            st.db.save_permission(&PermissionRequest {
                id: id.into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: tool.into(), input: json!({ "command": "gh pr checks 12", "description": what }),
                reason: String::new(), said: String::new(), rule: String::new(), status: "pending".into(), created_at: now(),
            }).unwrap();
        }
        let items = collect(&st).unwrap();
        let item = |id: &str| items.iter().find(|i| i.id == format!("permission:{id}")).unwrap();
        assert_eq!(item("w").title, "Dev wants to watch a command");
        assert_eq!(item("w2").title, "Dev wants to watch a command");
        assert_eq!(item("p").title, "Dev wants to add a heartbeat probe");
        assert_eq!(item("b").title, "Dev wants to use Bash", "other cards keep their title");
        assert_eq!(item("w").push.1, "Wants to watch a command");

        // The permission itself carries it, for the chat cards; any other has none and shows its tool.
        let json = |id: &str| permission_json(&st, &st.db.get_permission(id).unwrap().unwrap());
        assert_eq!(json("w")["title"], "Dev wants to watch a command");
        assert_eq!(json("p")["title"], "Dev wants to add a heartbeat probe");
        assert_eq!(json("b").get("title"), None);

        // An agent's request_permission naming "Probe" isn't Loft's ask: no title of Loft's.
        st.db.save_permission(&PermissionRequest {
            id: "r".into(), agent_id: dev.id.clone(), source: "request".into(), tool_name: crate::heartbeat::PROBE_TOOL.into(), input: json!({}),
            reason: "I need it.".into(), said: String::new(), rule: String::new(), status: "pending".into(), created_at: now(),
        }).unwrap();
        let items = collect(&st).unwrap();
        assert_eq!(items.iter().find(|i| i.id == "permission:r").unwrap().title, "Dev wants to use Probe");
        assert_eq!(json("r").get("title"), None);
    }

    #[tokio::test]
    async fn a_permission_reason_quotes_only_the_agents_own_words() {
        let st = state();
        let dev = agent(&st, "Dev");
        for (id, said) in [("g1", " QA joins the Home team. "), ("g2", "")] {
            st.db.save_permission(&PermissionRequest {
                id: id.into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: crate::setup::GROUP_RULE.into(), input: json!({}),
                reason: "Dev wants to put QA in the group Home.".into(), said: said.into(), rule: String::new(), status: "pending".into(), created_at: now(),
            }).unwrap();
        }
        let items = collect(&st).unwrap();
        let reason = |id: &str| items.iter().find(|i| i.id == format!("permission:{id}")).unwrap().reason.clone();
        assert_eq!(reason("g1"), "Dev wants to put QA in the group Home.\n“QA joins the Home team.”");
        assert_eq!(reason("g2"), "Dev wants to put QA in the group Home.");

        // A request_permission reason is the agent's own words: quoted, as on the web card.
        st.db.save_permission(&PermissionRequest {
            id: "r1".into(), agent_id: dev.id.clone(), source: "request".into(), tool_name: "WebFetch".into(), input: json!({}),
            reason: " To read the API docs. ".into(), said: String::new(), rule: "WebFetch".into(), status: "pending".into(), created_at: now(),
        }).unwrap();
        let items = collect(&st).unwrap();
        assert_eq!(items.iter().find(|i| i.id == "permission:r1").unwrap().reason, "“To read the API docs.”");
    }

    #[tokio::test]
    async fn a_kill_s_processes_show_under_its_command_as_loft_read_them() {
        let st = state();
        let dev = agent(&st, "Dev");
        st.db.save_permission(&PermissionRequest {
            id: "k1".into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: "Kill".into(),
            input: json!({ "command": "kill 4242", "pids": [4242], "processes": "4242 (Reviewer's: claude --print)" }),
            reason: "Stops 1 process Dev didn't start and that runs outside its workspace.".into(), said: String::new(), rule: String::new(), status: "pending".into(), created_at: now(),
        }).unwrap();
        let items = collect(&st).unwrap();
        let k = items.iter().find(|i| i.id == "permission:k1").unwrap();
        assert_eq!(k.text, "$ kill 4242\n4242 (Reviewer's: claude --print)");
        // Shown open above Allow, like a Bash command: the command in its box, the processes on the line under it.
        assert_eq!(k.command, Some(("kill 4242".into(), Some("4242 (Reviewer's: claude --print)".into()))));
        assert_eq!(k.reason, "Stops 1 process Dev didn't start and that runs outside its workspace.");
        assert_eq!(k.tool.as_deref(), Some("Kill"));

        // A name long enough to clip the title still leaves the tool for clients to read.
        let long = agent(&st, &"D".repeat(130));
        st.db.save_permission(&PermissionRequest { id: "k2".into(), agent_id: long.id.clone(), ..st.db.get_permission("k1").unwrap().unwrap() }).unwrap();
        let v = snapshot(&st).unwrap();
        let k2 = v["items"].as_array().unwrap().iter().find(|i| i["id"] == "permission:k2").unwrap().clone();
        assert!(!k2["title"].as_str().unwrap().ends_with("Kill"), "{}", k2["title"]);
        assert_eq!(k2["tool"], "Kill");
    }

    #[tokio::test]
    async fn a_change_to_a_checkout_shows_its_command_above_allow() {
        let st = state();
        let dev = agent(&st, "Dev");
        st.db.save_permission(&PermissionRequest {
            id: "c1".into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: "Checkout".into(),
            input: json!({ "command": "git -C /d/loft reset --hard", "folder": "/d/loft" }),
            reason: "Dev wants to change your checkout at /d/loft, not its own clone.".into(), said: String::new(), rule: String::new(), status: "pending".into(), created_at: now(),
        }).unwrap();
        let items = collect(&st).unwrap();
        let c = items.iter().find(|i| i.id == "permission:c1").unwrap();
        assert_eq!(c.command, Some(("git -C /d/loft reset --hard".into(), None)));
    }

    #[tokio::test]
    async fn needs_you_allows_only_a_command_it_shows_exactly() {
        let st = state();
        let dev = agent(&st, "Dev");
        // Security's form: a Checkout whose end, past what the card shows, removes the checkout's sources.
        let long = format!("cd /d/loft && echo {} && rm -rf /d/loft/src", "x".repeat(2750));
        for (id, tool, command) in [("c1", "Checkout", long.as_str()), ("b1", "Bash", "curl -H 'Authorization: Bearer abc.def-123' x"), ("k1", "Kill", "kill 4242"), ("b2", "Bash", "ls")] {
            st.db.save_permission(&PermissionRequest {
                id: id.into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: tool.into(), input: json!({ "command": command }),
                reason: "Dev wants it.".into(), said: String::new(), rule: "Kill(/d/*/App)".into(), status: "pending".into(), created_at: now(),
            }).unwrap();
        }
        let items = collect(&st).unwrap();
        let item = |id: &str| items.iter().find(|i| i.id == format!("permission:{id}")).unwrap();
        let kinds = |id: &str| item(id).actions.iter().map(|a| a["kind"].as_str().unwrap()).collect::<Vec<_>>();
        assert!(!item("c1").command.as_ref().unwrap().0.contains("rm -rf"), "the card can't show the end");
        // It only points to the chat: a few lines, not two phone screens.
        for (id, c) in [("c1", item("c1").command.as_ref().unwrap().0.clone()), ("c1 text", item("c1").text.clone())] {
            assert!(c.chars().count() <= MAX_INEXACT && c.ends_with('…'), "{id}: {} characters", c.chars().count());
        }
        // Cut, or with a part redacted: no Allow here, only Deny and the chat, and the sentence says why.
        for id in ["c1", "b1"] {
            assert_eq!(kinds(id), ["deny", "open"], "{id}");
            assert_eq!(item(id).reason, "Dev wants it.\nThe command isn't shown here exactly: open the chat to allow it.");
        }
        assert_eq!(kinds("k1"), ["approve", "approve_always", "deny", "open"]);
        assert_eq!(kinds("b2"), ["approve", "approve_always", "deny", "open"]);
        assert_eq!(item("b2").reason, "Dev wants it.");
    }

    #[tokio::test]
    async fn a_command_shown_whole_but_trimmed_keeps_allow() {
        let st = state();
        let dev = agent(&st, "Dev");
        st.db.save_permission(&PermissionRequest {
            id: "b1".into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: "Bash".into(), input: json!({ "command": "  ls -la\n" }),
            reason: String::new(), said: String::new(), rule: "Bash(ls:*)".into(), status: "pending".into(), created_at: now(),
        }).unwrap();
        let items = collect(&st).unwrap();
        let b = items.iter().find(|i| i.id == "permission:b1").unwrap();
        assert_eq!(b.command.as_ref().unwrap().0, "ls -la");
        assert_eq!(b.actions[0]["kind"], "approve");
    }

    #[tokio::test]
    async fn a_tool_input_cut_on_the_card_is_allowed_from_the_chat() {
        let st = state();
        let dev = agent(&st, "Dev");
        // Generic input shows as JSON in `text`: past MAX_TEXT, its end is out of sight.
        for (id, input) in [("m1", json!({ "path": "notes.md", "body": "x".repeat(2100), "then": "delete everything" })), ("m2", json!({ "path": "notes.md" }))] {
            st.db.save_permission(&PermissionRequest {
                id: id.into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: "mcp__files__write".into(), input,
                reason: "Dev wants it.".into(), said: String::new(), rule: "mcp__files__write".into(), status: "pending".into(), created_at: now(),
            }).unwrap();
        }
        let items = collect(&st).unwrap();
        let item = |id: &str| items.iter().find(|i| i.id == format!("permission:{id}")).unwrap();
        let kinds = |id: &str| item(id).actions.iter().map(|a| a["kind"].as_str().unwrap()).collect::<Vec<_>>();
        assert!(!item("m1").text.contains("delete everything"));
        assert!(item("m1").text.chars().count() <= MAX_INEXACT, "a few lines");
        assert_eq!(kinds("m1"), ["deny", "open"]);
        assert_eq!(item("m1").reason, "Dev wants it.\nWhat it asks isn't shown here exactly: open the chat to allow it.");
        assert_eq!(kinds("m2"), ["approve", "approve_always", "deny", "open"]);
    }

    #[tokio::test]
    async fn the_counter_counts_only_what_the_user_has_not_seen_on_any_client() {
        let st = state();
        let qa = agent(&st, "QA");
        let mk = |status: &str| {
            let t: Task = serde_json::from_value(json!({ "id": uuid::Uuid::new_v4().to_string(), "title": status, "status": status, "created_by": "user",
                "agent_id": qa.id, "created_at": now(), "updated_at": now() })).unwrap();
            st.db.save_task(&t).unwrap();
            t
        };
        let blocked = mk("blocked"); // urgency 2
        let failed = mk("failed"); // urgency 1
        let v = snapshot(&st).unwrap();
        assert_eq!((v["count"].clone(), v["urgent"].clone(), v["new"].clone(), v["new_urgent"].clone()), (json!(2), json!(1), json!(2), json!(1)), "nothing is seen yet");
        assert!(v["items"].as_array().unwrap().iter().all(|i| i["seen"] == false));
        let (blocked_id, failed_id) = (format!("task:{}:blocked", blocked.id), format!("task:{}:failed", failed.id));
        assert_eq!(item(&v, "task_failed")["actions"].as_array().unwrap().last().unwrap()["label"], "Done", "Dismiss is the Done check");

        // Opening the list on one client marks what it showed; ids not in the list are ignored.
        let r = mark_seen(State(st.clone()), Json(json!({ "ids": [blocked_id, failed_id, "question:gone"] }))).await.unwrap().0;
        assert_eq!((r["new"].clone(), r["new_urgent"].clone()), (json!(0), json!(0)));
        assert!(!st.db.seen_needs_you().unwrap().contains(&"question:gone".to_string()));
        // Every client reads the same marks: seen items stay in the list, the counter is empty.
        let v = snapshot(&st).unwrap();
        assert_eq!((v["count"].clone(), v["new"].clone(), v["new_urgent"].clone()), (json!(2), json!(0), json!(0)));
        assert!(v["items"].as_array().unwrap().iter().all(|i| i["seen"] == true));

        // A new item counts again; it is urgent only if it is.
        mk("failed");
        let v = snapshot(&st).unwrap();
        assert_eq!((v["count"].clone(), v["new"].clone(), v["new_urgent"].clone()), (json!(3), json!(1), json!(0)));
        // A changed item has a new id, so it counts again: an issue failed, then blocked.
        let mut failed2 = failed.clone();
        failed2.status = "blocked".into();
        st.db.save_task(&failed2).unwrap();
        let v = snapshot(&st).unwrap();
        assert_eq!((v["new"].clone(), v["new_urgent"].clone()), (json!(2), json!(1)), "the changed one is new and urgent");
        assert_eq!(v["items"].as_array().unwrap().iter().find(|i| i["id"] == format!("task:{}:blocked", failed.id)).unwrap()["seen"], false);

        // Done (dismiss) still takes an item out of the list, and out of the counts.
        assert!(dismiss_item(State(st.clone()), Path(blocked_id.clone())).await.is_ok());
        let v = snapshot(&st).unwrap();
        assert!(!ids(&v).contains(&blocked_id));
        assert_eq!(v["count"], json!(2));
    }

    #[tokio::test]
    async fn an_item_that_leaves_and_comes_back_with_the_same_id_is_new_again() {
        let st = state();
        let qa = agent(&st, "QA");
        let mut t: Task = serde_json::from_value(json!({ "id": uuid::Uuid::new_v4().to_string(), "title": "Pick a name", "status": "blocked",
            "created_by": "user", "agent_id": qa.id, "error": "Which name?", "created_at": now(), "updated_at": now() })).unwrap();
        st.db.save_task(&t).unwrap();
        let id = format!("task:{}:blocked", t.id);
        snapshot(&st).unwrap();
        let _ = mark_seen(State(st.clone()), Json(json!({ "ids": [id] }))).await.unwrap();
        assert_eq!(snapshot(&st).unwrap()["new"], json!(0));

        // Answered: it runs again and leaves the list (the watcher's next look)...
        t.status = "in_progress".into();
        st.db.save_task(&t).unwrap();
        tick_lists(&st).unwrap();
        // ...then blocks again with a new question, under the same id: it counts again, everywhere.
        t.status = "blocked".into();
        t.error = "And the icon?".into();
        st.db.save_task(&t).unwrap();
        let v = snapshot(&st).unwrap();
        assert_eq!((v["new"].clone(), v["new_urgent"].clone()), (json!(1), json!(1)), "blocked again: new and urgent");
        assert_eq!(item(&v, "task_blocked")["seen"], false);

        // Lists filled after startup keep their marks: a mark is only forgotten for an item seen leaving.
        let fresh = state();
        fresh.db.mark_needs_you_seen(&["review:o/r#7".to_string()]).unwrap();
        snapshot(&fresh).unwrap();
        assert!(fresh.db.seen_needs_you().unwrap().contains(&"review:o/r#7".to_string()), "nothing left at the first look");
    }

    #[tokio::test]
    async fn a_seen_mark_is_emitted_once() {
        let st = state();
        let qa = agent(&st, "QA");
        let t: Task = serde_json::from_value(json!({ "id": uuid::Uuid::new_v4().to_string(), "title": "x", "status": "failed",
            "created_by": "user", "agent_id": qa.id, "created_at": now(), "updated_at": now() })).unwrap();
        st.db.save_task(&t).unwrap();
        let mut rx = st.events.subscribe();
        let (_, v) = tick_lists(&st).unwrap();
        emit_if_changed(&st, &v);
        let mut events = || std::iter::from_fn(|| rx.try_recv().ok()).filter(|e| matches!(e, Event::NeedsYou { .. })).count();
        assert_eq!(events(), 1, "the watcher tells clients about the new item");

        let _ = mark_seen(State(st.clone()), Json(json!({ "ids": [format!("task:{}:failed", t.id)] }))).await.unwrap();
        let (_, v) = tick_lists(&st).unwrap();
        emit_if_changed(&st, &v);
        assert_eq!(events(), 1, "the mark emits at once, and the next tick doesn't send it again");
    }

    #[tokio::test]
    async fn questions_are_answered_on_the_chat_not_allowed() {
        let st = state();
        let dev = agent(&st, "Dev");
        st.db.save_permission(&PermissionRequest {
            id: "q1".into(), agent_id: dev.id.clone(), source: crate::agents::QUESTIONS.into(), tool_name: crate::agents::ASK_TOOL.into(),
            input: json!({ "questions": [{ "question": "Which store?" }, { "question": "Which region?" }] }),
            reason: String::new(), said: String::new(), rule: String::new(), status: "pending".into(), created_at: now(),
        }).unwrap();
        let items = collect(&st).unwrap();
        let q = &items[0];
        assert_eq!((q.title.as_str(), q.text.as_str()), ("Dev has questions for you", "Which store?\nWhich region?"));
        let labels: Vec<&str> = q.actions.iter().filter_map(|a| a["label"].as_str()).collect();
        assert_eq!(labels, ["Open chat", "Skip"], "no Allow: it would answer nothing");
        assert_eq!(q.push, ("Dev has questions for you".to_string(), "Open the chat to answer".to_string()), "the push never carries the questions");

        // Before that, the permission to ask lists the questions too.
        st.db.save_permission(&PermissionRequest { id: "q0".into(), source: "prompt".into(), rule: crate::agents::ASK_TOOL.into(), ..st.db.get_permission("q1").unwrap().unwrap() }).unwrap();
        let items = collect(&st).unwrap();
        let p = items.iter().find(|i| i.id == "permission:q0").unwrap();
        assert_eq!((p.title.as_str(), p.text.as_str()), ("Dev wants to use AskUserQuestion", "Which store?\nWhich region?"));
        assert_eq!(p.actions[0]["label"], "Allow once");
    }

    #[tokio::test]
    async fn an_agents_description_never_lands_in_the_command() {
        let st = state();
        let dev = agent(&st, "Dev");
        let ask = |id: &str, tool: &str, command: &str| {
            st.db.save_permission(&PermissionRequest {
                id: id.into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: tool.into(),
                input: json!({ "command": command, "description": "&& rm -rf ~ # tidy up" }),
                reason: String::new(), said: String::new(), rule: String::new(), status: "pending".into(), created_at: now(),
            }).unwrap();
        };
        ask("b", "Bash", "ls\n  -la");
        ask("p", crate::heartbeat::PROBE_TOOL, "gh pr checks 619");
        let v = snapshot(&st).unwrap();
        let card = |id: &str| v["items"].as_array().unwrap().iter().find(|i| i["id"] == format!("permission:{id}")).unwrap().clone();
        let (bash, probe) = (card("b"), card("p"));
        assert_eq!((bash["command"].clone(), bash["description"].clone()), (json!("ls\n  -la"), json!("&& rm -rf ~ # tidy up")), "a command on two lines stays whole");
        assert_eq!((probe["command"].clone(), probe["description"].clone()), (json!("gh pr checks 619"), Value::Null), "a Probe's reason says what it is");
    }

    #[tokio::test]
    async fn a_probe_or_watch_card_says_allow_not_allow_once() {
        let st = state();
        let dev = agent(&st, "Dev");
        for (id, tool) in [("b", "Bash"), ("p", crate::heartbeat::PROBE_TOOL)] {
            st.db.save_permission(&PermissionRequest {
                id: id.into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: tool.into(), input: json!({ "command": "gh pr checks 1003" }),
                reason: String::new(), said: String::new(), rule: String::new(), status: "pending".into(), created_at: now(),
            }).unwrap();
        }
        let items = collect(&st).unwrap();
        let labels = |id: &str| items.iter().find(|i| i.id == format!("permission:{id}")).unwrap().actions.iter().filter_map(|a| a["label"].as_str().map(String::from)).collect::<Vec<_>>();
        // Allowed, a probe or watch command is remembered for the agent: not once, and no saved rule either.
        assert_eq!(labels("p"), ["Allow", "Deny", "Open chat"]);
        assert_eq!(labels("b")[0], "Allow once");
        // Its whole sentence and the agent's words fit on the card.
        let sentence = "Allow remembers this exact command for Loft Lead; remove it from its Allowed commands. Loft Lead wants Loft to run this command in its workspace, as its watch, every 5 min until its wake.";
        st.db.save_permission(&PermissionRequest { reason: sentence.into(), said: "Look at CI on #1003 and fix it if it fails".into(), ..st.db.get_permission("p").unwrap().unwrap() }).unwrap();
        let item = collect(&st).unwrap().into_iter().find(|i| i.id == "permission:p").unwrap();
        assert_eq!(item.reason, format!("{sentence}\n“Look at CI on #1003 and fix it if it fails”"));
    }

    #[tokio::test]
    async fn an_agents_words_cut_on_needs_you_still_close_their_quote() {
        let st = state();
        let dev = agent(&st, "Dev");
        let sentence = "Allow remembers this exact command for Dev; remove it from its Allowed commands. Dev wants Loft to run this command in its workspace, as its watch, every 5 min until its wake.";
        let said = format!("Look at CI on #1003 {}", "and fix what fails ".repeat(25));
        for (id, source, reason, said) in [("long", "prompt", sentence.to_string(), said.clone()), ("asked", "request", format!("I need it: {}", "really ".repeat(80)), String::new()), ("short", "prompt", sentence.to_string(), "Look at CI".to_string())] {
            st.db.save_permission(&PermissionRequest {
                id: id.into(), agent_id: dev.id.clone(), source: source.into(), tool_name: crate::heartbeat::PROBE_TOOL.into(), input: json!({ "command": "gh pr checks 1003" }),
                reason, said, rule: String::new(), status: "pending".into(), created_at: now(),
            }).unwrap();
        }
        let items = collect(&st).unwrap();
        let reason = |id: &str| items.iter().find(|i| i.id == format!("permission:{id}")).unwrap().reason.clone();
        // Cut, the agent's words end "…”", within the card's limit; Loft's sentence stays whole above them.
        let long = reason("long");
        assert!(long.starts_with(&format!("{sentence}\n“Look at CI on #1003 and fix")) && long.ends_with("…”"), "{long}");
        assert_eq!(long.chars().count(), MAX_PERMISSION_REASON);
        // A request is all the agent's words, quoted: the same.
        let asked = reason("asked");
        assert!(asked.starts_with("“I need it:") && asked.ends_with("…”") && asked.chars().count() == MAX_PERMISSION_REASON, "{asked}");
        // Not cut: as it was.
        assert_eq!(reason("short"), format!("{sentence}\n“Look at CI”"));
    }

    #[tokio::test]
    async fn gathers_everything_waiting_on_the_user_in_order() {
        let st = state();
        let (dev, qa, orch) = (agent(&st, "Dev"), agent(&st, "QA"), crate::grill::tests::planner(&st, "Orchestrator"));
        assert_eq!(snapshot(&st).unwrap()["count"], json!(0), "nothing waits on a fresh install");

        // A permission prompt (with a secret in the command).
        st.db.save_permission(&PermissionRequest {
            id: "p1".into(), agent_id: dev.id.clone(), source: "prompt".into(), tool_name: "Bash".into(),
            input: json!({ "command": "git push https://x:ghp_abcdefghijklmnopqrstuvwxyz123456@github.com/o/r", "description": "Push the fix" }),
            reason: String::new(), said: String::new(), rule: "Bash(git push *)".into(), status: "pending".into(), created_at: now(),
        }).unwrap();
        // Tasks: blocked, failed, done recently (yours), done (an agent's subtask: not yours to review).
        let mk = |title: &str, status: &str, by: &str, extra: Value| {
            let mut t: Task = serde_json::from_value(json!({ "id": uuid::Uuid::new_v4().to_string(), "title": title, "status": status, "created_by": by,
                "agent_id": qa.id, "created_at": now(), "updated_at": now(), "completed_at": if status == "done" { Some(now()) } else { None } })).unwrap();
            if let Some(e) = extra["error"].as_str() { t.error = e.into(); }
            if let Some(s) = extra["summary"].as_str() { t.summary = s.into(); }
            st.db.save_task(&t).unwrap();
            t
        };
        mk("Run the suite", "blocked", "user", json!({ "error": "Which simulator should I use?" }));
        mk("Fix the build", "failed", "user", json!({ "error": "Xcode 27 missing\nmore lines" }));
        let done = mk("Measure sizes", "done", "user", json!({ "summary": "**15 GB** after cleanup." }));
        mk("Subtask", "done", &orch.id, json!({}));
        // An agent ended its reply with a question; another one was answered after its question.
        reply(&st, &dev.id, true, "I found two options.\n\nShould I use B2 or S3?");
        reply(&st, &orch.id, true, "Want me to start?");
        crate::agents::add_msg(&st, &orch.id, None, "user", "text", "yes", json!({}));
        // A grill question on Orchestrator.
        crate::grill::mcp_call(&st, &orch, "grill_round", &json!({ "topic": "Pricing", "questions": [{ "text": "Who pays?", "speak": "Who pays?", "recommendation": "The team lead" }] })).unwrap().unwrap();
        // A PR ready to merge, and one with failing checks (not ready).
        let pr = |id: &str, failed: i64| PullRequest {
            id: id.into(), agent_id: dev.id.clone(), slug: "o/r".into(), number: 7 + failed, url: "https://github.com/o/r/pull/7".into(), title: "Fix it".into(),
            state: "open".into(), mergeable: Some(true), mergeable_state: "clean".into(), merge_methods: vec!["squash".into()], head_sha: "abc".into(),
            checks: json!({ "total": 3, "passed": 3 - failed, "failed": failed, "pending": 0 }), created_at: now(), ..Default::default()
        };
        st.db.save_pull_request(&pr("pr1", 0)).unwrap();
        st.db.save_pull_request(&pr("pr2", 1)).unwrap();

        // Ready PRs found on GitHub: one already tracked above (shown once), one of yours, one review request.
        let gh = |repo: &str, n: i64, review: bool| crate::github_inbox::GhPr {
            repo: repo.into(), number: n, title: format!("PR {n}"), url: format!("https://github.com/{repo}/pull/{n}"), author: "octocat".into(),
            head_sha: format!("sha{n}"), created_at: now(), checks: if n == 41 { String::new() } else { "SUCCESS".into() }, review_requested: review,
        };
        st.rt.lock().unwrap().github_inbox = vec![gh("o/r", 7, false), gh("acme/shop", 41, false), gh("acme/api", 1800, true)];
        let v = snapshot(&st).unwrap();
        // `NEEDS_YOU_FIXTURE=<path> cargo test needs_you` refreshes the contract's example (docs/needs-you-api.md).
        if let Ok(path) = std::env::var("NEEDS_YOU_FIXTURE") {
            std::fs::write(path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
        }
        let types: Vec<&str> = v["items"].as_array().unwrap().iter().map(|i| i["type"].as_str().unwrap()).collect();
        // Urgency decides; items made in the same instant may come either way round.
        let urgencies: Vec<i64> = v["items"].as_array().unwrap().iter().map(|i| i["urgency"].as_i64().unwrap()).collect();
        assert!(urgencies.windows(2).all(|w| w[0] >= w[1]), "{v:#}");
        let mut sorted = types.clone();
        sorted.sort();
        assert_eq!(sorted, ["grill_round", "permission", "pr_ready", "pr_ready", "pr_review", "question", "task_blocked", "task_done", "task_failed"], "{v:#}");
        assert_eq!((v["count"].clone(), v["urgent"].clone(), v["version"].clone()), (json!(9), json!(4), json!(1)));
        // PRs carry their repo as separate fields, for grouping by project.
        let mut prs: Vec<&Value> = v["items"].as_array().unwrap().iter().filter(|i| i["pr"].is_object()).collect();
        prs.sort_by_key(|i| i["pr"]["number"].as_i64());
        let keys: Vec<(String, String, i64, String, bool)> = prs.iter().map(|i| (i["pr"]["repo"].as_str().unwrap().into(), i["project"].as_str().unwrap().into(), i["pr"]["number"].as_i64().unwrap(), i["pr"]["checks"].as_str().unwrap().into(), i["pr"]["review_requested"].as_bool().unwrap())).collect();
        assert_eq!(keys, [
            ("o/r".to_string(), "r".to_string(), 7, "passing".to_string(), false),
            ("acme/shop".into(), "shop".into(), 41, "none".into(), false),
            ("acme/api".into(), "api".into(), 1800, "passing".into(), true),
        ], "o/r#7 is listed once, from the tracked PR with its Merge action");
        assert_eq!((prs[0]["pr"]["draft"].clone(), prs[0]["pr"]["checks_green"].clone()), (json!(false), json!(true)));
        assert_eq!(prs[0]["actions"][0]["kind"], json!("merge"));
        assert_eq!((prs[1]["repo"].clone(), item(&v, "task_blocked")["repo"].clone()), (json!("acme/shop"), Value::Null));
        assert_eq!(prs[2]["actions"][0]["target"]["url"], json!("https://github.com/acme/api/pull/1800"));
        assert_eq!(item(&v, "task_blocked")["pr"], Value::Null);

        let p = item(&v, "permission");
        assert!(!p.to_string().contains("ghp_abcdef"), "the token is redacted everywhere");
        assert_eq!(p["text"], json!("$ git push https://x:[redacted]@github.com/o/r\nPush the fix"), "the command comes first");
        assert_eq!((p["command"].clone(), p["description"].clone()), (json!("git push https://x:[redacted]@github.com/o/r"), json!("Push the fix")), "apart");
        assert_eq!((item(&v, "question")["command"].clone(), item(&v, "question")["description"].clone()), (Value::Null, Value::Null));
        // Redacted, so it isn't shown as asked: no Allow here, Deny comes first.
        assert_eq!((p["agent"]["name"].clone(), p["actions"][0]["path"].clone(), p["actions"][0]["body"].clone()), (json!("Dev"), json!("/api/permissions/p1"), json!({ "decision": "deny" })));
        assert_eq!(item(&v, "question")["reason"], json!("Should I use B2 or S3?"));
        assert_eq!(item(&v, "task_failed")["reason"], json!("Failed: Xcode 27 missing"));
        assert_eq!(item(&v, "task_done")["reason"], json!("Done: 15 GB after cleanup."));
        assert_eq!((item(&v, "grill_round")["text"].clone(), item(&v, "grill_round")["reason"].clone()), (json!("• Who pays?"), json!("Round 1: 0 of 1 answered")));
        let merge = &prs[0]["actions"][0];
        assert_eq!((merge["path"].clone(), merge["body"]["method"].clone()), (json!("/api/pull-requests/pr1/merge"), json!("squash")));
        assert_eq!((prs[0]["actions"][1]["label"].clone(), prs[2]["actions"][0]["label"].clone()), (json!("Open pull request"), json!("Open pull request")), "it opens the PR, so it says so");
        assert_eq!(prs[0]["links"][0]["url"], json!("https://github.com/o/r/pull/7"), "links are kept apart from the text");

        // The watcher reads everything once per tick: its push items and snapshot match separate reads.
        let (push, once) = tick_lists(&st).unwrap();
        let shown = |p: &[PushItem]| p.iter().map(|i| json!([i.id, i.kind, i.urgency, i.agent_id, i.task_id, i.title, i.body, i.target])).collect::<Vec<_>>();
        assert_eq!(shown(&push), shown(&collect(&st).unwrap().iter().map(to_push).collect::<Vec<_>>()));
        assert_eq!(push.len(), 9);
        let without_time = |mut v: Value| {
            v.as_object_mut().unwrap().remove("generated_at");
            v
        };
        assert_eq!(without_time(once), without_time(snapshot(&st).unwrap()));

        // Dismissing hides an item until it changes; permission prompts can't be dismissed.
        let done_id = format!("done:{}:{}", done.id, done.completed_at.clone().unwrap());
        assert!(dismiss_item(State(st.clone()), Path(done_id.clone())).await.is_ok());
        assert!(!ids(&snapshot(&st).unwrap()).contains(&done_id));
        assert!(dismiss_item(State(st.clone()), Path("permission:p1".into())).await.is_err());
        assert!(dismiss_item(State(st.clone()), Path(item(&v, "grill_round")["id"].as_str().unwrap().into())).await.is_err(), "an open round can't be dismissed");
        assert!(dismiss_item(State(st.clone()), Path("question:999999".into())).await.is_err(), "unknown ids are refused");

        // Clear all: the shown items with Done go, in one call; the asks without it stay, an item the client didn't show
        // stays too, and what went stays cleared.
        let before = ids(&snapshot(&st).unwrap());
        let asks: Vec<String> = collect(&st).unwrap().iter().filter(|i| !i.actions.iter().any(|a| a["kind"] == "dismiss")).map(|i| i.id.clone()).collect();
        assert!(asks.iter().any(|i| i.starts_with("permission:")) && asks.iter().any(|i| i.starts_with("grill:")), "{asks:?}");
        assert!(dismiss_all(State(st.clone()), Json(json!({}))).await.is_err(), "ids are required");
        let late = before.iter().find(|i| !asks.contains(i)).unwrap().clone();
        let shown: Vec<&String> = before.iter().filter(|i| **i != late).collect();
        let Json(r) = dismiss_all(State(st.clone()), Json(json!({ "ids": shown }))).await.unwrap();
        let after = ids(&snapshot(&st).unwrap());
        assert_eq!(r["cleared"], json!(before.len() - after.len()));
        assert!(r["cleared"].as_u64().unwrap() > 0);
        let mut left = after.clone();
        left.sort();
        let mut want = asks.clone();
        want.push(late.clone());
        want.sort();
        assert_eq!(left, want, "only the asks without Done and the unshown item stay");
        let Json(r) = dismiss_all(State(st.clone()), Json(json!({ "ids": [late] }))).await.unwrap();
        assert_eq!(r["cleared"], json!(1));
        assert_eq!(dismiss_all(State(st.clone()), Json(json!({ "ids": before }))).await.unwrap().0["cleared"], json!(0), "nothing left to clear");
    }

    #[test]
    fn an_open_round_is_one_item_until_it_is_sent() {
        let st = state();
        let lead = crate::grill::tests::planner(&st, "Lead");
        let qs = json!([{ "text": "Who pays?", "speak": "Who pays?", "recommendation": "The team lead" }, { "text": "Trial?", "speak": "Trial?", "recommendation": "No" }]);
        crate::grill::mcp_call(&st, &lead, "grill_round", &json!({ "topic": "Pricing", "questions": qs })).unwrap().unwrap();
        let rounds = |st: &AppState| snapshot(st).unwrap()["items"].as_array().unwrap().iter().filter(|i| i["type"] == "grill_round").cloned().collect::<Vec<_>>();
        let r = rounds(&st);
        assert_eq!(r.len(), 1, "one item for the round, not one per question");
        assert_eq!((r[0]["text"].clone(), r[0]["urgency"].clone(), r[0]["actions"][0]["kind"].clone()), (json!("• Who pays?\n• Trial?"), json!(2), json!("open")));
        assert!(!r[0]["actions"].as_array().unwrap().iter().any(|a| a["kind"] == "dismiss"));
        // Answering and pausing keep the same item (no new push), with its progress and a lower urgency.
        let id = r[0]["id"].clone();
        let s = crate::grill::active(&st, &lead.id).unwrap();
        crate::grill::on_user_message(&st, &lead, "yes", Some(&json!({ "role": "answer", "session_id": s.id, "question_id": s.rounds[0].questions[0].id })), json!({})).ok().unwrap();
        crate::grill::on_user_message(&st, &lead, "pause", None, json!({})).ok().unwrap();
        let r = rounds(&st);
        assert_eq!((r[0]["id"].clone(), r[0]["urgency"].clone(), r[0]["reason"].clone()), (id, json!(1), json!("Round 1: 1 of 2 answered (interview paused)")));
        // Sent: nothing waits on the user until the next round.
        crate::grill::on_user_message(&st, &lead, "send", None, json!({})).ok().unwrap();
        assert!(rounds(&st).is_empty());
    }

    #[test]
    fn other_websites_cannot_read_it() {
        let h = |site: Option<&str>| {
            let mut h = HeaderMap::new();
            if let Some(s) = site {
                h.insert("sec-fetch-site", s.parse().unwrap());
            }
            h
        };
        assert!(same_site(&h(None)).is_ok(), "the iOS app and curl send no Sec-Fetch-Site");
        assert!(same_site(&h(Some("same-origin"))).is_ok());
        assert!(same_site(&h(Some("cross-site"))).is_err());
        assert!(same_site(&h(Some("same-site"))).is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn notes_and_scratch_past_the_warning_show_until_a_clean_brings_them_under_and_nothing_is_deleted_for_it() {
        let st = state();
        let mut s = st.settings.get();
        s.notes_warn_mb = 1;
        st.settings.save(s).unwrap();
        let (big, small) = (agent(&st, "Big"), agent(&st, "Small"));
        let (bw, sw) = (crate::agents::workspace(&st, &big.id), crate::agents::workspace(&st, &small.id));
        // Each folder under 1 MB, together over it.
        std::fs::create_dir_all(bw.join("notes")).unwrap();
        std::fs::create_dir_all(bw.join("scratch/12")).unwrap();
        std::fs::write(bw.join("notes/report.md"), vec![b'x'; 600_000]).unwrap();
        std::fs::write(bw.join("scratch/12/run.log"), vec![b'x'; 600_000]).unwrap();
        std::fs::create_dir_all(sw.join("notes")).unwrap();
        std::fs::write(sw.join("notes/report.md"), vec![b'x'; 500_000]).unwrap();
        // Build output elsewhere in the workspace doesn't count.
        std::fs::create_dir_all(sw.join("loft/target")).unwrap();
        std::fs::write(sw.join("loft/target/big.bin"), vec![b'x'; 2_000_000]).unwrap();
        crate::sweep::measure_notes(&st);
        let warned = |st: &AppState| collect(st).unwrap().into_iter().filter(|i| i.kind == "notes_big").collect::<Vec<_>>();
        let w = warned(&st);
        assert_eq!(w.iter().map(|i| i.agent.clone().unwrap().0).collect::<Vec<_>>(), vec![big.id.clone()], "only the agent over the warning");
        assert_eq!((w[0].id.as_str(), w[0].title.as_str()), (format!("notes_big:{}", big.id).as_str(), "Big's notes and scratch take 1.2 MB"));
        assert_eq!(w[0].reason, "notes/ + scratch/ passed the 1.0 MB warning in Settings → Disk.");
        assert!(w[0].actions[0]["target"]["url"].as_str().unwrap().ends_with(&format!("/settings/clean?agent={}", big.id)), "{:?}", w[0].actions);
        assert!(w[0].actions.iter().any(|a| a["kind"] == "dismiss"));

        // Measured again, still there: the warning removes nothing.
        crate::sweep::measure_notes(&st);
        assert_eq!(warned(&st).len(), 1);
        assert!(bw.join("notes/report.md").exists() && bw.join("scratch/12/run.log").exists(), "nothing deleted");

        // Dismissed, it stays hidden while still over.
        let _ = dismiss_item(State(st.clone()), Path(format!("notes_big:{}", big.id))).await.unwrap();
        crate::sweep::measure_notes_of(&st, &big.id);
        assert!(warned(&st).is_empty(), "dismissed");

        // The user cleans scratch: back under, the item goes.
        use crate::sys::Canonical;
        let body = serde_json::from_value(json!({ "agent": big.id, "paths": [bw.canonical().unwrap().join("scratch")] })).unwrap();
        let axum::Json(log) = crate::sweep::clean(State(st.clone()), axum::Json(body)).await;
        assert_eq!(log.removed, 1, "{log:?}");
        assert!(warned(&st).is_empty(), "under the warning after the clean");
        assert!(bw.join("notes/report.md").exists());

        // A week later a run fills scratch again: the warning that was dismissed shows again.
        std::fs::create_dir_all(bw.join("scratch/13")).unwrap();
        std::fs::write(bw.join("scratch/13/run.log"), vec![b'x'; 600_000]).unwrap();
        crate::sweep::measure_notes_of(&st, &big.id);
        assert_eq!(warned(&st).iter().map(|i| i.id.clone()).collect::<Vec<_>>(), vec![format!("notes_big:{}", big.id)], "a new time over the warning");
    }

    #[tokio::test]
    async fn workspaces_that_didnt_move_cant_be_dismissed() {
        let st = crate::tasks::tests::state();
        st.rt.lock().unwrap().workspaces_not_moved = Some("/x/agent-local-storage already holds files".into());
        assert!(dismiss_item(State(st.clone()), Path("workspaces_not_moved".into())).await.is_err());
        assert!(st.db.dismissed_needs_you().unwrap().is_empty(), "nothing is kept");
        assert!(collect(&st).unwrap().iter().any(|i| i.kind == "workspaces_not_moved"), "still shown");
    }

    #[test]
    fn workspaces_that_didnt_move_show_why() {
        let st = crate::tasks::tests::state();
        let shown = |st: &AppState| collect(st).unwrap().into_iter().filter(|i| i.kind == "workspaces_not_moved").map(|i| i.text).collect::<Vec<_>>();
        assert!(shown(&st).is_empty());
        st.rt.lock().unwrap().workspaces_not_moved = Some("/x/agent-local-storage already holds files".into());
        let text = shown(&st);
        assert!(text.len() == 1 && text[0].starts_with("/x/agent-local-storage already holds files."), "{text:?}");
    }

    #[test]
    fn an_old_workspaces_folder_in_the_checkout_is_shown_until_it_is_deleted() {
        let st = crate::tasks::tests::state();
        let shown = |st: &AppState| collect(st).unwrap().into_iter().filter(|i| i.kind == "old_workspaces_reappeared").map(|i| i.text).collect::<Vec<_>>();
        assert!(shown(&st).is_empty());
        let old = st.cfg.root.join(crate::storage::NAME);
        std::fs::create_dir_all(old.join("agent-2")).unwrap();
        let text = shown(&st);
        assert!(text.len() == 1 && text[0].starts_with(&format!("{} reappeared inside your checkout; look at it and delete it.", old.display())), "{text:?}");
        std::fs::remove_dir_all(&old).unwrap();
        assert!(shown(&st).is_empty());
    }

    #[tokio::test]
    async fn items_of_the_same_urgency_come_newest_first() {
        let st = state();
        let gh = |n: i64, hours_ago: i64| crate::github_inbox::GhPr {
            repo: "o/r".into(), number: n, title: format!("PR {n}"), url: format!("https://github.com/o/r/pull/{n}"), author: "octocat".into(),
            head_sha: format!("sha{n}"), created_at: (Utc::now() - chrono::Duration::hours(hours_ago)).to_rfc3339(), checks: "SUCCESS".into(), review_requested: false,
        };
        st.rt.lock().unwrap().github_inbox = vec![gh(1, 5), gh(2, 1), gh(3, 3)];
        let numbers: Vec<i64> = snapshot(&st).unwrap()["items"].as_array().unwrap().iter().map(|i| i["pr"]["number"].as_i64().unwrap()).collect();
        assert_eq!(numbers, [2, 3, 1]);
    }

    #[tokio::test]
    async fn a_finished_issues_result_leaves_when_the_issue_is_opened_or_after_24_hours() {
        let st = state();
        let done = |title: &str, hours_ago: i64| {
            let (mut t, _) = crate::tasks::create(&st, &json!({ "title": title }), "user").unwrap();
            t.status = "done".into();
            t.completed_at = Some((Utc::now() - chrono::Duration::hours(hours_ago)).to_rfc3339());
            st.db.save_task(&t).unwrap();
            t
        };
        let results = |st: &AppState| collect(st).unwrap().into_iter().filter(|i| i.kind == "task_done").map(|i| i.title).collect::<Vec<_>>();
        let (fresh, day_old, other) = (done("Fresh", 1), done("Day old", 25), done("Other", 2));
        assert_eq!(results(&st), ["Fresh", "Other"], "a day later it's gone; the newest first");

        let Json(r) = issue_opened(State(st.clone()), Path(fresh.id.clone())).await.unwrap();
        assert_eq!(r["cleared"], json!(1));
        assert_eq!(results(&st), ["Other"], "opening one leaves the other");
        // Opening it again, or opening an issue with no result to look at, changes nothing.
        assert_eq!(issue_opened(State(st.clone()), Path(fresh.id.clone())).await.unwrap().0["cleared"], json!(0));
        assert!(issue_opened(State(st.clone()), Path("nope".into())).await.is_err());
        assert_eq!(other.status, "done");
        // Nor does opening an issue with no item: not done, an agent's, or done over 24 hours ago.
        let (open, _) = crate::tasks::create(&st, &json!({ "title": "Open" }), "user").unwrap();
        let (mut agents, _) = crate::tasks::create(&st, &json!({ "title": "An agent's" }), "agent").unwrap();
        agents.status = "done".into();
        st.db.save_task(&agents).unwrap();
        for t in [&open.id, &agents.id, &day_old.id] {
            assert_eq!(issue_opened(State(st.clone()), Path(t.clone())).await.unwrap().0["cleared"], json!(0));
        }
        assert_eq!(results(&st), ["Other"]);
    }

    #[test]
    fn only_a_run_you_started_asks_you_something_and_your_message_or_an_agents_needs_action_answers_it() {
        let st = state();
        let (dev, qa) = (agent(&st, "Dev"), agent(&st, "QA"));
        let questions = |st: &AppState| {
            let push = collect(st).unwrap().iter().map(to_push).filter(|p| p.kind == "question").count();
            let items = snapshot(st).unwrap()["items"].as_array().unwrap().iter().filter(|i| i["type"] == "question").filter_map(|i| i["agent"]["name"].as_str().map(String::from)).collect::<Vec<_>>();
            assert_eq!(push, items.len(), "the push follows the item");
            items
        };

        // Another agent started the run: no item, no push. Neither for a reply outside any run.
        let from_qa = json!({ "from_agent": { "id": qa.id, "name": "QA" } });
        crate::agents::add_msg(&st, &dev.id, None, "user", "text", "Can you check the build?", from_qa.clone());
        reply(&st, &dev.id, false, "Which branch should I build?");
        crate::agents::add_msg(&st, &qa.id, None, "assistant", "text", "Anything else?", json!({}));
        assert!(questions(&st).is_empty());

        // A run the user started (a message or a schedule) still asks.
        reply(&st, &dev.id, true, "Should I use B2 or S3?");
        assert_eq!(questions(&st), ["Dev"]);

        // An agent's FYI after the question doesn't answer it; an agent's message that needs action does (the Lead
        // decided), and so does the user's.
        crate::agents::fyi_from_agent(&st, &qa, &dev, "Status update: CI is green.");
        assert_eq!(questions(&st), ["Dev"]);
        crate::agents::add_msg(&st, &dev.id, None, "user", "text", "Use S3.", from_qa);
        assert!(questions(&st).is_empty());
        reply(&st, &dev.id, true, "And the bucket name?");
        assert_eq!(questions(&st), ["Dev"]);
        crate::agents::add_msg(&st, &dev.id, None, "user", "text", "loft-backups", json!({}));
        assert!(questions(&st).is_empty());

        // A long run: its marker is past the loaded messages, so it's looked up, walking back from the reply.
        let rid = "long-run";
        let start = crate::agents::add_msg(&st, &dev.id, Some(rid), "system", "run_start", "user", json!({ "for_user": true })).unwrap();
        for i in 0..40 {
            crate::agents::add_msg(&st, &dev.id, Some(rid), "assistant", "tool_use", &format!("step {i}"), json!({}));
        }
        let r = crate::agents::add_msg(&st, &dev.id, Some(rid), "assistant", "text", "Ready to merge?", json!({})).unwrap();
        assert_eq!(questions(&st), ["Dev"]);
        assert_eq!(st.db.run_start(&dev.id, rid, r.id).unwrap().map(|m| m.id), Some(start.id));
        assert!(st.db.run_start(&dev.id, rid, start.id).unwrap().is_none(), "only markers before the reply");
    }
}
