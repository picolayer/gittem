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

pub(super) async fn context_answer(
    State(hub): State<SharedHub>,
    Json(req): Json<crate::hub::context::Request>,
) -> Response {
    match tokio::task::spawn_blocking(move || crate::hub::context::answer(&hub, &req)).await {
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
