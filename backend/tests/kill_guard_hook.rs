//! `loft kill-guard` as Claude Code runs it: a Bash call's hook input on stdin, Loft's URL in the environment.

use std::io::Write;
use std::process::{Command, Stdio};

const STORAGE: &str = "/nowhere/dev/loft/agent-local-storage";

/// The hook's exit code and stdout for `command` run in `cwd`, with Loft at `url`.
fn hook(command: &str, cwd: &str, url: &str) -> (i32, String) {
    let input = serde_json::json!({ "tool_name": "Bash", "cwd": cwd, "tool_input": { "command": command } }).to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_loft"))
        .arg("kill-guard")
        .env("LOFT_GUARD_URL", url)
        .env("GIT_CEILING_DIRECTORIES", STORAGE)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    (out.status.code().unwrap_or(-1), String::from_utf8_lossy(&out.stdout).into_owned())
}

/// When Loft doesn't answer, a command it would have asked about has Claude Code ask instead of running.
#[cfg(unix)]
#[test]
fn when_loft_does_not_answer_the_hook_asks() {
    // A port nothing listens on.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let url = format!("http://127.0.0.1:{port}/guard/agent");
    let clone = format!("{STORAGE}/abc/loft");
    let nested = format!("{}true{}; sudo kill -9 1", "echo $(".repeat(9), ")".repeat(9));
    for (command, cwd) in [("git reset --hard", "/nowhere/dev/loft"), ("cd ~/dev/lo*/ && git reset --hard", clone.as_str()), (nested.as_str(), clone.as_str())] {
        let (code, stdout) = hook(command, cwd, &url);
        assert_eq!(code, 0, "{command}");
        let v: serde_json::Value = serde_json::from_str(&stdout).unwrap_or_else(|_| panic!("no answer for {command}: {stdout:?}"));
        assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "ask", "{command}");
        assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    }
    // A command Loft has nothing to ask about runs as before, with no answer.
    assert_eq!(hook("git status", "/nowhere/dev/loft", &url), (0, String::new()));
    assert_eq!(hook("git reset --hard", &clone, &url), (0, String::new()));
}
