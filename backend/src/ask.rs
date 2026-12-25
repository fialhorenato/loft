//! `ask_user`: an agent's question with a few answers the chat shows as buttons. It is a message of its
//! own, `meta.question` holding the options and `answered`, which the user's next message sets.

use serde_json::{Value, json};

use crate::db::Agent;
use crate::state::AppState;

const MAX_OPTIONS: usize = 4;
const MAX_LABEL: usize = 60;

pub fn mcp_tools() -> Vec<Value> {
    vec![json!({
        "name": "ask_user",
        "description": "Ask the user a yes/no or pick-one question with 2–4 short answers, shown as buttons under the question in the chat. A tap sends that answer as the user's next message, as if typed; the user can also type something else. The question is posted as its own message: don't repeat it in your reply, and end your turn to wait for the answer.",
        "inputSchema": { "type": "object", "properties": {
            "question": { "type": "string", "description": "The question, in one or two lines." },
            "options": { "type": "array", "minItems": 2, "maxItems": MAX_OPTIONS, "items": { "type": "object", "properties": {
                "label": { "type": "string", "description": "The answer, a few words: what the user's reply says when they tap it." },
                "recommended": { "type": "boolean", "description": "The answer you recommend; at most one." }
            }, "required": ["label"] } }
        }, "required": ["question", "options"] }
    })]
}

/// Handle `ask_user`. None for any other tool.
pub fn mcp_call(state: &AppState, me: &Agent, name: &str, args: &Value) -> Option<Result<String, String>> {
    (name == "ask_user").then(|| ask(state, me, args))
}

fn ask(state: &AppState, me: &Agent, args: &Value) -> Result<String, String> {
    let question = args["question"].as_str().unwrap_or("").trim();
    if question.is_empty() {
        return Err("question is required".into());
    }
    let given = args["options"].as_array().cloned().unwrap_or_default();
    if !(2..=MAX_OPTIONS).contains(&given.len()) {
        return Err(format!("give 2 to {MAX_OPTIONS} options"));
    }
    let mut options = vec![];
    for o in &given {
        let label = o["label"].as_str().unwrap_or("").trim();
        if label.is_empty() || label.chars().count() > MAX_LABEL {
            return Err(format!("each option needs a label of 1 to {MAX_LABEL} characters"));
        }
        if options.iter().any(|x: &Value| x["label"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(label))) {
            return Err(format!("two options are labelled \"{label}\""));
        }
        options.push(json!({ "label": label, "recommended": o["recommended"].as_bool() == Some(true) }));
    }
    if options.iter().filter(|o| o["recommended"] == true).count() > 1 {
        return Err("at most one option is recommended".into());
    }
    let meta = json!({ "question": { "options": options, "answered": false } });
    crate::agents::add_msg(state, &me.id, None, "assistant", "text", question, meta).ok_or("Couldn't save the question.")?;
    Ok("Asked: the question and its buttons are in the chat. Don't repeat them in your reply; end your turn, and the user's answer comes as their next message.".into())
}

/// The user sent a message to `agent_id` (`by`, when it's saved in the chat): its open questions are answered,
/// and the chat hears about it.
pub fn answered(state: &AppState, agent_id: &str, by: Option<i64>) {
    emit(state, agent_id, state.db.answer_questions(agent_id, by).unwrap_or_default());
}

/// The user took their queued message `by` back: the questions it answered are open again.
pub fn reopened(state: &AppState, agent_id: &str, by: i64) {
    emit(state, agent_id, state.db.reopen_questions(agent_id, by).unwrap_or_default());
}

