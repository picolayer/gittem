//! The context engine's routes: answers to agents' hooks and their ledger, a checkout's notes,
//! why code is like it is, and edits by symbol.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{err, request_agent};
use crate::hub::state::SharedHub;

pub(super) async fn notes_get(
    State(hub): State<SharedHub>,
    Query(q): Query<crate::hub::context::NotesRequest>,
) -> Response {
    match tokio::task::spawn_blocking(move || crate::hub::context::notes_list(&hub, &q)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn why_get(
    State(hub): State<SharedHub>,
    Query(q): Query<crate::hub::context::NotesRequest>,
) -> Response {
    match tokio::task::spawn_blocking(move || crate::hub::context::why(&hub, &q)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn edit_post(State(hub): State<SharedHub>, Json(q): Json<crate::hub::edit::EditRequest>) -> Response {
    match tokio::task::spawn_blocking(move || crate::hub::edit::edit(&hub, &q)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn notes_post(
    State(hub): State<SharedHub>,
    headers: axum::http::HeaderMap,
    Json(q): Json<crate::hub::context::NotesRequest>,
) -> Response {
    let agent = request_agent(&headers);
    match tokio::task::spawn_blocking(move || crate::hub::context::notes_add(&hub, &q, agent)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn notes_check(
    State(hub): State<SharedHub>,
    Json(q): Json<crate::hub::context::CheckRequest>,
) -> Response {
    match tokio::task::spawn_blocking(move || crate::hub::context::notes_check(&hub, &q)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn context_answer(
    State(hub): State<SharedHub>,
    Json(req): Json<crate::hub::context::Request>,
) -> Response {
    match tokio::task::spawn_blocking(move || {
        let mut a = crate::hub::context::answer(&hub, &req);
        // Each hook call keeps the session's resource leases going; one after an idle spell gets
        // back what gittem stopped meanwhile (not at a stop: the agent is done for now).
        if let Some(s) = req.session.as_deref().filter(|s| !s.is_empty()) {
            let (notes, again) = hub.resources.touch(s, req.moment != "stop");
            for name in again {
                let h = hub.clone();
                let who = crate::resources::Who {
                    owner: s.to_string(),
                    agent: req.agent.clone(),
                    project: a.project.clone(),
                    cwd: req.cwd.clone(),
                };
                std::thread::spawn(move || {
                    h.resources.need(&name, &who, std::time::Duration::ZERO, true);
                    h.emit("resources", &serde_json::json!({ "name": name }));
                });
            }
            if !notes.is_empty() {
                let rest = std::mem::take(&mut a.text);
                a.text = notes.join("\n");
                if !rest.is_empty() {
                    a.text = format!("{}\n\n{rest}", a.text);
                }
            }
        }
        a
    })
    .await
    {
        Ok(a) => Json(a).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct LedgerQ {
    session: Option<String>,
    limit: Option<usize>,
}

pub(super) async fn context_ledger(State(hub): State<SharedHub>, Query(q): Query<LedgerQ>) -> Response {
    Json(json!({ "entries": hub.context.ledger(q.session.as_deref(), q.limit.unwrap_or(100).clamp(1, 2000)) }))
        .into_response()
}
