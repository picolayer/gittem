//! Folding the team's log: the board of tasks and who holds them, path leases, and whether a
//! message is addressed to a reader.

use std::collections::{HashMap, HashSet};

use serde::Serialize;
use serde_json::{Value, json};

use super::{Actor, Identity, TeamEvent};

#[derive(Debug, Clone, Serialize)]
pub struct Task {
    pub id: String,
    pub repo: Option<String>,
    pub title: String,
    pub text: String,
    pub paths: Vec<String>,
    pub by: Actor,
    pub by_hub: String,
    pub at: u64,
    pub status: String,
    /// Who holds it: the winning claim.
    pub claimed_by: Option<Actor>,
    pub claimed_hub: Option<String>,
    pub claimed_at: Option<u64>,
    /// The event of the winning claim.
    pub claim: Option<String>,
    /// Claims that lost the race (they arrived after the winner on every hub).
    pub lost_claims: Vec<Actor>,
    pub updated_at: u64,
    pub notes: Vec<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Lease {
    pub id: String,
    pub repo: Option<String>,
    pub paths: Vec<String>,
    pub by: Actor,
    pub hub: String,
    pub mine: bool,
    pub text: String,
    pub at: u64,
    pub expires_at: u64,
}

pub fn board(events: &[TeamEvent]) -> Vec<Task> {
    let mut tasks: Vec<Task> = Vec::new();
    let mut ix: HashMap<String, usize> = HashMap::new();
    for e in events {
        match e.kind.as_str() {
            "task" => {
                ix.insert(e.id.clone(), tasks.len());
                tasks.push(Task {
                    id: e.id.clone(),
                    repo: e.repo.clone(),
                    title: e.title.clone().unwrap_or_else(|| e.text.lines().next().unwrap_or("").to_string()),
                    text: e.text.clone(),
                    paths: e.paths.clone(),
                    by: e.from.clone(),
                    by_hub: e.author.clone(),
                    at: e.at,
                    status: "open".into(),
                    claimed_by: None,
                    claimed_hub: None,
                    claimed_at: None,
                    claim: None,
                    lost_claims: vec![],
                    updated_at: e.at,
                    notes: vec![],
                });
            }
            "claim" => {
                let Some(t) = e.re.as_ref().and_then(|r| ix.get(r)).map(|&i| &mut tasks[i]) else { continue };
                if t.claimed_by.is_none() && t.status != "done" {
                    t.claimed_by = Some(e.from.clone());
                    t.claimed_hub = Some(e.author.clone());
                    t.claimed_at = Some(e.at);
                    t.claim = Some(e.id.clone());
                    t.status = "doing".into();
                } else if t.claimed_by.as_ref() != Some(&e.from) {
                    t.lost_claims.push(e.from.clone());
                }
                t.updated_at = e.at;
            }
            "update" => {
                let Some(t) = e.re.as_ref().and_then(|r| ix.get(r)).map(|&i| &mut tasks[i]) else { continue };
                // The holder or the creator may move a task; anyone may comment.
                let allowed = t.claimed_hub.as_deref() == Some(e.author.as_str()) || t.by_hub == e.author;
                if let Some(s) = e.status.as_deref().filter(|_| allowed) {
                    t.status = s.to_string();
                    if s == "open" {
                        t.claimed_by = None;
                        t.claimed_hub = None;
                        t.claimed_at = None;
                        t.claim = None;
                    }
                }
                if !e.text.is_empty() {
                    t.notes.push(json!({ "by": e.from, "at": e.at, "text": e.text, "status": e.status }));
                }
                t.updated_at = e.at;
            }
            _ => {}
        }
    }
    tasks
}

pub fn leases(events: &[TeamEvent], me: &str, now: u64) -> Vec<Lease> {
    let released: HashSet<&str> =
        events.iter().filter(|e| e.kind == "release").filter_map(|e| e.re.as_deref()).collect();
    events
        .iter()
        .filter(|e| e.kind == "lease" && !released.contains(e.id.as_str()) && e.expires_at.unwrap_or(0) > now)
        .map(|e| Lease {
            id: e.id.clone(),
            repo: e.repo.clone(),
            paths: e.paths.clone(),
            by: e.from.clone(),
            hub: e.author.clone(),
            mine: e.author == me,
            text: e.text.clone(),
            at: e.at,
            expires_at: e.expires_at.unwrap_or(0),
        })
        .collect()
}

/// The branch a message names, unless it was written there.
pub(super) fn local_to(e: &TeamEvent) -> Option<&str> {
    let to = e.to.as_deref()?.strip_prefix("branch:")?;
    (e.kind == "msg" && e.from.branch.as_deref() != Some(to)).then_some(to)
}

/// Does `path` fall under `pat` (a path, a folder, or a glob)?
pub fn path_matches(pat: &str, path: &str) -> bool {
    let pat = pat.trim_start_matches("./").trim_end_matches('/');
    if pat.contains(['*', '?', '[']) {
        return globset::Glob::new(pat).map(|g| g.compile_matcher().is_match(path)).unwrap_or(false);
    }
    path == pat || path.starts_with(&format!("{pat}/"))
}

/// Is a message for this reader? `branches` are the reader's own branches (empty: the person).
pub(super) fn addressed(e: &TeamEvent, me: &Identity, branches: &[String]) -> bool {
    if e.author == me.id && e.kind == "msg" {
        // Written on this hub: it reaches the agent of another branch it names.
        return local_to(e).is_some_and(|b| branches.iter().any(|x| x == b));
    }
    match e.to.as_deref() {
        None | Some("all") => true,
        Some(t) => {
            if let Some(u) = t.strip_prefix("user:") {
                return u.eq_ignore_ascii_case(&me.user) || u == me.short();
            }
            if let Some(b) = t.strip_prefix("branch:") {
                return branches.is_empty() || branches.iter().any(|x| x == b);
            }
            false
        }
    }
}
