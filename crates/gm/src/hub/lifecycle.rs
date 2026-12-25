//! Worktree lifecycle over the API: make, set up, remove and restore worktrees, and the template.
//! The work itself is in `crate::worktree`; here it runs off the async threads, local services of
//! a removed worktree are stopped first, and the GUI hears about it (`worktree_lifecycle`).

use std::path::{Path, PathBuf};

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::api::{err, request_agent};
use super::state::SharedHub;
use crate::worktree::{self as wt, NewOpts, RemoveOpts, Repo};

fn repo_for(hub: &SharedHub, project: Option<&str>) -> Result<(String, Repo), Response> {
    let p = hub.project(project).map_err(super::api::project_err)?;
    let repo = Repo::cached(&p.path).map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok((p.id.clone(), repo))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, Response> {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(err(StatusCode::BAD_REQUEST, e.to_string())),
        Err(e) => Err(err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

#[derive(Deserialize)]
pub struct ProjQ {
    project: Option<String>,
    /// A folder in the repository, instead of project.
    #[serde(default)]
    repo: Option<String>,
}

#[derive(Deserialize)]
pub struct NewReq {
    project: Option<String>,
    /// A folder in the repository (instead of project): where an agent's checkout is.
    #[serde(default)]
    repo: Option<String>,
    branch: String,
    #[serde(default)]
    base: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    no_setup: bool,
}

pub async fn create(State(hub): State<SharedHub>, headers: HeaderMap, Json(b): Json<NewReq>) -> Response {
    let found = match &b.repo {
        Some(r) => Repo::cached(Path::new(r))
            .map(|r| (String::new(), r))
            .map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string())),
        None => repo_for(&hub, b.project.as_deref()),
    };
    let (project, repo) = match found {
        Ok(r) => r,
        Err(e) => return e,
    };
    let agent = request_agent(&headers);
    let o = NewOpts {
        branch: b.branch,
        base: b.base,
        path: b.path.map(PathBuf::from),
        by: agent.clone(),
        agent: agent.is_some(),
        no_setup: b.no_setup,
    };
    match blocking(move || wt::new(&repo, &o, &|_| {})).await {
        Ok(c) => {
            hub.emit("worktree_lifecycle", &json!({ "project": project, "created": c.path }));
            Json(c).into_response()
        }
        Err(e) => e,
    }
}

#[derive(Deserialize)]
pub struct PathReq {
    path: String,
    /// `remove`: a folder in the repository; `path` can then be a branch or a worktree's name.
    #[serde(default)]
    repo: Option<String>,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    delete_branch: bool,
    #[serde(default)]
    purge: bool,
}

pub async fn remove(State(hub): State<SharedHub>, headers: HeaderMap, Json(b): Json<PathReq>) -> Response {
    // Never seen from the folder the hub happens to run in.
    let from = PathBuf::from(b.repo.as_ref().unwrap_or(&b.path));
    if !from.is_absolute() {
        return err(StatusCode::BAD_REQUEST, "path must be absolute, or come with repo");
    }
    let repo = match Repo::discover(&from) {
        Ok(r) => r,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let path = match wt::resolve(&repo, &from, &b.path) {
        Ok(p) => p,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let stopped = hub.procs.stop_in(&path).await;
    let agent = request_agent(&headers);
    let o = RemoveOpts { force: b.force, delete_branch: b.delete_branch, purge: b.purge, agent: agent.is_some() };
    let repo2 = repo.clone();
    match blocking(move || wt::remove(&repo2, &path, &o, &|_| {})).await {
        Ok(mut r) => {
            if !stopped.is_empty() {
                r.notes.insert(0, format!("stopped {}", stopped.join(", ")));
            }
            hub.emit("worktree_lifecycle", &json!({ "removed": r.path }));
            Json(r).into_response()
        }
        Err(e) => e,
    }
}

pub async fn stop_services(State(hub): State<SharedHub>, Json(b): Json<PathReq>) -> Response {
    let path = Path::new(&b.path).canonicalize().unwrap_or_else(|_| PathBuf::from(&b.path));
    Json(json!({ "stopped": hub.procs.stop_in(&path).await })).into_response()
}

pub async fn setup(State(hub): State<SharedHub>, headers: HeaderMap, Json(b): Json<PathReq>) -> Response {
    let agent = request_agent(&headers);
    let path = PathBuf::from(&b.path);
    match blocking(move || wt::setup(&path, agent.clone(), agent.is_some(), &|_| {})).await {
        Ok(c) => {
            hub.emit("worktree_lifecycle", &json!({ "setup": c.path }));
            Json(c).into_response()
        }
        Err(e) => e,
    }
}

/// What the GUI shows above the list: the template, the trash, and per worktree who made it, how,
/// and its port offset.
pub async fn status(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let found = match &q.repo {
        Some(r) => Repo::cached(Path::new(r))
            .map(|r| (String::new(), r))
            .map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string())),
        None => repo_for(&hub, q.project.as_deref()),
    };
    let (project, repo) = match found {
        Ok(r) => r,
        Err(e) => return e,
    };
    // The watcher's list is in memory; asking git costs a process per request.
    let known: Option<Vec<std::path::PathBuf>> =
        (!project.is_empty()).then(|| hub.worktrees(&project).into_iter().map(|w| w.path.into()).collect());
    let r = blocking(move || {
        let (cfg, from) = repo.config(false).unwrap_or_default();
        let steps: Vec<_> = wt::steps::steps_cached(&repo.main, &repo.common.join("index"), &cfg).into_iter().map(|s| json!({ "name": s.name, "run": s.run, "dir": s.dir })).collect();
        let paths = known.filter(|k| !k.is_empty()).unwrap_or_else(|| crate::hub::worktrees::list(&repo.main).into_iter().map(|w| w.path).collect());
        let worktrees: Vec<_> = paths
            .into_iter()
            .map(|p| {
                let m = repo.meta_for(&p);
                json!({ "path": p, "port_offset": repo.slot_peek(&p).unwrap_or(0) * cfg.port_stride.unwrap_or(10), "by": m.as_ref().and_then(|m| m.by.clone()), "how": m.as_ref().map(|m| m.how.clone()), "created": m.as_ref().map(|m| m.created), "ms": m.as_ref().map(|m| m.ms) })
            })
            .collect();
        Ok(json!({
            "template": repo.template(),
            "trash": wt::trash(&repo),
            "steps": steps,
            "config_from": from,
            "root": repo.root(&cfg),
            "worktrees": worktrees,
            "integrations": wt::integrate::status(Some(&repo.main)).into_iter().map(|(t, on, file)| json!({ "tool": t, "on": on, "file": file })).collect::<Vec<_>>(),
        }))
    })
    .await;
    match r {
        Ok(mut v) => {
            v["project"] = json!(project);
            Json(v).into_response()
        }
        Err(e) => e,
    }
}

#[derive(Deserialize)]
pub struct RestoreReq {
    project: Option<String>,
    /// A folder in the repository, instead of project.
    #[serde(default)]
    repo: Option<String>,
    id: String,
}

pub async fn restore(State(hub): State<SharedHub>, Json(b): Json<RestoreReq>) -> Response {
    let found = match &b.repo {
        Some(r) => Repo::cached(Path::new(r))
            .map(|r| (String::new(), r))
            .map_err(|e| err(StatusCode::BAD_REQUEST, e.to_string())),
        None => repo_for(&hub, b.project.as_deref()),
    };
    let (project, repo) = match found {
        Ok(r) => r,
        Err(e) => return e,
    };
    match blocking(move || wt::restore(&repo, &b.id)).await {
        Ok(r) => {
            hub.emit("worktree_lifecycle", &json!({ "project": project, "restored": r.path }));
            Json(r).into_response()
        }
        Err(e) => e,
    }
}

pub async fn build_template(State(hub): State<SharedHub>, headers: HeaderMap, Query(q): Query<ProjQ>) -> Response {
    let (project, repo) = match repo_for(&hub, q.project.as_deref()) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let agent = request_agent(&headers).is_some();
    match blocking(move || {
        let (cfg, _) = repo.config(agent)?;
        wt::build_template(&repo, &cfg, &|_| {})
    })
    .await
    {
        Ok(t) => {
            hub.emit("worktree_lifecycle", &json!({ "project": project, "template": t.generation }));
            Json(t).into_response()
        }
        Err(e) => e,
    }
}

/// Keep each project's template at the remote's default branch (once one was built) and empty
/// old trash. Every few minutes; a refresh copies the previous template and reruns only the steps
/// whose inputs changed.
/// The worktrees registered in `common/worktrees`: (name, path), read from each one's `gitdir`.
fn registered(common: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(common.join("worktrees")) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let gitdir = std::fs::read_to_string(e.path().join("gitdir")).ok()?;
            let dotgit = PathBuf::from(gitdir.trim());
            Some((e.file_name().to_string_lossy().into_owned(), dotgit.parent()?.to_path_buf()))
        })
        .collect()
}

