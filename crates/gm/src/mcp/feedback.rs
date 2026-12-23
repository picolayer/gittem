//! The `feedback` tool: a report, with the session's last tool calls.

use serde_json::{Value, json};

use super::Client;

/// Keep that a tool was called and what on: a name or a path, never text or an answer.
pub(super) fn remember(c: &Client, tool: &str, args: &Value, failed: bool) {
    if tool == "feedback" {
        return;
    }
    let on = ["name", "symbol", "anchor", "path", "action", "moment"].iter().find_map(|k| args[*k].as_str());
    let on = on.map(|s| s.chars().take(100).collect::<String>());
    let mut calls = c.calls.lock().unwrap();
    calls.push_back(json!({ "at": crate::sysdetect::now_ms(), "tool": tool, "on": on, "failed": failed }));
    if calls.len() > 5 {
        calls.pop_front();
    }
}

pub(super) async fn feedback(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let action = args["action"].as_str().unwrap_or("report");
    match action {
        "report" => {}
        "list" => {
            let here = std::env::current_dir().map(|d| d.display().to_string()).unwrap_or_default();
            let v = c.get(&format!("/feedback?cwd={}", super::urlencode(&here))).await?;
            return Ok(json!(crate::feedback_cli::render(&v, "open", crate::feedback_cli::FOR_AGENTS)));
        }
        "done" | "reopen" => {
            let ids = args["ids"].as_array().filter(|i| !i.is_empty());
            let ids = ids.ok_or_else(|| anyhow::anyhow!("feedback {action} needs `ids`, from action `list`"))?;
            c.post("/feedback/done", json!({ "ids": ids, "done": action == "done" })).await?;
            return Ok(json!(format!("{} {}.", ids.len(), if action == "done" { "done" } else { "open again" })));
        }
        a => anyhow::bail!("feedback has no action `{a}`: report, list, done or reopen"),
    }
    let kinds = ["bug", "request", "irrelevant", "wrong", "helpful"];
    anyhow::ensure!(
        args["kind"].as_str().is_some_and(|k| kinds.contains(&k))
            && args["text"].as_str().is_some_and(|t| !t.trim().is_empty()),
        "feedback needs `kind` (bug, request, irrelevant, wrong or helpful) and `text`, a sentence"
    );
    let calls: Vec<Value> = c.calls.lock().unwrap().iter().cloned().collect();
    let mut body = crate::feedback_cli::body(args["kind"].clone(), args["text"].as_str().unwrap_or(""));
    body["about"] = args["about"].clone();
    body["calls"] = json!(calls);
    let v = c.post("/feedback", body).await?;
    Ok(v["answer"].clone())
}
