//! REST, SSE and WebSocket routes under /api.

use std::convert::Infallible;
use std::time::Duration;

use axum::{
    Json, Router,
    extract::State,
    http::StatusCode,
    response::{
        IntoResponse, Response,
        sse::{Event as SseEvent, KeepAlive, Sse},
    },
    routing::{delete, get, post},
};
use futures_util::Stream;
use serde::Deserialize;
use serde_json::json;

use super::projects::ProjectError;
use super::state::SharedHub;

mod build_cache;
mod changelog;
mod checkout;
mod ci;
mod code;
mod context;
mod contracts;
mod deps;
mod docs;
mod effects;
pub(in crate::hub) mod extensions;
mod feedback;
pub(super) mod github;
pub(in crate::hub) mod inbox;
mod keys;
mod local_services;
mod nodes;
mod projects;
mod repo;
mod resources;
mod rules;
pub(in crate::hub) mod secrets;
mod similar;
mod verify;
mod watches;
mod work;

use build_cache::{build_caches, switch_build_cache};
use checkout::{coverage_history, coverage_patch, coverage_run, diagnostics, precise_references, tools};
use ci::{ci_check, ci_escapes, ci_failure, ci_flaky, ci_quarantined, ci_report, ci_times, forge_view};
use code::{
    code_ast, code_changes, code_explore, code_file, code_files, code_graph, code_map, code_references, code_reindex,
    code_summary, code_symbol, code_symbols, services_topology,
};
use context::{context_answer, context_ledger, edit_post, notes_check, notes_get, notes_post, why_get};
use deps::{deps_inventory, deps_package, deps_sbom};
use effects::{effect_done, effects};
use github::{github_app_new, github_app_remove, github_usage};
use local_services::{local_service_action, local_service_logs, local_services};
use nodes::{cancel_job, create_job, job, jobs, node_connect, nodes};
use projects::{add_project, projects, reindex_project, remove_project};
use repo::{repo_snapshot, repo_sync};
use resources::{memory, need as resource_need, ran as resource_ran, resources, set_memory};
use rules::{checks, comments, deadcode, generators, known_violations, mcp_configs, rules, run_checks};
use secrets::{secrets_sync, secrets_view};
use verify::{base_impact, verified_get, verify_record};
use watches::{add_watch, list_watches, ready, remove_watch, watch_events};
use work::{attention, conflicts_view, context_quality, elsewhere, worktrees_view};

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
        .route("/mcp-keys", get(keys::list).post(keys::add))
        .route("/mcp-keys/{id}", delete(keys::revoke))
        .route("/checks", get(checks))
        .route("/checks/known", get(known_violations))
        .route("/generators", get(generators))
        .route("/contracts", get(contracts::contracts))
        .route("/checks/run", post(run_checks))
        .route("/nodes", get(nodes))
        .route("/nodes/connect", get(node_connect))
        .route("/nodes/{id}", delete(nodes::remove_node))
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
        .route("/notes/check", post(notes_check))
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
        .route("/extensions", get(extensions::list))
        .route("/extensions/log", get(extensions::log))
        .route("/extensions/{id}/trust", post(extensions::trust).delete(extensions::untrust))
        .route("/extensions/{id}/call", post(extensions::call))
        .route("/secrets/approvals", get(secrets::approvals))
        .route("/secrets/approvals/{id}", post(secrets::approve))
        .route("/tools", get(tools))
        .route("/failures", get(checkout::failures))
        .route("/changelog", get(changelog::changelog))
        .route("/docs/check", get(docs::docs_check))
        .route("/code/graph", get(code_graph))
        .route("/services", get(services_topology))
        .route("/local-services", get(local_services))
        .route("/local-services/{name}/logs", get(local_service_logs))
        .route("/local-services/{name}/{action}", post(local_service_action))
        .route("/forge", get(forge_view))
        .route("/similar", post(similar::similar))
        .route("/github", get(github_usage))
        .route("/github/apps", post(github_app_new))
        .route("/github/apps/{id}", delete(github_app_remove))
        .route("/ci/failure", get(ci_failure))
        .route("/ci/report", get(ci_report))
        .route("/ci/flaky", get(ci_flaky))
        .route("/ci/quarantined", get(ci_quarantined))
        .route("/ci/times", get(ci_times))
        .route("/ci/check", get(ci_check))
        .route("/ci/escapes", get(ci_escapes))
        .route("/verify", post(verify_record))
        .route("/verified", get(verified_get))
        .route("/base-impact", get(base_impact))
        .route("/worktrees", get(worktrees_view).post(super::lifecycle::create))
        .route("/worktrees/lifecycle", get(super::lifecycle::status))
        .route("/worktrees/remove", post(super::lifecycle::remove))
        .route("/worktrees/setup", post(super::lifecycle::setup))
        .route("/worktrees/restore", post(super::lifecycle::restore))
        .route("/worktrees/snapshots", get(checkout::snapshots))
        .route("/worktrees/back", post(checkout::back))
        .route("/worktrees/stop-services", post(super::lifecycle::stop_services))
        .route("/worktrees/agents", get(super::agents::list).post(super::agents::start))
        .route("/worktrees/agents/stop", post(super::agents::stop))
        .route("/worktrees/agents/logs", get(super::agents::logs))
        .route("/worktrees/template", post(super::lifecycle::build_template))
        .route("/conflicts", get(conflicts_view))
        .route("/code/elsewhere", get(elsewhere))
        .route("/context-quality", get(context_quality))
        .route("/attention", get(attention))
        .route("/watches", get(list_watches).post(add_watch))
        .route("/watches/{id}", delete(remove_watch))
        .route("/watch/events", get(watch_events))
        .route("/ready", get(ready))
        .route("/effects", get(effects))
        .route("/inbox", get(inbox::list).post(inbox::act))
        .route("/feedback", get(feedback::list).post(feedback::add))
        .route("/feedback/done", post(feedback::done))
        .route("/feedback/{id}/issue", get(feedback::issue))
        .route("/effects/{id}/done", post(effect_done))
        .route("/cache/builds", get(build_caches).post(switch_build_cache))
        .route("/config", get(local_services::settings_files))
        .route("/resources", get(resources))
        .route("/memory", get(memory).put(set_memory))
        .route("/resources/{name}/need", post(resource_need))
        .route("/resources/{name}/ran", post(resource_ran))
        .route("/resources/{name}/{action}", post(resources::action))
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
        "version": crate::VERSION,
        "pid": std::process::id(),
        "repo": repo,
        "projects": hub.project_views(),
        "default_project": hub.default_project_id(),
        "started_at": hub.started_at,
        "token_hint": format!("{}…", &hub.token[..hub.token.len().min(7)]),
    }))
    .into_response()
}