/// A new worktree is set up once it has stood this long with no checkout under way: the tool that
/// made it may still be writing files, or may set it up itself (a setup script that calls gm).
const SETTLE: std::time::Duration = std::time::Duration::from_secs(8);

/// Projects whose committed `gittem.toml` says `setup_new: true`: the hub sets up
/// worktrees that other tools make, without a hook in the tool. Only worktrees that appear while
/// the hub runs; ones gittem made or already set up are left alone.
pub fn spawn_auto_setup(hub: SharedHub) {
    tokio::spawn(async move {
        use std::collections::{HashMap, HashSet};
        // Per repository: worktrees known (set up, left alone, or there when the hub started), and
        // new ones with when they were first seen.
        let mut known: HashMap<PathBuf, HashSet<String>> = HashMap::new();
        let mut fresh: HashMap<(PathBuf, String), std::time::Instant> = HashMap::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            // A worktree another tool deleted with nothing run first (Cursor has no such script):
            // its services stop.
            for (checkout, names) in hub.procs.stop_gone().await {
                tracing::info!("{checkout} is gone: stopped {}", names.join(", "));
            }
            for p in hub.projects() {
                let Ok(repo) = Repo::cached(&p.path) else { continue };
                let now = registered(&repo.common);
                let Some(seen) = known.get_mut(&repo.common) else {
                    known.insert(repo.common.clone(), now.into_iter().map(|(n, _)| n).collect());
                    continue;
                };
                fresh.retain(|(c, n), _| c != &repo.common || now.iter().any(|w| &w.0 == n));
                for (name, path) in now {
                    if seen.contains(&name) {
                        continue;
                    }
                    let first =
                        *fresh.entry((repo.common.clone(), name.clone())).or_insert_with(std::time::Instant::now);
                    let busy = repo.common.join("worktrees").join(&name).join("index.lock").exists();
                    if first.elapsed() < SETTLE || busy || !path.is_dir() {
                        continue;
                    }
                    seen.insert(name.clone());
                    fresh.remove(&(repo.common.clone(), name.clone()));
                    // The setting on the remote's default branch, read when it's needed: a
                    // worktree made a second after the commit that turns it on is set up too.
                    let r = repo.clone();
                    if !tokio::task::spawn_blocking(move || {
                        r.config(true).ok().and_then(|c| c.0.setup_new).unwrap_or(false)
                    })
                    .await
                    .unwrap_or(false)
                    {
                        continue;
                    }
                    let (hub2, repo2, id) = (hub.clone(), repo.clone(), p.id.clone());
                    tokio::spawn(async move {
                        let shown = path.display().to_string();
                        // Left alone if gittem made it, or the tool's own script set it up.
                        let r =
                            tokio::task::spawn_blocking(move || wt::setup_new(&repo2, &path, "hub (a new worktree)"))
                                .await;
                        match r {
                            Ok(Ok(Some(c))) => {
                                tracing::info!("set up a new worktree another tool made: {shown}");
                                hub2.emit(
                                    "worktree_lifecycle",
                                    &json!({ "project": id, "setup": c.path, "by": "hub" }),
                                );
                            }
                            Ok(Ok(None)) => {}
                            Ok(Err(e)) => tracing::warn!("setting up the new worktree {shown}: {e}"),
                            Err(e) => tracing::warn!("setting up the new worktree {shown}: {e}"),
                        }
                    });
                }
            }
        }
    });
}

