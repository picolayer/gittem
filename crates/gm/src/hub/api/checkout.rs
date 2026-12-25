//! A checkout's checks (a worktree or the project folder): type and lint problems its change
//! introduced, references from a language server, coverage, and its resolved toolchain.

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;

use super::{DiagQuery, err, locate_checkout, no_checkout};
use crate::hub::{api::request_agent, state::SharedHub};

/// Type-check and lint problems a checkout's change introduced (vs its base), checking it first
/// when edits came after the last check. Without path or project: every checked worktree.
pub(super) async fn diagnostics(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    if q.path.is_none() && q.project.is_none() {
        return Json(hub.diag.all()).into_response();
    }
    let Some((project, wt)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let wait = std::time::Duration::from_secs(q.wait.unwrap_or(300).min(1800));
    match tokio::task::spawn_blocking(move || crate::hub::diag::report(&hub, &project, &wt, wait)).await {
        Ok(Some(s)) => Json(s).into_response(),
        Ok(None) => err(StatusCode::INTERNAL_SERVER_ERROR, "no report"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct PreciseQuery {
    /// The checkout (worktree or project folder).
    path: String,
    /// The definition: file relative to the checkout, its line, and the name.
    file: String,
    line: usize,
    name: String,
    /// Seconds to wait for a language server that is starting (default 20).
    wait: Option<u64>,
}

/// References from the language's own server (tsserver, ty, rust-analyzer): exact where name
/// matching guesses. `status: loading` while the server reads a big project.
pub(super) async fn precise_references(State(hub): State<SharedHub>, Query(q): Query<PreciseQuery>) -> Response {
    let Some((_, wt)) = locate_checkout(&hub, Some(&q.path), None) else {
        return no_checkout(&hub, Some(&q.path), None);
    };
    let wait = std::time::Duration::from_secs(q.wait.unwrap_or(20).min(300));
    match tokio::task::spawn_blocking(move || crate::hub::lsp::references(&hub, &wt, &q.file, q.line, &q.name, wait))
        .await
    {
        Ok(a) => Json(a).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// The project's coverage over time: one point per kept run, newest last.
pub(super) async fn coverage_history(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let tracked = crate::hub::cov::tracking_enabled(&root);
    let running = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref())
        .is_some_and(|(p, _)| crate::hub::cov::running_full(&hub, &p));
    let tc_root = root.clone();
    match tokio::task::spawn_blocking(move || {
        let tools: Vec<serde_json::Value> = crate::toolchain::resolve(&tc_root, &crate::languages_of(&tc_root)).tools.into_iter().filter(|t| t.job == "coverage").map(|t| serde_json::json!({ "lang": t.lang, "tool": t.tool, "source": t.source, "installed": t.path.is_some(), "install": t.install, "units": t.units })).collect();
        // The newest run's files, least covered first (by uncovered lines).
        let latest = crate::coverage::latest_run(&root).map(|r| {
            let mut files: Vec<serde_json::Value> = r.files.iter().map(|(p, f)| serde_json::json!({ "path": p, "lines": f.lines, "covered": f.covered })).collect();
            files.sort_by_key(|f| std::cmp::Reverse(f["lines"].as_u64().unwrap_or(0) - f["covered"].as_u64().unwrap_or(0)));
            serde_json::json!({ "commit": r.commit, "branch": r.branch, "scope": r.scope, "dirty": r.dirty, "at": r.at, "ms": r.ms, "lines": r.lines, "covered": r.covered, "runs": r.runs, "files": files })
        });
        (crate::coverage::history(&root), latest, tools)
    })
    .await
    {
        Ok((h, latest, tools)) => Json(serde_json::json!({ "tracking": tracked, "running": running, "tools": tools, "points": h, "latest": latest })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Run the whole suite under coverage now, in the background (`coverage` event when done).
pub(super) async fn coverage_run(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let started = crate::hub::cov::start_full(&hub, &project, &root);
    Json(serde_json::json!({ "started": started, "running": true })).into_response()
}

/// Which changed lines of a checkout no test runs (runs the affected tests under coverage).
pub(super) async fn coverage_patch(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, wt)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let wait = std::time::Duration::from_secs(q.wait.unwrap_or(50).min(1800));
    match tokio::task::spawn_blocking(move || crate::hub::cov::patch(&hub, &project, &wt, wait)).await {
        Ok(s) => Json(s).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// The project's resolved toolchain (see `gm tools`).
pub(super) async fn tools(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let langs = hub
        .project(Some(&project))
        .ok()
        .and_then(|p| p.summary().map(|s| s.languages.into_iter().collect()))
        .unwrap_or_default();
    match tokio::task::spawn_blocking(move || crate::toolchain::resolve(&root, &langs)).await {
        Ok(t) => Json(t).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// The failing tests of the newest recorded run on a checkout's current code, and whether each is
/// the change's (AS12): with the base branch's CI as already read, without waiting on GitHub.
pub(super) async fn failures(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let folder = hub.project(Some(&project)).map(|p| p.path.clone()).unwrap_or_else(|_| root.clone());
    let answer = tokio::task::spawn_blocking(move || {
        let Some(run) = crate::failures::last_failing_run(&root) else {
            return serde_json::json!({ "run": null, "report": null });
        };
        let report = crate::failures::report_now(&root, &folder, &run.failed, &run.environment);
        serde_json::json!({
            "run": { "at": run.at, "cmd": run.cmd, "source": run.source, "failed": run.failed.len(), "passed": run.passed.len() },
            "report": report,
        })
    })
    .await;
    match answer {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// The snapshots of a checkout's uncommitted work, newest first, each with what differs from now.
pub(super) async fn snapshots(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    match tokio::task::spawn_blocking(move || crate::snapshots::compared(&root)).await {
        Ok(Ok(all)) => Json(all).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, format!("{e:#}")),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct BackReq {
    /// The checkout (worktree or project folder).
    path: String,
    id: String,
    /// Only these files or folders, from the top of the checkout.
    #[serde(default)]
    files: Vec<String>,
}

/// Put a checkout back as a snapshot has it.
pub(super) async fn back(State(hub): State<SharedHub>, headers: HeaderMap, Json(b): Json<BackReq>) -> Response {
    let Some((project, root)) = locate_checkout(&hub, Some(&b.path), None) else {
        return no_checkout(&hub, Some(&b.path), None);
    };
    let why = crate::snapshots::Why { agent: request_agent(&headers), ..Default::default() };
    let work = move || {
        let root = root.canonicalize()?;
        let only = b.files.iter().map(|f| crate::snapshots::inside(&root, &root, std::path::Path::new(f)));
        let only = only.collect::<anyhow::Result<Vec<_>>>()?;
        crate::snapshots::back(&root, &b.id, &only, why)
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Ok(r)) => {
            hub.emit("worktree_lifecycle", &serde_json::json!({ "project": project, "back": r.path }));
            Json(r).into_response()
        }
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, format!("{e:#}")),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
