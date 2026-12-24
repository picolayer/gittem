//! Reading CI from GitHub: a period's workflow runs
//! (a day at a time, and a busy day in smaller windows, so every run is read), and the report of
//! the PRs merged in it.

use std::collections::HashMap;
use std::path::Path;

use futures_util::StreamExt;
use serde_json::{Value, json};

use super::compute::{compute, critical_path, ends_unknown, pr_of, slowest_ids};
use super::runner::{NO_RUNNER, labels, mark, may_lack_runner};
use super::time::{epoch, timestamp};
use super::{Report, SlowRun};
use crate::github::{GitHub, Need};

/// Runs GitHub lists for one filter at most.
const MAX_LISTED: usize = 1000;
/// The smallest window a busy period is split into: past it, the newest 1,000 runs are read.
const MIN_WINDOW_S: i64 = 900;
const MAX_PULLS: usize = 500;
/// Runs whose end is read from their jobs, at most; and earlier attempts of re-runs read.
const MAX_JOB_READS: usize = 600;
const MAX_ATTEMPT_READS: usize = 600;

async fn tagged<F: std::future::Future>(id: u64, f: F) -> (u64, F::Output) {
    (id, f.await)
}

/// A list out of an answer, without copying it.
fn taken(v: &mut Value) -> Vec<Value> {
    match v.take() {
        Value::Array(a) => a,
        _ => Vec::new(),
    }
}

/// A branch's runs from one head repository, back to `since` (at most 300 read).
async fn branch_runs(gh: &GitHub, url: String, head_repo: String, since: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for page in 1..=3 {
        let Ok(mut v) = gh.get(&format!("{url}&per_page=100&page={page}")).await else { break };
        let arr = taken(&mut v["workflow_runs"]);
        let n = arr.len();
        let older = arr.last().and_then(|r| r["created_at"].as_str()).and_then(epoch).is_some_and(|t| t < since - 600);
        out.extend(arr.into_iter().filter(|r| r["head_repository"]["full_name"].as_str() == Some(head_repo.as_str())));
        if n < 100 || older {
            break;
        }
    }
    out
}

/// One window's runs: all of them, or a split when GitHub has more than it lists for one filter.
enum Window {
    Read {
        runs: Vec<Value>,
        counted: usize,
    },
    /// Read it as two halves, split here.
    Split(i64),
}

/// The runs created in `[a, b)`, or a split of the window when there are more than GitHub lists.
/// `query` is the list's other filters, each followed by `&`.
async fn window(gh: &GitHub, query: String, a: i64, b: i64) -> Result<Window, String> {
    let range = format!("{}..{}", timestamp(a), timestamp(b - 1));
    let page = |n: usize| {
        let path = format!("/actions/runs?{query}created={range}&per_page=100&page={n}");
        async move { gh.get(&path).await }
    };
    let mut first = page(1).await?;
    let counted = first["total_count"].as_u64().unwrap_or(0) as usize;
    if counted > MAX_LISTED && b - a > MIN_WINDOW_S {
        return Ok(Window::Split(a + (b - a) / 2));
    }
    let mut runs = taken(&mut first["workflow_runs"]);
    for n in 2..=counted.min(MAX_LISTED).div_ceil(100) {
        let mut v = page(n).await?;
        let arr = taken(&mut v["workflow_runs"]);
        if arr.is_empty() {
            break;
        }
        runs.extend(arr);
    }
    Ok(Window::Read { runs, counted })
}

/// A period's runs, and how many GitHub counted in it.
#[derive(Debug, Default)]
pub(crate) struct Listed {
    pub runs: Vec<Value>,
    /// GitHub's count for the period. More than `runs.len()` when a window had more runs than
    /// GitHub lists even at its smallest.
    pub counted: usize,
}

impl Listed {
    /// Every run counted was read.
    pub fn complete(&self) -> bool {
        self.runs.len() >= self.counted
    }
}