pub fn spawn_upkeep(hub: SharedHub) {
    tokio::spawn(async move {
        // Worktrees on disk images (macOS) aren't mounted after a restart.
        for p in hub.projects() {
            let Ok(repo) = Repo::discover(&p.path) else { continue };
            let _ = tokio::task::spawn_blocking(move || {
                let (done, errors) = wt::mount_all(&repo);
                if !done.is_empty() {
                    tracing::info!("mounted {} worktree(s) of {} again", done.len(), repo.name);
                }
                for e in errors {
                    tracing::warn!("mounting a worktree again: {e}");
                }
            })
            .await;
        }
        let mut round = 0u32;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            round = round.wrapping_add(1);
            hub.similar.trim();
            for p in hub.projects() {
                let Ok(repo) = Repo::discover(&p.path) else { continue };
                // Snapshots nobody took a newer one after.
                if round % 12 == 1 {
                    let main = repo.main.clone();
                    let _ = tokio::task::spawn_blocking(move || crate::snapshots::clean(&main)).await;
                }
                let Some(t) = repo.template() else { continue };
                let hub2 = hub.clone();
                let id = p.id.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let cfg = repo.config(false).map(|c| c.0).unwrap_or_default();
                    wt::purge_trash(&repo, cfg.trash_days.unwrap_or(3));
                    let base = repo.base();
                    let tip = crate::git::read_command(&repo.main)
                        .args(["rev-parse", &base])
                        .output()
                        .ok()
                        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
                    // A template in a folder moves into a disk image (macOS) at its next rebuild.
                    // One built in a hurry for a `new` gets its build caches now.
                    if tip.is_some_and(|tip| tip != t.commit) || t.unwarmed {
                        // Commands come from the remote's default branch: nobody reviewed the working copy here.
                        let cfg = repo.config(true).map(|c| c.0).unwrap_or_default();
                        if let Ok(t) = wt::build_template(&repo, &cfg, &|_| {}) {
                            hub2.emit("worktree_lifecycle", &json!({ "project": id, "template": t.generation }));
                        }
                    }
                })
                .await;
            }
        }
    });
}
