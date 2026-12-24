//! Escapes (L9): failures CI found on the base branch that the merged pull request's own checks
//! didn't, each with the reason. A workflow that was green on the base branch and then failed is a
//! break; the pull requests merged in between are its suspects. For each one: whether its checks
//! ran that workflow and job on its last commit, whether they passed, and whether the base moved
//! between that run and the merge (merge skew). A gittem verified result for the PR's head is
//! named, since what verification missed is what the policy's full suite is there to catch.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;

use crate::cireport::{NO_RUNNER, epoch, is_gate, mark_no_runner, runs_from};
use crate::github::{GitHub, Need};

/// Breaks read in detail, newest first.
const MAX_BREAKS: usize = 25;
/// Failed push runs whose jobs are read for one no runner picked up, at most.
const MAX_FAILED_READS: usize = 300;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Suspect {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
    /// `not_run`, `stale`, `job_not_run`, `merged_red`, `merge_skew`, `passed`.
    pub reason: String,
    pub why: String,
    /// What a gittem verified result for the PR's head says, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verified: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Escape {
    pub workflow: String,
    pub run: u64,
    pub url: String,
    pub sha: String,
    pub at: String,
    /// Jobs that failed (checks that only gather the others left out).
    pub jobs: Vec<String>,
    /// Failing tests named in their logs.
    pub tests: Vec<String>,
    /// The overall reason: the suspect's, `several` when more than one PR merged in between, or
    /// `direct_push` when none did.
    pub reason: String,
    pub suspects: Vec<Suspect>,
    /// When the workflow was next green on the base branch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fixed_after_s: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct CiEscapes {
    pub repo: String,
    pub base: String,
    pub since: String,
    pub days: u64,
    /// Push runs on the base branch in the period.
    pub push_runs: usize,
    pub failed_push_runs: usize,
    /// Push runs GitHub ended because no runner picked up a job: neither failed nor green here.
    pub no_runner_runs: usize,
    /// Workflows that went from green to red on the base branch.
    pub breaks: usize,
    pub escapes: Vec<Escape>,
    /// (reason, escapes): for each break, its reason.
    pub reasons: Vec<(String, usize)>,
    /// Whether GitHub returned fewer runs than there were.
    pub truncated: bool,
    /// Push runs on the base branch GitHub counted from three days before the period, and how
    /// many were read: fewer read makes the result partial.
    pub runs_counted: usize,
    pub runs_listed: usize,
}

/// A break: the first failing push run of a workflow after a green one, with that green run and
/// the next green one.
#[derive(Debug, Clone)]
pub struct Break<'a> {
    pub run: &'a Value,
    pub last_ok: &'a Value,
    pub next_ok: Option<&'a Value>,
}

fn t(v: &Value, k: &str) -> i64 {
    v[k].as_str().and_then(epoch).unwrap_or(0)
}

/// Push runs on `base` of the repository itself, oldest first.
pub fn pushes<'a>(runs: &'a [Value], repo: &str, base: &str) -> Vec<&'a Value> {
    let mut p: Vec<&Value> = runs
        .iter()
        .filter(|r| {
            r["event"].as_str() == Some("push")
                && r["head_branch"].as_str() == Some(base)
                && r["head_repository"]["full_name"].as_str().is_none_or(|n| n == repo)
        })
        .collect();
    p.sort_by_key(|r| (t(r, "created_at"), r["id"].as_u64()));
    p
}

