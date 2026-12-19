//! Watches: what an agent or a person waits on, their events (long-polled), and parking an
//! agent session until something needs it.

use std::time::Duration;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{ProjQ, err, project_err, request_agent};
use crate::hub::state::SharedHub;

pub(super) async fn list_watches(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let (events, seq) = hub.watches.events(0, None, q.project.as_deref(), 1000);
    let recent: Vec<_> = events.into_iter().rev().take(100).collect();
    Json(json!({ "watches": hub.watches.list(q.project.as_deref()), "events": recent, "seq": seq, "kinds": crate::hub::watches::KINDS })).into_response()
}

pub(super) async fn add_watch(
    State(hub): State<SharedHub>,
    headers: axum::http::HeaderMap,
    Json(mut n): Json<crate::hub::watches::NewWatch>,
) -> Response {
    n.agent = request_agent(&headers);
    if n.resume {
        // Park: resume the agent session last seen in that worktree when something needs it.
        if n.wake.is_some() {
            return err(StatusCode::BAD_REQUEST, "give resume or wake, not both");
        }
        let Some(wt) = n.worktree.clone() else {
            return err(StatusCode::BAD_REQUEST, "resume needs the worktree the agent works in");
        };
        let Some((session, agent)) = hub.context.session_in(std::path::Path::new(&wt)) else {
            return err(
                StatusCode::CONFLICT,
                format!(
                    "no agent session seen in {wt} yet: gittem learns sessions from its hooks (gm context install claude)"
                ),
            );
        };
        if !agent.is_empty() && agent != "Claude Code" {
            return err(
                StatusCode::BAD_REQUEST,
                format!("resume knows how to resume Claude Code sessions, not {agent}: give wake"),
            );
        }
        n.wake = Some(crate::hub::watches::resume_command(&wt, &session));
        n.events.get_or_insert_with(|| crate::hub::watches::PARK_KINDS.iter().map(|k| k.to_string()).collect());
    }
    let p = match hub.project(n.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let (head, head_branch) = (n.head.clone(), n.head_branch.clone());
    match hub.watches.add(&p.id, n) {
        Ok(w) => {
            hub.emit("watch", &w);
            if w.once {
                // A wait: what it waits for may have happened already.
                tokio::spawn(crate::hub::watches::already(hub.clone(), w.clone(), head, head_branch));
            }
            if crate::hub::watches::ready::wants(&w) {
                // Judged now, then whenever its pull request changes.
                tokio::spawn(crate::hub::watches::ready::check(hub.clone(), w.clone()));
            }
            Json(w).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn remove_watch(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    if hub.watches.remove(&id) {
        hub.emit("watch_removed", &json!({ "id": id }));
        Json(json!({ "removed": id })).into_response()
    } else {
        err(StatusCode::NOT_FOUND, format!("no watch `{id}`"))
    }
}

#[derive(Deserialize)]
pub(super) struct EventsQ {
    since: Option<u64>,
    watch: Option<String>,
    project: Option<String>,
    /// Seconds to wait for a matching event (long-poll), at most 600.
    wait: Option<u64>,
}

pub(super) async fn watch_events(State(hub): State<SharedHub>, Query(q): Query<EventsQ>) -> Response {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(q.wait.unwrap_or(0).min(600));
    let since = q.since.unwrap_or(0);
    if let Some(w) = q.watch.as_deref() {
        // Someone is waiting on it: keep it alive until a while after this poll ends.
        hub.watches.touch(w, (q.wait.unwrap_or(0).min(600) + 120) * 1000);
    }
    loop {
        // Register interest before looking, so an event between the look and the wait isn't missed.
        let notified = hub.watches.notify.notified();
        let (events, seq) = hub.watches.events(since, q.watch.as_deref(), q.project.as_deref(), 200);
        let alive = q.watch.as_deref().is_none_or(|w| hub.watches.list(None).iter().any(|x| x.id == w));
        if !events.is_empty() || tokio::time::Instant::now() >= deadline || !alive {
            let next = events.last().map(|e| e.seq).unwrap_or(seq.max(since));
            return Json(json!({ "events": events, "next": next, "watching": alive })).into_response();
        }
        let _ = tokio::time::timeout_at(deadline, notified).await;
    }
}

#[derive(Deserialize)]
pub(super) struct ReadyQ {
    project: Option<String>,
    pr: Option<u64>,
    branch: Option<String>,
}

/// Whether a pull request is ready to merge as its repository defines it, and what's left.
pub(super) async fn ready(State(hub): State<SharedHub>, Query(q): Query<ReadyQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    match crate::hub::watches::ready::verdict(&p.path, q.pr, q.branch.as_deref()).await {
        Ok(Some(v)) => Json(json!({ "title": v.title(), "detail": v.detail(), "verdict": v })).into_response(),
        Ok(None) => Json(json!({
            "title": format!("no pull request for `{}` yet", q.branch.unwrap_or_default()),
            "verdict": null,
        }))
        .into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, e),
    }
}
