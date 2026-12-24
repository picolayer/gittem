//! The forge and CI: pull requests, runs and issues, why CI failed, where CI time goes, flaky
//! tests and escapes.

use std::time::Duration;

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;

use super::{err, project_err};
use crate::hub::projects::{Project, ProjectError};
use crate::hub::state::SharedHub;

/// The project named, else the innermost one holding `cwd`, else the hub's default.
pub(super) fn project_or_cwd(
    hub: &SharedHub,
    project: Option<&str>,
    cwd: Option<&str>,
) -> Result<std::sync::Arc<Project>, ProjectError> {
    let at_cwd = cwd.filter(|_| project.is_none()).and_then(|c| {
        hub.projects()
            .into_iter()
            .filter(|p| std::path::Path::new(c).starts_with(&p.path))
            .max_by_key(|p| p.path.as_os_str().len())
            .map(|p| p.id.clone())
            // A worktree beside the project's folder.
            .or_else(|| super::locate_checkout(hub, Some(c), None).map(|(id, _)| id))
    });
    hub.project(project.or(at_cwd.as_deref()))
}

/// How long CI reports are kept: reading them from GitHub takes many requests.
const CI_REPORT_KEEP: Duration = Duration::from_secs(600);

#[derive(Deserialize)]
pub(super) struct ForgeQuery {
    project: Option<String>,
    #[serde(default)]
    refresh: bool,
}

/// The project's pull requests, CI/CD runs, issues and project boards on its forge (GitHub),
/// for when the forge stays the origin. Cached for a minute; `refresh=true` refetches.
pub(super) async fn forge_view(State(hub): State<SharedHub>, Query(q): Query<ForgeQuery>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    Json(hub.forge.view(&p.id, &p.path, q.refresh).await).into_response()
}

#[derive(Deserialize)]
pub(super) struct CiFailQ {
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
pub(super) async fn ci_failure(State(hub): State<SharedHub>, Query(q): Query<CiFailQ>) -> Response {
    let p = match project_or_cwd(&hub, q.project.as_deref(), q.cwd.as_deref()) {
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
    let base = tokio::time::timeout(Duration::from_secs(20), crate::failures::ci_note(&p.path, f.run, &tests))
        .await
        .unwrap_or_default();
    let text = f.render()
        + &crate::cireport::flaky_note(&p.path, &tests)
        + &crate::quarantine::note_for(&p.path, &tests)
        + &base;
    Json(serde_json::json!({ "run": f.run, "jobs": f.jobs, "error": f.error, "text": text })).into_response()
}

#[derive(serde::Deserialize)]
pub(super) struct CiReportQ {
    project: Option<String>,
    cwd: Option<String>,
    days: Option<u64>,
}

/// Where the time goes between push and merge, for the PRs merged in the last `days` (default 30,
/// at most 90). Kept for 10 minutes.
pub(super) async fn ci_report(State(hub): State<SharedHub>, Query(q): Query<CiReportQ>) -> Response {
    static CACHE: std::sync::LazyLock<crate::ttl::Cache<(std::path::PathBuf, u64), crate::cireport::Report>> =
        std::sync::LazyLock::new(|| crate::ttl::Cache::new(CI_REPORT_KEEP));
    let p = match project_or_cwd(&hub, q.project.as_deref(), q.cwd.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let days = q.days.unwrap_or(30).clamp(1, 90);
    let key = (p.path.clone(), days);
    let cached = CACHE.get(&key);
    let report = match cached {
        Some(r) => r,
        None => match crate::cireport::report(&p.path, days).await {
            Ok(r) => {
                CACHE.put(key, r.clone());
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
pub(super) async fn ci_flaky(State(hub): State<SharedHub>, Query(q): Query<CiReportQ>) -> Response {
    let p = match project_or_cwd(&hub, q.project.as_deref(), q.cwd.as_deref()) {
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
pub(super) struct CiTimesQ {
    project: Option<String>,
    cwd: Option<String>,
    days: Option<u64>,
    run: Option<u64>,
}

/// Where CI runs' time goes (L11): one run (`run`), or the slowest successful pull request runs
/// of the last `days` (default 14, at most 60). Kept for 10 minutes.
pub(super) async fn ci_times(State(hub): State<SharedHub>, Query(q): Query<CiTimesQ>) -> Response {
    /// (project, run, days)
    type Key = (std::path::PathBuf, Option<u64>, u64);
    static CACHE: std::sync::LazyLock<crate::ttl::Cache<Key, crate::citimes::Times>> =
        std::sync::LazyLock::new(|| crate::ttl::Cache::new(CI_REPORT_KEEP));
    let p = match project_or_cwd(&hub, q.project.as_deref(), q.cwd.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let days = q.days.unwrap_or(14).clamp(1, 60);
    let key = (p.path.clone(), q.run, days);
    let cached = CACHE.get(&key);
    let t = match cached {
        Some(t) => t,
        None => match crate::citimes::times(&p.path, q.run, days).await {
            Ok(t) => {
                CACHE.put(key, t.clone());
                t
            }
            Err(e) => return err(StatusCode::BAD_GATEWAY, e),
        },
    };
    let text = t.render();
    Json(serde_json::json!({ "times": t, "text": text })).into_response()
}

/// Gaps in the workflow files (I18): files no job checks, filters that match nothing, steps that
/// are unsafe or never run. Read from the project's checkout, not from GitHub.
pub(super) async fn ci_check(State(hub): State<SharedHub>, Query(q): Query<CiReportQ>) -> Response {
    let p = match project_or_cwd(&hub, q.project.as_deref(), q.cwd.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let root = p.path.clone();
    match tokio::task::spawn_blocking(move || crate::verify::audit::audit(&root)).await {
        Ok(a) => {
            let text = a.render();
            Json(serde_json::json!({ "check": a, "text": text })).into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Escapes (L9): failures on the default branch the merged PRs' checks didn't catch, over the last
/// `days` (default 14, at most 60). Kept for 10 minutes.
pub(super) async fn ci_escapes(State(hub): State<SharedHub>, Query(q): Query<CiTimesQ>) -> Response {
    static CACHE: std::sync::LazyLock<crate::ttl::Cache<(std::path::PathBuf, u64), crate::ciescapes::CiEscapes>> =
        std::sync::LazyLock::new(|| crate::ttl::Cache::new(CI_REPORT_KEEP));
    let p = match project_or_cwd(&hub, q.project.as_deref(), q.cwd.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let days = q.days.unwrap_or(14).clamp(1, 60);
    let key = (p.path.clone(), days);
    let cached = CACHE.get(&key);
    let e = match cached {
        Some(e) => e,
        None => match crate::ciescapes::escapes(&p.path, days).await {
            Ok(e) => {
                CACHE.put(key, e.clone());
                e
            }
            Err(e) => return err(StatusCode::BAD_GATEWAY, e),
        },
    };
    let text = e.render();
    Json(serde_json::json!({ "escapes": e, "text": text })).into_response()
}

/// The quarantined tests, as the default branch has them (a branch can't quarantine its own
/// failures), and where they were read from.
pub(super) async fn ci_quarantined(State(hub): State<SharedHub>, Query(q): Query<CiReportQ>) -> Response {
    let p = match project_or_cwd(&hub, q.project.as_deref(), q.cwd.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let root = p.path.clone();
    match tokio::task::spawn_blocking(move || crate::quarantine::trusted(&root)).await {
        Ok((qt, from)) => Json(serde_json::json!({ "tests": qt.tests, "from": from })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
