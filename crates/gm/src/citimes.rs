//! Where a CI run's time goes (L11): each job's queue, setup and test time, the critical path the
//! run waited on, and shards of one job that finished far apart, with what an even split would
//! save. Read from GitHub Actions' run and job timings.

use std::collections::BTreeMap;
use std::path::Path;

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;

use crate::cireport::{epoch, gh_get, github, runs_from};

#[derive(Debug, Clone, Serialize)]
pub struct JobTimes {
    pub name: String,
    pub conclusion: String,
    /// From queued to started.
    pub queued_s: u64,
    pub total_s: u64,
    /// Checking out, setting up toolchains, installing, restoring and saving caches.
    pub setup_s: u64,
    /// Steps that run tests.
    pub test_s: u64,
    pub other_s: u64,
    /// On the chain of jobs the run waited on.
    pub on_path: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShardGroup {
    /// The job's name with the shard number as `*`, e.g. `test (ubuntu, */4)`.
    pub group: String,
    /// (job, seconds), by shard number.
    pub shards: Vec<(String, u64)>,
    pub slowest: String,
    pub max_s: u64,
    pub mean_s: u64,
    pub setup_mean_s: u64,
    /// The run's wait on these shards if the time after setup were split evenly: the longest
    /// setup plus an equal share.
    pub balanced_s: u64,
    /// How much sooner the slowest shard would finish with that split.
    pub saving_s: u64,
    /// A shard whose setup took far longer than the others' (a cache miss, a slow runner): the
    /// split doesn't fix that. (job, its setup, the shards' median setup)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slow_setup: Option<(String, u64, u64)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunTimes {
    pub id: u64,
    pub workflow: String,
    pub url: String,
    pub duration_s: u64,
    /// The jobs the run waited on, first to last.
    pub path: Vec<String>,
    pub jobs: Vec<JobTimes>,
    pub shards: Vec<ShardGroup>,
}

/// A shard group across the runs read: how often it was uneven and by how much.
#[derive(Debug, Clone, Serialize)]
pub struct ShardTrend {
    pub workflow: String,
    pub group: String,
    pub runs: usize,
    /// Runs where an even split would have finished a minute or more sooner.
    pub uneven: usize,
    pub saving_median_s: u64,
    /// The shard that was slowest most often, and in how many runs.
    pub slowest: (String, usize),
    /// Runs where one shard's setup took far longer than the others'.
    pub slow_setup: usize,
    pub example: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Times {
    pub repo: String,
    pub days: u64,
    pub runs: Vec<RunTimes>,
    pub trends: Vec<ShardTrend>,
}

const SETUP: &[&str] = &[
    "set up",
    "setup",
    "checkout",
    "install",
    "cache",
    "restore",
    "download",
    "post ",
    "complete job",
    "dependencies",
    "initialize containers",
    "stop containers",
    "pull ",
];
const TEST: &[&str] = &[
    "test",
    "pytest",
    "jest",
    "vitest",
    "spec",
    "e2e",
    "tox",
    "nox",
    "ctest",
    "nextest",
    "phpunit",
    "playwright",
    "cypress",
];

fn span(a: &Value, b: &Value) -> u64 {
    a.as_str().and_then(epoch).zip(b.as_str().and_then(epoch)).map(|(x, y)| (y - x).max(0) as u64).unwrap_or(0)
}

/// "setup", "test" or "other" for a step's name as GitHub shows it ("Run pytest -q", "Set up job").
pub fn step_kind(name: &str) -> &'static str {
    let n = name.to_lowercase();
    if SETUP.iter().any(|w| n.contains(w)) {
        "setup"
    } else if TEST.iter().any(|w| n.contains(w)) {
        "test"
    } else {
        "other"
    }
}

/// A shard's group key and number: `test (2/4)` → (`test (*/4)`, 2); `unit (ubuntu, 3)` →
/// (`unit (ubuntu, *)`, 3). Numbers in versions (`3.12`) don't count.
pub fn shard_key(name: &str) -> Option<(String, u32)> {
    static OF: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\b(\d{1,3})\s*(?:/|of)\s*(\d{1,3})\b").unwrap());
    if let Some(c) = OF.captures(name) {
        let m = c.get(0).unwrap();
        return Some((format!("{}*/{}{}", &name[..m.start()], &c[2], &name[m.end()..]), c[1].parse().ok()?));
    }
    // The last number that isn't part of a version or a longer word.
    let b = name.as_bytes();
    let mut end = b.len();
    while end > 0 {
        if b[end - 1].is_ascii_digit() {
            let mut start = end;
            while start > 0 && b[start - 1].is_ascii_digit() {
                start -= 1;
            }
            let before = if start > 0 { b[start - 1] } else { b' ' };
            let after = b.get(end).copied().unwrap_or(b' ');
            if before == b'.' || after == b'.' || end - start > 3 {
                return None;
            }
            return Some((format!("{}*{}", &name[..start], &name[end..]), name[start..end].parse().ok()?));
        }
        end -= 1;
    }
    None
}

fn shard_groups(jobs: &[JobTimes]) -> Vec<ShardGroup> {
    let mut by: BTreeMap<String, Vec<(u32, &JobTimes)>> = BTreeMap::new();
    for j in jobs.iter().filter(|j| j.conclusion == "success") {
        if let Some((k, i)) = shard_key(&j.name) {
            by.entry(k).or_default().push((i, j));
        }
    }
    let mut out = Vec::new();
    for (group, mut v) in by {
        v.sort_by_key(|(i, _)| *i);
        let idx: Vec<u32> = v.iter().map(|(i, _)| *i).collect();
        // Shards are numbered from 0 or 1 without gaps; anything else is a matrix of versions.
        let first = idx[0];
        if v.len() < 2 || first > 1 || idx.iter().enumerate().any(|(k, i)| *i != first + k as u32) {
            continue;
        }
        let n = v.len() as u64;
        let max = v.iter().max_by_key(|(_, j)| j.total_s).unwrap().1;
        let mean = v.iter().map(|(_, j)| j.total_s).sum::<u64>() / n;
        let setup = v.iter().map(|(_, j)| j.setup_s).sum::<u64>() / n;
        let rest = v.iter().map(|(_, j)| j.total_s.saturating_sub(j.setup_s)).sum::<u64>();
        // With an even split each shard still has its own setup: the run waits on the longest.
        let longest_setup = v.iter().map(|(_, j)| j.setup_s).max().unwrap_or(0);
        let balanced = (longest_setup + rest.div_ceil(n)).min(max.total_s);
        let mut setups: Vec<u64> = v.iter().map(|(_, j)| j.setup_s).collect();
        setups.sort_unstable();
        let median_setup = setups[(setups.len() - 1) / 2];
        let slow = v.iter().max_by_key(|(_, j)| j.setup_s).unwrap().1;
        let slow_setup = (slow.setup_s >= 2 * median_setup && slow.setup_s >= median_setup + 120)
            .then(|| (slow.name.clone(), slow.setup_s, median_setup));
        out.push(ShardGroup {
            group,
            shards: v.iter().map(|(_, j)| (j.name.clone(), j.total_s)).collect(),
            slowest: max.name.clone(),
            max_s: max.total_s,
            mean_s: mean,
            setup_mean_s: setup,
            balanced_s: balanced,
            saving_s: max.total_s.saturating_sub(balanced),
            slow_setup,
        });
    }
    out
}

/// One run's times from its jobs (as GitHub's jobs API returns them, with steps).
pub fn run_times(run: &Value, jobs: &[Value]) -> RunTimes {
    let path = crate::cireport::critical_path(jobs).map(|(p, _)| p).unwrap_or_default();
    let mut out: Vec<JobTimes> = jobs
        .iter()
        .filter(|j| j["conclusion"].as_str() != Some("skipped") && j["started_at"].is_string())
        .map(|j| {
            let mut t = BTreeMap::from([("setup", 0u64), ("test", 0), ("other", 0)]);
            for s in j["steps"].as_array().into_iter().flatten() {
                *t.get_mut(step_kind(s["name"].as_str().unwrap_or(""))).unwrap() +=
                    span(&s["started_at"], &s["completed_at"]);
            }
            let name = j["name"].as_str().unwrap_or("").to_string();
            JobTimes {
                on_path: path.contains(&name),
                conclusion: j["conclusion"].as_str().unwrap_or("").to_string(),
                queued_s: span(&j["created_at"], &j["started_at"]),
                total_s: span(&j["started_at"], &j["completed_at"]),
                setup_s: t["setup"],
                test_s: t["test"],
                other_s: t["other"],
                name,
            }
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.total_s));
    let shards = shard_groups(&out);
    let start = run["run_started_at"].as_str().and_then(epoch);
    let end = jobs
        .iter()
        .filter_map(|j| j["completed_at"].as_str().and_then(epoch))
        .max()
        .or_else(|| run["updated_at"].as_str().and_then(epoch));
    RunTimes {
        id: run["id"].as_u64().unwrap_or(0),
        workflow: run["path"]
            .as_str()
            .and_then(|p| p.rsplit('/').next())
            .or(run["name"].as_str())
            .unwrap_or("")
            .to_string(),
        url: run["html_url"].as_str().unwrap_or("").to_string(),
        duration_s: start.zip(end).map(|(a, b)| (b - a).max(0) as u64).unwrap_or(0),
        path,
        jobs: out,
        shards,
    }
}

/// Shard groups across runs, worst first.
pub fn trends(runs: &[RunTimes]) -> Vec<ShardTrend> {
    let mut by: BTreeMap<(String, String), Vec<(&RunTimes, &ShardGroup)>> = BTreeMap::new();
    for r in runs {
        for g in &r.shards {
            by.entry((r.workflow.clone(), g.group.clone())).or_default().push((r, g));
        }
    }
    let mut out: Vec<ShardTrend> = by
        .into_iter()
        .map(|((workflow, group), v)| {
            let mut savings: Vec<u64> = v.iter().map(|(_, g)| g.saving_s).collect();
            savings.sort_unstable();
            let mut slowest: BTreeMap<&str, usize> = BTreeMap::new();
            for (_, g) in &v {
                *slowest.entry(g.slowest.as_str()).or_default() += 1;
            }
            let top = slowest.into_iter().max_by_key(|(_, n)| *n).map(|(s, n)| (s.to_string(), n)).unwrap_or_default();
            let worst = v.iter().max_by_key(|(_, g)| g.saving_s).unwrap();
            // The lower median: with two runs, the smaller saving.
            ShardTrend {
                workflow,
                group,
                runs: v.len(),
                uneven: v.iter().filter(|(_, g)| g.saving_s >= 60).count(),
                saving_median_s: savings[(savings.len() - 1) / 2],
                slowest: top,
                slow_setup: v.iter().filter(|(_, g)| g.slow_setup.is_some()).count(),
                example: worst.0.url.clone(),
            }
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.saving_median_s));
    out
}

fn dur(s: u64) -> String {
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}

impl RunTimes {
    pub fn render(&self) -> String {
        let mut o = format!("{} took {} ({})\n", self.workflow, dur(self.duration_s), self.url);
        if !self.path.is_empty() {
            o.push_str(&format!("It waited on: {}.\n", self.path.join(" → ")));
        }
        o.push_str("\njob                                          total   queued   setup    tests    other\n");
        for j in self.jobs.iter().take(25) {
            let name: String = j.name.chars().take(42).collect();
            o.push_str(&format!(
                "{}{name:<43} {:>7}  {:>7}  {:>6}  {:>7}  {:>7}{}\n",
                if j.on_path { "*" } else { " " },
                dur(j.total_s),
                dur(j.queued_s),
                dur(j.setup_s),
                dur(j.test_s),
                dur(j.other_s),
                if j.conclusion != "success" { format!("  ({})", j.conclusion) } else { String::new() }
            ));
        }
        if self.jobs.len() > 25 {
            o.push_str(&format!(" … and {} shorter jobs\n", self.jobs.len() - 25));
        }
        o.push_str("* on the path the run waited on\n");
        for g in &self.shards {
            o.push_str(&format!(
                "\n{}: {} shards, the slowest ({}) took {}, the mean {}.",
                g.group,
                g.shards.len(),
                g.slowest,
                dur(g.max_s),
                dur(g.mean_s)
            ));
            if g.saving_s >= 60 {
                o.push_str(&format!(
                    " Split evenly by test time, the run would wait about {} on them: {} sooner.",
                    dur(g.balanced_s),
                    dur(g.saving_s)
                ));
            } else if g.slow_setup.is_none() {
                o.push_str(" They're even.");
            }
            if let Some((job, s, median)) = &g.slow_setup {
                o.push_str(&format!(" {job} took {} to set up, against {} for most shards: a cache miss or a slow runner, which a split doesn't fix.", dur(*s), dur(*median)));
            }
            if g.setup_mean_s * 2 >= g.mean_s && g.mean_s > 0 {
                o.push_str(&format!(" Setup is {} of each: more shards would add mostly setup.", dur(g.setup_mean_s)));
            }
            o.push('\n');
        }
        o
    }
}

impl Times {
    pub fn render(&self) -> String {
        let mut o = String::new();
        if self.runs.len() == 1 {
            return self.runs[0].render();
        }
        o.push_str(&format!(
            "The {} slowest successful pull request runs of {} in the last {} days.\n",
            self.runs.len(),
            self.repo,
            self.days
        ));
        if self.trends.is_empty() {
            o.push_str("\nNo sharded jobs among them.\n");
        }
        for t in &self.trends {
            o.push_str(&format!("\n{} · {}: uneven in {} of {} runs", t.workflow, t.group, t.uneven, t.runs));
            if t.uneven > 0 {
                o.push_str(&format!("; an even split by test time would finish {} sooner (median). The slowest was {} in {} of them. Worst run: {}", dur(t.saving_median_s), t.slowest.0, t.slowest.1, t.example));
            }
            o.push('.');
            if t.slow_setup > 0 {
                o.push_str(&format!(" In {} of them one shard's setup took far longer than the others' (a cache miss or a slow runner).", t.slow_setup));
            }
            o.push('\n');
        }
        o.push_str("\nWhere each run's time went:\n");
        for r in &self.runs {
            let path_setup: u64 = r.jobs.iter().filter(|j| j.on_path).map(|j| j.setup_s).sum();
            let path_tests: u64 = r.jobs.iter().filter(|j| j.on_path).map(|j| j.test_s).sum();
            let path_queue: u64 = r.jobs.iter().filter(|j| j.on_path).map(|j| j.queued_s).sum();
            o.push_str(&format!(
                "- {} {}: waited on {}; on that path {} queued, {} setup, {} tests. {}\n",
                r.workflow,
                dur(r.duration_s),
                r.path.last().map(String::as_str).unwrap_or("?"),
                dur(path_queue),
                dur(path_setup),
                dur(path_tests),
                r.url
            ));
        }
        o.push_str("\n`gm ci times --run ID` shows one run job by job.\n");
        o
    }
}

async fn jobs_of(
    http: &reqwest::Client,
    token: &str,
    api: &str,
    owner_name: &str,
    id: u64,
) -> Result<Vec<Value>, String> {
    let mut jobs = Vec::new();
    for page in 1..=3 {
        let v = gh_get(
            http.clone(),
            token.to_string(),
            format!("{api}/repos/{owner_name}/actions/runs/{id}/jobs?per_page=100&page={page}"),
        )
        .await?;
        let a = v["jobs"].as_array().cloned().unwrap_or_default();
        let n = a.len();
        jobs.extend(a);
        if n < 100 {
            break;
        }
    }
    Ok(jobs)
}

/// One run (`run`), or the slowest successful pull request runs of the last `days`: up to three
/// per workflow, twelve in all.
pub async fn times(path: &Path, run: Option<u64>, days: u64) -> Result<Times, String> {
    let (owner_name, api, http, token) = github(path).await?;
    let picked: Vec<Value> = match run {
        Some(id) => {
            vec![gh_get(http.clone(), token.clone(), format!("{api}/repos/{owner_name}/actions/runs/{id}")).await?]
        }
        None => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            let runs = runs_from(&http, &token, &api, &owner_name, "", now - days as i64 * 86_400, now).await?.runs;
            let mut ok: Vec<(u64, Value)> = runs
                .into_iter()
                .filter(|r| {
                    r["event"].as_str().is_some_and(|e| e.starts_with("pull_request"))
                        && r["conclusion"].as_str() == Some("success")
                })
                .map(|r| (span(&r["run_started_at"], &r["updated_at"]), r))
                .collect();
            ok.sort_by_key(|a| std::cmp::Reverse(a.0));
            let mut per: BTreeMap<String, usize> = BTreeMap::new();
            ok.into_iter()
                .filter(|(_, r)| {
                    let n = per.entry(r["path"].as_str().unwrap_or("").to_string()).or_default();
                    *n += 1;
                    *n <= 3
                })
                .take(12)
                .map(|(_, r)| r)
                .collect()
        }
    };
    let read: Vec<Option<RunTimes>> = futures_util::stream::iter(picked.into_iter().map(|r| {
        let (http, token, api, owner_name) = (http.clone(), token.clone(), api.clone(), owner_name.clone());
        async move {
            let jobs = jobs_of(&http, &token, &api, &owner_name, r["id"].as_u64()?).await.ok()?;
            Some(run_times(&r, &jobs))
        }
    }))
    .buffer_unordered(6)
    .collect()
    .await;
    let mut runs: Vec<RunTimes> = read.into_iter().flatten().collect();
    runs.sort_by_key(|a| std::cmp::Reverse(a.duration_s));
    let trends = trends(&runs);
    Ok(Times { repo: owner_name, days, runs, trends })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn shard_keys() {
        assert_eq!(shard_key("test (2/4)"), Some(("test (*/4)".into(), 2)));
        assert_eq!(shard_key("Shard 3 of 8"), Some(("Shard */8".into(), 3)));
        assert_eq!(shard_key("unit (ubuntu-latest, 3)"), Some(("unit (ubuntu-latest, *)".into(), 3)));
        assert_eq!(shard_key("test (3.12)"), None);
        assert_eq!(shard_key("lint"), None);
    }

