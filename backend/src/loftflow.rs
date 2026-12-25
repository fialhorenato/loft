//! A project's LoftFlow (ADR 0009): the ordered steps its Deliveries run. A project the user never changed reads
//! the default made from its Ticket reviewers setting. Only the user changes it, through `PUT /api/projects/loftflow`
//! (a user endpoint, ADR 0004); no MCP tool does. The Lead can only propose one (`propose_loftflow`): it waits in Needs
//! you and applies on the user's Approve. Every change is logged: who, when, and the flow before and after.

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{ApiResult, bad};
use crate::db::Agent;
use crate::state::AppState;

/// How many log lines the endpoint returns.
const LOG_LIMIT: usize = 50;
/// The most steps a LoftFlow has.
const MAX_STEPS: usize = 12;
/// GitHub's longest label name.
const MAX_LABEL: usize = 50;
/// A proposal's title and reason, at most.
const MAX_TITLE: usize = 120;
const MAX_REASON: usize = 500;
/// The user's description of how work should be checked, at most.
const MAX_DESCRIPTION: usize = 2000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Before the build: the Designer's mockup for the spec's UI tickets.
    Design,
    /// The Dev builds the ticket.
    Build,
    /// Reviewers check each ticket.
    Check,
    /// The Code reviewer reviews the whole spec PR once every ticket is closed.
    FinalReview,
}

/// A role in a step, and the label a ticket needs for it to apply (none: every ticket).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRole {
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// One step: the roles it wakes together.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowStep {
    pub kind: Kind,
    pub roles: Vec<StepRole>,
    /// Only the Design step is ever off.
    #[serde(default = "on")]
    pub on: bool,
}

fn on() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoftFlow {
    pub steps: Vec<FlowStep>,
}

fn role(role: &str, label: Option<&str>) -> StepRole {
    StepRole { role: role.into(), label: label.map(String::from) }
}

fn step(kind: Kind, roles: Vec<StepRole>) -> FlowStep {
    FlowStep { kind, roles, on: true }
}

/// The flow of a project the user never changed: the Design step (off), the build, one check step with its Ticket
/// reviewers (the Designer only on `ui`), then the final Code Review.
pub fn default_flow(state: &AppState, project: &str) -> LoftFlow {
    let checks: Vec<StepRole> = crate::project_settings::ticket_reviewers(state, project)
        .into_iter()
        .map(|r| role(r, (r == "designer").then_some("ui")))
        .collect();
    let mut steps = vec![FlowStep { on: false, ..step(Kind::Design, vec![role("designer", Some("ui"))]) }, step(Kind::Build, vec![role("dev", None)])];
    if !checks.is_empty() {
        steps.push(step(Kind::Check, checks));
    }
    steps.push(step(Kind::FinalReview, vec![role("code_reviewer", None)]));
    LoftFlow { steps }
}

/// `project`'s LoftFlow: the one the user saved, or the default.
pub fn flow(state: &AppState, project: &str) -> LoftFlow {
    let project = project.trim();
    state.db.loftflow(project).ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| default_flow(state, project))
}

/// The roles of each check step of `project`'s flow, in order, with the label each needs.
pub fn checks(state: &AppState, project: &str) -> Vec<Vec<StepRole>> {
    flow(state, project).steps.into_iter().filter(|s| s.kind == Kind::Check && s.on).map(|s| s.roles).collect()
}

/// Whether `project`'s flow has its Design step on: UI tickets wait for the design from the spec's UI grill.
pub fn design_on(state: &AppState, project: &str) -> bool {
    flow(state, project).steps.iter().any(|s| s.kind == Kind::Design && s.on)
}

/// Whether `project`'s flow ends with the final Code Review.
pub fn has_final_review(state: &AppState, project: &str) -> bool {
    flow(state, project).steps.iter().any(|s| s.kind == Kind::FinalReview && s.on)
}

