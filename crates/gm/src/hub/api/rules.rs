//! Project-wide scans served from the index snapshot (agent rules, comments, dead code, MCP
//! configs), and the enforced rules of `.gittem/checks.yaml`.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{ProjQ, checkout_for, err, project_err};
use crate::hub::state::SharedHub;

// ---- agent rules & MCP configs ----

/// A project-wide scan, served from the project's index snapshot: computed once after each
/// change (the watcher reindexes and warms it), not on every request.
async fn scan_project<T: serde::Serialize + Send + 'static>(
    hub: &SharedHub,
    q: ProjQ,
    key: &'static str,
    f: fn(&std::path::Path, Option<&crate::index::CodeIndex>) -> anyhow::Result<T>,
) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let id = p.id.clone();
    let r = tokio::task::spawn_blocking(move || -> anyhow::Result<std::sync::Arc<serde_json::Value>> {
        match p.index() {
            Some(idx) => {
                let mut failure = None;
                let v = idx.derived(key, || match f(&p.path, Some(&*idx)) {
                    Ok(r) => serde_json::to_value(r).ok(),
                    Err(e) => {
                        failure = Some(e);
                        None
                    }
                });
                v.ok_or_else(|| failure.unwrap_or_else(|| anyhow::anyhow!("scan failed")))
            }
            None => Ok(std::sync::Arc::new(serde_json::to_value(f(&p.path, None)?)?)),
        }
    })
    .await;
    match r {
        Ok(Ok(v)) => {
            let mut v = (*v).clone();
            v["project"] = json!(id);
            Json(v).into_response()
        }
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn rules(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    scan_project(&hub, q, "rules", crate::rules::scan_with).await
}

#[derive(Deserialize)]
pub(super) struct CommentsQ {
    project: Option<String>,
    /// A folder or file: totals and lists count only what is under it.
    #[serde(default)]
    path: String,
}

pub(super) async fn comments(State(hub): State<SharedHub>, Query(q): Query<CommentsQ>) -> Response {
    let path = q.path.trim_matches('/').trim_start_matches("./").to_string();
    if path.is_empty() || path == "." {
        return scan_project(&hub, ProjQ { project: q.project }, "comments", |_, idx| {
            idx.map(crate::comments::analyze).ok_or_else(|| anyhow::anyhow!("the project isn't indexed yet"))
        })
        .await;
    }
    // A folder's report is made on request: only its files are read.
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let id = p.id.clone();
    let r = tokio::task::spawn_blocking(move || {
        p.index()
            .map(|idx| crate::comments::analyze_under(&idx, &path))
            .ok_or_else(|| anyhow::anyhow!("the project isn't indexed yet"))
    })
    .await;
    match r {
        Ok(Ok(report)) => {
            let mut v = serde_json::to_value(report).unwrap_or_default();
            v["project"] = json!(id);
            Json(v).into_response()
        }
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn deadcode(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    scan_project(&hub, q, "deadcode", |_, idx| {
        idx.map(crate::deadcode::analyze).ok_or_else(|| anyhow::anyhow!("the project isn't indexed yet"))
    })
    .await
}

pub(super) async fn mcp_configs(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    scan_project(&hub, q, "mcp", |p, _| crate::rules::scan_mcp(p)).await
}

// ---- enforced rules (.gittem/checks.yaml) ----

#[derive(Deserialize, Default)]
pub(super) struct ChecksQ {
    project: Option<String>,
    /// tree (default) | change
    mode: Option<String>,
    base: Option<String>,
    /// The asker's checkout: a worktree's change is checked in that worktree.
    cwd: Option<String>,
}

async fn run_checks_for(hub: &SharedHub, q: ChecksQ, emit: bool) -> Response {
    let mode = match q.mode.as_deref().unwrap_or("tree") {
        "tree" | "all" => crate::checks::Mode::Tree,
        "change" => crate::checks::Mode::Change,
        m => return err(StatusCode::BAD_REQUEST, format!("mode must be `tree` or `change`, not `{m}`")),
    };
    let (id, root) = match checkout_for(hub, q.project.as_deref(), q.cwd.as_deref()) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let p = match hub.project(Some(&id)) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let main = root == p.path || root.canonicalize().ok() == p.path.canonicalize().ok();
    let base = q.base.filter(|b| !b.trim().is_empty());
    // The main checkout's whole-tree run is cached on the index snapshot (an explicit run still re-runs).
    let cacheable = main && matches!(mode, crate::checks::Mode::Tree) && base.is_none() && !emit;
    let r = tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        if cacheable
            && let Some(idx) = p.index()
            && let Some(v) = idx.derived("checks:tree", || {
                crate::checks::run(&p.path, crate::checks::Mode::Tree, None)
                    .ok()
                    .and_then(|r| serde_json::to_value(&r).ok())
            })
        {
            return Ok((*v).clone());
        }
        Ok(serde_json::to_value(crate::checks::run(&root, mode, base.as_deref())?)?)
    })
    .await;
    match r {
        Ok(Ok(mut v)) => {
            v["project"] = json!(id);
            if emit {
                hub.emit("checks", &json!({ "project": id, "mode": v["mode"], "ok": v["ok"], "summary": v["summary"], "checked_at": v["checked_at"] }));
            }
            Json(v).into_response()
        }
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn checks(State(hub): State<SharedHub>, Query(q): Query<ChecksQ>) -> Response {
    run_checks_for(&hub, q, false).await
}

/// Same as GET, with the options in the body, and announces the result on the event stream.
pub(super) async fn run_checks(State(hub): State<SharedHub>, body: Option<Json<serde_json::Value>>) -> Response {
    let b = body.map(|Json(v)| v).unwrap_or_default();
    let s = |k: &str| b.get(k).and_then(|v| v.as_str()).map(String::from);
    run_checks_for(&hub, ChecksQ { project: s("project"), mode: s("mode"), base: s("base"), cwd: s("cwd") }, true).await
}

/// The known violations each check has left, file by file, with their history.
/// The generators of the main checkout, in the order they run, and which have to.
pub(super) async fn generators(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let list = move || {
        let ask = crate::generate::Ask { mode: crate::generate::Mode::List, names: &[], all: false, base: None };
        crate::generate::cli::report(&p.path, &ask, false, &|_| {})
    };
    match tokio::task::spawn_blocking(list).await {
        Ok(Ok(r)) => Json(json!({ "project": q.project, "generators": r.generators, "error": null })).into_response(),
        // A mistake in the file, or a cycle: for the page to show.
        Ok(Err(e)) => Json(json!({ "project": q.project, "generators": [], "error": e })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn known_violations(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    match tokio::task::spawn_blocking(move || crate::checks::known::left(&p.path)).await {
        Ok(v) => Json(json!({ "project": q.project, "known": v })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
