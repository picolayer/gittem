//! REST, SSE and WebSocket routes under /api.

use std::convert::Infallible;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{StatusCode, header},
    response::{
        IntoResponse, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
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
        .route("/code/explore", post(code_explore))
        .route("/context", post(context_answer))
        .route("/context/ledger", get(context_ledger))
        .route("/notes", get(notes_get).post(notes_post))
        .route("/why", get(why_get))
        .route("/edit", post(edit_post))
        .route("/code/symbols/{id}", get(code_symbol))
        .route("/code/references/{id}", get(code_references))
        .route("/code/map", get(code_map))
        .route("/code/ast", get(code_ast))
        .route("/diagnostics", get(diagnostics))
        .route("/code/precise-references", get(precise_references))
        .route("/coverage", get(coverage_history))
        .route("/coverage/run", post(coverage_run))
        .route("/coverage/patch", get(coverage_patch))
        .route("/secrets", get(secrets_view))
        .route("/secrets/sync", post(secrets_sync))
        .route("/tools", get(tools))
        .route("/code/graph", get(code_graph))
        .route("/services", get(services_topology))
        .route("/local-services", get(local_services))
        .route("/local-services/{name}/logs", get(local_service_logs))
        .route("/local-services/{name}/{action}", post(local_service_action))
        .route("/forge", get(forge_view))
        .route("/ci/failure", get(ci_failure))
        .route("/ci/report", get(ci_report))
        .route("/ci/flaky", get(ci_flaky))
        .route("/ci/times", get(ci_times))
        .route("/ci/escapes", get(ci_escapes))
        .route("/verify", post(verify_record))
        .route("/verified", get(verified_get))
        .route("/base-impact", get(base_impact))
        .route("/worktrees", get(worktrees_view).post(super::lifecycle::create))
        .route("/worktrees/lifecycle", get(super::lifecycle::status))
        .route("/worktrees/remove", post(super::lifecycle::remove))
        .route("/worktrees/setup", post(super::lifecycle::setup))
        .route("/worktrees/restore", post(super::lifecycle::restore))
        .route("/worktrees/stop-services", post(super::lifecycle::stop_services))
        .route("/worktrees/template", post(super::lifecycle::build_template))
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

pub(super) fn err(status: StatusCode, msg: impl Into<String>) -> Response {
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
    let mine = q.here.as_deref().and_then(|h| {
        rep.work
            .iter()
            .filter(|w| w.kind == "worktree" && (h == w.id || h.starts_with(&format!("{}/", w.id))))
            .max_by_key(|w| w.id.len())
    });
    if let Some(m) = mine {
        let overlaps: Vec<_> = rep.overlaps.iter().filter(|o| o.a == m.id || o.b == m.id).collect();
        v["you"] = json!({ "work": m, "overlaps": overlaps });
    }
    if let Some(paths) = q.paths.as_deref().filter(|s| !s.is_empty()) {
        let label: std::collections::HashMap<&str, &super::conflicts::Work> =
            rep.work.iter().map(|w| (w.id.as_str(), w)).collect();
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
                None => {
                    super::deps::inventory(&h, &p, false).await.ok().and_then(|i| serde_json::to_value(&i.summary).ok())
                }
            }
        })
    };
    let (dead, comments, forge, deps) = tokio::join!(
        tokio::time::timeout(wait, dead),
        tokio::time::timeout(wait, comments),
        tokio::time::timeout(wait, forge),
        tokio::time::timeout(wait, deps)
    );
    let ok = |r: Result<Result<Option<Value>, tokio::task::JoinError>, tokio::time::error::Elapsed>| {
        r.ok().and_then(|r| r.ok()).flatten()
    };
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

async fn add_watch(
    State(hub): State<SharedHub>,
    headers: axum::http::HeaderMap,
    Json(mut n): Json<super::watches::NewWatch>,
) -> Response {
    n.agent = request_agent(&headers);
    if n.resume {
        // Park: resume the agent session last seen in that worktree when something needs it.
        if n.wake.is_some() {
            return err(StatusCode::BAD_REQUEST, "give resume or wake, not both");
        }
        let Some(wt) = n.worktree.clone() else {
            return err(StatusCode::BAD_REQUEST, "resume needs the worktree the agent works in");
        };
        let Some((session, agent)) = hub.context.session_in(std::path::Path::new(&wt)) else {
            return err(
                StatusCode::CONFLICT,
                format!(
                    "no agent session seen in {wt} yet: gittem learns sessions from its hooks (gm context install claude)"
                ),
            );
        };
        if !agent.is_empty() && agent != "Claude Code" {
            return err(
                StatusCode::BAD_REQUEST,
                format!("resume knows how to resume Claude Code sessions, not {agent}: give wake"),
            );
        }
        n.wake = Some(super::watches::resume_command(&wt, &session));
        n.events.get_or_insert_with(|| super::watches::PARK_KINDS.iter().map(|k| k.to_string()).collect());
    }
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
    scan_project(&hub, q, "comments", |_, idx| {
        idx.map(crate::comments::analyze).ok_or_else(|| anyhow::anyhow!("the project isn't indexed yet"))
    })
    .await
}

