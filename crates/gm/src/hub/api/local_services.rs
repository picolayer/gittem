//! A checkout's local services (`gittem.toml`): their state, start, stop and restart,
//! and their output.

use std::time::Duration;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{DiagQuery, err, locate_checkout, no_checkout, request_agent};
use crate::hub::projects::ProjectError;
use crate::hub::state::SharedHub;

/// The checkout's local services (`gittem.toml`) and their state.
pub(super) async fn local_services(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let (defs, error) = match crate::hub::procs::load(&root) {
        Ok(d) => (d, None),
        Err(e) => (Default::default(), Some(e)),
    };
    let services: Vec<Value> =
        defs.iter().map(|(n, d)| json!({ "name": n, "def": d, "status": hub.procs.status(&root, n, d) })).collect();
    // Running, or failed, elsewhere: the same project's other checkouts.
    let here = root.display().to_string();
    let elsewhere: Vec<_> = hub
        .procs
        .all()
        .into_iter()
        .filter(|s| s.checkout != here && (s.pid.is_some() || s.state == "failed"))
        .filter(|s| s.name != crate::hub::agents::NAME)
        .filter(|s| locate_checkout(&hub, Some(&s.checkout), None).is_some_and(|(p, _)| p == project))
        .collect();
    Json(json!({ "checkout": here, "file": crate::config::FILE, "configured": crate::config::has(&root, crate::config::Section::Services), "error": error, "services": services, "elsewhere": elsewhere })).into_response()
}

/// The checkout's settings files and this machine's, and what's wrong with them.
pub(super) async fn settings_files(State(hub): State<SharedHub>, Query(q): Query<SvcQ>) -> Response {
    let root = match locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) {
        Some((_, root)) => Some(root),
        // This machine's settings are there without a project too.
        None if q.path.is_none()
            && matches!(hub.project(q.project.as_deref()), Err(ProjectError::NoProjects | ProjectError::Gone(..))) =>
        {
            None
        }
        None => return no_checkout(&hub, q.path.as_deref(), q.project.as_deref()),
    };
    let home = crate::sysdetect::gittem_dir();
    match tokio::task::spawn_blocking(move || crate::config::cli::view(root.as_deref(), &home)).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct SvcQ {
    path: Option<String>,
    project: Option<String>,
    since: Option<u64>,
    last: Option<usize>,
    /// Long-poll: hold up to this many seconds (max 30) for new lines.
    wait: Option<u64>,
}

/// start | stop | restart a local service.
pub(super) async fn local_service_action(
    State(hub): State<SharedHub>,
    headers: axum::http::HeaderMap,
    Path((name, action)): Path<(String, String)>,
    Query(q): Query<SvcQ>,
) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let agent = request_agent(&headers);
    let defs = match crate::hub::procs::load(&root) {
        Ok(d) => d,
        Err(e) => return err(StatusCode::BAD_REQUEST, e),
    };
    let result = match action.as_str() {
        "start" => hub.procs.start(&hub, &root, &name, agent).await,
        "stop" => {
            hub.procs.stop(&root, &name).await;
            Ok(match defs.get(&name) {
                Some(d) => hub.procs.status(&root, &name, d),
                None => return err(StatusCode::NOT_FOUND, format!("no service `{name}`")),
            })
        }
        "restart" => {
            hub.procs.stop(&root, &name).await;
            hub.procs.start(&hub, &root, &name, agent).await
        }
        _ => return err(StatusCode::NOT_FOUND, "action is start, stop or restart"),
    };
    match result {
        Ok(s) => Json(s).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

/// A local service's recent output (values of its secrets already replaced).
pub(super) async fn local_service_logs(
    State(hub): State<SharedHub>,
    Path(name): Path<String>,
    Query(q): Query<SvcQ>,
) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let since = q.since.unwrap_or(0);
    let last = q.last.unwrap_or(200).min(3000);
    let wait = Duration::from_secs(q.wait.unwrap_or(0).min(30));
    let (lines, seq) = hub.procs.follow(&root, &name, since, last, wait).await;
    let status =
        crate::hub::procs::load(&root).ok().and_then(|d| d.get(&name).map(|d| hub.procs.status(&root, &name, d)));
    Json(json!({ "lines": lines, "seq": seq, "run": hub.started_at, "status": status })).into_response()
}