/// Every run created from `from` until now: a day at a time, and a day with more runs than GitHub
/// lists for one filter (1,000) in halves, down to a quarter of an hour. `filter` narrows the
/// list (`branch=main&event=push`), with no leading `&`.
pub(crate) async fn runs_from(gh: &GitHub, filter: &str, from: i64, now: i64) -> Result<Listed, String> {
    let query = if filter.is_empty() { String::new() } else { format!("{filter}&") };
    let start = from - from.rem_euclid(86_400);
    let mut todo: Vec<(i64, i64)> =
        (0..=((now - start) / 86_400)).map(|d| (start + d * 86_400, start + (d + 1) * 86_400)).collect();
    let mut out = Listed::default();
    while !todo.is_empty() {
        let read: Vec<(Result<Window, String>, (i64, i64))> =
            futures_util::stream::iter(std::mem::take(&mut todo).into_iter().map(|(a, b)| {
                let query = query.clone();
                async move { (window(gh, query, a, b).await, (a, b)) }
            }))
            .buffer_unordered(6)
            .collect()
            .await;
        for (w, (a, b)) in read {
            match w? {
                Window::Read { runs, counted } => {
                    out.runs.extend(runs);
                    out.counted += counted;
                }
                Window::Split(m) => todo.extend([(a, m), (m, b)]),
            }
        }
    }
    out.runs.sort_by_key(|r| r["id"].as_u64());
    out.runs.dedup_by_key(|r| r["id"].as_u64());
    Ok(out)
}

