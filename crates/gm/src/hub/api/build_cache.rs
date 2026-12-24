//! The compile and package caches a project's tools have, and turning gittem's on or off
//! (`gm cache builds`, `on`, `off`).

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{DiagQuery, err, locate_checkout, no_checkout};
use crate::build_cache::{cli, detect};
use crate::hub::state::SharedHub;

pub(super) async fn build_caches(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    match tokio::task::spawn_blocking(move || detect::report(&root)).await {
        Ok(r) => {
            let text = cli::text(&r);
            Json(json!({ "caches": r.caches, "config_error": r.config_error, "config_file": r.config_file, "text": text }))
                .into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct SwitchBody {
    tool: String,
    on: bool,
    size: Option<String>,
}

pub(super) async fn switch_build_cache(
    State(hub): State<SharedHub>,
    Query(q): Query<DiagQuery>,
    Json(b): Json<SwitchBody>,
) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    match tokio::task::spawn_blocking(move || cli::switch(&root, Some(&b.tool), b.on, b.size)).await {
        Ok(Ok(text)) => {
            hub.emit("resources", &json!({}));
            Json(json!({ "text": text })).into_response()
        }
        Ok(Err(e)) => err(StatusCode::CONFLICT, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