/// Breaks among push runs (oldest first): per workflow, a failure right after a success. Cancelled
/// and skipped runs are passed over; a run still going ends the search.
pub fn breaks<'a>(pushes: &[&'a Value], since: i64) -> Vec<Break<'a>> {
    let mut by_wf: BTreeMap<&str, Vec<&'a Value>> = BTreeMap::new();
    for r in pushes {
        by_wf.entry(r["path"].as_str().unwrap_or("")).or_default().push(r);
    }
    let mut out = Vec::new();
    for runs in by_wf.values() {
        let done: Vec<&'a Value> = runs
            .iter()
            .copied()
            .filter(|r| matches!(r["conclusion"].as_str(), Some("success" | "failure" | "timed_out")))
            .collect();
        for (i, r) in done.iter().enumerate() {
            if r["conclusion"].as_str() == Some("success") || i == 0 || t(r, "created_at") < since {
                continue;
            }
            if done[i - 1]["conclusion"].as_str() != Some("success") {
                continue;
            }
            let next_ok = done[i + 1..].iter().copied().find(|n| n["conclusion"].as_str() == Some("success"));
            out.push(Break { run: r, last_ok: done[i - 1], next_ok });
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(t(b.run, "created_at")));
    out
}

/// Why `pr`'s checks didn't catch what failed in `failed_jobs` of `workflow` on the base branch.
/// `pr_jobs` are the jobs of the PR's last run of that workflow on its last commit, when read.
pub fn classify(
    pr: &Value,
    runs: &[Value],
    workflow: &str,
    failed_jobs: &[String],
    pr_jobs: Option<&Value>,
    base_pushes: &[&Value],
    base: &str,
) -> (String, String) {
    let number = pr["number"].as_u64().unwrap_or(0);
    let head = pr["head"]["sha"].as_str().unwrap_or("");
    let name = workflow.rsplit('/').next().unwrap_or(workflow);
    let mine: Vec<&Value> = runs
        .iter()
        .filter(|r| {
            r["path"].as_str() == Some(workflow) && r["event"].as_str().is_some_and(|e| e.starts_with("pull_request"))
        })
        .filter(|r| {
            r["pull_requests"].as_array().is_some_and(|a| a.iter().any(|p| p["number"].as_u64() == Some(number)))
                || r["head_sha"].as_str() == Some(head)
        })
        .collect();
    if mine.is_empty() {
        return ("not_run".into(), format!("{name} didn't run for the PR: its triggers or path filters left it out"));
    }
    let Some(last) = mine
        .iter()
        .filter(|r| r["head_sha"].as_str() == Some(head))
        .max_by_key(|r| (t(r, "created_at"), r["id"].as_u64()))
    else {
        let older = mine.iter().max_by_key(|r| t(r, "created_at")).and_then(|r| r["head_sha"].as_str()).unwrap_or("");
        return (
            "stale".into(),
            format!(
                "{name} last ran on an older commit of the PR ({}), not the one merged",
                &older[..older.len().min(7)]
            ),
        );
    };
    let merged = pr["merged_at"].as_str().and_then(epoch).unwrap_or(i64::MAX);
    match last["conclusion"].as_str() {
        Some("success") => {}
        Some(NO_RUNNER) => {
            return ("merged_red".into(), format!("merged though no runner had picked up a job of {name} on the PR"));
        }
        Some(c) => {
            // GitHub touches a run when its PR merges: an end at the merge is either.
            let end = t(last, "updated_at");
            let why = if end > merged + 60 {
                format!("merged while {name} was still running on the PR; it then ended in {c}")
            } else if end >= merged {
                format!("merged while {name} was running on the PR, or after it ended in {c}")
            } else {
                format!("merged after {name} ended in {c} on the PR")
            };
            return ("merged_red".into(), why);
        }
        None => return ("merged_red".into(), format!("merged while {name} was still running on the PR")),
    }
    if let Some(jobs) = pr_jobs.and_then(|j| j["jobs"].as_array()) {
        let ran = |n: &str| jobs.iter().find(|j| j["name"].as_str() == Some(n));
        let skipped: Vec<&str> = failed_jobs
            .iter()
            .map(String::as_str)
            .filter(|n| ran(n).is_none_or(|j| j["conclusion"].as_str() == Some("skipped")))
            .collect();
        if !skipped.is_empty() && skipped.len() == failed_jobs.len() {
            return ("job_not_run".into(), format!("{} didn't run on the PR", skipped.join(", ")));
        }
    }
    let ran_at = t(last, "created_at");
    let landed: HashSet<&str> = base_pushes
        .iter()
        .filter(|p| (ran_at..merged).contains(&t(p, "created_at")))
        .filter_map(|p| p["head_sha"].as_str())
        .collect();
    if !landed.is_empty() {
        return (
            "merge_skew".into(),
            format!(
                "passed on the PR, but {} commit{} landed on {base} between its last run and the merge, so the merged code never ran together before it landed",
                landed.len(),
                if landed.len() == 1 { "" } else { "s" }
            ),
        );
    }
    (
        "passed".into(),
        "passed on the PR's own commit: flaky, or something outside the change (a dependency, the runner, the time)"
            .to_string(),
    )
}