/// Checks a flow the user sent and tidies its labels (trimmed; an empty one is none). The shape is fixed: an
/// optional Design step first, the Build, the check steps, and an optional final Code Review last.
fn valid(mut f: LoftFlow) -> Result<LoftFlow, String> {
    if f.steps.len() > MAX_STEPS {
        return Err(format!("A LoftFlow has at most {MAX_STEPS} steps."));
    }
    for s in &mut f.steps {
        for r in &mut s.roles {
            r.role = r.role.trim().to_string();
            r.label = r.label.as_deref().map(str::trim).filter(|l| !l.is_empty()).map(String::from);
            if r.label.as_ref().is_some_and(|l| l.chars().count() > MAX_LABEL) {
                return Err(format!("A label has at most {MAX_LABEL} characters."));
            }
        }
    }
    let builds: Vec<usize> = f.steps.iter().enumerate().filter(|(_, s)| s.kind == Kind::Build).map(|(i, _)| i).collect();
    let [build] = builds[..] else { return Err("A LoftFlow has exactly one Build step.".into()) };
    for (i, s) in f.steps.iter().enumerate() {
        let only = |want: &str, label: Option<&str>| s.roles.len() == 1 && s.roles[0].role == want && s.roles[0].label.as_deref() == label;
        match s.kind {
            Kind::Design if i != 0 => return Err("The Design step comes first, before the Build.".into()),
            Kind::Design if !only("designer", Some("ui")) => return Err("The Design step has the Designer, only on `ui` tickets.".into()),
            Kind::Build if !only("dev", None) => return Err("The Build step has the Dev alone, on every ticket.".into()),
            Kind::Check if i < build => return Err("Check steps come after the Build.".into()),
            Kind::Check if s.roles.is_empty() => return Err("A check step has at least one role.".into()),
            Kind::FinalReview if i != f.steps.len() - 1 => return Err("The final Code Review is the last step.".into()),
            Kind::FinalReview if !only("code_reviewer", None) => return Err("The final Code Review has the Code reviewer alone.".into()),
            _ => {}
        }
        if !s.on && s.kind != Kind::Design {
            return Err("Only the Design step can be off: remove another step instead.".into());
        }
        if s.kind == Kind::Check {
            for (j, r) in s.roles.iter().enumerate() {
                if !crate::project_settings::REVIEWER_ROLES.iter().any(|(k, _)| *k == r.role) {
                    let roles = crate::project_settings::REVIEWER_ROLES.iter().map(|(k, _)| format!("`{k}`")).collect::<Vec<_>>().join(", ");
                    return Err(format!("`{}` can't check tickets: a check step takes {roles}.", r.role));
                }
                if s.roles[..j].iter().any(|o| o.role == r.role) {
                    return Err(format!("`{}` is twice in one step.", r.role));
                }
            }
        }
    }
    Ok(f)
}

fn view(state: &AppState, project: &str) -> Value {
    let log: Vec<Value> = state
        .db
        .loftflow_log(project, LOG_LIMIT)
        .unwrap_or_default()
        .into_iter()
        .map(|(at, by, before, after, note)| {
            let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
            json!({ "at": at, "by": by, "before": parse(&before), "after": parse(&after), "note": note })
        })
        .collect();
    let edited = state.db.loftflow(project).ok().flatten().is_some();
    // The describe-it box needs a Lead to draft: without one it says so and keeps the templates.
    let lead = state.db.agent_with_role(project, "lead").ok().flatten().map(|a| json!({ "id": a.id, "name": a.name, "avatar": a.avatar }));
    json!({ "project": project, "flow": flow(state, project), "default": !edited, "log": log, "roles": roles(state, project), "lead": lead })
}

/// Every role a step can have, as the user sees it, with the agents a Delivery of the project wakes in it, by the
/// team rule as Project settings show them (none: a step skips it): the first one's face, every one's name and every
/// one's id (Live finds a run's role by its agent). When they depend on the group delivering, `agent` has every
/// group's, each name with its group, and `groups` each group's.
fn roles(state: &AppState, project: &str) -> Vec<Value> {
    let agents = state.db.list_agents().unwrap_or_default();
    std::iter::once("dev")
        .chain(crate::project_settings::REVIEWER_ROLES.iter().map(|(k, _)| *k))
        .map(|r| {
            let (agent, groups) = match crate::project_settings::role_agents(&agents, project, r) {
                Ok(a) => (a, None),
                Err(each) => (any_group(&each), Some(each)),
            };
            json!({ "role": r, "label": crate::planning::role_label(r), "agent": agent, "groups": groups })
        })
        .collect()
}

