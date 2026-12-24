//! The hub's projects: list, add, remove and reindex them.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{err, project_err};
use crate::hub::state::SharedHub;

pub(super) async fn projects(State(hub): State<SharedHub>) -> Response {
    Json(json!({ "default": hub.default_project_id(), "projects": hub.project_views() })).into_response()
}

#[derive(Deserialize)]
pub(super) struct AddProject {
    path: String,
    name: Option<String>,
}

pub(super) async fn add_project(State(hub): State<SharedHub>, Json(body): Json<AddProject>) -> Response {
    let h = hub.clone();
    // Validation touches the filesystem (canonicalize); keep it off the async workers.
    let added = tokio::task::spawn_blocking(move || h.add_project(&body.path, body.name, false)).await;
    match added {
        Ok(Ok(p)) => {
            hub.spawn_index(vec![p.clone()]);
            hub.forge.spawn_refresh(&p.id, &p.path);
            (StatusCode::CREATED, Json(hub.project_view(&p))).into_response()
        }
        Ok(Err(e)) => project_err(e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn remove_project(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    match hub.remove_project(&id) {
        Ok(v) => Json(v).into_response(),
        Err(e) => project_err(e),
    }
}

pub(super) async fn reindex_project(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    let p = match hub.listed_project(Some(&id)) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let h = hub.clone();
    let p2 = p.clone();
    match tokio::task::spawn_blocking(move || h.reindex_project(&p2)).await {
        Ok(Ok(_)) => Json(hub.project_view(&p)).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