    fn job(name: &str, start: &str, end: &str, steps: &[(&str, &str, &str)]) -> Value {
        json!({ "name": name, "conclusion": "success", "created_at": start, "started_at": start, "completed_at": end,
                "steps": steps.iter().map(|(n, a, b)| json!({ "name": n, "started_at": a, "completed_at": b })).collect::<Vec<_>>() })
    }

    #[test]
    fn uneven_shards_and_versions() {
        let t = |m: u32, s: u32| format!("2026-12-01T10:{m:02}:{s:02}Z");
        let jobs = vec![
            job(
                "lint",
                &t(0, 0),
                &t(2, 0),
                &[("Set up job", &t(0, 0), &t(0, 30)), ("Run ruff check", &t(0, 30), &t(2, 0))],
            ),
            job(
                "test (1/3)",
                &t(2, 5),
                &t(14, 5),
                &[
                    ("Run actions/checkout@v4", &t(2, 5), &t(3, 5)),
                    ("Run pytest --splits 3 --group 1", &t(3, 5), &t(14, 5)),
                ],
            ),
            job(
                "test (2/3)",
                &t(2, 5),
                &t(6, 5),
                &[
                    ("Run actions/checkout@v4", &t(2, 5), &t(3, 5)),
                    ("Run pytest --splits 3 --group 2", &t(3, 5), &t(6, 5)),
                ],
            ),
            job(
                "test (3/3)",
                &t(2, 5),
                &t(7, 5),
                &[
                    ("Run actions/checkout@v4", &t(2, 5), &t(3, 5)),
                    ("Run pytest --splits 3 --group 3", &t(3, 5), &t(7, 5)),
                ],
            ),
            job("py (3.11)", &t(2, 5), &t(4, 0), &[]),
            job("py (3.12)", &t(2, 5), &t(9, 0), &[]),
        ];
        let r = run_times(
            &json!({ "id": 1, "path": ".github/workflows/ci.yml", "html_url": "u", "run_started_at": t(0, 0) }),
            &jobs,
        );
        assert_eq!(r.duration_s, 14 * 60 + 5);
        assert_eq!(r.path, vec!["lint", "test (1/3)"]);
        let lint = r.jobs.iter().find(|j| j.name == "lint").unwrap();
        assert_eq!((lint.setup_s, lint.test_s, lint.other_s), (30, 0, 90));
        assert_eq!(r.shards.len(), 1, "{:?}", r.shards);
        let g = &r.shards[0];
        assert_eq!(
            (g.group.as_str(), g.slowest.as_str(), g.max_s, g.setup_mean_s),
            ("test (*/3)", "test (1/3)", 720, 60)
        );
        // 18 min of tests over 3 shards, plus a minute of setup each.
        assert_eq!((g.balanced_s, g.saving_s), (60 + 360, 300));
        let text = r.render();
        assert!(
            text.contains("Split evenly by test time, the run would wait about 7m 0s on them: 5m 0s sooner."),
            "{text}"
        );
        assert!(g.slow_setup.is_none());
        let tr = trends(&[r.clone(), r]);
        assert_eq!((tr[0].runs, tr[0].uneven, tr[0].saving_median_s, tr[0].slow_setup), (2, 2, 300, 0));
    }

    #[test]
    fn a_slow_setup_is_not_a_split_problem() {
        let t = |m: u32, s: u32| format!("2026-12-01T10:{m:02}:{s:02}Z");
        // Shard 1 spent 10 minutes setting up; the tests take 8 minutes in every shard.
        let jobs: Vec<Value> = (1..=3)
            .map(|i| {
                let setup_end = if i == 1 { 10 } else { 1 };
                job(
                    &format!("it ({i}/3)"),
                    &t(0, 0),
                    &t(setup_end + 8, 0),
                    &[
                        ("Run actions/setup-go@v5", &t(0, 0), &t(setup_end, 0)),
                        ("Run go test ./...", &t(setup_end, 0), &t(setup_end + 8, 0)),
                    ],
                )
            })
            .collect();
        let r = run_times(&json!({ "id": 2, "path": "ci.yml", "html_url": "u", "run_started_at": t(0, 0) }), &jobs);
        let g = &r.shards[0];
        assert_eq!(g.saving_s, 0, "{g:?}");
        assert_eq!(g.slow_setup, Some(("it (1/3)".into(), 600, 60)));
        assert!(r.render().contains("it (1/3) took 10m 0s to set up, against 1m 0s for most shards"), "{}", r.render());
    }
}
