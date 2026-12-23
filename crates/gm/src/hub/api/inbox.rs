//! The inbox: what needs the person, and what they do about it. An agent reads what concerns the
//! branch it works on; only a person marks an item read or done, or snoozes it.

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{checkout_for, err, request_agent};
use crate::hub::inbox::{Action, State as ItemState};
use crate::hub::state::SharedHub;

#[derive(Deserialize, Default)]
pub(super) struct InboxQ {
    /// Only this project's items (and those of no project).
    project: Option<String>,
    /// open (the default), snoozed, done or all.
    state: Option<String>,
    /// The checkout asking: only what concerns its branch.
    cwd: Option<String>,
}

pub(super) async fn list(State(hub): State<SharedHub>, headers: HeaderMap, Query(q): Query<InboxQ>) -> Response {
    let want = match q.state.as_deref().unwrap_or("open") {
        "open" => Some(ItemState::Open),
        "snoozed" => Some(ItemState::Snoozed),
        "done" => Some(ItemState::Done),
        "all" => None,
        s => return err(StatusCode::BAD_REQUEST, format!("unknown state `{s}`: open, snoozed, done or all")),
    };
    let mut late = false;
    for p in hub.projects() {
        late |= super::work::current_conflicts(&hub, &p.id).await;
    }
    if late {
        let h = hub.clone();
        let _ = tokio::task::spawn_blocking(move || crate::hub::inbox::refresh(&h)).await;
    }
    let in_state = |i: &crate::hub::inbox::Item| want.is_none_or(|w| i.state() == w);
    let agent = request_agent(&headers);
    let cwd = q.cwd.as_deref().filter(|c| !c.is_empty());
    if agent.is_some() || cwd.is_some() {
        let Some(cwd) = cwd else {
            return err(
                StatusCode::FORBIDDEN,
                "the inbox is the person's: an agent reads what concerns its branch, so say where you work (cwd)",
            );
        };
        let (project, root) = match checkout_for(&hub, None, Some(cwd)) {
            Ok(x) => x,
            Err(r) => return r,
        };
        let r = root.clone();
        let branch =
            tokio::task::spawn_blocking(move || crate::git::read_trimmed(&r, &["rev-parse", "--abbrev-ref", "HEAD"]))
                .await
                .ok()
                .flatten()
                .filter(|b| b != "HEAD");
        let items = hub.inbox.list(|i| {
            in_state(i)
                && i.need.project.as_ref() == Some(&project)
                && branch.as_ref().is_some_and(|b| i.need.branches.contains(b))
        });
        let items: Vec<Value> = items.iter().map(|i| i.view()).collect();
        return Json(json!({ "project": project, "branch": branch, "items": items })).into_response();
    }
    let project = q.project.as_deref().filter(|p| !p.is_empty());
    let items =
        hub.inbox.list(|i| in_state(i) && project.is_none_or(|p| i.need.project.as_deref().is_none_or(|x| x == p)));
    let items: Vec<Value> = items.iter().map(|i| i.view()).collect();
    Json(json!({ "items": items, "counts": hub.inbox.counts() })).into_response()
}

#[derive(Deserialize)]
pub(super) struct Act {
    ids: Vec<String>,
    action: Action,
    /// For `snooze`: until when, ms since 1970.
    until: Option<u64>,
}

pub(super) async fn act(State(hub): State<SharedHub>, headers: HeaderMap, Json(b): Json<Act>) -> Response {
    if let Some(a) = request_agent(&headers) {
        return err(StatusCode::FORBIDDEN, format!("{a} can't clear the inbox: it is the person's"));
    }
    match hub.inbox.act(&b.ids, b.action, b.until) {
        Ok(items) => {
            hub.emit("inbox", &hub.inbox.counts());
            let items: Vec<Value> = items.iter().map(|i| i.view()).collect();
            Json(json!({ "items": items, "counts": hub.inbox.counts() })).into_response()
        }
        Err(e) if e.starts_with("no inbox item") => err(StatusCode::NOT_FOUND, e),
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}
