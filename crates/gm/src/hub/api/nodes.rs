//! Nodes and the jobs they run: the node WebSocket, and creating, watching and cancelling jobs.

use std::time::Duration;

use axum::{
    Json,
    extract::{
        Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::code::index_for;
use super::{err, request_agent};
use crate::hub::state::SharedHub;
use crate::protocol::{HubMsg, NodeMsg};

pub(super) async fn nodes(State(hub): State<SharedHub>) -> Response {
    Json(hub.nodes()).into_response()
}

/// Forget a node that is gone for good.
pub(super) async fn remove_node(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    let known = hub.nodes().iter().any(|n| n.id == id);
    match hub.remove_node(&id) {
        Ok(n) => Json(n).into_response(),
        Err(e) => err(if known { StatusCode::CONFLICT } else { StatusCode::NOT_FOUND }, e),
    }
}

// ---- node websocket ----

pub(super) async fn node_connect(State(hub): State<SharedHub>, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| handle_node(hub, socket))
}

async fn handle_node(hub: SharedHub, socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    // First message must be Hello.
    let hello = loop {
        match stream.next().await {
            Some(Ok(Message::Text(t))) => match serde_json::from_str::<NodeMsg>(t.as_str()) {
                Ok(NodeMsg::Hello(h)) => break h,
                _ => return,
            },
            Some(Ok(_)) => continue,
            _ => return,
        }
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<HubMsg>();
    let name = hello.name.clone();
    let (node_id, conn) = hub.node_connected(hello, tx.clone());
    tracing::info!("node connected: {name} ({node_id})");
    let _ = tx.send(HubMsg::Welcome { node_id: node_id.clone() });

    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let Ok(text) = serde_json::to_string(&msg) else { continue };
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    loop {
        // Nodes heartbeat every 2 s; 15 s of silence means the node is gone.
        let next = tokio::time::timeout(Duration::from_secs(15), stream.next()).await;
        let Ok(Some(Ok(msg))) = next else { break };
        let Message::Text(t) = msg else {
            if matches!(msg, Message::Close(_)) {
                break;
            }
            continue;
        };
        match serde_json::from_str::<NodeMsg>(t.as_str()) {
            Ok(NodeMsg::Heartbeat(m)) => hub.node_heartbeat(&node_id, m),
            Ok(NodeMsg::JobStarted { job_id }) => hub.job_started(&job_id),
            Ok(NodeMsg::JobLog { job_id, stream, text }) => hub.job_log(&job_id, &stream, &text),
            Ok(NodeMsg::JobDone { job_id, exit_code, cancelled }) => {
                let msg = match (cancelled, exit_code) {
                    (true, _) => "cancelled".to_string(),
                    (_, Some(c)) => format!("exited with code {c}"),
                    (_, None) => "terminated by signal".to_string(),
                };
                hub.job_log(&job_id, "system", &msg);
                hub.job_finished(&job_id, exit_code, cancelled);
            }
            Ok(NodeMsg::Hello(_)) => {}
            Err(e) => tracing::warn!("bad message from {node_id}: {e}"),
        }
    }
    writer.abort();
    hub.node_disconnected(&node_id, conn);
    tracing::info!("node disconnected: {node_id}");
}

// ---- jobs ----

pub(super) async fn jobs(State(hub): State<SharedHub>) -> Response {
    Json(hub.jobs()).into_response()
}

#[derive(Deserialize)]
pub(super) struct CreateJob {
    #[serde(default)]
    command: String,
    /// Run only the tests the project's change affects: `true`, or `{base, depth}`. `command`
    /// is then an optional template with `{tests}` for the selected paths.
    #[serde(default)]
    affected: Option<Value>,
    #[serde(default)]
    node: String,
    sync: Option<bool>,
    project: Option<String>,
    /// Run the command with this stage's secrets.
    #[serde(default)]
    stage: Option<String>,
}

pub(super) async fn create_job(
    State(hub): State<SharedHub>,
    headers: axum::http::HeaderMap,
    Json(body): Json<CreateJob>,
) -> Response {
    let project = body.project.as_deref().filter(|p| !p.is_empty());
    let mut command = body.command;
    let mut selection = None;
    if let Some(a) = body.affected.as_ref().filter(|a| !matches!(a, Value::Bool(false) | Value::Null)) {
        let (p, idx) = match index_for(&hub, project) {
            Ok(x) => x,
            Err(r) => return r,
        };
        let base = a.get("base").and_then(Value::as_str).map(String::from);
        let depth = a.get("depth").and_then(Value::as_u64).unwrap_or(0) as usize;
        let template = command.clone();
        let planned = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let req = crate::impact::Request {
                base: base.as_deref(),
                configured_base: None,
                rev: None,
                depth,
                sources_only: false,
                mentions: true,
                exact_base: false,
                tree_index: false,
            };
            let report = crate::impact::analyze(&p.path, &idx, &req)?;
            let run = report.runnable_tests(&p.path);
            Ok((report.test_command(&p.path, Some(template.as_str())), report.selection(&run)))
        })
        .await;
        match planned {
            Ok(Ok((Some(cmd), sel))) => {
                command = cmd;
                selection = Some(sel);
            }
            Ok(Ok((None, sel))) => {
                return Json(
                    json!({ "skipped": true, "reason": "no tests are affected by the change", "selection": sel }),
                )
                .into_response();
            }
            Ok(Err(e)) => return err(StatusCode::BAD_REQUEST, e.to_string()),
            Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    }
    if command.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "command is empty");
    }
    let who = crate::hub::state::JobWho {
        agent: request_agent(&headers),
        stage: body.stage.filter(|s| !s.trim().is_empty()),
    };
    match hub.create_job(command, &body.node, body.sync, project, selection, who) {
        Ok(j) => Json(j).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
pub(super) struct JobQ {
    /// Long-poll: hold the request up to this many seconds (max 60) until the job finishes.
    wait: Option<u64>,
}

fn job_done(status: &str) -> bool {
    matches!(status, "succeeded" | "failed" | "cancelled")
}

pub(super) async fn job(State(hub): State<SharedHub>, Path(id): Path<String>, Query(q): Query<JobQ>) -> Response {
    if let Some(secs) = q.wait.filter(|s| *s > 0) {
        // Subscribe before checking, so a finish between the check and the wait isn't missed.
        let mut rx = hub.events.subscribe();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(secs.min(60));
        loop {
            match hub.job(&id) {
                Some((j, _)) if !job_done(&j.status) => {}
                _ => break,
            }
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Err(_) => break,
                Ok(Ok(ev)) if ev.name == "job" && ev.data["id"].as_str() == Some(id.as_str()) => {}
                Ok(Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(_)) => break,
            }
        }
    }
    match hub.job(&id) {
        Some((job, logs)) => Json(json!({ "job": job, "logs": logs })).into_response(),
        None => err(StatusCode::NOT_FOUND, "no such job"),
    }
}

pub(super) async fn cancel_job(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    match hub.cancel_job(&id) {
        Some(j) => Json(j).into_response(),
        None => err(StatusCode::NOT_FOUND, "no such job"),
    }
}
