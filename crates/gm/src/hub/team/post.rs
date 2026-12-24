//! Local actions: this hub's person or agents post a message, a task, a claim, an update, a
//! lease or a release to the team's log.

use serde::Deserialize;
use serde_json::json;

use super::sync::{nobody, wake_here};
use super::{Actor, TeamEvent, signed};
use crate::hub::state::SharedHub;
use crate::sysdetect::now_ms;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Post {
    pub kind: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub re: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    /// lease: minutes (default 60, max 24 h).
    #[serde(default)]
    pub minutes: Option<u64>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
}

/// Post it. For a message that may reach nobody, also why.
pub fn post(hub: &SharedHub, p: Post) -> Result<(TeamEvent, Option<String>), String> {
    let t = &hub.team;
    if !matches!(p.kind.as_str(), "msg" | "task" | "claim" | "update" | "lease" | "release") {
        return Err("kind must be msg, task, claim, update, lease or release".into());
    }
    if matches!(p.kind.as_str(), "msg" | "task")
        && p.text.trim().is_empty()
        && p.title.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err("text is required".into());
    }
    if matches!(p.kind.as_str(), "claim" | "update" | "release") && p.re.is_none() {
        return Err("re (the task or lease id) is required".into());
    }
    if p.kind == "lease" && p.paths.is_empty() {
        return Err("paths are required for a lease".into());
    }
    if p.text.len() > 8000 {
        return Err("text is too long (8000 bytes max)".into());
    }
    if let Some(s) = &p.status
        && !matches!(s.as_str(), "open" | "doing" | "blocked" | "done")
    {
        return Err("status must be open, doing, blocked or done".into());
    }
    let project = hub.project(p.project.as_deref()).ok();
    let repo = project.as_ref().and_then(|pr| t.repo_of(pr));
    let e = TeamEvent {
        id: String::new(),
        author: String::new(),
        seq: 0,
        lamport: 0,
        at: 0,
        kind: p.kind.clone(),
        repo,
        from: Actor { user: t.me.user.clone(), agent: p.agent, branch: p.branch },
        to: if p.kind == "msg" { Some(p.to.unwrap_or_else(|| "all".into())) } else { None },
        re: p.re,
        title: p.title,
        text: p.text,
        status: p.status,
        paths: p.paths,
        expires_at: (p.kind == "lease").then(|| now_ms() + p.minutes.unwrap_or(60).clamp(1, 24 * 60) * 60_000),
        sig: String::new(),
    };
    let e = t.append_local(e);
    t.bump();
    let mut note = None;
    if let (Some(pr), Some(to)) = (&project, e.to.as_deref()) {
        note = nobody(hub, pr, e.repo.as_deref(), to);
        wake_here(hub, pr, &e);
    }
    hub.emit("team", &json!({ "event": e.id }));
    // Tell teammates to pull now.
    let peers = t.peers.lock().unwrap().clone();
    for peer in peers {
        let hub = hub.clone();
        tokio::spawn(async move {
            let _ = signed(&hub.team, reqwest::Method::POST, &peer.id, &peer.url, "/team/nudge", None).await;
        });
    }
    Ok((e, note))
}
