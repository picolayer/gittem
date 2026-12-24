//! Keys for agents elsewhere that read code over MCP (hub/keys.rs). A person makes and revokes them.

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use super::{err, request_agent};
use crate::hub::state::SharedHub;

pub(super) async fn list(State(hub): State<SharedHub>) -> Response {
    match hub.keys.view() {
        Ok(keys) => Json(json!({ "keys": keys, "address": address(&hub) })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Where agents reach `/mcp`, as far as the hub knows.
fn address(hub: &SharedHub) -> String {
    let base = hub.keys.listen.get().map_or_else(|| hub.keys.own_address(), |a| format!("http://{a}"));
    format!("{base}/mcp")
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct New {
    name: String,
    #[serde(default)]
    projects: Vec<String>,
    /// Every project, also those added later.
    #[serde(default)]
    all_projects: bool,
}

pub(super) async fn add(State(hub): State<SharedHub>, headers: HeaderMap, Json(b): Json<New>) -> Response {
    if let Some(a) = request_agent(&headers) {
        return err(StatusCode::FORBIDDEN, format!("{a} can't make a key to this hub: a person does"));
    }
    if b.all_projects == !b.projects.is_empty() {
        return err(StatusCode::BAD_REQUEST, "say which projects the key opens, or all of them");
    }
    let mut projects = Vec::new();
    for id in &b.projects {
        match hub.project(Some(id)) {
            Ok(p) => projects.push(p),
            Err(e) => return err(StatusCode::NOT_FOUND, e.to_string()),
        }
    }
    let some: Vec<_> = projects.iter().map(|p| &**p).collect();
    match hub.keys.add(&b.name, (!b.all_projects).then_some(&some)) {
        Ok((k, secret)) => {
            hub.emit("mcp_keys", &json!({}));
            let v: Value = json!({ "id": k.id, "name": k.name, "key": secret, "address": address(&hub) });
            Json(v).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

pub(super) async fn revoke(State(hub): State<SharedHub>, headers: HeaderMap, Path(id): Path<String>) -> Response {
    if let Some(a) = request_agent(&headers) {
        return err(StatusCode::FORBIDDEN, format!("{a} can't revoke a key to this hub: a person does"));
    }
    match hub.keys.revoke(&id) {
        Ok(true) => {
            hub.emit("mcp_keys", &json!({}));
            Json(json!({ "ok": true })).into_response()
        }
        Ok(false) => err(StatusCode::BAD_REQUEST, format!("no key `{id}`")),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}
