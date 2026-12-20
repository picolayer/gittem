//! Resources a shell command needs (spec §7.12). Before an agent's command runs, the hub makes
//! sure of each: it holds the session's lease, and starts what isn't running. A command whose
//! resource is still starting is refused, with the command that waits for it. After the command,
//! the hub reads what it started in the resource, so gittem knows that's the agents'.

use std::time::Duration;

use serde_json::{Value, json};

use super::{Dialect, post};

/// The shell command of a tool call, for the tools that run one.
pub(super) fn shell_command(v: &Value) -> Option<String> {
    let tool = v["tool_name"].as_str()?;
    if !matches!(tool, "Bash" | "run_shell_command") {
        return None;
    }
    match &v["tool_input"]["command"] {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        _ => None,
    }
}

/// How long to wait for a resource to be ready, within each agent's hook timeout (Claude Code's is
/// 5 s; the request gets 1 s more than the wait).
fn wait_ms(d: Dialect) -> u64 {
    match d {
        Dialect::Claude => 3_000,
        _ => 7_000,
    }
}

fn needs(cmd: &str) -> Vec<crate::resources::Need> {
    let cfg = crate::resources::load_config(&crate::sysdetect::gittem_dir()).unwrap_or_default();
    crate::resources::needs(cmd, &cfg)
}

/// Before the command: a refusal while what it needs is still starting, and what to tell the agent.
pub(super) async fn before(hub: &str, token: &str, d: Dialect, v: &Value, cmd: &str) -> (Option<String>, Vec<String>) {
    let (mut deny, mut notes) = (None, Vec::new());
    for n in needs(cmd) {
        let wait = if n.wait { wait_ms(d) } else { 0 };
        let body = json!({ "session": v["session_id"], "agent": d.name(), "cwd": v["cwd"], "wait_ms": wait });
        let path = format!("/api/resources/{}/need", crate::text::urlencode(&n.name));
        let Some(r) = post(hub, token, &path, &body, Duration::from_millis(wait + 1_000)).await else { continue };
        let text = r["text"].as_str().unwrap_or("").to_string();
        // `gm resources need` waits itself: nothing to add.
        if r["known"] != true || !n.wait || text.is_empty() {
            continue;
        }
        if r["starting"] == true && deny.is_none() {
            deny = Some(text);
        } else {
            notes.push(text);
        }
    }
    (deny, notes)
}

/// After the command: the hub reads what it started.
pub(super) async fn after(hub: &str, token: &str, v: &Value, cmd: &str) {
    let Some(session) = v["session_id"].as_str().filter(|s| !s.is_empty()) else { return };
    for n in needs(cmd).into_iter().filter(|n| n.wait) {
        let path = format!("/api/resources/{}/ran", crate::text::urlencode(&n.name));
        let _ = post(hub, token, &path, &json!({ "session": session }), Duration::from_secs(1)).await;
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::shell_command;

    #[test]
    fn reads_the_command_of_each_agents_shell_tool() {
        let claude = json!({ "tool_name": "Bash", "tool_input": { "command": "docker compose up -d" } });
        assert_eq!(shell_command(&claude).as_deref(), Some("docker compose up -d"));
        let codex = json!({ "tool_name": "Bash", "tool_input": { "command": ["docker", "ps"] } });
        assert_eq!(shell_command(&codex).as_deref(), Some("docker ps"));
        let gemini = json!({ "tool_name": "run_shell_command", "tool_input": { "command": "kind get clusters" } });
        assert_eq!(shell_command(&gemini).as_deref(), Some("kind get clusters"));
        let read = json!({ "tool_name": "Read", "tool_input": { "file_path": "docker-compose.yml" } });
        assert_eq!(shell_command(&read), None);
    }
}