/// One role's agents across the groups `each` lists ([`crate::project_settings::role_agents`]): the first one's face,
/// every one's name with its group and every one's id, once each. None when no group has one.
fn any_group(each: &[Value]) -> Option<Value> {
    let (mut ids, mut names): (Vec<Value>, Vec<String>) = (vec![], vec![]);
    let mut first: Option<&Value> = None;
    for g in each {
        let a = &g["agent"];
        if a.is_null() {
            continue;
        }
        first.get_or_insert(a);
        for id in a["ids"].as_array().into_iter().flatten() {
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        names.push(format!("{} ({})", a["name"].as_str().unwrap_or(""), g["group"].as_str().unwrap_or("")));
    }
    first.map(|a| json!({ "id": a["id"], "ids": ids, "name": names.join(", "), "avatar": a["avatar"] }))
}

fn project_of(raw: &str) -> Result<String, crate::api::ApiError> {
    match crate::repos::project_name(raw) {
        Ok(p) if !p.is_empty() => Ok(p),
        Ok(_) => Err(bad("project is required")),
        Err(e) => Err(bad(e)),
    }
}

#[derive(Deserialize)]
pub struct ProjectQuery {
    project: String,
}

/// `GET /api/projects/loftflow?project=`: the project's LoftFlow, whether it's still the default, and its changes.
pub async fn get_route(State(state): State<AppState>, Query(q): Query<ProjectQuery>) -> ApiResult<Value> {
    Ok(Json(view(&state, &project_of(&q.project)?)))
}

/// `PUT /api/projects/loftflow` with `{ project, steps }`: the user's whole new LoftFlow.
pub async fn put_route(State(state): State<AppState>, Json(body): Json<Value>) -> ApiResult<Value> {
    let project = project_of(body["project"].as_str().unwrap_or(""))?;
    let after: LoftFlow = serde_json::from_value(json!({ "steps": body["steps"] })).map_err(|e| bad(format!("steps aren't a LoftFlow: {e}")))?;
    let after = valid(after).map_err(bad)?;
    let before = flow(&state, &project);
    let designed = design_on(&state, &project);
    if after != before {
        let (b, a) = (serde_json::to_string(&before).unwrap(), serde_json::to_string(&after).unwrap());
        state.db.save_loftflow(&project, "user", "", &b, &a)?;
        // A waiting proposal now shows another Now, out of date: an open Needs you redraws it.
        if state.db.loftflow_proposals()?.iter().any(|p| p.project == project) {
            crate::needs_you::changed(&state);
        }
        if designed && !design_on(&state, &project) {
            crate::delivery::flow_changed(&state, &project).await;
        }
    }
    Ok(Json(view(&state, &project)))
}

#[derive(Deserialize)]
pub struct DraftBody {
    project: String,
    text: String,
}

/// `POST /api/projects/loftflow/draft` with `{ project, text }`: the user describes how work should be checked, and the
/// project's Lead drafts a LoftFlow from it with `propose_loftflow`. The user's words show in the Lead's chat.
pub async fn draft_route(State(state): State<AppState>, Json(body): Json<DraftBody>) -> ApiResult<Value> {
    let project = project_of(&body.project)?;
    let text = body.text.trim();
    if text.is_empty() {
        return Err(bad("Describe how you want work checked."));
    }
    if text.chars().count() > MAX_DESCRIPTION {
        return Err(bad(format!("A description has at most {MAX_DESCRIPTION} characters.")));
    }
    let lead = state
        .db
        .agent_with_role(&project, "lead")?
        .ok_or_else(|| crate::api::ApiError(axum::http::StatusCode::NOT_FOUND, format!("{project} has no Lead to draft a LoftFlow. Pick a template instead.")))?;
    crate::agents::add_msg(&state, &lead.id, None, "user", "text", text, json!({ "loftflow_draft": project }));
    crate::agents::wake_for_user(&state, &lead.id, draft_prompt(&state, &project, text));
    Ok(Json(json!({ "lead": { "id": lead.id, "name": lead.name, "avatar": lead.avatar } })))
}

/// The Lead's wake for a description: the user's words, the flow now and the team's roles, and to answer with
/// `propose_loftflow`.
fn draft_prompt(state: &AppState, project: &str, text: &str) -> String {
    let now = serde_json::to_string(&flow(state, project)).unwrap();
    let team: Vec<String> = roles(state, project)
        .iter()
        .map(|r| format!("`{}` ({})", r["role"].as_str().unwrap_or(""), r["agent"]["name"].as_str().map_or("no one on the team: a step skips it", |n| n)))
        .collect();
    format!(
        "[LoftFlow draft for {project}] The user describes how they want work on {project} checked:\n{text}\n\nDraft {project}'s LoftFlow from it and send it with `mcp__loft__propose_loftflow` (project `{project}`), a short title and your reason in one sentence. It shows on the user's graph with its changes marked and applies only if they approve it. If the description can't be a LoftFlow, say why in one or two lines instead.\nThe LoftFlow now: {now}\nThe roles: {}.",
        team.join(", ")
    )
}

// ---- the Lead's proposals --------------------------------------------------

pub fn mcp_tools() -> Vec<Value> {
    vec![json!({
        "name": "propose_loftflow",
        "description": "As a project's Lead: propose a whole new LoftFlow for it, with a short title and your reason. It changes nothing: it waits in the user's Needs you, showing the flow now and the one you propose, and applies only if the user approves it. A new proposal replaces the one the project had waiting. Read the current flow first: `steps` is the whole list, in order, each `{ kind, roles: [{ role, label? }], on }`. `kind` is `design` (optional, first: the Designer only on `ui`, `on` true or false), `build` (exactly one: the Dev), `check` (after the build: one or more of `qa`, `security`, `designer`, `code_reviewer`, each on every ticket or only on tickets with its `label`, all running together) or `final_review` (optional, last: the Code reviewer).",
        "inputSchema": { "type": "object", "properties": {
            "project": { "type": "string", "description": "The project; your main project when omitted." },
            "title": { "type": "string", "description": "What changes, in a few words, like \"Run Security before QA\"." },
            "reason": { "type": "string", "description": "Why, in a sentence the user reads before approving." },
            "steps": { "type": "array", "items": { "type": "object" }, "description": "The whole proposed LoftFlow, in order." }
        }, "required": ["title", "reason", "steps"] }
    })]
}

/// Handle the proposal tool. None when `name` isn't it.
pub fn mcp_call(state: &AppState, me: &Agent, name: &str, args: &Value) -> Option<Result<String, String>> {
    (name == "propose_loftflow").then(|| propose(state, me, args))
}

/// `propose_loftflow`: the Lead's whole new flow waits in Needs you; nothing changes until the user approves it.
fn propose(state: &AppState, me: &Agent, args: &Value) -> Result<String, String> {
    if me.role != "lead" {
        return Err("Only the project's Lead proposes a LoftFlow change. Tell the Lead what you'd change and why.".into());
    }
    let project = crate::project_settings::project_arg(me, args)?;
    let words = |k: &str, max: usize| -> Result<String, String> {
        let v = args[k].as_str().map(str::trim).filter(|v| !v.is_empty()).ok_or(format!("`{k}` is required."))?;
        if v.chars().count() > max {
            return Err(format!("`{k}` has at most {max} characters."));
        }
        Ok(v.to_string())
    };
    let (title, reason) = (words("title", MAX_TITLE)?, words("reason", MAX_REASON)?);
    let after: LoftFlow = serde_json::from_value(json!({ "steps": args["steps"] })).map_err(|e| format!("`steps` isn't a LoftFlow: {e}"))?;
    let after = valid(after)?;
    let before = flow(state, &project);
    if after == before {
        return Err(format!("That is {project}'s LoftFlow already: there is nothing to propose."));
    }
    state
        .db
        .propose_loftflow(&crate::db::LoftFlowProposal {
            id: 0,
            project: project.clone(),
            agent_id: me.id.clone(),
            title,
            reason,
            before: serde_json::to_string(&before).unwrap(),
            after: serde_json::to_string(&after).unwrap(),
            created_at: crate::db::now(),
        })
        .map_err(|e| e.to_string())?;
    Ok(format!("Proposed. It waits in the user's Needs you; {project}'s LoftFlow stays as it is unless the user approves it."))
}

/// A proposal as its Needs you item shows it: the flow now and the proposed one, and whether the user changed the flow
/// after the Lead proposed (then Now is the current flow, not the one the Lead saw), the roles as the editor names them,
/// and the Lead's avatar for its sticker.
pub(crate) fn proposal_view(state: &AppState, p: &crate::db::LoftFlowProposal) -> Value {
    let now = flow(state, &p.project);
    let seen: Option<LoftFlow> = serde_json::from_str(&p.before).ok();
    let proposed: Value = serde_json::from_str(&p.after).unwrap_or(Value::Null);
    let lead = state.db.get_agent(&p.agent_id).ok().flatten().map(|a| a.avatar);
    json!({ "id": p.id, "project": p.project, "now": now, "proposed": proposed, "stale": seen.as_ref() != Some(&now), "roles": roles(state, &p.project), "lead_avatar": lead })
}

#[derive(Deserialize)]
pub struct Decision {
    decision: String,
}

/// `POST /api/projects/loftflow/proposals/{id}` with `{ decision: "approve" | "reject" }`: the user's answer to a
/// Lead's proposal. Approve saves the proposed flow, logged as the Lead's proposal with its reason; Reject drops it.
pub async fn decide_route(State(state): State<AppState>, Path(id): Path<i64>, Json(body): Json<Decision>) -> ApiResult<Value> {
    let p = state.db.loftflow_proposals()?.into_iter().find(|p| p.id == id).ok_or_else(|| crate::api::ApiError(axum::http::StatusCode::NOT_FOUND, "That proposal is gone: it was approved, rejected or replaced.".into()))?;
    match body.decision.as_str() {
        "approve" => {
            let after: LoftFlow = serde_json::from_str(&p.after).map_err(|e| bad(format!("The proposal isn't a LoftFlow any more: {e}")))?;
            let after = valid(after).map_err(bad)?;
            let before = flow(&state, &p.project);
            let designed = design_on(&state, &p.project);
            if after != before {
                state.db.save_loftflow(&p.project, "lead", &p.reason, &serde_json::to_string(&before).unwrap(), &serde_json::to_string(&after).unwrap())?;
                if designed && !design_on(&state, &p.project) {
                    crate::delivery::flow_changed(&state, &p.project).await;
                }
            }
            state.db.delete_loftflow_proposal(id)?;
            Ok(Json(view(&state, &p.project)))
        }
        "reject" => {
            state.db.delete_loftflow_proposal(id)?;
            Ok(Json(view(&state, &p.project)))
        }
        _ => Err(bad("decision is `approve` or `reject`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn put(st: &AppState, project: &str, steps: Value) -> Result<Value, crate::api::ApiError> {
        put_route(State(st.clone()), Json(json!({ "project": project, "steps": steps }))).await.map(|Json(v)| v)
    }

    async fn get(st: &AppState, project: &str) -> Value {
        get_route(State(st.clone()), Query(ProjectQuery { project: project.into() })).await.ok().unwrap().0
    }

    fn default_json() -> Value {
        json!([
            { "kind": "design", "roles": [{ "role": "designer", "label": "ui" }], "on": false },
            { "kind": "build", "roles": [{ "role": "dev" }], "on": true },
            { "kind": "check", "roles": [{ "role": "qa" }, { "role": "security" }, { "role": "designer", "label": "ui" }], "on": true },
            { "kind": "final_review", "roles": [{ "role": "code_reviewer" }], "on": true },
        ])
    }

    #[tokio::test]
    async fn a_role_shows_every_agent_of_the_team_in_it() {
        let st = crate::tasks::tests::state();
        let mut ids = vec![];
        for n in ["Loft Designer", "Loft Designer (2)"] {
            let mut a = crate::tasks::tests::agent(&st, n);
            (a.project, a.role) = ("two".into(), "designer".into());
            st.db.save_agent(&a).unwrap();
            ids.push(a.id);
        }
        let v = get(&st, "two").await;
        let designer = v["roles"].as_array().unwrap().iter().find(|r| r["role"] == "designer").unwrap();
        assert_eq!(designer["agent"]["name"], "Loft Designer, Loft Designer (2)");
        assert_eq!(designer["agent"]["ids"], json!(ids), "Live finds a run's role by any of them");
        let rows = crate::project_settings::reviewer_rows(&st, "two");
        assert_eq!(rows.iter().find(|r| r["role"] == "designer").unwrap()["agent"]["name"], "Loft Designer, Loft Designer (2)");
    }

    #[tokio::test]
    async fn a_project_never_changed_reads_the_default_made_from_its_ticket_reviewers() {
        let st = crate::tasks::tests::state();
        let v = get(&st, "never-touched").await;
        assert_eq!(v["flow"]["steps"], default_json());
        assert_eq!((v["default"].clone(), v["log"].clone()), (json!(true), json!([])));
        // Every role a step can have, with the team's agent in it: none on this team.
        let roles: Vec<_> = v["roles"].as_array().unwrap().iter().map(|r| (r["role"].as_str().unwrap(), r["label"].as_str().unwrap(), r["agent"].is_null())).collect();
        assert_eq!(roles, [("dev", "Dev", true), ("qa", "QA", true), ("security", "Security", true), ("designer", "Designer", true), ("code_reviewer", "Code reviewer", true)]);
        // Its Ticket reviewers shape the check step; none at all leaves no check step.
        crate::project_settings::set(&st, "rv", "ticket_reviewers", &json!(["security", "code_reviewer"]), None).unwrap();
        assert_eq!(checks(&st, "rv"), vec![vec![role("security", None), role("code_reviewer", None)]]);
        crate::project_settings::set(&st, "none", "ticket_reviewers", &json!([]), None).unwrap();
        assert!(checks(&st, "none").is_empty());
        assert!(has_final_review(&st, "none"));
    }

    #[tokio::test]
    async fn the_user_saves_a_flow_and_every_change_is_logged_with_who_when_and_before_and_after() {
        let st = crate::tasks::tests::state();
        let mine = json!([
            { "kind": "build", "roles": [{ "role": "dev" }] },
            { "kind": "check", "roles": [{ "role": "qa" }] },
            { "kind": "check", "roles": [{ "role": "security", "label": " backend " }, { "role": "designer", "label": "" }] },
        ]);
        let v = put(&st, "loft", mine.clone()).await.ok().unwrap();
        assert_eq!(v["default"], false);
        assert_eq!(v["flow"]["steps"][2]["roles"], json!([{ "role": "security", "label": "backend" }, { "role": "designer" }]), "labels tidied");
        assert!(!has_final_review(&st, "loft"), "the final Code Review was removed");
        assert_eq!(checks(&st, "loft").len(), 2);
        put(&st, "loft", v["flow"]["steps"].clone()).await.ok().unwrap(); // no change: no line
        let log = get(&st, "loft").await["log"].as_array().unwrap().clone();
        assert_eq!(log.len(), 1, "{log:?}");
        assert_eq!(log[0]["by"], "user");
        assert_eq!(log[0]["before"]["steps"], default_json());
        assert_eq!(log[0]["after"]["steps"], v["flow"]["steps"]);
        assert!(chrono::DateTime::parse_from_rfc3339(log[0]["at"].as_str().unwrap()).is_ok());
        assert_eq!(get(&st, "other").await["log"], json!([]), "another project is untouched");
        // Its Ticket reviewers no longer shape a flow the user saved.
        crate::project_settings::set(&st, "loft", "ticket_reviewers", &json!(["code_reviewer"]), None).unwrap();
        assert_eq!(checks(&st, "loft")[0], vec![role("qa", None)]);
    }

    #[tokio::test]
    async fn a_flow_out_of_shape_is_refused_and_changes_nothing() {
        let st = crate::tasks::tests::state();
        let b = json!({ "kind": "build", "roles": [{ "role": "dev" }] });
        let qa = json!({ "kind": "check", "roles": [{ "role": "qa" }] });
        let design = json!({ "kind": "design", "roles": [{ "role": "designer", "label": "ui" }], "on": false });
        let cr = json!({ "kind": "final_review", "roles": [{ "role": "code_reviewer" }] });
        let cases = [
            json!([]),
            json!([qa]),
            json!([b, b]),
            json!([qa, b]),
            json!([b, design]),
            json!([b, cr, qa]),
            json!([b, { "kind": "check", "roles": [] }]),
            json!([b, { "kind": "check", "roles": [{ "role": "dev" }] }]),
            json!([b, { "kind": "check", "roles": [{ "role": "lead" }] }]),
            json!([b, { "kind": "check", "roles": [{ "role": "qa" }, { "role": "qa", "label": "ui" }] }]),
            json!([b, { "kind": "check", "roles": [{ "role": "qa" }], "on": false }]),
            json!([b, { "kind": "check", "roles": [{ "role": "qa", "label": "x".repeat(51) }] }]),
            json!([{ "kind": "build", "roles": [{ "role": "qa" }] }]),
            json!([{ "kind": "design", "roles": [{ "role": "designer" }] }, b]),
            json!([b, { "kind": "final_review", "roles": [{ "role": "qa" }] }]),
            json!([b, { "kind": "lead", "roles": [{ "role": "lead" }] }]),
            json!("build"),
            json!(std::iter::once(b.clone()).chain(std::iter::repeat_n(qa.clone(), MAX_STEPS)).collect::<Vec<_>>()),
        ];
        for steps in cases {
            let err = put(&st, "loft", steps.clone()).await.unwrap_err();
            assert_eq!(err.0, axum::http::StatusCode::BAD_REQUEST, "{steps}");
        }
        assert_eq!(get(&st, "loft").await["default"], true, "nothing saved");
        // The default's shape, the Design step on, and a flow with only the build are fine.
        put(&st, "loft", default_json()).await.ok().unwrap();
        put(&st, "loft", json!([{ "kind": "design", "roles": [{ "role": "designer", "label": "ui" }], "on": true }, b, qa, cr])).await.ok().unwrap();
        put(&st, "loft", json!([b])).await.ok().unwrap();
        assert!(checks(&st, "loft").is_empty() && !has_final_review(&st, "loft"));
    }

    #[tokio::test]
    async fn a_project_name_must_stay_inside_the_projects_folder() {
        let st = crate::tasks::tests::state();
        for p in ["", "../x", "/abs"] {
            assert!(put(&st, p, default_json()).await.is_err(), "{p:?}");
        }
    }

    #[test]
    fn no_mcp_tool_writes_the_loftflow() {
        let tools = crate::mcp::tools(&crate::tasks::tests::state());
        for t in tools.as_array().unwrap() {
            let text = t.to_string().to_lowercase();
            assert!(t["name"] == "propose_loftflow" || !text.contains("loftflow"), "{}", t["name"]);
        }
    }

    fn member(st: &AppState, role: &str) -> Agent {
        let mut a = crate::tasks::tests::agent(st, role);
        st.db.update_agent(&a.id, |x| (x.role, x.project) = (role.into(), "loft".into())).unwrap();
        a = st.db.get_agent(&a.id).unwrap().unwrap();
        a
    }

    fn security_first() -> Value {
        json!([
            { "kind": "build", "roles": [{ "role": "dev" }] },
            { "kind": "check", "roles": [{ "role": "security" }] },
            { "kind": "check", "roles": [{ "role": "qa" }] },
            { "kind": "final_review", "roles": [{ "role": "code_reviewer" }] },
        ])
    }

    fn propose_as(st: &AppState, me: &Agent, title: &str, steps: Value) -> Result<String, String> {
        mcp_call(st, me, "propose_loftflow", &json!({ "title": title, "reason": "Security fails often; running it first saves QA a run.", "steps": steps })).unwrap()
    }

    /// The Needs you item of the project's waiting proposal.
    fn item(st: &AppState) -> Option<Value> {
        crate::needs_you::snapshot(st).unwrap()["items"].as_array().unwrap().iter().find(|i| i["type"] == "loftflow").cloned()
    }

    async fn decide(st: &AppState, id: &Value, decision: &str) -> Result<Value, crate::api::ApiError> {
        decide_route(State(st.clone()), Path(id.as_i64().unwrap()), Json(Decision { decision: decision.into() })).await.map(|Json(v)| v)
    }

    #[tokio::test]
    async fn only_the_lead_proposes_and_a_proposal_changes_nothing_until_approved() {
        let st = crate::tasks::tests::state();
        for role in ["dev", "qa", "security", "designer", "code_reviewer", "custom"] {
            let err = propose_as(&st, &member(&st, role), "Run Security before QA", security_first()).unwrap_err();
            assert!(err.contains("Only the project's Lead"), "{role}: {err}");
        }
        assert!(item(&st).is_none());
        let lead = member(&st, "lead");
        propose_as(&st, &lead, "Run Security before QA", security_first()).unwrap();
        assert_eq!(get(&st, "loft").await["default"], true, "nothing saved");
        assert_eq!(get(&st, "loft").await["log"], json!([]));
        let i = item(&st).unwrap();
        assert_eq!((i["title"].clone(), i["project"].clone(), i["urgency"].clone()), (json!("Run Security before QA"), json!("loft"), json!(2)));
        assert_eq!(i["reason"], "Security fails often; running it first saves QA a run.");
        assert_eq!(i["agent"]["id"], json!(lead.id));
        assert_eq!(i["loftflow"]["now"]["steps"], default_json());
        assert_eq!(i["loftflow"]["proposed"]["steps"][1]["roles"], json!([{ "role": "security" }]));
        assert_eq!(i["loftflow"]["stale"], false);
        // A client that draws only the title and reason (the iPhone, the Mac) gets a link to the web card, never a
        // one-tap Approve: what's approved is the step list.
        let actions = i["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0]["kind"], "open");
        assert!(actions[0]["target"]["url"].as_str().unwrap().ends_with("/needs-you"));
        assert!(actions.iter().all(|a| a.get("method").is_none() && a.get("path").is_none()), "{actions:?}");
        // It can't be dismissed: Reject is how it goes.
        let dismissed = crate::needs_you::dismiss_item(State(st.clone()), Path(i["id"].as_str().unwrap().into())).await;
        assert!(dismissed.is_err());
    }

    #[tokio::test]
    async fn a_description_reaches_the_projects_lead_and_a_project_with_none_says_so() {
        let st = crate::tasks::tests::state();
        let draft = |text: &str| draft_route(State(st.clone()), Json(DraftBody { project: "loft".into(), text: text.into() }));
        assert_eq!(get(&st, "loft").await["lead"], Value::Null);
        let err = draft("Security only on login tickets").await.err().unwrap();
        assert_eq!(err.0, axum::http::StatusCode::NOT_FOUND);
        assert!(err.1.contains("no Lead"), "{}", err.1);
        let lead = member(&st, "lead");
        crate::tasks::tests::busy(&st, &lead);
        assert_eq!(get(&st, "loft").await["lead"]["id"], json!(lead.id));
        assert!(draft("  ").await.is_err(), "an empty description");
        assert!(draft(&"x".repeat(MAX_DESCRIPTION + 1)).await.is_err(), "too long");
        let Json(r) = draft(" Security only on login tickets ").await.ok().unwrap();
        assert_eq!(r["lead"]["id"], json!(lead.id));
        // The Lead's wake: the words, the flow now and the tool to answer with.
        let q = st.rt.lock().unwrap().queued.get(&lead.id).map(|q| q.join("\n---\n")).unwrap_or_default();
        assert!(q.starts_with("[LoftFlow draft for loft] The user describes how they want work on loft checked:\nSecurity only on login tickets\n"), "{q}");
        assert!(q.contains("mcp__loft__propose_loftflow") && q.contains(&serde_json::to_string(&flow(&st, "loft")).unwrap()), "{q}");
        // Its chat keeps what the user wrote, as the user's message.
        let m = st.db.list_messages(&lead.id, 10, None).unwrap().pop().unwrap();
        assert_eq!((m.role.as_str(), m.content.as_str(), m.meta["loftflow_draft"].clone()), ("user", "Security only on login tickets", json!("loft")));
        assert_eq!(get(&st, "loft").await["default"], true, "nothing changes until the user approves a draft");
    }

    #[tokio::test]
    async fn a_proposal_out_of_shape_or_the_same_flow_is_refused() {
        let st = crate::tasks::tests::state();
        let lead = member(&st, "lead");
        assert!(propose_as(&st, &lead, "No build", json!([{ "kind": "check", "roles": [{ "role": "qa" }] }])).is_err());
        assert!(propose_as(&st, &lead, "Same", default_json()).unwrap_err().contains("already"));
        assert!(propose_as(&st, &lead, " ", security_first()).unwrap_err().contains("`title` is required"));
        let other = mcp_call(&st, &lead, "propose_loftflow", &json!({ "project": "not-mine", "title": "t", "reason": "r", "steps": security_first() })).unwrap();
        assert!(other.unwrap_err().contains("isn't one of your projects"));
        assert!(item(&st).is_none());
    }

    #[tokio::test]
    async fn approve_applies_the_proposal_and_logs_it_with_the_lead_and_its_reason() {
        let st = crate::tasks::tests::state();
        propose_as(&st, &member(&st, "lead"), "Run Security before QA", security_first()).unwrap();
        let id = item(&st).unwrap()["loftflow"]["id"].clone();
        let v = decide(&st, &id, "approve").await.ok().unwrap();
        assert_eq!(v["flow"]["steps"][1]["roles"], json!([{ "role": "security" }]));
        assert_eq!(checks(&st, "loft"), vec![vec![role("security", None)], vec![role("qa", None)]]);
        let log = v["log"].as_array().unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!((log[0]["by"].clone(), log[0]["note"].clone()), (json!("lead"), json!("Security fails often; running it first saves QA a run.")));
        assert_eq!(log[0]["before"]["steps"], default_json());
        assert!(item(&st).is_none(), "it left Needs you");
        assert_eq!(decide(&st, &id, "approve").await.unwrap_err().0, axum::http::StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn reject_discards_the_proposal() {
        let st = crate::tasks::tests::state();
        propose_as(&st, &member(&st, "lead"), "Run Security before QA", security_first()).unwrap();
        let id = item(&st).unwrap()["loftflow"]["id"].clone();
        assert_eq!(decide(&st, &id, "maybe").await.unwrap_err().0, axum::http::StatusCode::BAD_REQUEST);
        let v = decide(&st, &id, "reject").await.ok().unwrap();
        assert_eq!((v["default"].clone(), v["log"].clone()), (json!(true), json!([])));
        assert!(item(&st).is_none());
    }

    #[tokio::test]
    async fn a_flow_the_user_changed_after_the_proposal_shows_as_out_of_date_and_approve_still_replaces_it() {
        let st = crate::tasks::tests::state();
        let lead = member(&st, "lead");
        propose_as(&st, &lead, "Run QA alone", json!([{ "kind": "build", "roles": [{ "role": "dev" }] }, { "kind": "check", "roles": [{ "role": "qa" }] }])).unwrap();
        // A new proposal replaces the one waiting.
        propose_as(&st, &lead, "Run Security before QA", security_first()).unwrap();
        let items = crate::needs_you::snapshot(&st).unwrap()["items"].as_array().unwrap().iter().filter(|i| i["type"] == "loftflow").count();
        assert_eq!(items, 1);
        let mine = json!([{ "kind": "build", "roles": [{ "role": "dev" }] }, { "kind": "check", "roles": [{ "role": "qa" }, { "role": "security" }] }]);
        let mut rx = st.events.subscribe();
        put(&st, "loft", mine.clone()).await.ok().unwrap();
        let told = std::iter::from_fn(|| rx.try_recv().ok()).any(|e| matches!(e, crate::state::Event::NeedsYou { .. }));
        assert!(told, "an open Needs you hears that the proposal's Now changed, though its ids didn't");
        let i = item(&st).unwrap();
        assert_eq!(i["title"], "Run Security before QA");
        assert_eq!((i["loftflow"]["stale"].clone(), i["loftflow"]["now"]["steps"][1]["roles"].clone()), (json!(true), mine[1]["roles"].clone()));
        let v = decide(&st, &i["loftflow"]["id"], "approve").await.ok().unwrap();
        assert_eq!(v["flow"]["steps"], get(&st, "loft").await["flow"]["steps"]);
        assert_eq!(v["flow"]["steps"][1]["roles"], json!([{ "role": "security" }]));
        assert_eq!(v["log"][0]["before"]["steps"][1]["roles"], mine[1]["roles"], "it logs the flow it replaced");
        assert_eq!(v["log"].as_array().unwrap().len(), 2);
    }
}
