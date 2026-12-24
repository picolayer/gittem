//! Jobs no runner picked up. GitHub cancels such a job after about 15 minutes and marks its run
//! as failed, though nothing in the change was tried, let alone wrong.

use std::collections::BTreeMap;

use futures_util::StreamExt;
use serde_json::{Value, json};

use super::flaky::is_gate;
use super::time::epoch;
use crate::github::GitHub;

/// The conclusion the reports give a run that ended only for want of a runner, so that it isn't
/// counted among the failures.
pub(crate) const NO_RUNNER: &str = "no_runner";

/// GitHub waits about 15 minutes for a runner: a run that failed sooner had another reason, and
/// its jobs aren't read to find out.
const GIVES_UP_AFTER_S: i64 = 600;

/// The jobs no runner picked up in a run that GitHub says failed, from its list of jobs: cancelled
/// before any step, on no machine. None when another job failed or was cancelled, except one that
/// only gathers the others.
pub(crate) fn unclaimed(list: &Value) -> Vec<&Value> {
    let jobs: Vec<&Value> = list["jobs"].as_array().into_iter().flatten().collect();
    if list["total_count"].as_u64().is_some_and(|n| n as usize > jobs.len()) {
        return Vec::new();
    }
    let concluded = |j: &Value| j["conclusion"].as_str().unwrap_or("").to_string();
    let waiting = |j: &Value| {
        concluded(j) == "cancelled"
            && j["steps"].as_array().is_none_or(Vec::is_empty)
            && j["runner_id"].as_u64().unwrap_or(0) == 0
            && j["runner_name"].as_str().unwrap_or("").is_empty()
    };
    let (none, rest): (Vec<&Value>, Vec<&Value>) = jobs
        .into_iter()
        .filter(|j| !matches!(&*concluded(j), "success" | "skipped" | "neutral"))
        .partition(|j| waiting(j));
    if rest.iter().any(|j| !is_gate(j["name"].as_str().unwrap_or(""))) { Vec::new() } else { none }
}

/// Whether a run or an attempt failed after long enough for GitHub to have given up on a runner.
pub(super) fn may_lack_runner(run: &Value) -> bool {
    let at = |k: &str| run[k].as_str().and_then(epoch);
    run["conclusion"].as_str() == Some("failure")
        && at("run_started_at")
            .or_else(|| at("created_at"))
            .zip(at("updated_at"))
            .is_some_and(|(a, b)| b - a >= GIVES_UP_AFTER_S)
}

/// The labels asked for by the jobs of `list` that no runner picked up.
pub(super) fn labels(list: &Value) -> Vec<String> {
    let of = |j: &&Value| -> String {
        let l: Vec<&str> = j["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if l.is_empty() { "no label".into() } else { l.join("+") }
    };
    unclaimed(list).iter().map(of).collect()
}

/// Change the conclusion of the runs that failed only for want of a runner, reading the jobs of
/// `max` at most. Returns how many weren't read.
pub(crate) async fn mark(gh: &GitHub, runs: &mut [Value], max: usize) -> usize {
    let ask: Vec<(usize, Value)> = runs
        .iter()
        .enumerate()
        .filter(|(_, r)| may_lack_runner(r))
        .map(|(i, r)| (i, json!({ "id": r["id"], "status": r["status"], "run_attempt": r["run_attempt"] })))
        .collect();
    let left = ask.len().saturating_sub(max);
    let read: Vec<(usize, Vec<String>)> = futures_util::stream::iter(
        ask.into_iter()
            .take(max)
            .map(|(i, run)| async move { (i, gh.jobs(&run).await.map(|v| labels(&v)).unwrap_or_default()) }),
    )
    .buffer_unordered(8)
    .collect()
    .await;
    for (i, labels) in read.into_iter().filter(|(_, l)| !l.is_empty()) {
        runs[i]["conclusion"] = json!(NO_RUNNER);
        runs[i]["no_runner"] = json!(labels);
    }
    left
}

/// How often each label had no runner, most often first.
pub(super) fn by_label<'a>(runs: impl Iterator<Item = &'a [String]>) -> Vec<(String, usize)> {
    let mut n: BTreeMap<&str, usize> = BTreeMap::new();
    for l in runs.flatten() {
        *n.entry(l).or_default() += 1;
    }
    let mut v: Vec<(String, usize)> = n.into_iter().map(|(l, n)| (l.to_string(), n)).collect();
    v.sort_by_key(|x| std::cmp::Reverse(x.1));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(name: &str, conclusion: &str, runner: u64) -> Value {
        let steps = if runner > 0 { json!([{ "name": "Set up job" }]) } else { json!([]) };
        json!({ "name": name, "conclusion": conclusion, "runner_id": runner, "runner_name": if runner > 0 { "r" } else { "" }, "steps": steps, "labels": ["macos-latest"] })
    }

    #[test]
    fn only_a_job_without_a_machine_is_unclaimed() {
        let names = |jobs: &[Value]| -> Vec<String> {
            let list = json!({ "total_count": jobs.len(), "jobs": jobs });
            unclaimed(&list).iter().map(|j| j["name"].as_str().unwrap().to_string()).collect()
        };
        let (ok, mac) = (job("web", "success", 7), job("shop (macos-latest)", "cancelled", 0));
        assert_eq!(names(&[ok.clone(), mac.clone(), job("deploy", "skipped", 0)]), ["shop (macos-latest)"]);
        // A job that gathers the others fails with them.
        assert_eq!(names(&[mac.clone(), job("all checks pass", "failure", 8)]), ["shop (macos-latest)"]);
        // A failure cancels the rest of its matrix; one cancelled while it ran had a machine.
        assert!(names(&[mac.clone(), job("shop (ubuntu-latest)", "failure", 8)]).is_empty());
        assert!(names(&[mac.clone(), job("shop (ubuntu-latest)", "cancelled", 8)]).is_empty());
        assert!(names(&[ok]).is_empty());
        // More jobs than were listed: the rest may have failed.
        assert!(unclaimed(&json!({ "total_count": 101, "jobs": [mac] })).is_empty());
    }

    #[test]
    fn a_run_that_failed_at_once_isnt_looked_into() {
        let run =
            |to: &str, c: &str| json!({ "conclusion": c, "run_started_at": "2026-12-23T10:25:38Z", "updated_at": to });
        assert!(may_lack_runner(&run("2026-12-23T10:41:13Z", "failure")));
        assert!(!may_lack_runner(&run("2026-12-23T10:27:00Z", "failure")));
        assert!(!may_lack_runner(&run("2026-12-23T10:41:13Z", "cancelled")));
    }
}
