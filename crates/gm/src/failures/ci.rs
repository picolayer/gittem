//! The base branch's CI, as evidence about a failing test: the newest finished run of each
//! workflow on the branch, and the runs on the commit a change started from, each failed one with
//! the tests it failed on. Read from GitHub Actions and kept for 10 minutes, in memory and on disk
//! so the command line shares the hub's reads.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How long a read of the base's CI stands.
const KEEP: Duration = Duration::from_secs(600);

/// One finished run on the base branch.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CiRun {
    pub id: u64,
    pub workflow: String,
    pub url: String,
    /// The commit, shortened.
    pub sha: String,
    pub conclusion: String,
    /// When it started: `2026-12-19`.
    pub date: String,
    /// The tests its failed jobs failed on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<String>,
    /// Its failed jobs whose logs name no test.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<String>,
}

impl CiRun {
    pub fn failed(&self) -> bool {
        matches!(self.conclusion.as_str(), "failure" | "timed_out")
    }
}

/// The base branch's CI as read at one time.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BaseCi {
    /// The branch on GitHub: `main`.
    pub branch: String,
    /// The commit the change started from.
    pub commit: String,
    /// The newest finished run of each workflow on the branch.
    pub tip: Vec<CiRun>,
    /// Runs on `commit`, newest of each workflow.
    pub at_commit: Vec<CiRun>,
    /// Why it couldn't be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl BaseCi {
    /// The newest failed run, at the commit first, whose failing tests include `test`.
    pub fn failing(&self, test: &str) -> Option<&CiRun> {
        self.at_commit
            .iter()
            .chain(self.tip.iter())
            .find(|r| r.failed() && r.tests.iter().any(|t| crate::cireport::same_test(test, t)))
    }

    /// A run on the commit, when every finished run on it passed.
    pub fn green_at_commit(&self) -> Option<&CiRun> {
        let done: Vec<&CiRun> = self.at_commit.iter().filter(|r| r.conclusion != "cancelled").collect();
        (!done.is_empty() && done.iter().all(|r| r.conclusion == "success")).then(|| done[0])
    }

    /// The branch's newest runs that failed.
    pub fn red(&self) -> Vec<&CiRun> {
        self.tip.iter().filter(|r| r.failed()).collect()
    }
}

static MEMORY: LazyLock<crate::ttl::Cache<String, BaseCi>> = LazyLock::new(|| crate::ttl::Cache::new(KEEP));
static BUSY: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

fn key(project: &Path, branch: &str, commit: &str) -> String {
    let id = crate::parse_cache::repo_id(project);
    blake3::hash(format!("{id}\0{branch}\0{commit}").as_bytes()).to_hex()[..24].to_string()
}

fn disk(key: &str) -> PathBuf {
    crate::sysdetect::gittem_dir().join("cache/base-ci").join(format!("{key}.json"))
}

/// A read kept in memory or on disk in the last 10 minutes.
fn kept(key: &str) -> Option<BaseCi> {
    if let Some(c) = MEMORY.get(&key.to_string()) {
        return Some(c);
    }
    let f = disk(key);
    let fresh = f.metadata().ok()?.modified().ok()?.elapsed().ok()? < KEEP;
    let c: BaseCi = serde_json::from_slice(&std::fs::read(&f).ok()?).ok().filter(|_| fresh)?;
    MEMORY.put(key.to_string(), c.clone());
    Some(c)
}

fn keep(key: &str, c: &BaseCi) {
    MEMORY.put(key.to_string(), c.clone());
    // A read that failed isn't kept on disk: the next process tries again.
    if c.error.is_none()
        && let Ok(b) = serde_json::to_vec(c)
    {
        let f = disk(key);
        let _ = std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")));
        crate::files::save(&f, b);
    }
}

/// The base's CI: kept from the last 10 minutes, else read now.
pub async fn get(project: &Path, branch: &str, commit: &str) -> BaseCi {
    let k = key(project, branch, commit);
    if let Some(c) = kept(&k) {
        return c;
    }
    let c = read(project, branch, commit).await;
    keep(&k, &c);
    c
}

/// The base's CI when read in the last 10 minutes. Otherwise starts reading it in the background
/// (once at a time) and returns None: for hooks, which can't wait on GitHub.
pub fn cached(project: &Path, branch: &str, commit: &str) -> Option<BaseCi> {
    let k = key(project, branch, commit);
    if let Some(c) = kept(&k) {
        return Some(c);
    }
    if BUSY.lock().map(|mut b| b.insert(k.clone())).unwrap_or(false) {
        let (p, b, c) = (project.to_path_buf(), branch.to_string(), commit.to_string());
        std::thread::spawn(move || {
            if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                let got = rt.block_on(read(&p, &b, &c));
                keep(&k, &got);
            }
            if let Ok(mut busy) = BUSY.lock() {
                busy.remove(&k);
            }
        });
    }
    None
}

/// Read the base's CI from GitHub Actions.
async fn read(project: &Path, branch: &str, commit: &str) -> BaseCi {
    let mut out = BaseCi { branch: branch.to_string(), commit: commit.to_string(), ..Default::default() };
    if let Err(e) = read_into(project, &mut out).await {
        out.error = Some(e);
    }
    out
}

