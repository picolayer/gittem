//! Work in flight and what needs a person's attention: worktrees, the conflicts between work,
//! context quality, and the attention counts across every feature.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ProjQ, err, project_err};
use crate::hub::state::SharedHub;

pub(super) async fn worktrees_view(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let mut wts = hub.worktrees(&p.id);
    // Pull requests come from the forge cache, which refreshes on its own schedule: slowly while
    // nobody uses the hub.
    let branches = wts.iter().filter(|w| !w.main).filter_map(|w| w.branch.clone()).collect();
    if hub.forge.catch_up(&p.id, &p.path, branches).await {
        crate::hub::worktrees::link_prs(&mut wts, &hub.forge.known_pulls(&p.id));
    }
    // Pull requests are linked by the watcher; fill gaps from what the forge cache already knows.
    if wts.iter().any(|w| w.pr.is_none()) {
        let mut known = wts.clone();
        crate::hub::worktrees::link_prs(&mut known, &hub.forge.known_pulls(&p.id));
        for (w, k) in wts.iter_mut().zip(known) {
            if w.pr.is_none() {
                w.pr = k.pr;
            }
        }
    }
    Json(json!({ "project": p.id, "worktrees": wts, "active": crate::hub::watch::active(&wts) })).into_response()
}

#[derive(Deserialize)]
pub(super) struct ConflictQ {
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

/// The report isn't kept current while nobody uses the hub: whoever comes back waits for it.
/// Returns whether it had to be made.
pub(super) async fn current_conflicts(hub: &SharedHub, project: &str) -> bool {
    let (h, id) = (hub.clone(), project.to_string());
    let wait = std::time::Duration::from_secs(10);
    tokio::task::spawn_blocking(move || h.usage.wait_for_conflicts(&id, wait)).await.unwrap_or(false)
}

pub(super) async fn conflicts_view(State(hub): State<SharedHub>, Query(q): Query<ConflictQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    current_conflicts(&hub, &p.id).await;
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
                let breaks = rep.breaks.iter().filter(|b| b.removes == w.id || b.user == w.id).count();
                let twins = rep.twins.iter().filter(|t| t.a == w.id || t.b == w.id).count();
                let migrations =
                    rep.migrations.iter().filter(|c| c.a == w.id || c.b.as_ref() == Some(&w.id)).count();
                if mine.is_empty() && w.base_conflicts.is_empty() && breaks + twins + migrations == 0 {
                    return None;
                }
                Some(json!({
                    "id": w.id, "kind": w.kind, "pr": w.pr, "branch": w.branch,
                    "high": high, "low": mine.len() - high, "rebase": w.base_conflicts.len(), "breaks": breaks, "twins": twins,
                    "migrations": migrations,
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
        let (dir, target) = (std::path::PathBuf::from(&m.id), m.target.clone());
        let dropped = tokio::task::spawn_blocking(move || crate::dropped::check(&dir, &target, None)).await;
        if let Ok(Some(d)) = dropped {
            v["you"]["dropped"] = json!({ "questions": d.lines(), "not_checked": d.not_checked });
        }
    }
    if let Some(paths) = q.paths.as_deref().filter(|s| !s.is_empty()) {
        let label: std::collections::HashMap<&str, &crate::hub::conflicts::Work> =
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
pub(super) async fn context_quality(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let h = hub.clone();
    let r = tokio::task::spawn_blocking(move || -> anyhow::Result<Value> {
        let (rules, checks) = crate::hub::context_quality_inputs(&p)?;
        let (snap, parts, agents, detail) = crate::hub::context_quality::evaluate(&rules, checks.as_deref());
        h.context_history.record(&p.id, snap.clone());
        let (sizes, refreshing) = crate::hub::context_quality::size_history_cached(&p.path);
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
pub(super) async fn attention(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let id = p.id.clone();
    current_conflicts(&hub, &id).await;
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
    // The state of the registry lookup goes along: 0 vulnerable means nothing before one ended.
    let summary = |i: &crate::deps::Inventory, status: String| {
        let mut v = serde_json::to_value(&i.summary).ok()?;
        v["lookup"] = status.into();
        Some(v)
    };
    let last_deps = hub.deps.last(&p.id).and_then(|i| summary(&i, hub.deps.status(&p.id, &i)));
    let deps = {
        let (h, p) = (hub.clone(), p.clone());
        tokio::spawn(async move {
            match last_deps {
                Some(v) => Some(v),
                None => crate::hub::deps::inventory(&h, &p, false)
                    .await
                    .ok()
                    .and_then(|i| summary(&i, i.enrichment.status.clone())),
            }
        })
    };
    let (dead, comments, forge, deps) = tokio::join!(
        tokio::time::timeout(wait, dead),
        tokio::time::timeout(wait, comments),
        tokio::time::timeout(wait, forge),
        tokio::time::timeout(wait, deps)
    );
    // A part that is null for now, as against one there is nothing to say about: a repository that
    // isn't on GitHub has no pull requests however often the GUI asks.
    let indexing = !p.indexed() && p.status() != "error";
    let mut pending: Vec<&str> = Vec::new();
    for (part, late) in [
        ("dead_code", dead.is_err() || indexing),
        ("comments", comments.is_err() || indexing),
        ("pulls", forge.is_err()),
        ("deps", deps.is_err()),
        ("conflicts", hub.conflicts_for(&id).is_none()),
    ] {
        if late {
            pending.push(part);
        }
    }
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
            "breaks": r.breaks.len(),
            "twins": r.twins.len(),
            "migrations": r.migrations.len(),
            "work": r.work.len(),
            "computed_at": r.computed_at,
        })
    });
    // What agents left outside the repository: the ledger's open entries and their watches and jobs.
    let effects = {
        hub.effects.close_exited();
        let mut open = hub.effects.list(|e| e.open() && e.project.as_deref() == Some(id.as_str()));
        open.extend(crate::hub::context::live_effects(&hub, Some(&id), 0));
        json!({
            "open": open.len(),
            "leftovers": open.iter().filter(|e| crate::effects::leftover(&e.effect.kind)).count(),
        })
    };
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
        json!({ "vulnerable": n(&s, "vulnerable"), "license_errors": n(&s, "license_errors"), "license_warnings": n(&s, "license_warnings"), "deprecated": n(&s, "deprecated"), "outdated": n(&s, "outdated"), "total": n(&s, "total"), "public": n(&s, "public"), "advisories_unchecked": n(&s, "advisories_unchecked"), "registry_unchecked": n(&s, "registry_unchecked"), "lookup": s["lookup"] })
    });
    let dead = dead.map(|d| json!({ "symbols": n(&d, "symbols_total"), "files": len(&d, "files"), "lines": n(&d, "symbol_lines") + n(&d, "file_lines") }));
    let comments = comments.map(|c| {
        let todo: u64 = c.get("marker_counts").and_then(|m| m.as_object()).map(|m| m.values().filter_map(|x| x.as_u64()).sum()).unwrap_or(0);
        json!({ "todo": todo, "commented_out": n(&c, "commented_out_total"), "suppressions": n(&c, "suppressions_total"), "stale_refs": n(&c, "stale_refs_total") })
    });
    let team = {
        let o = crate::hub::team::overview(&hub);
        let peers = o["peers"].as_array().cloned().unwrap_or_default();
        let m = crate::hub::team::messages(&hub, None, Some("me"), None, 1);
        let b = crate::hub::team::board_view(&hub, hub.team.repo_of(&p).as_deref());
        let open = b["tasks"].as_array().map(|a| a.iter().filter(|t| t["status"] != "done").count()).unwrap_or(0);
        json!({ "peers": peers.len(), "online": peers.iter().filter(|x| x["online"] == true).count(), "unread": m["unread"], "open_tasks": open, "leases": b["leases"].as_array().map(|a| a.len()).unwrap_or(0) })
    };
    Json(json!({
        "project": id,
        "team": team,
        "conflicts": conflicts,
        "worktrees": worktrees,
        "watches": watches,
        "effects": effects,
        "pulls": pulls,
        "context": context,
        "deps": deps,
        "dead_code": dead,
        "comments": comments,
        "pending": pending,
    }))
    .into_response()
}

#[derive(Deserialize)]
pub(super) struct ElsewhereQ {
    name: String,
    /// The checkout asking: its own uses aren't elsewhere.
    path: String,
    project: Option<String>,
}

/// Who uses a name outside a checkout: other worktrees and open pull requests that start using
/// it, and the target branch since the checkout branched (AS13).
pub(super) async fn elsewhere(State(hub): State<SharedHub>, Query(q): Query<ElsewhereQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    current_conflicts(&hub, &p.id).await;
    let rep = hub.conflicts.lock().unwrap().get(&p.id).cloned();
    let uses = tokio::task::spawn_blocking(move || {
        crate::hub::conflicts::breaks::elsewhere(rep.as_deref(), std::path::Path::new(&q.path), &q.name)
    })
    .await
    .unwrap_or_default();
    let uses: Vec<Value> = uses.into_iter().map(|(w, at)| json!({ "where": w, "at": at })).collect();
    Json(json!({ "uses": uses })).into_response()
}
