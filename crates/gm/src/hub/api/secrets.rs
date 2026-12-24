//! A checkout's secrets, as names only (never values), and syncing a stage from its source.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};

use super::{DiagQuery, err, locate_checkout, no_checkout, project_err, request_agent};
use crate::hub::outside::Outside;
use crate::hub::state::SharedHub;

/// The project's secrets as names only (never values): per stage what is on this machine and
/// where each came from, what agents get under the policy they work under, and the recent audit log.
pub(super) async fn secrets_view(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    match tokio::task::spawn_blocking(move || crate::secrets::view(&root)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(serde::Deserialize)]
pub(super) struct SecretsSyncQuery {
    path: Option<String>,
    project: Option<String>,
    stage: Option<String>,
}

/// Sync a stage from the source now: for the person at the GUI, or for an agent under the
/// reviewed policy.
pub(super) async fn secrets_sync(
    State(hub): State<SharedHub>,
    headers: HeaderMap,
    Query(q): Query<SecretsSyncQuery>,
) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let agent = request_agent(&headers);
    let (policy, _) = match crate::secrets::load_policy(&root, agent.is_some()) {
        Ok(x) => x,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let stage = q.stage.unwrap_or_else(|| policy.default_stage());
    if stage != policy.default_stage() && !policy.stages.contains(&stage) {
        return err(StatusCode::BAD_REQUEST, format!("{stage} isn't a stage in {}", crate::secrets::POLICY));
    }
    match crate::secrets::sync(&root, &policy, std::slice::from_ref(&stage), agent).await {
        Ok(r) => Json(serde_json::json!(
            r.iter()
                .map(|r| {
                    let failed: Vec<&String> = r.failed.iter().map(|f| &f.0).chain(&r.no_text).collect();
                    let error = r.failed.first().map(|f| &f.1);
                    serde_json::json!({
                        "stage": r.stage, "synced": r.synced, "failed": failed, "error": error, "kept": r.kept, "ms": r.ms,
                    })
                })
                .collect::<Vec<_>>()
        ))
        .into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

/// Agents' requests to use a secret that a person hasn't answered, and the approvals in force,
/// over all projects.
pub(super) async fn approvals(State(hub): State<SharedHub>) -> Response {
    match tokio::task::spawn_blocking(move || open_requests(&hub)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Projects that are checkouts of one repository share its requests: each is listed once.
pub(in crate::hub) fn open_requests(hub: &SharedHub) -> Vec<serde_json::Value> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for p in hub.projects() {
        for r in crate::secrets::requests(&p.path) {
            if (r.waiting() || r.active()) && seen.insert(r.id.clone()) {
                let (waiting, r) = (r.waiting(), r.shown());
                out.push(serde_json::json!({
                    "id": r.id, "project": p.id, "at": r.at, "who": r.who, "stage": r.stage, "names": r.names,
                    "every": r.every, "command": r.command, "folder": r.folder, "tool": r.tool, "waiting": waiting,
                }));
            }
        }
    }
    out
}

#[derive(serde::Deserialize)]
pub(super) struct Answer {
    project: String,
    approve: bool,
}

pub(super) async fn approve(
    State(hub): State<SharedHub>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Answer>,
) -> Response {
    if let Some(a) = request_agent(&headers) {
        return err(StatusCode::FORBIDDEN, format!("{a} can't approve secrets: a person does"));
    }
    let p = match hub.project(Some(&b.project)) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    match tokio::task::spawn_blocking(move || crate::secrets::decide(&p.path, &id, b.approve)).await {
        Ok(Ok(_)) => {
            hub.emit("approvals", &serde_json::json!({}));
            Json(serde_json::json!({ "ok": true })).into_response()
        }
        Ok(Err(e)) => err(StatusCode::CONFLICT, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Tell the GUI when an agent asks for a secret or a request ends. `gm run` writes requests as
/// files, with or without a hub, and [`Outside`] looks at the others like that.
pub(in crate::hub) fn watch_approvals(hub: SharedHub) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(1));
        let mut last = Vec::new();
        let outside = std::sync::Arc::new(std::sync::Mutex::new(Outside::default()));
        loop {
            every.tick().await;
            let (h, o) = (hub.clone(), outside.clone());
            let look = move || {
                o.lock().unwrap_or_else(|e| e.into_inner()).look(&h);
                open_requests(&h)
            };
            let Ok(now) = tokio::task::spawn_blocking(look).await else { continue };
            if now != last {
                hub.emit("approvals", &serde_json::json!({}));
                last = now;
            }
        }
    });
}
