//! A checkout's secrets, as names only (never values), and syncing a stage from its source.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};

use super::{DiagQuery, err, locate_checkout, request_agent};
use crate::hub::state::SharedHub;

/// The project's secrets as names only (never values): per stage what is on this machine and
/// where each came from, the policy agents work under, and the recent audit log.
pub(super) async fn secrets_view(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "unknown project");
    };
    match tokio::task::spawn_blocking(move || {
        use crate::secrets as s;
        // No policy in this checkout: still show what another checkout of the same repo synced
        // (the store is keyed by repo, not folder). Agents get none of it here.
        let Ok((policy, from)) = s::load_policy(&root, false) else {
            let mut stored: Vec<serde_json::Value> = std::fs::read_dir(s::dir(&root))
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| {
                    let stage = e.file_name().to_str()?.strip_suffix(".json")?.to_string();
                    let m = s::read_meta(&root, &stage)?;
                    let names: Vec<serde_json::Value> = m.names.iter().map(|(n, x)| serde_json::json!({ "name": n, "kind": x.kind, "from": x.from, "agents": false, "proxy": [], "database": false, "approval": null })).collect();
                    Some(serde_json::json!({ "stage": stage, "synced_at": m.synced_at, "names": names, "failed": m.failed, "agents": false }))
                })
                .collect();
            stored.sort_by_key(|v| std::cmp::Reverse(v["synced_at"].as_u64()));
            return serde_json::json!({ "configured": false, "keystore": s::keystore(), "stored": stored });
        };
        let agent_policy = s::load_policy(&root, true).map(|(_, f)| f).map_err(|e| e.to_string());
        let stages: Vec<String> = if policy.stages.is_empty() { vec![policy.default_stage()] } else { policy.stages.clone() };
        let stages: Vec<serde_json::Value> = stages
            .iter()
            .map(|st| {
                let m = s::read_meta(&root, st);
                let names: Vec<serde_json::Value> = m.as_ref().map(|m| m.names.iter().map(|(n, x)| serde_json::json!({ "name": n, "kind": x.kind, "from": x.from, "agents": !policy.withheld(n), "proxy": policy.proxy_hosts(n), "database": policy.is_database(n), "approval": policy.approval(n) })).collect()).unwrap_or_default();
                serde_json::json!({ "stage": st, "synced_at": m.as_ref().and_then(|m| m.synced_at), "names": names, "failed": m.as_ref().map(|m| m.failed.clone()).unwrap_or_default(), "agents": policy.agents.stages.contains(st) || (policy.agents.stages.is_empty() && *st == policy.default_stage()) })
            })
            .collect();
        let mut audit = s::read_audit(&root, 200);
        audit.reverse();
        serde_json::json!({
            "configured": true,
            "policy": from,
            "agent_policy": agent_policy.as_ref().ok(),
            "agent_policy_error": agent_policy.as_ref().err(),
            "source": policy.source,
            "default_stage": policy.default_stage(),
            "stages": stages,
            "agents": policy.agents,
            "apps": policy.apps.iter().map(|a| a.path.clone()).collect::<Vec<_>>(),
            "keystore": s::keystore(),
            "audit": audit,
        })
    })
    .await
    {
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
        return err(StatusCode::NOT_FOUND, "unknown project");
    };
    let agent = request_agent(&headers);
    let (policy, _) = match crate::secrets::load_policy(&root, agent.is_some()) {
        Ok(x) => x,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let stage = q.stage.unwrap_or_else(|| policy.default_stage());
    if stage != policy.default_stage() && !policy.stages.contains(&stage) {
        return err(StatusCode::BAD_REQUEST, format!("{stage} isn't a stage in {}", crate::secrets::POLICY_FILE));
    }
    match crate::secrets::sync(&root, &policy, std::slice::from_ref(&stage), agent).await {
        Ok(r) => Json(serde_json::json!(
            r.iter()
                .map(|r| serde_json::json!({ "stage": r.stage, "synced": r.synced, "failed": r.failed, "ms": r.ms }))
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
    let Ok(p) = hub.project(Some(&b.project)) else { return err(StatusCode::NOT_FOUND, "unknown project") };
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
/// files, with or without a hub.
pub(in crate::hub) fn watch_approvals(hub: SharedHub) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(std::time::Duration::from_secs(1));
        let mut last = Vec::new();
        loop {
            every.tick().await;
            let h = hub.clone();
            let Ok(now) = tokio::task::spawn_blocking(move || open_requests(&h)).await else { continue };
            if now != last {
                hub.emit("approvals", &serde_json::json!({}));
                last = now;
            }
        }
    });
}
