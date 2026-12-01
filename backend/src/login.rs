//! Whether the `claude` CLI is logged in, read from the same stored login the usage numbers use.
//! Logging in needs a browser and a terminal, so Loft only shows the status and, on the Mac, opens Terminal to do it.
use axum::Json;
use serde_json::{json, Value};

use crate::api::{bad, ApiResult};

/// How to log in. Open Terminal is a Mac-only feature, so elsewhere only the command is offered.
pub const STEPS: &str = if crate::api::ON_MAC {
    "Log in from a terminal on the Mac: run `claude auth login` and finish in the browser, or press Open Terminal in Settings › Claude login."
} else {
    "Log in from a terminal on this machine: run `claude auth login` and finish in the browser."
};

/// On a hosted machine: its own Terminal tab, where the login stays in the user's home folder. Loft never
/// takes the login itself (no form, no stored code), as Anthropic's terms for hosted Claude Code require.
pub const HOSTED_STEPS: &str = "Open the Terminal tab, run `claude auth login`, open the link it prints and paste the code back into the terminal.";

pub fn steps() -> &'static str {
    if crate::hosted::on() { HOSTED_STEPS } else { STEPS }
}

/// The status from the stored credentials (Err: none found) and the account's email, if the CLI's config has it.
pub fn status_from(creds: Result<Value, String>, email: Option<String>) -> Value {
    let oauth = match &creds {
        Ok(c) => &c["claudeAiOauth"],
        Err(_) => &Value::Null,
    };
    let Some(_) = oauth["accessToken"].as_str() else {
        let why = match creds {
            // The usage error adds "; run `claude` and log in", which the steps already say.
            Err(e) => format!("{}.", e.split(';').next().unwrap_or_default().trim_end_matches('.')),
            Ok(_) => "Claude Code isn't logged in with a Claude plan.".into(),
        };
        return json!({ "logged_in": false, "account": null, "plan": null, "note": why, "steps": steps() });
    };
    // An expired token refreshes by itself on the next run, so it still counts as logged in.
    json!({ "logged_in": true, "account": email, "plan": oauth["subscriptionType"], "note": null, "steps": steps() })
}

fn email() -> Option<String> {
    let path = match crate::sessions::config_dir() {
        Some(d) => d.join(".claude.json"),
        None => dirs::home_dir()?.join(".claude.json"),
    };
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    v["oauthAccount"]["emailAddress"].as_str().map(String::from)
}

pub async fn status() -> Value {
    status_from(crate::usage::credentials().await.map_err(|e| e.to_string()), email())
}

pub async fn get() -> Json<Value> {
    Json(status().await)
}

/// A run's error text, with the fix added when the CLI says it isn't logged in.
pub fn with_fix(msg: &str) -> String {
    let m = msg.to_lowercase();
    if m.contains("not logged in") || m.contains("please run /login") {
        format!("{msg}\nLoft can't log in for you. {}", steps())
    } else {
        msg.to_string()
    }
}

/// The status as chat text, for `/login`.
pub async fn text() -> String {
    let s = status().await;
    if s["logged_in"] == true {
        let who = s["account"].as_str().map_or(String::new(), |a| format!(" as {a}"));
        let plan = s["plan"].as_str().map_or(String::new(), |p| format!(" ({p} plan)"));
        let switch = if crate::hosted::on() {
            "in the Terminal tab: run `claude auth login`"
        } else if crate::api::ON_MAC {
            "from a terminal on the Mac: run `claude auth login`, or press Open Terminal in Settings › Claude login"
        } else {
            "from a terminal on this machine: run `claude auth login`"
        };
        format!("Claude is logged in{who}{plan}. To switch accounts, log in again {switch}.")
    } else {
        format!("Claude is not logged in. {}", steps())
    }
}

/// Opens Terminal on the Mac running `claude auth login`.
pub async fn open_terminal() -> ApiResult<Value> {
    if crate::hosted::on() {
        return Err(bad(HOSTED_STEPS));
    }
    if !cfg!(target_os = "macos") {
        return Err(bad("Open Terminal works on the Mac only. Run `claude auth login` in a terminal."));
    }
    let out = crate::sys::async_command("osascript")
        .args(["-e", "tell application \"Terminal\" to do script \"claude auth login\"", "-e", "tell application \"Terminal\" to activate"])
        .output()
        .await
        .map_err(|e| bad(format!("Couldn't open Terminal: {e}")))?;
    if !out.status.success() {
        return Err(bad(format!("Couldn't open Terminal: {}", String::from_utf8_lossy(&out.stderr).trim())));
    }
    Ok(Json(json!({ "ok": true })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reads_a_fake_credential_store() {
        let ok = status_from(Ok(json!({ "claudeAiOauth": { "accessToken": "t", "subscriptionType": "max", "expiresAt": 1 } })), Some("a@b.c".into()));
        assert_eq!((ok["logged_in"].clone(), ok["account"].clone(), ok["plan"].clone()), (json!(true), json!("a@b.c"), json!("max")), "an expired token still refreshes by itself");
        let none = status_from(Err("no Claude Code login found; run `claude` and log in".into()), None);
        assert_eq!((none["logged_in"].clone(), none["note"].clone()), (json!(false), json!("no Claude Code login found.")));
        assert!(none["steps"].as_str().unwrap().contains("claude auth login"));
        let api_key = status_from(Ok(json!({})), None);
        assert_eq!(api_key["logged_in"], false);
        assert!(with_fix("Not logged in · Please run /login").contains("claude auth login"));
        assert_eq!(with_fix("boom"), "boom");
    }
}
