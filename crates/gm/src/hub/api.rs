//! REST, SSE and WebSocket routes under /api.

use std::convert::Infallible;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::{Path, Query, State, ws::{Message, WebSocket, WebSocketUpgrade}},
    http::{StatusCode, header},
    response::{IntoResponse, Response, sse::{Event as SseEvent, KeepAlive, Sse}},
    routing::{delete, get, post},
};
use futures_util::{SinkExt, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::projects::{Project, ProjectError};
use super::state::SharedHub;
use crate::index::skip_dir;
use crate::protocol::{HubMsg, NodeMsg};

pub fn router() -> Router<SharedHub> {
    Router::new()
        .route("/hub", get(hub_info))
        .route("/projects", get(projects).post(add_project))
        .route("/projects/{id}", delete(remove_project))
        .route("/projects/{id}/reindex", post(reindex_project))
        .route("/rules", get(rules))
        .route("/comments", get(comments))
        .route("/deadcode", get(deadcode))
        .route("/mcp", get(mcp_configs))
        .route("/checks", get(checks))
        .route("/checks/run", post(run_checks))
        .route("/nodes", get(nodes))
        .route("/nodes/connect", get(node_connect))
        .route("/jobs", get(jobs).post(create_job))
        .route("/jobs/{id}", get(job))
        .route("/jobs/{id}/cancel", post(cancel_job))
        .route("/code/summary", get(code_summary))
        .route("/code/files", get(code_files))
        .route("/code/file", get(code_file))
        .route("/code/symbols", get(code_symbols))
        .route("/code/symbols/{id}", get(code_symbol))
        .route("/code/references/{id}", get(code_references))
        .route("/code/map", get(code_map))
        .route("/code/ast", get(code_ast))
        .route("/diagnostics", get(diagnostics))
        .route("/tools", get(tools))
        .route("/code/graph", get(code_graph))
        .route("/services", get(services_topology))
        .route("/forge", get(forge_view))
        .route("/worktrees", get(worktrees_view))
        .route("/conflicts", get(conflicts_view))
        .route("/context-quality", get(context_quality))
        .route("/attention", get(attention))
        .route("/watches", get(list_watches).post(add_watch))
        .route("/watches/{id}", delete(remove_watch))
        .route("/watch/events", get(watch_events))
        .route("/code/reindex", post(code_reindex))
        .route("/code/changes", get(code_changes))
        .route("/deps", get(deps_inventory))
        .route("/deps/package", get(deps_package))
        .route("/deps/sbom", get(deps_sbom))
        .route("/design", get(super::design::get_design))
        .route("/design/guide", get(super::design::get_guide).post(super::design::write_guide))
        .route("/design/preview", post(super::design::start_preview).delete(super::design::stop_preview))
        .route("/repo/snapshot", get(repo_snapshot))
        .route("/repo/sync", post(repo_sync))
        .route("/events", get(events))
}

fn err(status: StatusCode, msg: impl Into<String>) -> Response {
    (status, Json(json!({ "error": msg.into() }))).into_response()
}

async fn hub_info(State(hub): State<SharedHub>) -> Response {
    // `repo` is the default project, for clients older than projects.
    let repo = hub.project(None).ok().map(|p| {
        json!({ "path": p.path.display().to_string(), "name": p.path.file_name().map(|n| n.to_string_lossy().to_string()) })
    });
    Json(json!({
        "name": hub.name,
        "version": env!("CARGO_PKG_VERSION"),
        "repo": repo,
        "projects": hub.project_views(),
        "default_project": hub.default_project_id(),
        "started_at": hub.started_at,
        "token_hint": format!("{}…", &hub.token[..hub.token.len().min(7)]),
    }))
    .into_response()
}

// ---- projects ----

fn project_err(e: ProjectError) -> Response {
    let status = match e {
        ProjectError::NotFound(_) => StatusCode::NOT_FOUND,
        ProjectError::NoProjects => StatusCode::SERVICE_UNAVAILABLE,
        ProjectError::Invalid(_) => StatusCode::BAD_REQUEST,
        ProjectError::Exists(_) => StatusCode::CONFLICT,
    };
    err(status, e.to_string())
}

#[derive(Deserialize, Default)]
struct ProjQ {
    project: Option<String>,
}

async fn projects(State(hub): State<SharedHub>) -> Response {
    Json(json!({ "default": hub.default_project_id(), "projects": hub.project_views() })).into_response()
}

#[derive(Deserialize)]
struct AddProject {
    path: String,
    name: Option<String>,
}

async fn add_project(State(hub): State<SharedHub>, Json(body): Json<AddProject>) -> Response {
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

async fn remove_project(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    match hub.remove_project(&id) {
        Ok(v) => Json(v).into_response(),
        Err(e) => project_err(e),
    }
}

async fn reindex_project(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    let p = match hub.project(Some(&id)) {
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

async fn worktrees_view(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let mut wts = hub.worktrees(&p.id);
    // Pull requests come from the forge cache, which refreshes on its own schedule.
    // Pull requests are linked by the watcher; fill gaps from what the forge cache already knows.
    if wts.iter().any(|w| w.pr.is_none()) {
        let mut known = wts.clone();
        super::worktrees::link_prs(&mut known, &hub.forge.known_pulls(&p.id));
        for (w, k) in wts.iter_mut().zip(known) {
            if w.pr.is_none() {
                w.pr = k.pr;
            }
        }
    }
    Json(json!({ "project": p.id, "worktrees": wts, "active": super::watch::active(&wts) })).into_response()
}

#[derive(Deserialize)]
struct ConflictQ {
    project: Option<String>,
    /// Comma-separated paths: who else is changing these.
    paths: Option<String>,
    /// The asker's working directory: marks its own work and what it collides with.
    here: Option<String>,
    /// Only per-work risk counts (for badges on worktree and pull request lists): a few KB
    /// instead of the whole report.
    #[serde(default)]
    summary: bool,
}

async fn conflicts_view(State(hub): State<SharedHub>, Query(q): Query<ConflictQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let Some(rep) = hub.conflicts_for(&p.id) else {
        return Json(json!({ "project": p.id, "pending": true, "computed_at": 0, "work": [], "overlaps": [], "hotspots": [], "in_flight": {} })).into_response();
    };
    if q.summary {
        let work: Vec<Value> = rep
            .work
            .iter()
            .filter_map(|w| {
                let mine: Vec<_> = rep.overlaps.iter().filter(|o| o.a == w.id || o.b == w.id).collect();
                let high = mine.iter().filter(|o| o.risk == "high").count();
                if mine.is_empty() && w.base_conflicts.is_empty() {
                    return None;
                }
                Some(json!({
                    "id": w.id, "kind": w.kind, "pr": w.pr, "branch": w.branch,
                    "high": high, "low": mine.len() - high, "rebase": w.base_conflicts.len(),
                }))
            })
            .collect();
        return Json(json!({ "project": p.id, "computed_at": rep.computed_at, "work": work })).into_response();
    }
    let mut v = serde_json::to_value(&*rep).unwrap_or_default();
    v["project"] = json!(p.id);
    // Paths are relative to the repo; a worktree asker's cwd maps to its own work item.
    let mine = q.here.as_deref().and_then(|h| rep.work.iter().filter(|w| w.kind == "worktree" && (h == w.id || h.starts_with(&format!("{}/", w.id)))).max_by_key(|w| w.id.len()));
    if let Some(m) = mine {
        let overlaps: Vec<_> = rep.overlaps.iter().filter(|o| o.a == m.id || o.b == m.id).collect();
        v["you"] = json!({ "work": m, "overlaps": overlaps });
    }
    if let Some(paths) = q.paths.as_deref().filter(|s| !s.is_empty()) {
        let label: std::collections::HashMap<&str, &super::conflicts::Work> = rep.work.iter().map(|w| (w.id.as_str(), w)).collect();
        let me = mine.map(|m| m.id.as_str());
        let who: serde_json::Map<String, Value> = paths
            .split(',')
            .map(|x| x.trim().trim_start_matches("./"))
            .filter(|x| !x.is_empty())
            .map(|path| {
                let others: Vec<Value> = rep
                    .in_flight
                    .iter()
                    .filter(|(f, _)| f.as_str() == path || f.starts_with(&format!("{}/", path.trim_end_matches('/'))))
                    .flat_map(|(f, ids)| ids.iter().filter(|i| Some(i.as_str()) != me).map(move |i| (f, i)))
                    .filter_map(|(f, i)| label.get(i.as_str()).map(|w| json!({ "file": f, "id": w.id, "label": w.label, "kind": w.kind, "agent": w.agent, "pr": w.pr, "active": w.active })))
                    .take(50)
                    .collect();
                (path.to_string(), json!(others))
            })
            .collect();
        v["paths"] = Value::Object(who);
        // The full map is large; with paths the answer is about those.
        v["in_flight"] = json!({});
    }
    Json(v).into_response()
}

/// Context quality now, its daily history, and the size trend from git.
async fn context_quality(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let h = hub.clone();
    let r = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
        let (rules, checks) = super::context_quality_inputs(&h, &p)?;
        let (snap, parts, agents, detail) = super::context_quality::evaluate(&rules, checks.as_deref());
        h.context_history.record(&p.id, snap.clone());
        let (sizes, refreshing) = super::context_quality::size_history_cached(&p.path);
        Ok(json!({ "project": p.id, "now": snap, "parts": parts, "agents": agents, "detail": detail, "history": h.context_history.get(&p.id), "size_history": sizes, "size_history_pending": refreshing && sizes.is_none() }))
    })
    .await;
    match r {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Counts of what needs a person's attention, across every feature, for the home page and the
/// sidebar. Each part comes from its own cache; a part that isn't ready within a moment is
/// `null` and keeps computing in the background, so this answers fast even on a cold hub.
async fn attention(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let id = p.id.clone();
    let wait = std::time::Duration::from_millis(400);
    let n = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
    let len = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);

    // Index-derived scans (shared with their own pages, so the first view of either warms both).
    let derived = |key: &'static str, f: fn(&crate::index::CodeIndex) -> Option<Value>| {
        let p = p.clone();
        tokio::task::spawn_blocking(move || p.index().and_then(|idx| idx.derived(key, || f(&idx))))
    };
    let dead = derived("deadcode", |i| serde_json::to_value(crate::deadcode::analyze(i)).ok());
    let comments = derived("comments", |i| serde_json::to_value(crate::comments::analyze(i)).ok());
    let forge = {
        let (h, id, path) = (hub.clone(), p.id.clone(), p.path.clone());
        tokio::spawn(async move { serde_json::to_value(h.forge.view(&id, &path, false).await).ok() })
    };
    // The last inventory, however old: rescanning lockfiles is the Dependencies page's job,
    // not something a badge refresh should pay for once a minute.
    let last_deps = hub.deps.last(&p.id).and_then(|i| serde_json::to_value(&i.summary).ok());
    let deps = {
        let (h, p) = (hub.clone(), p.clone());
        tokio::spawn(async move {
            match last_deps {
                Some(v) => Some(v),
                None => super::deps::inventory(&h, &p, false).await.ok().and_then(|i| serde_json::to_value(&i.summary).ok()),
            }
        })
    };
    let (dead, comments, forge, deps) = tokio::join!(
        tokio::time::timeout(wait, dead),
        tokio::time::timeout(wait, comments),
        tokio::time::timeout(wait, forge),
        tokio::time::timeout(wait, deps)
    );
    let ok = |r: Result<Result<Option<Value>, tokio::task::JoinError>, tokio::time::error::Elapsed>| r.ok().and_then(|r| r.ok()).flatten();
    let dead = dead.ok().and_then(|r| r.ok()).flatten();
    let comments = comments.ok().and_then(|r| r.ok()).flatten();

    let conflicts = hub.conflicts_for(&id).map(|r| {
        json!({
            "high": r.overlaps.iter().filter(|o| o.risk == "high").count(),
            "low": r.overlaps.iter().filter(|o| o.risk != "high").count(),
            "rebase": r.work.iter().filter(|w| !w.base_conflicts.is_empty()).count(),
            "hotspots": r.hotspots.len(),
            "work": r.work.len(),
            "computed_at": r.computed_at,
        })
    });
    let worktrees = {
        let all = hub.worktrees.lock().unwrap();
        let v = all.get(&id).map(|v| v.as_slice()).unwrap_or(&[]);
        json!({
            "total": v.len(),
            "active": v.iter().filter(|w| w.active).count(),
            "dirty": v.iter().filter(|w| w.changed + w.staged + w.untracked > 0).count(),
            "merged": v.iter().filter(|w| w.pr.as_ref().is_some_and(|p| p.state == "merged")).count(),
        })
    };
    let now = crate::sysdetect::now_ms();
    let (events, _) = hub.watches.events(0, None, Some(&id), 1000);
    let watches = json!({
        "active": hub.watches.list(Some(&id)).len(),
        "events_24h": events.iter().filter(|e| now.saturating_sub(e.at) < 86_400_000).count(),
        "last": events.last(),
    });
    let pulls = ok(forge).filter(|f| f.get("repo").is_some_and(|r| !r.is_null())).map(|f| {
        let open = f.get("open_pulls").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        let count = |k: &str, v: &str| open.iter().filter(|p| p.get(k).and_then(|x| x.as_str()) == Some(v)).count();
        let runs = f.get("runs").and_then(|x| x.as_array()).cloned().unwrap_or_default();
        json!({
            "open": n(&f, "open_pulls_total"),
            "failing": count("checks", "failure"),
            "changes_requested": count("review", "changes_requested"),
            "approved": count("review", "approved"),
            "runs_failed": runs.iter().filter(|r| r.get("conclusion").and_then(|x| x.as_str()) == Some("failure")).count(),
            "runs_running": runs.iter().filter(|r| r.get("status").and_then(|x| x.as_str()).is_some_and(|s| s != "completed")).count(),
            "issues": n(&f, "issues_total"),
        })
    });
    let context = hub.context_history.get(&id).last().map(|s| {
        json!({ "score": s.score, "stale": s.stale, "inconsistent": s.inconsistent, "tokens": s.tokens_max, "violations": s.violations, "day": s.day })
    });
    let deps = ok(deps).map(|s| {
        json!({ "vulnerable": n(&s, "vulnerable"), "license_errors": n(&s, "license_errors"), "license_warnings": n(&s, "license_warnings"), "deprecated": n(&s, "deprecated"), "outdated": n(&s, "outdated") })
    });
    let dead = dead.map(|d| json!({ "symbols": n(&d, "symbols_total"), "files": len(&d, "files"), "lines": n(&d, "symbol_lines") + n(&d, "file_lines") }));
    let comments = comments.map(|c| {
        let todo: u64 = c.get("marker_counts").and_then(|m| m.as_object()).map(|m| m.values().filter_map(|x| x.as_u64()).sum()).unwrap_or(0);
        json!({ "todo": todo, "commented_out": n(&c, "commented_out_total"), "suppressions": n(&c, "suppressions_total"), "stale_refs": n(&c, "stale_refs_total") })
    });
    let team = {
        let o = super::team::overview(&hub);
        let peers = o["peers"].as_array().cloned().unwrap_or_default();
        let m = super::team::messages(&hub, None, Some("me"), None, 1);
        let b = super::team::board_view(&hub, hub.team.repo_of(&p).as_deref());
        let open = b["tasks"].as_array().map(|a| a.iter().filter(|t| t["status"] != "done").count()).unwrap_or(0);
        json!({ "peers": peers.len(), "online": peers.iter().filter(|x| x["online"] == true).count(), "unread": m["unread"], "open_tasks": open, "leases": b["leases"].as_array().map(|a| a.len()).unwrap_or(0) })
    };
    Json(json!({
        "project": id,
        "team": team,
        "conflicts": conflicts,
        "worktrees": worktrees,
        "watches": watches,
        "pulls": pulls,
        "context": context,
        "deps": deps,
        "dead_code": dead,
        "comments": comments,
    }))
    .into_response()
}

async fn list_watches(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let (events, seq) = hub.watches.events(0, None, q.project.as_deref(), 1000);
    let recent: Vec<_> = events.into_iter().rev().take(100).collect();
    Json(json!({ "watches": hub.watches.list(q.project.as_deref()), "events": recent, "seq": seq, "kinds": super::watches::KINDS })).into_response()
}

async fn add_watch(State(hub): State<SharedHub>, Json(n): Json<super::watches::NewWatch>) -> Response {
    let p = match hub.project(n.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    match hub.watches.add(&p.id, n) {
        Ok(w) => {
            hub.emit("watch", &w);
            Json(w).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

async fn remove_watch(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    if hub.watches.remove(&id) {
        hub.emit("watch_removed", &json!({ "id": id }));
        Json(json!({ "removed": id })).into_response()
    } else {
        err(StatusCode::NOT_FOUND, format!("no watch `{id}`"))
    }
}

#[derive(Deserialize)]
struct EventsQ {
    since: Option<u64>,
    watch: Option<String>,
    project: Option<String>,
    /// Seconds to wait for a matching event (long-poll), at most 600.
    wait: Option<u64>,
}

async fn watch_events(State(hub): State<SharedHub>, Query(q): Query<EventsQ>) -> Response {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(q.wait.unwrap_or(0).min(600));
    let since = q.since.unwrap_or(0);
    loop {
        // Register interest before looking, so an event between the look and the wait isn't missed.
        let notified = hub.watches.notify.notified();
        let (events, seq) = hub.watches.events(since, q.watch.as_deref(), q.project.as_deref(), 200);
        let alive = q.watch.as_deref().is_none_or(|w| hub.watches.list(None).iter().any(|x| x.id == w));
        if !events.is_empty() || tokio::time::Instant::now() >= deadline || !alive {
            let next = events.last().map(|e| e.seq).unwrap_or(seq.max(since));
            return Json(json!({ "events": events, "next": next, "watching": alive })).into_response();
        }
        let _ = tokio::time::timeout_at(deadline, notified).await;
    }
}

async fn rules(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    scan_project(&hub, q, "rules", crate::rules::scan_with).await
}

async fn comments(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    scan_project(&hub, q, "comments", |_, idx| idx.map(crate::comments::analyze).ok_or_else(|| anyhow::anyhow!("the project isn't indexed yet"))).await
}

async fn deadcode(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    scan_project(&hub, q, "deadcode", |_, idx| idx.map(crate::deadcode::analyze).ok_or_else(|| anyhow::anyhow!("the project isn't indexed yet"))).await
}

async fn mcp_configs(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    scan_project(&hub, q, "mcp", |p, _| crate::rules::scan_mcp(p)).await
}

// ---- enforced rules (.gittem/checks.yaml) ----

#[derive(Deserialize, Default)]
struct ChecksQ {
    project: Option<String>,
    /// tree (default) | change
    mode: Option<String>,
    base: Option<String>,
}

async fn run_checks_for(hub: &SharedHub, q: ChecksQ, emit: bool) -> Response {
    let mode = match q.mode.as_deref().unwrap_or("tree") {
        "tree" | "all" => crate::checks::Mode::Tree,
        "change" => crate::checks::Mode::Change,
        m => return err(StatusCode::BAD_REQUEST, format!("mode must be `tree` or `change`, not `{m}`")),
    };
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let id = p.id.clone();
    let base = q.base.filter(|b| !b.trim().is_empty());
    // The whole-tree run is cached on the index snapshot (an explicit run still re-runs).
    let cacheable = matches!(mode, crate::checks::Mode::Tree) && base.is_none() && !emit;
    let r = tokio::task::spawn_blocking(move || -> anyhow::Result<serde_json::Value> {
        if cacheable {
            if let Some(idx) = p.index() {
                if let Some(v) = idx.derived("checks:tree", || crate::checks::run(&p.path, crate::checks::Mode::Tree, None).ok().and_then(|r| serde_json::to_value(&r).ok())) {
                    return Ok((*v).clone());
                }
            }
        }
        Ok(serde_json::to_value(crate::checks::run(&p.path, mode, base.as_deref())?)?)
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

async fn checks(State(hub): State<SharedHub>, Query(q): Query<ChecksQ>) -> Response {
    run_checks_for(&hub, q, false).await
}

/// Same as GET, with the options in the body, and announces the result on the event stream.
async fn run_checks(State(hub): State<SharedHub>, body: Option<Json<serde_json::Value>>) -> Response {
    let b = body.map(|Json(v)| v).unwrap_or_default();
    let s = |k: &str| b.get(k).and_then(|v| v.as_str()).map(String::from);
    run_checks_for(&hub, ChecksQ { project: s("project"), mode: s("mode"), base: s("base") }, true).await
}

async fn nodes(State(hub): State<SharedHub>) -> Response {
    Json(hub.nodes()).into_response()
}

// ---- node websocket ----

async fn node_connect(State(hub): State<SharedHub>, ws: WebSocketUpgrade) -> Response {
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
        let msg = match next {
            Ok(Some(Ok(m))) => m,
            _ => break,
        };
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

async fn jobs(State(hub): State<SharedHub>) -> Response {
    Json(hub.jobs()).into_response()
}

#[derive(Deserialize)]
struct CreateJob {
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
}

async fn create_job(State(hub): State<SharedHub>, Json(body): Json<CreateJob>) -> Response {
    let project = body.project.as_deref().filter(|p| !p.is_empty());
    let mut command = body.command;
    let mut selection = None;
    if let Some(a) = body.affected.as_ref().filter(|a| !matches!(a, Value::Bool(false) | Value::Null)) {
        let (p, idx) = match index_for(&hub, project) {
            Ok(x) => x,
            Err(r) => return r,
        };
        let base = a.get("base").and_then(Value::as_str).map(String::from);
        let depth = a.get("depth").and_then(Value::as_u64).unwrap_or(2) as usize;
        let template = command.clone();
        let planned = tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
            let req = crate::impact::Request { base: base.as_deref(), configured_base: None, rev: None, depth, sources_only: false, mentions: true };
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
                return Json(json!({ "skipped": true, "reason": "no tests are affected by the change", "selection": sel })).into_response();
            }
            Ok(Err(e)) => return err(StatusCode::BAD_REQUEST, e.to_string()),
            Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        }
    }
    if command.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "command is empty");
    }
    match hub.create_job(command, &body.node, body.sync, project, selection) {
        Ok(j) => Json(j).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct JobQ {
    /// Long-poll: hold the request up to this many seconds (max 60) until the job finishes.
    wait: Option<u64>,
}

fn job_done(status: &str) -> bool {
    matches!(status, "succeeded" | "failed" | "cancelled")
}

async fn job(State(hub): State<SharedHub>, Path(id): Path<String>, Query(q): Query<JobQ>) -> Response {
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
                Ok(Ok(_)) | Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                Ok(Err(_)) => break,
            }
        }
    }
    match hub.job(&id) {
        Some((job, logs)) => Json(json!({ "job": job, "logs": logs })).into_response(),
        None => err(StatusCode::NOT_FOUND, "no such job"),
    }
}

async fn cancel_job(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    match hub.cancel_job(&id) {
        Some(j) => Json(j).into_response(),
        None => err(StatusCode::NOT_FOUND, "no such job"),
    }
}

// ---- code index ----

/// Resolve `?project=` (default project when absent) to its code index.
fn index_for(hub: &SharedHub, project: Option<&str>) -> Result<(std::sync::Arc<Project>, std::sync::Arc<crate::index::CodeIndex>), Response> {
    let p = hub.project(project).map_err(project_err)?;
    match p.index() {
        Some(i) => Ok((p, i)),
        None => Err(err(StatusCode::SERVICE_UNAVAILABLE, format!("code index for `{}` is not ready yet", p.name))),
    }
}

macro_rules! with_index {
    ($hub:expr, $project:expr) => {
        match index_for(&$hub, $project.as_deref()) {
            Ok((_, i)) => i,
            Err(r) => return r,
        }
    };
}

async fn code_summary(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let idx = with_index!(hub, q.project);
    Json(idx.summary()).into_response()
}

#[derive(Deserialize)]
struct FilesQuery {
    project: Option<String>,
    /// `false` leaves test files out.
    tests: Option<bool>,
}

async fn code_files(State(hub): State<SharedHub>, Query(q): Query<FilesQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    Json(idx.file_rows(q.tests.unwrap_or(true))).into_response()
}

#[derive(Deserialize)]
struct FileQuery {
    path: String,
    project: Option<String>,
}

async fn code_file(State(hub): State<SharedHub>, Query(q): Query<FileQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    match idx.file(&q.path) {
        Some((f, syms)) => {
            Json(json!({ "path": f.path, "lang": f.lang.name(), "content": &*f.content, "symbols": syms })).into_response()
        }
        None => err(StatusCode::NOT_FOUND, "file not in index"),
    }
}

#[derive(Deserialize)]
struct SymQuery {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
    project: Option<String>,
    tests: Option<bool>,
}

async fn code_symbols(State(hub): State<SharedHub>, Query(q): Query<SymQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    Json(idx.search_in(&q.q, q.limit.unwrap_or(50).min(500), q.tests.unwrap_or(true))).into_response()
}

async fn code_symbol(State(hub): State<SharedHub>, Path(id): Path<String>, Query(q): Query<ProjQ>) -> Response {
    let idx = with_index!(hub, q.project);
    match idx.symbol_by_id(&id) {
        Some(i) => Json(idx.symbol_detail(i)).into_response(),
        None => err(StatusCode::NOT_FOUND, "no such symbol"),
    }
}

#[derive(Deserialize)]
struct RefQuery {
    project: Option<String>,
    limit: Option<usize>,
    /// Include same-name matches in files that don't import the definition's file.
    all: Option<bool>,
}

async fn code_references(State(hub): State<SharedHub>, Path(id): Path<String>, Query(q): Query<RefQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    let Some(i) = idx.symbol_by_id(&id) else { return err(StatusCode::NOT_FOUND, "no such symbol") };
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let all = q.all.unwrap_or(false);
    match tokio::task::spawn_blocking(move || {
        let (refs, total, unlinked) = idx.references(i, limit, all);
        json!({ "symbol": idx.sym(i), "total": total, "unlinked": unlinked, "references": refs })
    })
    .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct MapQuery {
    project: Option<String>,
    #[serde(default)]
    dir: String,
    budget: Option<usize>,
    tests: Option<bool>,
}

async fn code_map(State(hub): State<SharedHub>, Query(q): Query<MapQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    let budget = q.budget.unwrap_or(8000).clamp(500, 200_000);
    let tests = q.tests.unwrap_or(false);
    match tokio::task::spawn_blocking(move || idx.repo_map(&q.dir, budget, tests)).await {
        Ok(map) => Json(json!({ "map": map })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct AstQuery {
    project: Option<String>,
    pattern: String,
    /// Comma-separated languages; empty: every language the pattern parses in.
    #[serde(default)]
    lang: String,
    #[serde(default)]
    path: String,
    limit: Option<usize>,
    tests: Option<bool>,
}

#[derive(Deserialize)]
struct DiagQuery {
    /// A checkout of one of the hub's projects (a worktree or the project folder).
    path: Option<String>,
    project: Option<String>,
    /// Seconds to wait for a check in progress (default 300; 0 returns what is there).
    wait: Option<u64>,
}

/// Which project and checkout a path belongs to.
fn locate_checkout(hub: &SharedHub, path: Option<&str>, project: Option<&str>) -> Option<(String, std::path::PathBuf)> {
    let projects = hub.projects();
    match path {
        Some(p) => {
            let p = std::path::Path::new(p).canonicalize().ok()?;
            for pr in &projects {
                if let Some(w) = hub.worktrees(&pr.id).into_iter().filter(|w| p.starts_with(&w.path)).max_by_key(|w| w.path.len()) {
                    return Some((pr.id.clone(), std::path::PathBuf::from(&w.path)));
                }
            }
            projects.iter().find(|pr| pr.path.canonicalize().is_ok_and(|r| p.starts_with(&r))).map(|pr| (pr.id.clone(), pr.path.canonicalize().unwrap()))
        }
        None => {
            let pr = hub.project(project).ok()?;
            Some((pr.id.clone(), pr.path.canonicalize().ok()?))
        }
    }
}

/// Type-check and lint problems a checkout's change introduced (vs its base), checking it first
/// when edits came after the last check. Without path or project: every checked worktree.
async fn diagnostics(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    if q.path.is_none() && q.project.is_none() {
        return Json(hub.diag.all()).into_response();
    }
    let Some((project, wt)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "that folder isn't in a project this hub knows: add it with `gm project add`");
    };
    let wait = std::time::Duration::from_secs(q.wait.unwrap_or(300).min(1800));
    match tokio::task::spawn_blocking(move || super::diag::report(&hub, &project, &wt, wait)).await {
        Ok(Some(s)) => Json(s).into_response(),
        Ok(None) => err(StatusCode::INTERNAL_SERVER_ERROR, "no report"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// The project's resolved toolchain (see `gm tools`).
async fn tools(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "unknown project");
    };
    let langs = hub.project(Some(&project)).ok().and_then(|p| p.index().map(|i| i.summary().languages.into_iter().collect())).unwrap_or_default();
    match tokio::task::spawn_blocking(move || crate::toolchain::resolve(&root, &langs)).await {
        Ok(t) => Json(t).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn code_ast(State(hub): State<SharedHub>, Query(q): Query<AstQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    let mut langs = Vec::new();
    for l in q.lang.split(',').map(str::trim).filter(|l| !l.is_empty()) {
        match crate::index::Lang::from_name(l) {
            Some(crate::index::Lang::TypeScript) if !q.lang.contains("tsx") => langs.extend([crate::index::Lang::TypeScript, crate::index::Lang::Tsx]),
            Some(x) => langs.push(x),
            None => return err(StatusCode::BAD_REQUEST, format!("unknown language `{l}`: use rust, python, typescript, tsx, javascript, go or csharp")),
        }
    }
    if q.pattern.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "pass a pattern, like `$A.unwrap()`");
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 2000);
    let tests = q.tests.unwrap_or(true);
    match tokio::task::spawn_blocking(move || {
        let c = crate::ast::compile(&q.pattern, &langs);
        crate::ast::search(&idx, &c, &q.path, tests, limit)
    })
    .await
    {
        Ok(r) => Json(r).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct GraphQuery {
    project: Option<String>,
    /// Folder to show, one level at a time. Without it: the old file graph (top 300 files).
    dir: Option<String>,
    tests: Option<bool>,
}

async fn code_graph(State(hub): State<SharedHub>, Query(q): Query<GraphQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    match q.dir {
        Some(dir) => {
            let tests = q.tests.unwrap_or(true);
            match tokio::task::spawn_blocking(move || idx.module_graph(&dir, tests)).await {
                Ok(g) => Json(g).into_response(),
                Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
        None => Json(idx.graph(300)).into_response(),
    }
}

#[derive(Deserialize)]
struct ForgeQuery {
    project: Option<String>,
    #[serde(default)]
    refresh: bool,
}

/// The project's pull requests, CI/CD runs, issues and project boards on its forge (GitHub),
/// for when the forge stays the origin. Cached for a minute; `refresh=true` refetches.
async fn forge_view(State(hub): State<SharedHub>, Query(q): Query<ForgeQuery>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    Json(hub.forge.view(&p.id, &p.path, q.refresh).await).into_response()
}

/// Deployable units (services, apps, lambdas, jobs, infrastructure) and how they connect.
/// Built once per index (about 1.5 s on a 22k-file monorepo), then served from memory.
async fn services_topology(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let idx = with_index!(hub, q.project);
    match tokio::task::spawn_blocking(move || serde_json::to_value(idx.topology())).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn code_reindex(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let h = hub.clone();
    match tokio::task::spawn_blocking(move || h.reindex_project(&p)).await {
        Ok(Ok(idx)) => Json(idx.summary()).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct ChangesQ {
    project: Option<String>,
    base: Option<String>,
    rev: Option<String>,
    depth: Option<usize>,
    #[serde(default)]
    sources_only: bool,
    mentions: Option<bool>,
}

/// Change impact: changed symbols, impacted files, tests and packages to run (see `crate::impact`).
async fn code_changes(State(hub): State<SharedHub>, Query(q): Query<ChangesQ>) -> Response {
    let (p, idx) = match index_for(&hub, q.project.as_deref()) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let r = tokio::task::spawn_blocking(move || {
        let req = crate::impact::Request { base: q.base.as_deref(), configured_base: None, rev: q.rev.as_deref(), depth: q.depth.unwrap_or(2), sources_only: q.sources_only, mentions: q.mentions.unwrap_or(true) };
        crate::impact::analyze(&p.path, &idx, &req)
    })
    .await;
    match r {
        Ok(Ok(rep)) => Json(rep).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ---- dependencies ----

#[derive(Deserialize)]
struct DepsQ {
    project: Option<String>,
    #[serde(default)]
    rescan: bool,
    purl: Option<String>,
    format: Option<String>,
}

async fn deps_inventory(State(hub): State<SharedHub>, Query(q): Query<DepsQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    match super::deps::inventory(&hub, &p, q.rescan).await {
        Ok(inv) => Json(&*inv).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn deps_package(State(hub): State<SharedHub>, Query(q): Query<DepsQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let Some(purl) = q.purl.as_deref() else { return err(StatusCode::BAD_REQUEST, "purl is required") };
    let inv = match super::deps::inventory(&hub, &p, false).await {
        Ok(i) => i,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let Some(c) = inv.components.iter().find(|c| c.purl == purl) else { return err(StatusCode::NOT_FOUND, "no such package in this project") };
    let findings: Vec<_> = inv.findings.iter().filter(|f| f.purl == c.purl).collect();
    // Other versions of the same package pinned elsewhere in the project.
    let others: Vec<&str> = inv.components.iter().filter(|o| o.name == c.name && o.ecosystem == c.ecosystem && o.purl != c.purl).map(|o| o.version.as_str()).collect();
    let versions = if c.public { super::deps::versions(&hub, c.ecosystem, &c.name).await } else { Value::Null };
    Json(json!({
        "component": c,
        "class_label": c.license_class.label(),
        "findings": findings,
        "other_versions": others,
        "releases": versions,
        "project_license": inv.project.spdx,
    }))
    .into_response()
}

async fn deps_sbom(State(hub): State<SharedHub>, Query(q): Query<DepsQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let inv = match super::deps::inventory(&hub, &p, false).await {
        Ok(i) => i,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let (doc, suffix) = match q.format.as_deref().unwrap_or("cyclonedx") {
        "cyclonedx" | "cdx" => (crate::deps::cyclonedx(&inv, &p.name), "cdx"),
        "spdx" => (crate::deps::spdx(&inv, &p.name), "spdx"),
        f => return err(StatusCode::BAD_REQUEST, format!("unknown format `{f}`: use cyclonedx or spdx")),
    };
    let name: String = p.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    (
        [
            (axum::http::header::CONTENT_TYPE, "application/json".to_string()),
            (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.{suffix}.json\"")),
        ],
        serde_json::to_string_pretty(&doc).unwrap_or_default(),
    )
        .into_response()
}

// ---- repo snapshot (for nodes without a checkout of the project) ----

async fn repo_snapshot(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let repo = match hub.project(q.project.as_deref()) {
        Ok(p) => p.path.clone(),
        Err(e) => return project_err(e),
    };
    let built = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(enc);
        let walker = ignore::WalkBuilder::new(&repo)
            .hidden(false)
            .filter_entry(|e| !e.file_name().to_str().map(skip_dir).unwrap_or(false))
            .build();
        for entry in walker.flatten() {
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            if entry.metadata().map(|m| m.len() > 20_000_000).unwrap_or(true) {
                continue;
            }
            let rel = entry.path().strip_prefix(&repo)?;
            tar.append_path_with_name(entry.path(), rel)?;
        }
        Ok(tar.into_inner()?.finish()?)
    })
    .await;
    match built {
        Ok(Ok(bytes)) => ([(header::CONTENT_TYPE, "application/gzip")], bytes).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Incremental sync: only files that differ from what the node has, plus deletes (see `crate::sync`).
async fn repo_sync(State(hub): State<SharedHub>, Query(q): Query<ProjQ>, Json(req): Json<crate::sync::SyncRequest>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let h = hub.clone();
    let built = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<(String, Vec<u8>)>> {
        match h.sync.diff(&p.id, &p.path, &req)? {
            crate::sync::Diff::UnknownBase => Ok(None),
            crate::sync::Diff::Ok { manifest, changed, deleted, full } => {
                let bytes = crate::sync::build_archive(&p.path, &manifest, &changed, deleted, full)?;
                Ok(Some((manifest.id.clone(), bytes)))
            }
        }
    })
    .await;
    match built {
        Ok(Ok(Some((id, bytes)))) => ([(header::CONTENT_TYPE, "application/gzip".to_string()), (header::ETAG, format!("\"{id}\""))], bytes).into_response(),
        Ok(Ok(None)) => (StatusCode::CONFLICT, Json(json!({ "error": "unknown base manifest", "need": "have" }))).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ---- server-sent events ----

async fn events(State(hub): State<SharedHub>) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let rx = hub.events.subscribe();
    let stream = futures_util::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let e = SseEvent::default().event(ev.name).data(ev.data.to_string());
                    return Some((Ok(e), rx));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}