pub(super) fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub async fn report(path: &Path, days: u64) -> Result<Report, String> {
    let gh = &GitHub::open(path, "CI report", Need::Bulk).await?;
    let owner_name = gh.owner_name();
    let now = now_s();
    let since = now - days as i64 * 86_400;
    // Merged PRs: closed ones by last update, newest first, until older than the period.
    let mut pulls: Vec<Value> = Vec::new();
    'pages: for page in 1..=(MAX_PULLS / 100) {
        let v = gh.get(&format!("/pulls?state=closed&sort=updated&direction=desc&per_page=100&page={page}")).await?;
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
    let listed = runs_from(gh, "", from, now).await?;
    let (runs_counted, runs_listed, truncated) = (listed.counted, listed.runs.len(), !listed.complete());
    let mut runs = listed.runs;
    // PRs opened before that: their branch's runs, newest first, back to when they opened.
    let older: Vec<(String, String, i64)> = pulls
        .iter()
        .filter_map(pr_of)
        .filter(|p| p.merged >= since && p.opened < from && !p.head_repo.is_empty())
        .map(|p| {
            (format!("/actions/runs?branch={}", crate::mcp::urlencode(p.head_ref)), p.head_repo.to_string(), p.opened)
        })
        .collect();
    let by_branch: Vec<Vec<Value>> = futures_util::stream::iter(
        older.into_iter().take(100).map(|(url, head_repo, opened)| branch_runs(gh, url, head_repo, opened)),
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
    let by_id: HashMap<u64, Value> = runs
        .iter()
        .filter_map(|r| {
            Some((r["id"].as_u64()?, json!({ "id": r["id"], "status": r["status"], "run_attempt": r["run_attempt"] })))
        })
        .collect();
    let reads: Vec<(u64, Value)> =
        unknown.into_iter().take(MAX_JOB_READS).filter_map(|id| Some((id, by_id.get(&id)?.clone()))).collect();
    let read: Vec<(u64, Result<Value, String>)> =
        futures_util::stream::iter(reads.into_iter().map(|(id, run)| tagged(id, async move { gh.jobs(&run).await })))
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
                format!("/actions/runs/{}/attempts/{}", r["id"].as_u64()?, r["run_attempt"].as_u64()? - 1),
            ))
        })
        .collect();
    unread += reruns.len().saturating_sub(MAX_ATTEMPT_READS);
    let read: Vec<(u64, Result<Value, String>)> = futures_util::stream::iter(
        reruns
            .into_iter()
            .take(MAX_ATTEMPT_READS)
            // An attempt with another after it is over.
            .map(|(id, path)| {
                tagged(id, async move {
                    let mut a = gh.get_fixed(&path, 0).await?;
                    if may_lack_runner(&a) {
                        let jobs = gh.get_fixed(&format!("{path}/jobs?per_page=100"), 0).await?;
                        a["no_runner"] = json!(labels(&jobs));
                    }
                    Ok(a)
                })
            }),
    )
    .buffer_unordered(8)
    .collect()
    .await;
    let previous: HashMap<u64, Value> = read.into_iter().filter_map(|(id, v)| Some((id, v.ok()?))).collect();
    unread += mark(gh, &mut runs, MAX_JOB_READS).await;
    for r in runs.iter_mut() {
        if let Some(p) = r["id"].as_u64().and_then(|id| previous.get(&id)) {
            let lacked = p["no_runner"].as_array().is_some_and(|l| !l.is_empty());
            r["previous_conclusion"] = if lacked { json!(NO_RUNNER) } else { p["conclusion"].clone() };
            if lacked && r["no_runner"].is_null() {
                r["no_runner"] = p["no_runner"].clone();
            }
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
    (rep.runs_counted, rep.runs_listed) = (runs_counted, runs_listed);
    for (id, workflow, url, duration) in slowest_ids(&runs, &rep.pr_runs, since, 5) {
        let Some(run) = by_id.get(&id) else { continue };
        let Ok(v) = gh.jobs(run).await else { continue };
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
    gh.whole()?;
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use axum::extract::{Query, State};
    use serde_json::{Value, json};

    use super::{GitHub, Need, runs_from};
    use crate::cireport::{epoch, timestamp};

    /// A GitHub that lists at most 1,000 runs for a query, as the real one does.
    async fn github_with(created: Vec<i64>) -> String {
        async fn list(
            State(runs): State<Arc<Vec<i64>>>,
            Query(q): Query<HashMap<String, String>>,
        ) -> axum::Json<Value> {
            let (a, b) = q["created"].split_once("..").unwrap();
            let (a, b) = (epoch(a).unwrap(), epoch(b).unwrap());
            let here: Vec<(usize, i64)> =
                runs.iter().copied().enumerate().filter(|(_, t)| *t >= a && *t <= b).collect();
            let (page, per) = (q["page"].parse::<usize>().unwrap(), q["per_page"].parse::<usize>().unwrap());
            let listed: Vec<Value> = here
                .iter()
                .take(1000)
                .skip((page - 1) * per)
                .take(per)
                .map(|(i, t)| json!({ "id": i, "created_at": timestamp(*t) }))
                .collect();
            axum::Json(json!({ "total_count": here.len(), "workflow_runs": listed }))
        }
        let app = axum::Router::new()
            .route("/repos/o/r/actions/runs", axum::routing::get(list))
            .with_state(Arc::new(created));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        url
    }

    #[tokio::test]
    async fn a_busy_day_is_read_whole_and_a_burst_is_said_to_be_partial() {
        let day = epoch("2026-12-10T00:00:00Z").unwrap();
        let gh = |api: &str| GitHub::test(api, &[("me", crate::github::Kind::Person)], Need::Bulk);
        // 3,000 runs over a day: GitHub lists 1,000 of them for the day; halves get the rest.
        let api = github_with((0..3000).map(|i| day + i * 28).collect()).await;
        let got = runs_from(&gh(&api), "", day + 60, day + 3600).await.unwrap();
        assert_eq!((got.runs.len(), got.counted, got.complete()), (3000, 3000, true));
        // 1,500 runs in one minute: even a quarter of an hour has more than GitHub lists.
        let api = github_with((0..1500).map(|i| day + 7200 + i % 60).collect()).await;
        let got = runs_from(&gh(&api), "", day, day + 3600).await.unwrap();
        assert_eq!((got.runs.len(), got.counted, got.complete()), (1000, 1500, false));
    }
}