fn short(s: &str) -> &str {
    &s[..s.len().min(7)]
}

/// `YYYY-MM-DD HH:MM` UTC.
fn when(s: i64) -> String {
    let r = s.rem_euclid(86_400);
    format!("{} {:02}:{:02}", crate::cireport::date(s), r / 3600, r % 3600 / 60)
}

fn dur(s: i64) -> String {
    match s {
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 2 * 86_400 => format!("{:.1} h", s as f64 / 3600.0),
        s => format!("{:.1} days", s as f64 / 86_400.0),
    }
}

/// Failed jobs of a run (gathering checks left out) and the tests their logs name: at most 3 logs.
async fn failed_jobs(gh: &GitHub, run: &Value) -> (Vec<String>, Vec<String>) {
    let Ok(v) = gh.jobs(run).await else { return (Vec::new(), Vec::new()) };
    let failed: Vec<&Value> = v["jobs"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|j| {
                    matches!(j["conclusion"].as_str(), Some("failure" | "timed_out"))
                        && !is_gate(j["name"].as_str().unwrap_or(""))
                })
                .collect()
        })
        .unwrap_or_default();
    let names: Vec<String> = failed.iter().filter_map(|j| j["name"].as_str().map(str::to_string)).collect();
    let mut tests: Vec<String> = Vec::new();
    for j in failed.iter().take(3) {
        let Some(id) = j["id"].as_u64() else { continue };
        if let Ok(log) = gh.log(id).await {
            for t in crate::cifail::summarize(&log, 40).tests {
                if !tests.contains(&t) {
                    tests.push(t);
                }
            }
        }
    }
    (names, tests)
}

