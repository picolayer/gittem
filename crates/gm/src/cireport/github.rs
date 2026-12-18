//! Reading GitHub's REST API with the hub's credentials: retried reads, a period's workflow runs a
//! day at a time, and the report of the PRs merged in it.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::Value;

use super::compute::{compute, critical_path, ends_unknown, pr_of, slowest_ids};
use super::time::{date, epoch};
use super::{Report, SlowRun};

/// Runs read at most: GitHub answers a filtered run list up to 1,000.
const MAX_RUNS_PER_DAY: usize = 1000;
const MAX_PULLS: usize = 500;
/// Runs whose end is read from their jobs, at most; and earlier attempts of re-runs read.
const MAX_JOB_READS: usize = 600;
const MAX_ATTEMPT_READS: usize = 600;

/// A GitHub API read, tried three times: connections drop and GitHub answers 5xx or a secondary
/// rate limit now and then under many reads.
pub(crate) async fn gh_get(http: reqwest::Client, token: String, url: String) -> Result<Value, String> {
    let mut last = String::new();
    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(1500 * attempt * attempt)).await;
        }
        let r = match http.get(&url).bearer_auth(&token).header("Accept", "application/vnd.github+json").send().await {
            Ok(r) => r,
            Err(e) => {
                last = format!("GitHub: {e}");
                continue;
            }
        };
        let status = r.status();
        let v: Value = match r.json().await {
            Ok(v) => v,
            Err(e) => {
                last = format!("GitHub: {e}");
                continue;
            }
        };
        if let Some(m) = v.get("message").and_then(|m| m.as_str()) {
            last = format!("GitHub: {m}");
            if status.is_server_error() || m.contains("secondary rate limit") {
                continue;
            }
            return Err(last);
        }
        return Ok(v);
    }
    Err(last)
}

async fn tagged<F: std::future::Future>(id: u64, f: F) -> (u64, F::Output) {
    (id, f.await)
}

/// A branch's runs from one head repository, back to `since` (at most 300 read).
async fn branch_runs(http: reqwest::Client, token: String, url: String, head_repo: String, since: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for page in 1..=3 {
        let Ok(v) = gh_get(http.clone(), token.clone(), format!("{url}&per_page=100&page={page}")).await else { break };
        let arr = v["workflow_runs"].as_array().cloned().unwrap_or_default();
        let n = arr.len();
        let older = arr.last().and_then(|r| r["created_at"].as_str()).and_then(epoch).is_some_and(|t| t < since - 600);
        out.extend(arr.into_iter().filter(|r| r["head_repository"]["full_name"].as_str() == Some(head_repo.as_str())));
        if n < 100 || older {
            break;
        }
    }
    out
}

/// The runs created on one day (UTC), and whether GitHub had more than it returns.
async fn runs_on(http: reqwest::Client, token: String, url: String, day: i64) -> Result<(Vec<Value>, bool), String> {
    let d = date(day);
    let mut out: Vec<Value> = Vec::new();
    for page in 1..=(MAX_RUNS_PER_DAY / 100) {
        let v = gh_get(http.clone(), token.clone(), format!("{url}?created={d}&per_page=100&page={page}")).await?;
        let total = v["total_count"].as_u64().unwrap_or(0) as usize;
        let arr = v["workflow_runs"].as_array().cloned().unwrap_or_default();
        let n = arr.len();
        out.extend(arr);
        if n < 100 {
            return Ok((out, false));
        }
        if page == MAX_RUNS_PER_DAY / 100 {
            return Ok((out, total > MAX_RUNS_PER_DAY));
        }
    }
    Ok((out, false))
}

/// Read the period from GitHub and report.
/// GitHub for the project at `path`: (owner/name, API base, client, token).
pub(crate) async fn github(path: &Path) -> Result<(String, String, reqwest::Client, String), String> {
    let p = path.to_path_buf();
    let repo = tokio::task::spawn_blocking(move || crate::forge::detect(&p))
        .await
        .ok()
        .flatten()
        .ok_or("the project's `origin` isn't on GitHub")?;
    let host = repo.host.clone();
    let (token, _) = tokio::task::spawn_blocking(move || crate::forge::github_token(&host))
        .await
        .ok()
        .flatten()
        .ok_or("not signed in to GitHub")?;
    let api = if repo.host == "github.com" {
        "https://api.github.com".to_string()
    } else {
        format!("https://{}/api/v3", repo.host)
    };
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent("gittem (https://gittem.com)")
        .build()
        .map_err(|e| e.to_string())?;
    Ok((format!("{}/{}", repo.owner, repo.name), api, http, token))
}