pub(super) fn project_err(e: ProjectError) -> Response {
    let status = match e {
        ProjectError::NotFound(_) => StatusCode::NOT_FOUND,
        ProjectError::NoProjects => StatusCode::SERVICE_UNAVAILABLE,
        ProjectError::Gone(..) => StatusCode::GONE,
        ProjectError::Invalid(_) => StatusCode::BAD_REQUEST,
        ProjectError::Exists(_) => StatusCode::CONFLICT,
    };
    err(status, e.to_string())
}

#[derive(Deserialize, Default)]
struct ProjQ {
    project: Option<String>,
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
            let top = crate::git::read_command(&p)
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

/// Why [`locate_checkout`] found nothing, in terms of what was asked for.
fn no_checkout(hub: &SharedHub, path: Option<&str>, project: Option<&str>) -> Response {
    let Some(path) = path else {
        return match hub.project(project) {
            Err(e) => project_err(e),
            Ok(p) => err(StatusCode::NOT_FOUND, format!("can't open {}", p.path.display())),
        };
    };
    let path = std::path::Path::new(path);
    if let Some(p) = hub.projects().into_iter().find(|p| path.starts_with(&p.path) && p.gone()) {
        return project_err(ProjectError::Gone(p.name.clone(), p.path.clone()));
    }
    if !path.exists() {
        return err(StatusCode::NOT_FOUND, format!("no such folder: {}", path.display()));
    }
    err(
        StatusCode::NOT_FOUND,
        format!("{} isn't in a project this hub knows: add it with `gm up`, run there", path.display()),
    )
}

/// The project and checkout a question about "my change" is asked from: the checkout holding `cwd`
/// (a worktree answers for its own change), else the project's main checkout. A `cwd` in no project
/// this hub serves, or in another project than `project` names, is refused rather than answered
/// for the main checkout, which would be someone else's change.
fn checkout_for(
    hub: &SharedHub,
    project: Option<&str>,
    cwd: Option<&str>,
) -> Result<(String, std::path::PathBuf), Response> {
    let Some(cwd) = cwd.map(str::trim).filter(|c| !c.is_empty()) else {
        let p = hub.project(project).map_err(project_err)?;
        return Ok((p.id.clone(), p.path.clone()));
    };
    let Some((id, root)) = locate_checkout(hub, Some(cwd), None) else {
        return Err(err(StatusCode::BAD_REQUEST, format!("{cwd} is not in a checkout of a project this hub serves")));
    };
    if let Some(named) = project.filter(|n| !n.is_empty()) {
        let p = hub.project(Some(named)).map_err(project_err)?;
        if p.id != id {
            return Err(err(StatusCode::BAD_REQUEST, format!("{cwd} is a checkout of `{id}`, not of `{}`", p.id)));
        }
    }
    Ok((id, root))
}

// ---- server-sent events ----

async fn events(State(hub): State<SharedHub>) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    let rx = hub.events.subscribe();
    let looking = super::usage::Looking::at(&hub);
    let stream = futures_util::stream::unfold((rx, looking), |(mut rx, looking)| async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let e = SseEvent::default().event(ev.name).data(ev.data.to_string());
                    return Some((Ok(e), (rx, looking)));
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &std::path::Path, args: &[&str]) {
        let o = std::process::Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    /// A repository that isn't on GitHub has no pull requests, which isn't "still computing": the
    /// GUI asked again every 4 s for as long as a tab was open.
    #[tokio::test]
    async fn attention_tells_unavailable_from_pending() {
        let d = std::env::temp_dir().join(format!("gm-attention-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q"]);
        std::fs::write(d.join("a.txt"), "a\n").unwrap();
        git(&d, &["add", "."]);
        git(&d, &["commit", "-qm", "init"]);
        let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(d.to_str().unwrap(), Some("local".into()), false).unwrap();
        let r = work::attention(State(hub), axum::extract::Query(ProjQ { project: Some(p.id.clone()) })).await;
        let body = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let pending: Vec<&str> = v["pending"].as_array().unwrap().iter().filter_map(|x| x.as_str()).collect();
        assert!(v["pulls"].is_null() && !pending.contains(&"pulls"), "{v}");
        assert!(v["conflicts"].is_null() && pending.contains(&"conflicts"), "{v}");
        std::fs::remove_dir_all(&d).ok();
    }

    /// A project whose folder is gone says so everywhere. Some routes answered from what was left
    /// in memory, a clean bill of health, and others that they didn't know the project.
    #[tokio::test]
    async fn a_project_whose_folder_is_gone_says_so() {
        let d = std::env::temp_dir().join(format!("gm-gone-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q"]);
        std::fs::write(d.join("till.py"), "def total():\n    return 1\n").unwrap();
        let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(d.to_str().unwrap(), Some("till".into()), false).unwrap();
        hub.reindex_project(&p).unwrap();
        // The hub doesn't have to be told: the next question notices, and open pages hear of it.
        std::fs::remove_dir_all(&d).unwrap();
        let mut events = hub.events.subscribe();

        let q = || axum::extract::Query(DiagQuery { path: None, project: Some(p.id.clone()), wait: None });
        let by_id = || axum::extract::Query(ProjQ { project: Some(p.id.clone()) });
        let answers = [
            work::attention(State(hub.clone()), by_id()).await,
            work::worktrees_view(State(hub.clone()), by_id()).await,
            code::code_summary(State(hub.clone()), by_id()).await,
            checkout::coverage_history(State(hub.clone()), q()).await,
            secrets::secrets_view(State(hub.clone()), q()).await,
            extensions::list(State(hub.clone()), q()).await,
            changelog::changelog(State(hub.clone()), q()).await,
            local_services::local_services(State(hub.clone()), q()).await,
        ];
        for (n, r) in answers.into_iter().enumerate() {
            assert_eq!(r.status(), StatusCode::GONE, "answer {n}");
            let body = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert!(v["error"].as_str().unwrap().contains(p.path.to_str().unwrap()), "{v}");
        }
        let e = events.try_recv().unwrap();
        assert_eq!((e.name, &e.data["gone"]), ("project", &json!(true)));
        assert!(events.try_recv().is_err(), "said once");
        let since = hub.project_view(&p).error_at;
        assert!(since.is_some());

        // Asking to index it changes nothing until the folder is back.
        assert!(hub.reindex_project(&p).is_err());
        assert_eq!((p.status(), hub.project_view(&p).error_at), ("error", since));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("till.py"), "def total():\n    return 1\n").unwrap();
        hub.reindex_project(&p).unwrap();
        let v = hub.project_view(&p);
        assert_eq!((v.status.as_str(), v.gone, v.error_at), ("ready", false, None));
        assert!(hub.project(None).is_ok());
        std::fs::remove_dir_all(&d).ok();
    }