async fn read_into(project: &Path, out: &mut BaseCi) -> Result<(), String> {
    let gh = &crate::github::GitHub::open(project, "the base's CI", crate::github::Need::Now).await?;
    let list = |q: String| async move { gh.get(&format!("/actions/runs?{q}")).await };
    let branch = crate::text::urlencode(&out.branch);
    let (tip, at) = tokio::join!(
        list(format!("branch={branch}&event=push&status=completed&per_page=50")),
        list(format!("head_sha={}&per_page=50", out.commit)),
    );
    out.tip = newest_per_workflow(&tip?, None);
    out.at_commit = newest_per_workflow(&at?, Some(&out.branch));
    // Why each failed run failed; a run in both lists is read once.
    let mut failed: Vec<u64> =
        out.tip.iter().chain(out.at_commit.iter()).filter(|r| r.failed()).map(|r| r.id).collect();
    failed.sort_unstable();
    failed.dedup();
    let reads =
        futures_util::future::join_all(failed.iter().take(8).map(|id| crate::forge::run_failure(project, *id))).await;
    for f in reads {
        let tests: Vec<String> =
            f.jobs.iter().flat_map(|j| j.summary.tests.iter().map(|t| crate::cireport::test_key(t))).collect();
        let jobs: Vec<String> = f
            .jobs
            .iter()
            .filter(|j| j.summary.tests.is_empty() && !crate::cireport::is_gate(&j.job))
            .map(|j| j.job.clone())
            .collect();
        for r in out.tip.iter_mut().chain(out.at_commit.iter_mut()).filter(|r| r.id == f.run) {
            if !f.no_runner.is_empty() {
                // Nothing was found wrong with the commit, or right: like a run that was cancelled.
                r.conclusion = "cancelled".into();
            }
            r.tests.clone_from(&tests);
            r.jobs.clone_from(&jobs);
        }
    }
    Ok(())
}

/// The newest finished run of each workflow in a run list (GitHub lists newest first). With
/// `branch`, only runs of pushes to it.
fn newest_per_workflow(v: &Value, branch: Option<&str>) -> Vec<CiRun> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for r in v["workflow_runs"].as_array().into_iter().flatten() {
        if r["status"].as_str() != Some("completed") {
            continue;
        }
        if let Some(b) = branch
            && (r["head_branch"].as_str() != Some(b) || r["event"].as_str() != Some("push"))
        {
            continue;
        }
        let workflow = r["name"].as_str().unwrap_or("").to_string();
        if !seen.insert(r["workflow_id"].as_u64().unwrap_or(0)) {
            continue;
        }
        out.push(CiRun {
            id: r["id"].as_u64().unwrap_or(0),
            workflow,
            url: r["html_url"].as_str().unwrap_or("").to_string(),
            sha: r["head_sha"].as_str().unwrap_or("").chars().take(7).collect(),
            conclusion: r["conclusion"].as_str().unwrap_or("").to_string(),
            date: r["run_started_at"]
                .as_str()
                .or(r["created_at"].as_str())
                .and_then(crate::cireport::epoch)
                .map(crate::cireport::date)
                .unwrap_or_default(),
            ..Default::default()
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_finished_run_of_each_workflow() {
        let v = serde_json::json!({ "workflow_runs": [
            { "id": 9, "workflow_id": 1, "name": "tests", "status": "in_progress", "head_branch": "main", "event": "push" },
            { "id": 8, "workflow_id": 1, "name": "tests", "status": "completed", "conclusion": "failure", "head_sha": "abcdef1234", "head_branch": "main", "event": "push", "created_at": "2026-12-18T10:00:00Z" },
            { "id": 7, "workflow_id": 1, "name": "tests", "status": "completed", "conclusion": "success", "head_branch": "main", "event": "push" },
            { "id": 6, "workflow_id": 2, "name": "lint", "status": "completed", "conclusion": "success", "head_branch": "fix", "event": "pull_request" },
        ]});
        let all = newest_per_workflow(&v, None);
        assert_eq!(all.iter().map(|r| r.id).collect::<Vec<_>>(), vec![8, 6]);
        assert_eq!((all[0].sha.as_str(), all[0].date.as_str()), ("abcdef1", "2026-12-18"));
        assert_eq!(newest_per_workflow(&v, Some("main")).iter().map(|r| r.id).collect::<Vec<_>>(), vec![8]);
        let ci = BaseCi {
            tip: vec![CiRun {
                id: 8,
                conclusion: "failure".into(),
                tests: vec!["tests/test_a.py::test_x".into()],
                ..Default::default()
            }],
            at_commit: vec![CiRun { id: 5, conclusion: "success".into(), ..Default::default() }],
            ..Default::default()
        };
        assert_eq!(ci.failing("app/tests/test_a.py::test_x").map(|r| r.id), Some(8));
        assert!(ci.failing("tests/test_a.py::test_y").is_none());
        assert_eq!(ci.green_at_commit().map(|r| r.id), Some(5));
        assert_eq!(ci.red().len(), 1);
    }
}