fn emit(state: &AppState, agent_id: &str, ids: Vec<i64>) {
    for id in ids {
        if let Ok(Some(m)) = state.db.get_message(agent_id, id) {
            state.emit(crate::state::Event::Message { message: json!(m) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(labels: &[&str]) -> Value {
        json!(labels.iter().map(|l| json!({ "label": l, "recommended": *l == "Publish" })).collect::<Vec<_>>())
    }

    #[test]
    fn ask_user_posts_the_question_with_its_options_unanswered() {
        let st = crate::tasks::tests::state();
        let me = crate::tasks::tests::agent(&st, "Planner");
        let out = mcp_call(&st, &me, "ask_user", &json!({ "question": " Publish these 3 tickets? ", "options": opts(&["Publish", "Change something"]) })).unwrap().unwrap();
        assert!(out.starts_with("Asked"), "{out}");
        let m = st.db.list_messages(&me.id, 10, None).unwrap().pop().unwrap();
        assert_eq!((m.role.as_str(), m.kind.as_str(), m.content.as_str()), ("assistant", "text", "Publish these 3 tickets?"));
        assert_eq!(m.meta["question"], json!({ "options": [{ "label": "Publish", "recommended": true }, { "label": "Change something", "recommended": false }], "answered": false }));
        assert!(mcp_call(&st, &me, "remember", &json!({})).is_none());
    }

    #[tokio::test]
    async fn the_users_next_message_marks_the_question_answered_in_the_chat_api() {
        use axum::Json;
        use axum::extract::{Path, Query, State};
        let st = crate::tasks::tests::state();
        let me = crate::tasks::tests::agent(&st, "Planner");
        crate::tasks::tests::busy(&st, &me);
        let mut events = st.events.subscribe();
        mcp_call(&st, &me, "ask_user", &json!({ "question": "Publish these 2 tickets?", "options": opts(&["Publish", "Change something"]) })).unwrap().unwrap();
        let listed = || async {
            let Json(v) = crate::api::list_messages(State(st.clone()), Path(me.id.clone()), Query(serde_json::from_value(json!({})).unwrap())).await.map_err(|e| e.1).unwrap();
            v.as_array().unwrap().iter().filter(|m| m["meta"]["question"].is_object()).map(|m| m["meta"]["question"]["answered"].clone()).collect::<Vec<_>>()
        };
        assert_eq!(listed().await, [json!(false)]);
        while events.try_recv().is_ok() {}

        // A typed answer counts as much as a tapped one: both are the user's next message.
        let send = |text: &str| crate::api::send_message(State(st.clone()), Path(me.id.clone()), Json(serde_json::from_value(json!({ "text": text })).unwrap()));
        let _ = send("Drop the second one").await.map_err(|e| e.1).unwrap();
        assert_eq!(listed().await, [json!(true)]);
        let evs: Vec<Value> = std::iter::from_fn(|| events.try_recv().ok()).map(|e| serde_json::to_value(e).unwrap()).collect();
        assert!(evs.iter().any(|e| e["message"]["meta"]["question"]["answered"] == true), "the chat hears the question is answered: {evs:?}");

        // A later question is open again until the next message.
        mcp_call(&st, &me, "ask_user", &json!({ "question": "And now?", "options": opts(&["Publish", "Change something"]) })).unwrap().unwrap();
        assert_eq!(listed().await, [json!(true), json!(false)]);
        let _ = send("Publish").await.map_err(|e| e.1).unwrap();
        assert_eq!(listed().await, [json!(true), json!(true)]);
    }

    #[tokio::test]
    async fn only_a_message_the_agent_gets_answers_its_question() {
        use axum::Json;
        use axum::extract::{Path, State};
        let st = crate::tasks::tests::state();
        let me = crate::tasks::tests::agent(&st, "Planner");
        let other = crate::tasks::tests::agent(&st, "Dev");
        crate::tasks::tests::busy(&st, &me);
        let open = || st.db.list_messages(&me.id, 50, None).unwrap().iter().filter(|m| m.meta["question"]["answered"] == false).count();
        let send = |body: Value| crate::api::send_message(State(st.clone()), Path(me.id.clone()), Json(serde_json::from_value(body).unwrap()));
        mcp_call(&st, &me, "ask_user", &json!({ "question": "Go?", "options": opts(&["Publish", "Change something"]) })).unwrap().unwrap();

        // Refused (an unknown attached task) or for someone else (opens with @-mentions): still open.
        assert!(send(json!({ "text": "Publish", "meta": { "task_id": "nope" } })).await.is_err());
        assert_eq!(open(), 1);
        let _ = send(json!({ "text": format!("@{} have a look", other.name) })).await.map_err(|e| e.1).unwrap();
        assert_eq!(open(), 1);

        // A resend of a message already saved doesn't answer a question asked since.
        let _ = send(json!({ "text": "Publish", "client_id": "c1" })).await.map_err(|e| e.1).unwrap();
        assert_eq!(open(), 0);
        mcp_call(&st, &me, "ask_user", &json!({ "question": "Again?", "options": opts(&["Publish", "Change something"]) })).unwrap().unwrap();
        let Json(r) = send(json!({ "text": "Publish", "client_id": "c1" })).await.map_err(|e| e.1).unwrap();
        assert_eq!((r["duplicate"].clone(), open()), (json!(true), 1));

        // A grill answer (routed by the grill, not saved as chat) is the user's reply too.
        crate::grill::tests::round(&st, &me, &["Which?"]).unwrap();
        let _ = send(json!({ "text": "I don't know" })).await.map_err(|e| e.1).unwrap();
        assert_eq!(open(), 0);
    }

    #[tokio::test]
    async fn a_queued_answer_taken_back_reopens_its_question() {
        use axum::Json;
        use axum::extract::{Path, State};
        let st = crate::tasks::tests::state();
        let me = crate::tasks::tests::agent(&st, "Planner");
        crate::tasks::tests::busy(&st, &me);
        let question = |id: i64| st.db.get_message(&me.id, id).unwrap().unwrap().meta["question"].clone();
        let send = |text: &str| crate::api::send_message(State(st.clone()), Path(me.id.clone()), Json(serde_json::from_value(json!({ "text": text })).unwrap()));
        let ask = |q: &str| {
            mcp_call(&st, &me, "ask_user", &json!({ "question": q, "options": opts(&["Publish", "Change something"]) })).unwrap().unwrap();
            st.db.list_messages(&me.id, 50, None).unwrap().last().unwrap().id
        };
        let first = ask("Go?");
        let Json(r) = send("Publish").await.map_err(|e| e.1).unwrap();
        let tap = r["message"]["id"].as_i64().unwrap();
        assert_eq!((r["queued"].clone(), question(first)["answered_by"].clone()), (json!(true), json!(tap)));
        let second = ask("And then?");
        let Json(r) = send("Change something").await.map_err(|e| e.1).unwrap();
        let later = r["message"]["id"].as_i64().unwrap();

        // Cancelled before a run took it, the tap never reached the agent: only its question opens again.
        assert!(crate::agents::cancel_queued(&st, &me.id, later).unwrap());
        assert_eq!(question(second), json!({ "options": question(first)["options"], "answered": false }));
        assert_eq!(question(first)["answered"], true);
    }

    #[test]
    fn ask_user_refuses_a_bad_question_and_saves_nothing() {
        let st = crate::tasks::tests::state();
        let me = crate::tasks::tests::agent(&st, "Planner");
        let err = |args: Value| mcp_call(&st, &me, "ask_user", &args).unwrap().unwrap_err();
        assert_eq!(err(json!({ "question": "", "options": opts(&["A", "B"]) })), "question is required");
        assert_eq!(err(json!({ "question": "Q?", "options": opts(&["A"]) })), "give 2 to 4 options");
        assert_eq!(err(json!({ "question": "Q?", "options": opts(&["A", "B", "C", "D", "E"]) })), "give 2 to 4 options");
        assert_eq!(err(json!({ "question": "Q?", "options": opts(&["A", " "]) })), "each option needs a label of 1 to 60 characters");
        assert_eq!(err(json!({ "question": "Q?", "options": opts(&["Yes", "yes"]) })), "two options are labelled \"yes\"");
        let two = json!([{ "label": "A", "recommended": true }, { "label": "B", "recommended": true }]);
        assert_eq!(err(json!({ "question": "Q?", "options": two })), "at most one option is recommended");
        assert!(st.db.list_messages(&me.id, 10, None).unwrap().is_empty());
    }
}
