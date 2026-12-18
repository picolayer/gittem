//! The checkout the agent runs in: its root, the paths it changed, and the branch a team message
//! or a watch is about.

use std::time::Duration;

use serde_json::{Value, json};

/// The agent's checkout (git top level of the working directory).
pub(super) fn local_root() -> Option<std::path::PathBuf> {
    static ROOT: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        let dir = std::env::current_dir().ok()?;
        let o = crate::git::read_command(&dir).args(["rev-parse", "--show-toplevel"]).output().ok()?;
        o.status.success().then(|| std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
    })
    .clone()
}

/// Who is writing: this agent (from its environment) on the branch checked out here.
pub(super) fn team_actor(mut body: Value) -> Value {
    let agent = if std::env::var_os("CLAUDECODE").is_some() {
        "Claude Code"
    } else if std::env::vars().any(|(k, _)| k.starts_with("CODEX_")) {
        "Codex"
    } else if std::env::var_os("CURSOR_TRACE_ID").is_some() {
        "Cursor"
    } else {
        "agent"
    };
    body["agent"] = json!(agent);
    if let Ok(dir) = std::env::current_dir() {
        let br = crate::git::read_command(&dir)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        if let Some(b) = br.filter(|b| b != "HEAD") {
            body["branch"] = json!(b);
        }
    }
    body
}

/// Paths changed in the checkout here (working tree and commits ahead of origin's default branch).
pub(super) fn my_changed_paths() -> String {
    // Several tools ask within one agent step; git status on a large repo takes ~100 ms.
    static LAST: std::sync::Mutex<Option<(std::time::Instant, String)>> = std::sync::Mutex::new(None);
    if let Some((at, v)) = LAST.lock().unwrap().as_ref()
        && at.elapsed() < Duration::from_secs(3)
    {
        return v.clone();
    }
    let v = changed_paths_now();
    *LAST.lock().unwrap() = Some((std::time::Instant::now(), v.clone()));
    v
}

fn changed_paths_now() -> String {
    let Ok(dir) = std::env::current_dir() else { return String::new() };
    let git = |a: &[&str]| {
        crate::git::read_command(&dir)
            .args(a)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default()
    };
    let mut paths: Vec<String> = git(&["status", "--porcelain"])
        .lines()
        .filter_map(|l| l.get(3..))
        .map(|p| p.rsplit(" -> ").next().unwrap_or(p).trim_matches('"').to_string())
        .collect();
    let base = git(&["merge-base", "HEAD", "origin/HEAD"]);
    if !base.trim().is_empty() {
        paths.extend(git(&["diff", "--name-only", base.trim(), "HEAD"]).lines().map(String::from));
    }
    paths.sort();
    paths.dedup();
    paths.truncate(200);
    paths.join(",")
}

/// A watch request from tool arguments; with no target, the branch checked out here.
pub(super) fn watch_body(args: &Value, once: bool) -> Value {
    let mut b = json!({});
    for k in ["pr", "branch", "worktree", "events", "wake", "hours", "label", "project", "resume"] {
        if !args[k].is_null() && args[k] != json!("") {
            b[k] = args[k].clone();
        }
    }
    b["once"] = json!(once || args["once"].as_bool() == Some(true));
    if (b["pr"].is_null() && b["branch"].is_null() && b["worktree"].is_null()
        || (args["resume"].as_bool() == Some(true) && b["worktree"].is_null()))
        && let Ok(dir) = std::env::current_dir()
    {
        let git = |a: &[&str]| {
            crate::git::read_command(&dir)
                .args(a)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        if let Some(br) = git(&["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD") {
            b["branch"] = json!(br);
        }
        if let Some(top) = git(&["rev-parse", "--show-toplevel"]) {
            b["worktree"] = json!(top);
        }
    }
    if b["label"].is_null() {
        b["label"] = json!("agent (MCP)");
    }
    b
}