    /// A folder outside every project, and a hub without projects, get their own answers.
    #[tokio::test]
    async fn a_checkout_that_is_not_found_says_why() {
        let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
        let d = std::env::temp_dir().join(format!("gm-no-checkout-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        let why = async |path: Option<&std::path::Path>| {
            let r = no_checkout(&hub, path.map(|p| p.to_str().unwrap()), None);
            let status = r.status();
            let body = axum::body::to_bytes(r.into_body(), 1 << 20).await.unwrap();
            (status, String::from_utf8_lossy(&body).to_string())
        };
        assert_eq!(why(None).await.0, StatusCode::SERVICE_UNAVAILABLE);
        let (status, text) = why(Some(&d)).await;
        assert!(status == StatusCode::NOT_FOUND && text.contains("`gm up`"), "{text}");
        let (status, text) = why(Some(&d.join("nowhere"))).await;
        assert!(status == StatusCode::NOT_FOUND && text.contains("no such folder"), "{text}");
        std::fs::remove_dir_all(&d).ok();
    }

    /// A question about "my change" from a linked worktree is answered for that worktree: the
    /// main checkout's change is someone else's, and answering for it gave agents a false pass.
    #[test]
    fn a_worktree_asks_about_its_own_change() {
        let d = std::env::temp_dir().join(format!("gm-checkout-for-{}", uuid::Uuid::new_v4()));
        let main = d.join("repo");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-q"]);
        std::fs::write(main.join("a.txt"), "a\n").unwrap();
        git(&main, &["add", "."]);
        git(&main, &["commit", "-qm", "init"]);
        let wt = d.join("repo-fix");
        git(&main, &["worktree", "add", "-q", "-b", "fix", wt.to_str().unwrap()]);
        std::fs::create_dir_all(wt.join("src")).unwrap();

        let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(main.to_str().unwrap(), Some("repo".into()), false).unwrap();
        let canon = |x: &std::path::Path| x.canonicalize().unwrap();

        // No cwd: the project's own checkout, as before.
        let (id, root) = checkout_for(&hub, None, None).unwrap();
        assert_eq!((id.as_str(), root), (p.id.as_str(), p.path.clone()));
        // From the worktree, or a folder inside it: that worktree.
        for here in [&wt, &wt.join("src")] {
            let (id, root) = checkout_for(&hub, Some(&p.id), Some(here.to_str().unwrap())).unwrap();
            assert_eq!((id.as_str(), canon(&root)), (p.id.as_str(), canon(&wt)));
        }
        let (_, root) = checkout_for(&hub, None, Some(main.to_str().unwrap())).unwrap();
        assert_eq!(canon(&root), canon(&main));
        // A folder no project holds is refused, not answered for the main checkout.
        assert!(checkout_for(&hub, None, Some(d.to_str().unwrap())).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