/// Escapes on the default branch over the last `days`.
pub async fn escapes(root: &Path, days: u64) -> Result<CiEscapes, String> {
    let gh = &GitHub::open(root, "CI escapes", Need::Bulk).await?;
    let owner_name = gh.owner_name();
    let get = |path: String| async move { gh.get(&path).await };
    let info = get(String::new()).await?;
    let base = info["default_branch"].as_str().unwrap_or("main").to_string();
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let since = now - days as i64 * 86_400;
    // The base branch's push runs only, so a busy day of pull request runs can't crowd them out;
    // three days more, for the green run before the first break.
    let filter = format!("branch={}&event=push", crate::mcp::urlencode(&base));
    let mut listed = runs_from(gh, &filter, since - 3 * 86_400, now).await?;
    mark_no_runner(gh, &mut listed.runs, MAX_FAILED_READS).await;
    let (truncated, runs_counted, runs_listed) = (!listed.complete(), listed.counted, listed.runs.len());
    let base_pushes = pushes(&listed.runs, &owner_name, &base);
    let in_period: Vec<&&Value> = base_pushes.iter().filter(|r| t(r, "created_at") >= since).collect();
    let mut out = CiEscapes {
        repo: owner_name.clone(),
        base: base.clone(),
        since: when(since)[..10].to_string(),
        days,
        push_runs: in_period.len(),
        no_runner_runs: in_period.iter().filter(|r| r["conclusion"].as_str() == Some(NO_RUNNER)).count(),
        failed_push_runs: in_period
            .iter()
            .filter(|r| matches!(r["conclusion"].as_str(), Some("failure" | "timed_out")))
            .count(),
        truncated,
        runs_counted,
        runs_listed,
        ..Default::default()
    };
    let found = breaks(&base_pushes, since);
    // Each suspect's runs, by its branch: read once.
    let mut branch_runs: HashMap<String, Vec<Value>> = HashMap::new();
    out.breaks = found.len();
    // Merged PRs, by the commit their merge made on the base branch.
    let mut by_commit: HashMap<String, Value> = HashMap::new();
    'pages: for page in 1..=5 {
        let v = get(format!(
            "/pulls?state=closed&base={}&sort=updated&direction=desc&per_page=100&page={page}",
            crate::mcp::urlencode(&base)
        ))
        .await?;
        let a = v.as_array().cloned().unwrap_or_default();
        let n = a.len();
        for pr in a {
            if pr["updated_at"].as_str().and_then(epoch).is_some_and(|u| u < since - 3 * 86_400) {
                break 'pages;
            }
            if let Some(m) = pr["merge_commit_sha"].as_str().filter(|_| pr["merged_at"].is_string()) {
                by_commit.insert(m.to_string(), pr.clone());
            }
        }
        if n < 100 {
            break;
        }
    }
    let flaky = crate::cireport::cached(root);
    for b in found.iter().take(MAX_BREAKS) {
        let run_id = b.run["id"].as_u64().unwrap_or(0);
        let sha = b.run["head_sha"].as_str().unwrap_or("").to_string();
        let from = b.last_ok["head_sha"].as_str().unwrap_or("");
        let workflow = b.run["path"].as_str().unwrap_or("").to_string();
        let (jobs, tests) = failed_jobs(gh, b.run).await;
        // The commits that landed between the green run and this one.
        let commits: Vec<String> = match get(format!("/compare/{from}...{sha}")).await {
            Ok(c) => c["commits"]
                .as_array()
                .map(|a| a.iter().filter_map(|c| c["sha"].as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            Err(_) => vec![sha.clone()],
        };
        let mut prs: Vec<Value> = commits.iter().filter_map(|c| by_commit.get(c).cloned()).collect();
        if prs.is_empty() {
            // Merged before the period's list reached, or by a rebase: GitHub's own link.
            if let Ok(v) = get(format!("/commits/{sha}/pulls")).await {
                prs = v
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter(|p| p["merged_at"].is_string() && p["base"]["ref"].as_str() == Some(base.as_str()))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
            }
        }
        // The suspects' runs: their branches' newest 100.
        for pr in &prs {
            let head_ref = pr["head"]["ref"].as_str().unwrap_or("").to_string();
            if head_ref.is_empty() || branch_runs.contains_key(&head_ref) {
                continue;
            }
            let url = format!("/actions/runs?branch={}&per_page=100", crate::mcp::urlencode(&head_ref));
            let mut got = get(url).await.ok().and_then(|v| v["workflow_runs"].as_array().cloned()).unwrap_or_default();
            // Only the run on the commit that was merged is judged.
            let head = pr["head"]["sha"].as_str().unwrap_or("");
            let last = |r: &&mut Value| r["head_sha"].as_str() == Some(head) && r["path"].as_str() == Some(&workflow);
            for r in got.iter_mut().filter(last) {
                mark_no_runner(gh, std::slice::from_mut(r), 1).await;
            }
            branch_runs.insert(head_ref, got);
        }
        let runs: Vec<Value> = prs
            .iter()
            .filter_map(|pr| branch_runs.get(pr["head"]["ref"].as_str().unwrap_or("")))
            .flatten()
            .cloned()
            .collect();
        // Each suspect's last run of the workflow on its last commit: its jobs.
        let pr_runs: Vec<Option<u64>> = prs
            .iter()
            .map(|pr| {
                let head = pr["head"]["sha"].as_str().unwrap_or("");
                runs.iter()
                    .filter(|r| {
                        r["path"].as_str() == Some(workflow.as_str())
                            && r["head_sha"].as_str() == Some(head)
                            && r["event"].as_str().is_some_and(|e| e.starts_with("pull_request"))
                    })
                    .max_by_key(|r| (t(r, "created_at"), r["id"].as_u64()))
                    .and_then(|r| r["id"].as_u64())
            })
            .collect();
        let urls: Vec<Option<String>> =
            pr_runs.iter().map(|id| id.map(|id| format!("/actions/runs/{id}/jobs?per_page=100"))).collect();
        let job_lists: Vec<Option<Value>> = futures_util::stream::iter(urls.into_iter().map(|url| async move {
            match url {
                Some(u) => gh.get(&u).await.ok(),
                None => None,
            }
        }))
        .buffered(4)
        .collect()
        .await;
        let mut suspects = Vec::new();
        for (pr, pr_jobs) in prs.iter().zip(job_lists.iter()) {
            let (reason, why) = classify(pr, &runs, &workflow, &jobs, pr_jobs.as_ref(), &base_pushes, &base);
            let head = pr["head"]["sha"].as_str().unwrap_or("").to_string();
            let r2 = root.to_path_buf();
            let verified = tokio::task::spawn_blocking(move || {
                crate::verified::read_ref(&r2, &format!("{}{head}", crate::verified::REF_PREFIX))
            })
            .await
            .ok()
            .flatten()
            .map(|r| {
                format!(
                    "gittem verified it on {}@{} ({}, {})",
                    r.machine.user,
                    r.machine.host,
                    r.selection,
                    crate::verified::headline(&r)
                )
            });
            suspects.push(Suspect {
                number: pr["number"].as_u64().unwrap_or(0),
                title: pr["title"].as_str().unwrap_or("").to_string(),
                author: pr["user"]["login"].as_str().unwrap_or("").to_string(),
                url: pr["html_url"].as_str().unwrap_or("").to_string(),
                reason,
                why,
                verified,
            });
        }
        let reason = match suspects.len() {
            0 => "direct_push".to_string(),
            1 => suspects[0].reason.clone(),
            _ => "several".to_string(),
        };
        let mut tests = tests;
        if let Some(f) = &flaky {
            for (t, n) in f.known(&tests) {
                if let Some(x) = tests.iter_mut().find(|x| crate::cireport::same_test(x, &t)) {
                    *x = format!("{x} (flaky: passed on a re-run {n}× in {} days)", crate::cireport::FLAKY_DAYS);
                }
            }
        }
        out.escapes.push(Escape {
            workflow: b.run["name"].as_str().unwrap_or(&workflow).to_string(),
            run: run_id,
            url: b.run["html_url"].as_str().unwrap_or("").to_string(),
            sha,
            at: when(t(b.run, "created_at")),
            jobs,
            tests,
            reason,
            suspects,
            // From when the failure was known to when a run said green again.
            fixed: b.next_ok.map(|n| when(t(n, "updated_at"))),
            fixed_after_s: b.next_ok.map(|n| (t(n, "updated_at") - t(b.run, "updated_at")).max(0)),
        });
    }
    // A test that broke the base branch more than once in the period is likely flaky.
    let mut times: HashMap<String, usize> = HashMap::new();
    for e in &out.escapes {
        for t in e.tests.iter().collect::<HashSet<_>>() {
            *times.entry(crate::cireport::test_key(t)).or_default() += 1;
        }
    }
    for e in out.escapes.iter_mut() {
        for t in e.tests.iter_mut() {
            if let Some(n) = times.get(&crate::cireport::test_key(t)).filter(|&&n| n > 1) {
                *t = format!("{t} (broke {} {n} times in the period)", out.base);
            }
        }
    }
    let mut reasons: BTreeMap<String, usize> = BTreeMap::new();
    for e in &out.escapes {
        *reasons.entry(e.reason.clone()).or_default() += 1;
    }
    out.reasons = reasons.into_iter().collect();
    out.reasons.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    gh.whole()?;
    Ok(out)
}

/// The reason keys in words.
pub fn reason_words(r: &str) -> &'static str {
    match r {
        "not_run" => "the workflow didn't run on the PR",
        "stale" => "it ran on an older commit of the PR",
        "job_not_run" => "the failing job didn't run on the PR",
        "merged_red" => "merged with it failing or running",
        "merge_skew" => "passed on the PR, but the base moved before the merge: the merged code never ran",
        "passed" => "passed on the PR's own commit",
        "several" => "several PRs merged in between",
        "direct_push" => "pushed without a pull request",
        _ => "other",
    }
}