async fn deadcode(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    scan_project(&hub, q, "deadcode", |_, idx| {
        idx.map(crate::deadcode::analyze).ok_or_else(|| anyhow::anyhow!("the project isn't indexed yet"))
    })
    .await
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
                if let Some(v) = idx.derived("checks:tree", || {
                    crate::checks::run(&p.path, crate::checks::Mode::Tree, None)
                        .ok()
                        .and_then(|r| serde_json::to_value(&r).ok())
                }) {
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
    /// Run the command with this stage's secrets.
    #[serde(default)]
    stage: Option<String>,
}

/// The agent behind a request: `gm mcp` and agent-run `gm` commands send `x-gittem-agent`.
/// Requests without it are a person's (the GUI). Anything holding the hub token can leave it
/// out, so this sorts honest callers; it is not a boundary (docs/guide/secrets.md).
pub(super) fn request_agent(h: &axum::http::HeaderMap) -> Option<String> {
    h.get("x-gittem-agent")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(64).collect())
}

async fn create_job(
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
        let depth = a.get("depth").and_then(Value::as_u64).unwrap_or(2) as usize;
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
    let who =
        super::state::JobWho { agent: request_agent(&headers), stage: body.stage.filter(|s| !s.trim().is_empty()) };
    match hub.create_job(command, &body.node, body.sync, project, selection, who) {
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
fn index_for(
    hub: &SharedHub,
    project: Option<&str>,
) -> Result<(std::sync::Arc<Project>, std::sync::Arc<crate::index::CodeIndex>), Response> {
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

/// The project and its index: `(project, index)`.
macro_rules! with_project_index {
    ($hub:expr, $project:expr) => {
        match index_for(&$hub, $project.as_deref()) {
            Ok(x) => x,
            Err(r) => return r,
        }
    };
}

/// An answer from the index, with what it may be missing in the `x-gittem-index` header
/// (`hub/fresh.rs`). `scope`: the folder the answer covers.
fn answered(p: &Project, idx: &crate::index::CodeIndex, v: serde_json::Value, scope: Option<&str>) -> Response {
    let f = super::fresh::report(p, idx, &v, scope);
    with_index_header(Json(v).into_response(), &f)
}

fn with_index_header(mut r: Response, report: &serde_json::Value) -> Response {
    if let Ok(h) = axum::http::HeaderValue::from_str(&super::fresh::header_value(report)) {
        r.headers_mut().insert("x-gittem-index", h);
    }
    r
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
    let (p, idx) = with_project_index!(hub, q.project);
    match idx.file(&q.path) {
        Some((f, syms)) => {
            let v = json!({ "path": f.path, "lang": f.lang.name(), "content": &*f.content, "symbols": syms });
            answered(&p, &idx, v, None)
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
    let (p, idx) = with_project_index!(hub, q.project);
    let limit = q.limit.unwrap_or(50).min(500);
    let found = idx.search_in(&q.q, limit, q.tests.unwrap_or(true));
    // Words, not a name: the best symbols of a full-text search instead of nothing.
    if found.is_empty() && q.q.split_whitespace().count() > 1 {
        let tests = q.tests.unwrap_or(false);
        let ix = idx.clone();
        return match tokio::task::spawn_blocking(move || {
            let r = ix.explore(&q.q, &crate::index::ExploreOptions { limit: limit.min(50), budget: 0, tests });
            let mut out = Vec::new();
            for f in &r.files {
                for s in f.symbols.iter().take(3) {
                    if let Some(i) = ix.symbol_by_id(&s.id) {
                        out.push(ix.sym(i).clone());
                    }
                }
            }
            out.truncate(limit);
            out
        })
        .await
        {
            Ok(v) => answered(&p, &idx, json!(v), None),
            Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
    }
    answered(&p, &idx, json!(found), None)
}

#[derive(Deserialize)]
struct ExploreBody {
    q: String,
    project: Option<String>,
    limit: Option<usize>,
    /// Characters of code to return with the files.
    budget: Option<usize>,
    tests: Option<bool>,
}

async fn code_explore(State(hub): State<SharedHub>, Json(b): Json<ExploreBody>) -> Response {
    let (p, idx) = with_project_index!(hub, b.project);
    let opt = crate::index::ExploreOptions {
        limit: b.limit.unwrap_or(10).clamp(1, 100),
        budget: b.budget.unwrap_or(0).min(100_000),
        tests: b.tests.unwrap_or(false),
    };
    match tokio::task::spawn_blocking(move || {
        let t = std::time::Instant::now();
        let r = idx.explore(&b.q, &opt);
        let mut v = serde_json::to_value(&r).unwrap_or_default();
        v["ms"] = json!(t.elapsed().as_millis() as u64);
        let mut f = super::fresh::report(&p, &idx, &v, None);
        f["files"] = json!(idx.files.len());
        v["index"] = f;
        v
    })
    .await
    {
        Ok(v) => {
            let f = v["index"].clone();
            with_index_header(Json(v).into_response(), &f)
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn notes_get(State(hub): State<SharedHub>, Query(q): Query<super::context::NotesRequest>) -> Response {
    match tokio::task::spawn_blocking(move || super::context::notes_list(&hub, &q)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn why_get(State(hub): State<SharedHub>, Query(q): Query<super::context::NotesRequest>) -> Response {
    match tokio::task::spawn_blocking(move || super::context::why(&hub, &q)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn edit_post(State(hub): State<SharedHub>, Json(q): Json<super::edit::EditRequest>) -> Response {
    match tokio::task::spawn_blocking(move || super::edit::edit(&hub, &q)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn notes_post(
    State(hub): State<SharedHub>,
    headers: axum::http::HeaderMap,
    Json(q): Json<super::context::NotesRequest>,
) -> Response {
    let agent = request_agent(&headers);
    match tokio::task::spawn_blocking(move || super::context::notes_add(&hub, &q, agent)).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn context_answer(State(hub): State<SharedHub>, Json(req): Json<super::context::Request>) -> Response {
    match tokio::task::spawn_blocking(move || super::context::answer(&hub, &req)).await {
        Ok(a) => Json(a).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct LedgerQ {
    session: Option<String>,
    limit: Option<usize>,
}

async fn context_ledger(State(hub): State<SharedHub>, Query(q): Query<LedgerQ>) -> Response {
    Json(json!({ "entries": hub.context.ledger(q.session.as_deref(), q.limit.unwrap_or(100).clamp(1, 2000)) }))
        .into_response()
}

async fn code_symbol(State(hub): State<SharedHub>, Path(id): Path<String>, Query(q): Query<ProjQ>) -> Response {
    let (p, idx) = with_project_index!(hub, q.project);
    match idx.symbol_by_id(&id) {
        Some(i) => {
            let v = json!(idx.symbol_detail(i));
            answered(&p, &idx, v, None)
        }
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
    let (p, idx) = with_project_index!(hub, q.project);
    let Some(i) = idx.symbol_by_id(&id) else { return err(StatusCode::NOT_FOUND, "no such symbol") };
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let all = q.all.unwrap_or(false);
    let ix = idx.clone();
    match tokio::task::spawn_blocking(move || {
        let (refs, total, unlinked) = ix.references(i, limit, all);
        json!({ "symbol": ix.sym(i), "total": total, "unlinked": unlinked, "references": refs })
    })
    .await
    {
        Ok(v) => answered(&p, &idx, v, None),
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
    let (p, idx) = with_project_index!(hub, q.project);
    let budget = q.budget.unwrap_or(8000).clamp(500, 200_000);
    let tests = q.tests.unwrap_or(false);
    let (ix, dir) = (idx.clone(), q.dir.clone());
    match tokio::task::spawn_blocking(move || ix.repo_map(&q.dir, budget, tests)).await {
        Ok(map) => answered(&p, &idx, json!({ "map": map }), Some(dir.as_str())),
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
                if let Some(w) =
                    hub.worktrees(&pr.id).into_iter().filter(|w| p.starts_with(&w.path)).max_by_key(|w| w.path.len())
                {
                    return Some((pr.id.clone(), std::path::PathBuf::from(&w.path)));
                }
            }
            if let Some(found) = projects
                .iter()
                .find(|pr| pr.path.canonicalize().is_ok_and(|r| p.starts_with(&r)))
                .map(|pr| (pr.id.clone(), pr.path.canonicalize().unwrap()))
            {
                return Some(found);
            }
            // A worktree made a moment ago, before the watcher listed it: ask git which repository it is.
            let repo = crate::worktree::Repo::discover(&p).ok()?;
            let top = std::process::Command::new(crate::sysdetect::git())
                .arg("-C")
                .arg(&p)
                .args(["rev-parse", "--show-toplevel"])
                .output()
                .ok()
                .map(|o| std::path::PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))?;
            let pr = projects.iter().find(|pr| pr.path.canonicalize().is_ok_and(|r| r == repo.main))?;
            Some((pr.id.clone(), top.canonicalize().ok()?))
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
        return err(
            StatusCode::NOT_FOUND,
            "that folder isn't in a project this hub knows: add it with `gm project add`",
        );
    };
    let wait = std::time::Duration::from_secs(q.wait.unwrap_or(300).min(1800));
    match tokio::task::spawn_blocking(move || super::diag::report(&hub, &project, &wt, wait)).await {
        Ok(Some(s)) => Json(s).into_response(),
        Ok(None) => err(StatusCode::INTERNAL_SERVER_ERROR, "no report"),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
struct PreciseQuery {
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
async fn precise_references(State(hub): State<SharedHub>, Query(q): Query<PreciseQuery>) -> Response {
    let Some((_, wt)) = locate_checkout(&hub, Some(&q.path), None) else {
        return err(StatusCode::NOT_FOUND, "that folder isn't in a project this hub knows");
    };
    let wait = std::time::Duration::from_secs(q.wait.unwrap_or(20).min(300));
    match tokio::task::spawn_blocking(move || super::lsp::references(&hub, &wt, &q.file, q.line, &q.name, wait)).await {
        Ok(a) => Json(a).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// The project's coverage over time: one point per kept run, newest last.
async fn coverage_history(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "unknown project");
    };
    let tracked = super::cov::tracking_enabled(&root);
    let running = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref())
        .is_some_and(|(p, _)| super::cov::running_full(&hub, &p));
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

/// The project's secrets as names only (never values): per stage what is on this machine and
/// where each came from, the policy agents work under, and the recent audit log.
async fn secrets_view(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "unknown project");
    };
    match tokio::task::spawn_blocking(move || {
        use crate::secrets as s;
        let (policy, from) = match s::load_policy(&root, false) {
            Ok(x) => x,
            // No policy in this checkout: still show what another checkout of the same repo
            // synced (the store is keyed by repo, not folder). Agents get none of it here.
            Err(_) => {
                let mut stored: Vec<serde_json::Value> = std::fs::read_dir(s::dir(&root))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| {
                        let stage = e.file_name().to_str()?.strip_suffix(".json")?.to_string();
                        let m = s::read_meta(&root, &stage)?;
                        let names: Vec<serde_json::Value> = m.names.iter().map(|(n, x)| serde_json::json!({ "name": n, "kind": x.kind, "from": x.from, "agents": false })).collect();
                        Some(serde_json::json!({ "stage": stage, "synced_at": m.synced_at, "names": names, "failed": m.failed, "agents": false }))
                    })
                    .collect();
                stored.sort_by_key(|v| std::cmp::Reverse(v["synced_at"].as_u64()));
                return serde_json::json!({ "configured": false, "keystore": s::keystore(), "stored": stored });
            }
        };
        let agent_policy = s::load_policy(&root, true).map(|(_, f)| f).map_err(|e| e.to_string());
        let stages: Vec<String> = if policy.stages.is_empty() { vec![policy.default_stage()] } else { policy.stages.clone() };
        let stages: Vec<serde_json::Value> = stages
            .iter()
            .map(|st| {
                let m = s::read_meta(&root, st);
                let names: Vec<serde_json::Value> = m.as_ref().map(|m| m.names.iter().map(|(n, x)| serde_json::json!({ "name": n, "kind": x.kind, "from": x.from, "agents": !policy.agents.deny.iter().any(|g| globset::Glob::new(g).is_ok_and(|g| g.compile_matcher().is_match(n))) })).collect()).unwrap_or_default();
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

/// The checkout's local services (`.gittem/services.yaml`) and their state.
async fn local_services(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "that folder isn't in a project this hub knows");
    };
    let (defs, error) = match super::procs::load(&root) {
        Ok(d) => (d, None),
        Err(e) => (Default::default(), Some(e)),
    };
    let services: Vec<Value> =
        defs.iter().map(|(n, d)| json!({ "name": n, "def": d, "status": hub.procs.status(&root, n, d) })).collect();
    // Running elsewhere: the same project's other checkouts.
    let here = root.display().to_string();
    let elsewhere: Vec<_> = hub.procs.all().into_iter().filter(|s| s.checkout != here && s.pid.is_some()).collect();
    Json(json!({ "checkout": here, "file": super::procs::FILE, "configured": root.join(super::procs::FILE).exists(), "error": error, "services": services, "elsewhere": elsewhere })).into_response()
}

#[derive(Deserialize)]
struct SvcQ {
    path: Option<String>,
    project: Option<String>,
    since: Option<u64>,
    last: Option<usize>,
    /// Long-poll: hold up to this many seconds (max 30) for new lines.
    wait: Option<u64>,
}

/// start | stop | restart a local service.
async fn local_service_action(
    State(hub): State<SharedHub>,
    headers: axum::http::HeaderMap,
    Path((name, action)): Path<(String, String)>,
    Query(q): Query<SvcQ>,
) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "that folder isn't in a project this hub knows");
    };
    let agent = request_agent(&headers);
    let defs = match super::procs::load(&root) {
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
async fn local_service_logs(State(hub): State<SharedHub>, Path(name): Path<String>, Query(q): Query<SvcQ>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "that folder isn't in a project this hub knows");
    };
    let since = q.since.unwrap_or(0);
    let last = q.last.unwrap_or(200).min(3000);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(q.wait.unwrap_or(0).min(30));
    loop {
        let (lines, seq) = hub.procs.logs(&root, &name, since, last);
        if !lines.is_empty() || tokio::time::Instant::now() >= deadline {
            let status =
                super::procs::load(&root).ok().and_then(|d| d.get(&name).map(|d| hub.procs.status(&root, &name, d)));
            return Json(json!({ "lines": lines, "seq": seq, "status": status })).into_response();
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

#[derive(serde::Deserialize)]
struct SecretsSyncQuery {
    path: Option<String>,
    project: Option<String>,
    stage: Option<String>,
}

/// Sync a stage from the source now (the person at the GUI asked for it).
async fn secrets_sync(State(hub): State<SharedHub>, Query(q): Query<SecretsSyncQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "unknown project");
    };
    let (policy, _) = match crate::secrets::load_policy(&root, false) {
        Ok(x) => x,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let stage = q.stage.unwrap_or_else(|| policy.default_stage());
    match crate::secrets::sync(&root, &policy, std::slice::from_ref(&stage), None).await {
        Ok(r) => Json(serde_json::json!(
            r.iter()
                .map(|r| serde_json::json!({ "stage": r.stage, "synced": r.synced, "failed": r.failed, "ms": r.ms }))
                .collect::<Vec<_>>()
        ))
        .into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, e.to_string()),
    }
}

/// Run the whole suite under coverage now, in the background (`coverage` event when done).
async fn coverage_run(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "unknown project");
    };
    let started = super::cov::start_full(&hub, &project, &root);
    Json(serde_json::json!({ "started": started, "running": true })).into_response()
}

/// Which changed lines of a checkout no test runs (runs the affected tests under coverage).
async fn coverage_patch(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, wt)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "that folder isn't in a project this hub knows");
    };
    let wait = std::time::Duration::from_secs(q.wait.unwrap_or(50).min(1800));
    match tokio::task::spawn_blocking(move || super::cov::patch(&hub, &project, &wt, wait)).await {
        Ok(s) => Json(s).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// The project's resolved toolchain (see `gm tools`).
async fn tools(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((project, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return err(StatusCode::NOT_FOUND, "unknown project");
    };
    let langs = hub
        .project(Some(&project))
        .ok()
        .and_then(|p| p.index().map(|i| i.summary().languages.into_iter().collect()))
        .unwrap_or_default();
    match tokio::task::spawn_blocking(move || crate::toolchain::resolve(&root, &langs)).await {
        Ok(t) => Json(t).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn code_ast(State(hub): State<SharedHub>, Query(q): Query<AstQuery>) -> Response {
    let (p, idx) = with_project_index!(hub, q.project);
    let mut langs = Vec::new();
    for l in q.lang.split(',').map(str::trim).filter(|l| !l.is_empty()) {
        match crate::index::Lang::from_name(l) {
            Some(crate::index::Lang::TypeScript) if !q.lang.contains("tsx") => {
                langs.extend([crate::index::Lang::TypeScript, crate::index::Lang::Tsx])
            }
            Some(x) => langs.push(x),
            None => {
                return err(
                    StatusCode::BAD_REQUEST,
                    format!("unknown language `{l}`: use rust, python, typescript, tsx, javascript, go or csharp"),
                );
            }
        }
    }
    if q.pattern.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "pass a pattern, like `$A.unwrap()`");
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 2000);
    let tests = q.tests.unwrap_or(true);
    let (ix, scope) = (idx.clone(), q.path.clone());
    match tokio::task::spawn_blocking(move || {
        let c = crate::ast::compile(&q.pattern, &langs);
        crate::ast::search(&ix, &c, &q.path, tests, limit)
    })
    .await
    {
        Ok(r) => answered(&p, &idx, json!(r), Some(scope.as_str())),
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

#[derive(Deserialize)]
struct CiFailQ {
    project: Option<String>,
    /// Where the asker runs: picks the project when `project` isn't given.
    cwd: Option<String>,
    run: Option<u64>,
    branch: Option<String>,
    pr: Option<u64>,
}

/// Why CI failed: a run's failed jobs, each with its failing tests and the log lines around them.
/// Without `run`, the newest failed run on `branch` (or the PR's branch), when it's the newest run
/// of its workflow there.
async fn ci_failure(State(hub): State<SharedHub>, Query(q): Query<CiFailQ>) -> Response {
    let by_cwd = q
        .project
        .is_none()
        .then(|| {
            q.cwd.as_deref().and_then(|c| {
                hub.projects()
                    .into_iter()
                    .filter(|p| std::path::Path::new(c).starts_with(&p.path))
                    .max_by_key(|p| p.path.as_os_str().len())
                    .map(|p| p.id.clone())
            })
        })
        .flatten();
    let p = match hub.project(q.project.as_deref().or(by_cwd.as_deref())) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let run = match q.run {
        Some(r) => r,
        None => {
            let v = hub.forge.view(&p.id, &p.path, false).await;
            if let Some(e) = &v.error {
                return err(StatusCode::BAD_GATEWAY, e.clone());
            }
            let branch = match (&q.branch, q.pr) {
                (Some(b), _) => b.clone(),
                (None, Some(n)) => match v.open_pulls.iter().chain(v.recent_pulls.iter()).find(|x| x.number == n) {
                    Some(x) => x.branch.clone(),
                    None => {
                        return err(
                            StatusCode::NOT_FOUND,
                            format!("no pull request #{n} among the open and recent ones"),
                        );
                    }
                },
                (None, None) => return err(StatusCode::BAD_REQUEST, String::from("give run, branch or pr")),
            };
            // The newest run of each workflow on the branch; the newest of those that failed.
            let mut seen = std::collections::HashSet::new();
            let latest: Vec<&crate::forge::PipelineRun> = v
                .runs
                .iter()
                .filter(|r| r.branch == branch && r.status == "completed" && seen.insert(r.workflow.clone()))
                .collect();
            match latest.iter().find(|r| matches!(r.conclusion.as_deref(), Some("failure" | "timed_out"))) {
                Some(r) => r.id,
                None if latest.is_empty() => return Json(serde_json::json!({ "text": format!("No finished CI run on `{branch}` among the repository's last 50 runs.") })).into_response(),
                None => return Json(serde_json::json!({ "text": format!("CI isn't failing on `{branch}`: the newest run of each workflow passed or was cancelled ({}).", latest.iter().map(|r| format!("{}: {}", r.workflow, r.conclusion.as_deref().unwrap_or("?"))).collect::<Vec<_>>().join(", ")) })).into_response(),
            }
        }
    };
    let f = crate::forge::run_failure(&p.path, run).await;
    let tests: Vec<String> = f.jobs.iter().flat_map(|j| j.summary.tests.iter().cloned()).collect();
    let text =
        f.render() + &crate::cireport::flaky_note(&p.path, &tests) + &crate::quarantine::note_for(&p.path, &tests);
    Json(serde_json::json!({ "run": f.run, "jobs": f.jobs, "error": f.error, "text": text })).into_response()
}

#[derive(serde::Deserialize)]
struct CiReportQ {
    project: Option<String>,
    cwd: Option<String>,
    days: Option<u64>,
}

/// Where the time goes between push and merge, for the PRs merged in the last `days` (default 30,
/// at most 90). Kept for 10 minutes.
async fn ci_report(State(hub): State<SharedHub>, Query(q): Query<CiReportQ>) -> Response {
    static CACHE: std::sync::LazyLock<
        std::sync::Mutex<
            std::collections::HashMap<(std::path::PathBuf, u64), (std::time::Instant, crate::cireport::Report)>,
        >,
    > = std::sync::LazyLock::new(Default::default);
    let by_cwd = q
        .project
        .is_none()
        .then(|| {
            q.cwd.as_deref().and_then(|c| {
                hub.projects()
                    .into_iter()
                    .filter(|p| std::path::Path::new(c).starts_with(&p.path))
                    .max_by_key(|p| p.path.as_os_str().len())
                    .map(|p| p.id.clone())
            })
        })
        .flatten();
    let p = match hub.project(q.project.as_deref().or(by_cwd.as_deref())) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let days = q.days.unwrap_or(30).clamp(1, 90);
    let key = (p.path.clone(), days);
    let cached = CACHE.lock().ok().and_then(|c| {
        c.get(&key).filter(|(at, _)| at.elapsed() < std::time::Duration::from_secs(600)).map(|(_, r)| r.clone())
    });
    let report = match cached {
        Some(r) => r,
        None => match crate::cireport::report(&p.path, days).await {
            Ok(r) => {
                if let Ok(mut c) = CACHE.lock() {
                    c.insert(key, (std::time::Instant::now(), r.clone()));
                }
                r
            }
            Err(e) => return err(StatusCode::BAD_GATEWAY, e),
        },
    };
    let text = report.render();
    Json(serde_json::json!({ "report": report, "text": text })).into_response()
}

/// Tests that failed and then passed on a re-run of the same commit in GitHub Actions, in the last
/// `days` (default 30, at most 90). Kept for an hour.
async fn ci_flaky(State(hub): State<SharedHub>, Query(q): Query<CiReportQ>) -> Response {
    let by_cwd = q
        .project
        .is_none()
        .then(|| {
            q.cwd.as_deref().and_then(|c| {
                hub.projects()
                    .into_iter()
                    .filter(|p| std::path::Path::new(c).starts_with(&p.path))
                    .max_by_key(|p| p.path.as_os_str().len())
                    .map(|p| p.id.clone())
            })
        })
        .flatten();
    let p = match hub.project(q.project.as_deref().or(by_cwd.as_deref())) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    match crate::cireport::flaky_cached(&p.path, q.days.unwrap_or(crate::cireport::FLAKY_DAYS).clamp(1, 90)).await {
        Ok(f) => {
            let text = f.render();
            Json(serde_json::json!({ "flaky": f, "text": text })).into_response()
        }
        Err(e) => err(StatusCode::BAD_GATEWAY, e),
    }
}

#[derive(Deserialize)]
struct CiTimesQ {
    project: Option<String>,
    cwd: Option<String>,
    days: Option<u64>,
    run: Option<u64>,
}

/// Where CI runs' time goes (L11): one run (`run`), or the slowest successful pull request runs
/// of the last `days` (default 14, at most 60). Kept for 10 minutes.
async fn ci_times(State(hub): State<SharedHub>, Query(q): Query<CiTimesQ>) -> Response {
    static CACHE: std::sync::LazyLock<
        std::sync::Mutex<
            std::collections::HashMap<
                (std::path::PathBuf, Option<u64>, u64),
                (std::time::Instant, crate::citimes::Times),
            >,
        >,
    > = std::sync::LazyLock::new(Default::default);
    let by_cwd = q
        .project
        .is_none()
        .then(|| {
            q.cwd.as_deref().and_then(|c| {
                hub.projects()
                    .into_iter()
                    .filter(|p| std::path::Path::new(c).starts_with(&p.path))
                    .max_by_key(|p| p.path.as_os_str().len())
                    .map(|p| p.id.clone())
            })
        })
        .flatten();
    let p = match hub.project(q.project.as_deref().or(by_cwd.as_deref())) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let days = q.days.unwrap_or(14).clamp(1, 60);
    let key = (p.path.clone(), q.run, days);
    let cached = CACHE.lock().ok().and_then(|c| {
        c.get(&key).filter(|(at, _)| at.elapsed() < std::time::Duration::from_secs(600)).map(|(_, r)| r.clone())
    });
    let t = match cached {
        Some(t) => t,
        None => match crate::citimes::times(&p.path, q.run, days).await {
            Ok(t) => {
                if let Ok(mut c) = CACHE.lock() {
                    c.insert(key, (std::time::Instant::now(), t.clone()));
                }
                t
            }
            Err(e) => return err(StatusCode::BAD_GATEWAY, e),
        },
    };
    let text = t.render();
    Json(serde_json::json!({ "times": t, "text": text })).into_response()
}

/// Escapes (L9): failures on the default branch the merged PRs' checks didn't catch, over the last
/// `days` (default 14, at most 60). Kept for 10 minutes.
async fn ci_escapes(State(hub): State<SharedHub>, Query(q): Query<CiTimesQ>) -> Response {
    static CACHE: std::sync::LazyLock<
        std::sync::Mutex<
            std::collections::HashMap<(std::path::PathBuf, u64), (std::time::Instant, crate::ciescapes::CiEscapes)>,
        >,
    > = std::sync::LazyLock::new(Default::default);
    let by_cwd = q
        .project
        .is_none()
        .then(|| {
            q.cwd.as_deref().and_then(|c| {
                hub.projects()
                    .into_iter()
                    .filter(|p| std::path::Path::new(c).starts_with(&p.path))
                    .max_by_key(|p| p.path.as_os_str().len())
                    .map(|p| p.id.clone())
            })
        })
        .flatten();
    let p = match hub.project(q.project.as_deref().or(by_cwd.as_deref())) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let days = q.days.unwrap_or(14).clamp(1, 60);
    let key = (p.path.clone(), days);
    let cached = CACHE.lock().ok().and_then(|c| {
        c.get(&key).filter(|(at, _)| at.elapsed() < std::time::Duration::from_secs(600)).map(|(_, r)| r.clone())
    });
    let e = match cached {
        Some(e) => e,
        None => match crate::ciescapes::escapes(&p.path, days).await {
            Ok(e) => {
                if let Ok(mut c) = CACHE.lock() {
                    c.insert(key, (std::time::Instant::now(), e.clone()));
                }
                e
            }
            Err(e) => return err(StatusCode::BAD_GATEWAY, e),
        },
    };
    let text = e.render();
    Json(serde_json::json!({ "escapes": e, "text": text })).into_response()
}

#[derive(Deserialize)]
struct VerifyReq {
    cwd: String,
    base: Option<String>,
    #[serde(default)]
    all: bool,
    job: Option<String>,
    timeout: Option<u64>,
    #[serde(default)]
    publish: bool,
}

/// The repository root of `dir`, when it's in a project the hub knows (under its path, or one
/// of its git worktrees).
fn known_root(hub: &SharedHub, dir: &str) -> Result<std::path::PathBuf, Response> {
    known_project(hub, dir).map(|(r, _)| r)
}

fn known_project(hub: &SharedHub, dir: &str) -> Result<(std::path::PathBuf, std::sync::Arc<Project>), Response> {
    let git = |d: &std::path::Path, args: &[&str]| {
        std::process::Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(d)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let root = git(std::path::Path::new(dir), &["rev-parse", "--show-toplevel"])
        .map(std::path::PathBuf::from)
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, format!("{dir} is not in a git repository")))?;
    let common = |d: &std::path::Path| git(d, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let mine = common(&root);
    let projects = hub.projects();
    let known = projects
        .iter()
        .filter(|p| root.starts_with(&p.path))
        .max_by_key(|p| p.path.as_os_str().len())
        .or_else(|| projects.iter().find(|p| mine.is_some() && common(&p.path) == mine));
    match known {
        Some(p) => Ok((root, p.clone())),
        None => Err(err(
            StatusCode::NOT_FOUND,
            format!("{} is not a project this hub knows (gm project add)", root.display()),
        )),
    }
}

#[derive(Deserialize)]
struct CwdQ {
    cwd: String,
}

/// What a rebase onto the default branch would bring to the worktree at `cwd`: whether it reaches
/// the change's tests, files changed on both sides, and which tests to run again.
async fn base_impact(State(hub): State<SharedHub>, Query(q): Query<CwdQ>) -> Response {
    let (root, p) = match known_project(&hub, &q.cwd) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let Some(idx) = p.index() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "the project is still being indexed");
    };
    let Some(base) = super::worktrees::default_branch(&p.path) else {
        return err(StatusCode::NOT_FOUND, "no default branch");
    };
    let Some(head) = super::worktrees::rev(&p.path, &base) else {
        return err(StatusCode::NOT_FOUND, format!("can't read {base}"));
    };
    let short = base.rsplit('/').next().unwrap_or(&base).to_string();
    match tokio::task::spawn_blocking(move || crate::basemove::assess(&root, &idx, &short, &head)).await {
        Ok(Some(b)) => {
            let (title, detail) = crate::basemove::describe(&b);
            Json(json!({ "impact": b, "text": format!("{title}. {detail}") })).into_response()
        }
        Ok(None) => {
            Json(json!({ "impact": null, "text": format!("Up to date with {base}, or no change of its own.") }))
                .into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

static VERIFYING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

/// Verifications that run at once: a quarter of the cores (at least one), or `GITTEM_VERIFY_SLOTS`.
/// The others wait their turn, so several agents' verifications don't slow each other down.
fn verify_slots() -> usize {
    std::env::var("GITTEM_VERIFY_SLOTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get() / 4).unwrap_or(1).max(1))
}

static VERIFY_SLOTS: std::sync::LazyLock<tokio::sync::Semaphore> =
    std::sync::LazyLock::new(|| tokio::sync::Semaphore::new(verify_slots()));

/// Runs `gm verify` on the worktree's committed tree, as the hub, and keeps the signed result.
/// Agents can ask for this; nothing lets them write a result.
async fn verify_record(State(hub): State<SharedHub>, Json(q): Json<VerifyReq>) -> Response {
    use crate::verified;
    let root = match known_root(&hub, &q.cwd) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let dirty = verified::uncommitted(&root);
    if !dirty.is_empty() {
        let n = dirty.len();
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": format!("{n} uncommitted file{}: a verified result is bound to a commit, so commit first", if n == 1 { "" } else { "s" }), "uncommitted": dirty.into_iter().take(20).collect::<Vec<_>>() })),
        )
            .into_response();
    }
    let Some((commit, tree)) = verified::resolve(&root, "HEAD") else {
        return err(StatusCode::BAD_REQUEST, "the worktree has no commit");
    };
    if !VERIFYING.lock().unwrap().insert(root.clone()) {
        return err(StatusCode::CONFLICT, "a verification is already running in this worktree");
    }
    struct Done(std::path::PathBuf);
    impl Drop for Done {
        fn drop(&mut self) {
            VERIFYING.lock().unwrap().remove(&self.0);
        }
    }
    let _done = Done(root.clone());
    let waited = std::time::Instant::now();
    let Ok(_slot) = VERIFY_SLOTS.acquire().await else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "the hub is shutting down");
    };
    let queued_s = (waited.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let started = crate::cireport::timestamp(now);
    let logs = verified::dir().join("logs").join(format!("{}-{now}", &commit[..12]));
    let Ok(exe) = std::env::current_exe() else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "can't find the gm binary");
    };
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("verify")
        .arg("--repo")
        .arg(&root)
        .arg("--json")
        .arg("--logs")
        .arg(&logs)
        .arg("--timeout")
        .arg(q.timeout.unwrap_or(900).clamp(10, 7200).to_string());
    if let Some(b) = &q.base {
        cmd.arg("--base").arg(b);
    }
    if q.all {
        cmd.arg("--all");
    }
    if let Some(j) = &q.job {
        cmd.arg("--job").arg(j);
    }
    // A re-push runs only what changed since the newest passing result on this branch.
    if !q.all && q.job.is_none() {
        cmd.arg("--since").arg("auto");
    }
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = match cmd.output().await {
        Ok(o) => o,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, format!("gm verify didn't start: {e}")),
    };
    let v: Value = match serde_json::from_slice(&out.stdout) {
        Ok(v) => v,
        Err(_) => {
            let e = String::from_utf8_lossy(&out.stderr);
            return err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!(
                    "gm verify failed: {}",
                    e.chars().rev().take(600).collect::<String>().chars().rev().collect::<String>()
                ),
            );
        }
    };
    if verified::resolve(&root, "HEAD").map(|(c, _)| c) != Some(commit.clone()) {
        return err(StatusCode::CONFLICT, "HEAD moved while it ran, so the result isn't recorded");
    }
    let mut rec = verified::from_outcome(&v, &root, &commit, &tree, &started, Some(&logs));
    rec.job = q.job.clone();
    rec.all = q.all;
    verified::sign(&mut rec, &hub.team.me);
    if let Err(e) = verified::save(&rec) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, format!("can't save the result: {e}"));
    }
    let published = if q.publish {
        let status = match verified::publish(&rec, &root, &hub.team.http).await {
            Ok(s) => s,
            Err(e) => format!("not posted to GitHub: {e}"),
        };
        // The record travels with the commit, for `gm ci verified` in CI.
        let (r2, root2) = (rec.clone(), root.clone());
        let pushed = tokio::task::spawn_blocking(move || {
            verified::store_ref(&root2, &r2).and_then(|_| verified::push_ref(&root2, "origin", &r2.commit))
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        Some(match pushed {
            Ok(p) => format!("{status}; {p}"),
            Err(e) => format!("{status}; the record wasn't pushed: {e}"),
        })
    } else {
        None
    };
    let mut text = verified::render(&rec, true, "this hub");
    if queued_s >= 1.0 {
        text.push_str(&format!(
            "Waited {queued_s} s for a free slot ({} verification{} run at once on this machine).\n",
            verify_slots(),
            if verify_slots() == 1 { "" } else { "s" }
        ));
    }
    if let Some(p) = &published {
        text.push_str(&format!("\n{p}\n"));
    }
    Json(json!({ "record": rec, "valid": true, "signer": "this hub", "text": text, "published": published, "queued_s": queued_s })).into_response()
}

#[derive(Deserialize)]
struct VerifiedQ {
    cwd: String,
    rev: Option<String>,
}

/// The kept result for a commit, whether its signature checks out, and whose key signed it.
async fn verified_get(State(hub): State<SharedHub>, Query(q): Query<VerifiedQ>) -> Response {
    use crate::verified;
    let root = match known_root(&hub, &q.cwd) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let rev = q.rev.unwrap_or_else(|| "HEAD".into());
    let Some((commit, tree)) = verified::resolve(&root, &rev) else {
        return err(StatusCode::NOT_FOUND, format!("no commit {rev}"));
    };
    let Some(rec) = verified::load(&commit) else {
        return err(StatusCode::NOT_FOUND, format!("{} has no verified result: run gm verify --record", &commit[..12]));
    };
    let valid = verified::valid(&rec) && rec.tree == tree;
    let signer = if rec.machine.hub == hub.team.me.id {
        "this hub".to_string()
    } else if let Some(p) = hub.team.peers.lock().unwrap().iter().find(|p| p.id == rec.machine.hub) {
        format!("teammate {} ({})", p.user, p.hub_name)
    } else {
        "a key this hub doesn't know".to_string()
    };
    let text = verified::render(&rec, valid, &signer);
    Json(json!({ "record": rec, "valid": valid, "signer": signer, "text": text })).into_response()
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
        let req = crate::impact::Request {
            base: q.base.as_deref(),
            configured_base: None,
            rev: q.rev.as_deref(),
            depth: q.depth.unwrap_or(2),
            sources_only: q.sources_only,
            mentions: q.mentions.unwrap_or(true),
            exact_base: false,
        };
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
    let Some(c) = inv.components.iter().find(|c| c.purl == purl) else {
        return err(StatusCode::NOT_FOUND, "no such package in this project");
    };
    let findings: Vec<_> = inv.findings.iter().filter(|f| f.purl == c.purl).collect();
    // Other versions of the same package pinned elsewhere in the project.
    let others: Vec<&str> = inv
        .components
        .iter()
        .filter(|o| o.name == c.name && o.ecosystem == c.ecosystem && o.purl != c.purl)
        .map(|o| o.version.as_str())
        .collect();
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
    let name: String =
        p.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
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
async fn repo_sync(
    State(hub): State<SharedHub>,
    Query(q): Query<ProjQ>,
    Json(req): Json<crate::sync::SyncRequest>,
) -> Response {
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
        Ok(Ok(Some((id, bytes)))) => {
            ([(header::CONTENT_TYPE, "application/gzip".to_string()), (header::ETAG, format!("\"{id}\""))], bytes)
                .into_response()
        }
        Ok(Ok(None)) => {
            (StatusCode::CONFLICT, Json(json!({ "error": "unknown base manifest", "need": "have" }))).into_response()
        }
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