/// Every run created from `from` until now, a day at a time; and whether some day had more than
/// GitHub returns.
pub(crate) async fn runs_from(
    http: &reqwest::Client,
    token: &str,
    api: &str,
    owner_name: &str,
    from: i64,
    now: i64,
) -> Result<(Vec<Value>, bool), String> {
    let days_back: Vec<i64> =
        (0..=((now - from) / 86_400)).map(|d| from - from.rem_euclid(86_400) + d * 86_400).collect();
    let day_runs: Vec<Result<(Vec<Value>, bool), String>> =
        futures_util::stream::iter(days_back.into_iter().map(|day| {
            runs_on(http.clone(), token.to_string(), format!("{api}/repos/{owner_name}/actions/runs"), day)
        }))
        .buffer_unordered(6)
        .collect()
        .await;
    let mut runs: Vec<Value> = Vec::new();
    let mut truncated = false;
    for d in day_runs {
        let (r, cut) = d?;
        runs.extend(r);
        truncated |= cut;
    }
    Ok((runs, truncated))
}

pub(super) fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub async fn report(path: &Path, days: u64) -> Result<Report, String> {
    let (owner_name, api, http, token) = github(path).await?;
    let get = |url: String| gh_get(http.clone(), token.clone(), url);
    let now = now_s();
    let since = now - days as i64 * 86_400;
    // Merged PRs: closed ones by last update, newest first, until older than the period.
    let mut pulls: Vec<Value> = Vec::new();
    'pages: for page in 1..=(MAX_PULLS / 100) {
        let v = get(format!(
            "{api}/repos/{owner_name}/pulls?state=closed&sort=updated&direction=desc&per_page=100&page={page}"
        ))
        .await?;
        let a = v.as_array().cloned().unwrap_or_default();
        let n = a.len();
        for pr in a {
            if pr["updated_at"].as_str().and_then(epoch).is_some_and(|u| u < since) {
                break 'pages;
            }
            if pr["merged_at"].is_string() {
                pulls.push(pr);
            }
        }
        if n < 100 {
            break;
        }
    }
    // Runs from when the oldest PR opened (at most two weeks before the period), a day at a time:
    // GitHub answers a filtered list up to 1,000 runs.
    let oldest = pulls.iter().filter_map(|p| p["created_at"].as_str().and_then(epoch)).min().unwrap_or(since);
    let from = oldest.max(since - 14 * 86_400).min(since);
    let (mut runs, truncated) = runs_from(&http, &token, &api, &owner_name, from, now).await?;
    // PRs opened before that: their branch's runs, newest first, back to when they opened.
    let older: Vec<(String, String, i64)> = pulls
        .iter()
        .filter_map(pr_of)
        .filter(|p| p.merged >= since && p.opened < from && !p.head_repo.is_empty())
        .map(|p| {
            (
                format!("{api}/repos/{owner_name}/actions/runs?branch={}", crate::mcp::urlencode(p.head_ref)),
                p.head_repo.to_string(),
                p.opened,
            )
        })
        .collect();
    let by_branch: Vec<Vec<Value>> = futures_util::stream::iter(
        older
            .into_iter()
            .take(100)
            .map(|(url, head_repo, opened)| branch_runs(http.clone(), token.clone(), url, head_repo, opened)),
    )
    .buffer_unordered(6)
    .collect()
    .await;
    runs.extend(by_branch.into_iter().flatten());
    runs.sort_by_key(|r| r["id"].as_u64());
    runs.dedup_by_key(|r| r["id"].as_u64());
    // Runs GitHub touched when the PR merged: their end from their jobs.
    let unknown = ends_unknown(&pulls, &runs, &owner_name);
    let mut unread = unknown.len().saturating_sub(MAX_JOB_READS);
    let jobs_url = |id: u64| format!("{api}/repos/{owner_name}/actions/runs/{id}/jobs?per_page=100");
    let reads: Vec<(u64, String)> = unknown.into_iter().take(MAX_JOB_READS).map(|id| (id, jobs_url(id))).collect();
    let read: Vec<(u64, Result<Value, String>)> = futures_util::stream::iter(
        reads.into_iter().map(|(id, url)| tagged(id, gh_get(http.clone(), token.clone(), url))),
    )
    .buffer_unordered(8)
    .collect()
    .await;
    let ends: HashMap<u64, Value> = read.into_iter().filter_map(|(id, v)| v.ok().map(|v| (id, v))).collect();
    // Re-runs: what the attempt before concluded.
    let reruns: Vec<(u64, String)> = runs
        .iter()
        .filter(|r| {
            r["run_attempt"].as_u64().unwrap_or(1) > 1 && r["created_at"].as_str().and_then(epoch).unwrap_or(0) >= since
        })
        .filter_map(|r| {
            Some((
                r["id"].as_u64()?,
                format!(
                    "{api}/repos/{owner_name}/actions/runs/{}/attempts/{}",
                    r["id"].as_u64()?,
                    r["run_attempt"].as_u64()? - 1
                ),
            ))
        })
        .collect();
    unread += reruns.len().saturating_sub(MAX_ATTEMPT_READS);
    let read: Vec<(u64, Result<Value, String>)> = futures_util::stream::iter(
        reruns
            .into_iter()
            .take(MAX_ATTEMPT_READS)
            .map(|(id, url)| tagged(id, gh_get(http.clone(), token.clone(), url))),
    )
    .buffer_unordered(8)
    .collect()
    .await;
    let previous: HashMap<u64, String> =
        read.into_iter().filter_map(|(id, v)| Some((id, v.ok()?["conclusion"].as_str()?.to_string()))).collect();
    for r in runs.iter_mut() {
        if let Some(p) = r["id"].as_u64().and_then(|id| previous.get(&id)) {
            r["previous_conclusion"] = Value::String(p.clone());
        }
        let Some(v) = r["id"].as_u64().and_then(|id| ends.get(&id)) else { continue };
        let jobs = v["jobs"].as_array().cloned().unwrap_or_default();
        // No jobs: it failed before any started.
        let end = jobs
            .iter()
            .filter_map(|j| j["completed_at"].as_str())
            .max_by_key(|t| epoch(t))
            .map(String::from)
            .or_else(|| r["run_started_at"].as_str().map(String::from));
        if let Some(end) = end {
            r["updated_at"] = Value::String(end);
            r["end_from_jobs"] = Value::Bool(true);
        }
    }
    let mut rep = compute(&owner_name, since, &pulls, &runs, truncated);
    rep.pr_runs.sort_unstable();
    // The critical path of the five slowest successful PR runs.
    rep.unread = unread;
    for (id, workflow, url, duration) in slowest_ids(&runs, &rep.pr_runs, since, 5) {
        let Ok(v) = get(jobs_url(id)).await else { continue };
        let jobs = v["jobs"].as_array().cloned().unwrap_or_default();
        let Some((path, last)) = critical_path(&jobs) else { continue };
        let span = |a: &Value, b: &Value| -> u64 {
            a.as_str().and_then(epoch).zip(b.as_str().and_then(epoch)).map(|(x, y)| (y - x).max(0) as u64).unwrap_or(0)
        };
        let job_s = span(&last["started_at"], &last["completed_at"]);
        // Setup: steps that check out, install, restore caches or set things up.
        let setup: u64 = last["steps"]
            .as_array()
            .map(|s| {
                s.iter()
                    .filter(|x| {
                        let n = x["name"].as_str().unwrap_or("").to_lowercase();
                        [
                            "set up",
                            "setup",
                            "checkout",
                            "install",
                            "cache",
                            "restore",
                            "download",
                            "post ",
                            "complete job",
                        ]
                        .iter()
                        .any(|w| n.contains(w))
                    })
                    .map(|x| span(&x["started_at"], &x["completed_at"]))
                    .sum()
            })
            .unwrap_or(0);
        rep.slowest.push(SlowRun {
            workflow,
            url,
            duration_s: duration,
            job: last["name"].as_str().unwrap_or("").to_string(),
            job_s,
            job_setup_s: setup,
            path,
        });
    }
    Ok(rep)
}