impl CiEscapes {
    pub fn render(&self) -> String {
        let partial = if self.truncated {
            format!(
                " Partial: {} of {} push runs read (GitHub lists 1,000 at most, even for a quarter of an hour), so breaks may be missing.",
                self.runs_listed, self.runs_counted
            )
        } else {
            String::new()
        };
        let no_runner = match self.no_runner_runs {
            0 => String::new(),
            n => format!(", {n} had a job no runner picked up"),
        };
        let mut s = format!(
            "Escapes on {} of {}, since {}: {} push runs, {} failed{}; {} times a workflow went from green to red.{partial}\n",
            self.base, self.repo, self.since, self.push_runs, self.failed_push_runs, no_runner, self.breaks
        );
        if self.escapes.is_empty() {
            s.push_str("No breaks: every failure on the base branch followed another failure, or there were none.\n");
            return s;
        }
        s.push_str("\nWhy the PR's checks didn't catch it:\n");
        for (r, n) in &self.reasons {
            s.push_str(&format!("  {n:>3}  {}\n", reason_words(r)));
        }
        for e in &self.escapes {
            let fixed = match (&e.fixed, e.fixed_after_s) {
                (Some(_), Some(after)) if after < 60 => "a run that finished at the same time was green".to_string(),
                (Some(_), Some(after)) => format!("green again {} later", dur(after)),
                _ => "still red".to_string(),
            };
            s.push_str(&format!("\n{} failed at {} on {} ({fixed})\n  {}\n", e.workflow, e.at, short(&e.sha), e.url));
            if !e.jobs.is_empty() {
                s.push_str(&format!("  jobs: {}\n", e.jobs.join(", ")));
            }
            if !e.tests.is_empty() {
                let more = if e.tests.len() > 5 { format!(" and {} more", e.tests.len() - 5) } else { String::new() };
                s.push_str(&format!(
                    "  tests: {}{more}\n",
                    e.tests.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
                ));
            }
            if e.suspects.is_empty() {
                s.push_str(&format!("  no pull request merged in between: {}\n", reason_words("direct_push")));
            }
            for p in &e.suspects {
                s.push_str(&format!("  #{} {} ({}): {}\n", p.number, p.title, p.author, p.why));
                if let Some(v) = &p.verified {
                    s.push_str(&format!("    {v}\n"));
                }
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A workflow run of `path` on `event`, at the head (branch, commit).
    fn run(id: u64, path: &str, event: &str, (branch, sha): (&str, &str), at: &str, concl: &str, prs: &[u64]) -> Value {
        json!({ "id": id, "name": path, "path": path, "event": event, "head_branch": branch, "head_sha": sha, "head_repository": { "full_name": "o/x" }, "created_at": at, "conclusion": concl, "pull_requests": prs.iter().map(|n| json!({ "number": n })).collect::<Vec<_>>() })
    }

    #[test]
    fn breaks_and_why_the_pr_missed_them() {
        let ci = ".github/workflows/ci.yml";
        let runs = vec![
            run(1, ci, "push", ("main", "m1"), "2026-12-01T09:00:00Z", "success", &[]),
            // PR 7 passed at 09:30; m2 landed at 10:00; PR 7 merged at 11:00 as m3, which failed.
            run(2, ci, "pull_request", ("fix", "p7"), "2026-12-01T09:30:00Z", "success", &[7]),
            run(3, ci, "push", ("main", "m2"), "2026-12-01T10:00:00Z", "cancelled", &[]),
            run(4, ci, "push", ("main", "m3"), "2026-12-01T11:00:00Z", "failure", &[]),
            run(5, ci, "push", ("main", "m4"), "2026-12-01T12:00:00Z", "failure", &[]),
            run(6, ci, "push", ("main", "m5"), "2026-12-01T13:00:00Z", "success", &[]),
            // Another workflow that never broke, and a PR branch's push run that doesn't count.
            run(7, "docs.yml", "push", ("main", "m3"), "2026-12-01T11:00:00Z", "success", &[]),
            run(8, ci, "push", ("fix", "p7"), "2026-12-01T09:31:00Z", "failure", &[]),
        ];
        let p = pushes(&runs, "o/x", "main");
        assert_eq!(p.len(), 6);
        let b = breaks(&p, 0);
        // One break: m3 after m1 (the cancelled run passed over); m4 is a failure after a failure.
        assert_eq!(b.len(), 1);
        assert_eq!(
            (b[0].run["id"].as_u64(), b[0].last_ok["id"].as_u64(), b[0].next_ok.and_then(|n| n["id"].as_u64())),
            (Some(4), Some(1), Some(6))
        );
        // A run no runner picked up says nothing about the commit: passed over, like a cancelled one.
        let mut idle = runs.clone();
        idle[3]["conclusion"] = json!(NO_RUNNER);
        let p2 = pushes(&idle, "o/x", "main");
        assert_eq!(breaks(&p2, 0).iter().map(|b| b.run["id"].as_u64()).collect::<Vec<_>>(), [Some(5)]);
        // Before the period: not counted.
        assert!(breaks(&p, epoch("2026-12-01T11:30:00Z").unwrap()).is_empty());
        let pr =
            |n: u64, head: &str| json!({ "number": n, "head": { "sha": head }, "merged_at": "2026-12-01T11:00:00Z" });
        let failed = vec!["test (ubuntu)".to_string()];
        let jobs = |c: &str| json!({ "jobs": [{ "name": "test (ubuntu)", "conclusion": c }] });
        // m2 landed between the PR's run and the merge.
        let (r, why) = classify(&pr(7, "p7"), &runs, ci, &failed, Some(&jobs("success")), &p, "main");
        assert_eq!(r, "merge_skew", "{why}");
        assert!(why.contains("1 commit landed on main"));
        // Nothing landed in between: it passed on the PR.
        let quiet: Vec<&Value> = p.iter().copied().filter(|r| r["head_sha"] != "m2").collect();
        assert_eq!(classify(&pr(7, "p7"), &runs, ci, &failed, Some(&jobs("success")), &quiet, "main").0, "passed");
        assert_eq!(classify(&pr(7, "p7"), &runs, ci, &failed, Some(&jobs("skipped")), &p, "main").0, "job_not_run");
        // The workflow never ran for PR 8; PR 7's last commit p9 never ran it.
        assert_eq!(classify(&pr(8, "q1"), &runs, ci, &failed, None, &p, "main").0, "not_run");
        assert_eq!(classify(&pr(7, "p9"), &runs, ci, &failed, None, &p, "main").0, "stale");
        let mut red = runs.clone();
        red[1]["conclusion"] = json!("failure");
        assert_eq!(classify(&pr(7, "p7"), &red, ci, &failed, None, &p, "main").0, "merged_red");
    }

    #[test]
    fn a_partial_read_says_so_in_the_headline() {
        let e = CiEscapes { base: "main".into(), repo: "o/r".into(), push_runs: 1000, ..Default::default() };
        assert!(!e.render().contains("Partial"));
        let e = CiEscapes { truncated: true, runs_listed: 1000, runs_counted: 1240, ..e };
        let head = e.render().lines().next().unwrap().to_string();
        assert!(head.ends_with("Partial: 1000 of 1240 push runs read (GitHub lists 1,000 at most, even for a quarter of an hour), so breaks may be missing."), "{head}");
    }
}
