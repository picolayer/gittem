//! Flaky tests from CI history (L10): tests that failed in a run that then passed on a re-run of
//! the same commit, read from the failed attempts' logs, cached per project.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::Value;

use super::github::{gh_get, github, now_s, runs_from};
use super::time::{date, epoch};
use super::{CiFlaky, CiFlakyTest};

/// The same test as runners print it: vitest's `file.ts:123 > name` and project label dropped.
pub fn test_key(t: &str) -> String {
    static LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:.*?\s{2,})?(\S+?\.[cm]?[jt]sx?)(?::\d+)?( > .*)$").unwrap()
    });
    match LINE.captures(t) {
        Some(c) => format!("{}{}", &c[1], &c[2]),
        None => t.to_string(),
    }
}

/// What one run's failed attempt failed on: (job, tests) per failed job.
/// The jobs of a run's failed attempt, each with the tests that failed in it.
type FailedJobs = Vec<(String, Vec<String>)>;

async fn failed_attempt(
    http: reqwest::Client,
    token: String,
    api: String,
    owner_name: String,
    run: Value,
) -> Option<(Value, FailedJobs)> {
    let id = run["id"].as_u64()?;
    let prev = run["run_attempt"].as_u64()?.checked_sub(1).filter(|&a| a > 0)?;
    let base = format!("{api}/repos/{owner_name}/actions/runs/{id}/attempts/{prev}");
    let attempt = gh_get(http.clone(), token.clone(), base.clone()).await.ok()?;
    if !matches!(attempt["conclusion"].as_str(), Some("failure" | "timed_out")) {
        return None;
    }
    let jobs = gh_get(http.clone(), token.clone(), format!("{base}/jobs?per_page=100")).await.ok()?;
    let failed: Vec<Value> = jobs["jobs"]
        .as_array()
        .map(|a| {
            a.iter().filter(|j| matches!(j["conclusion"].as_str(), Some("failure" | "timed_out"))).cloned().collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for j in failed.iter().take(3) {
        let name = j["name"].as_str().unwrap_or("").to_string();
        let jid = j["id"].as_u64().unwrap_or(0);
        let mut tests = Vec::new();
        for attempt in 0..2u64 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
            if let Ok(r) =
                http.get(format!("{api}/repos/{owner_name}/actions/jobs/{jid}/logs")).bearer_auth(&token).send().await
                && r.status().is_success()
                && let Ok(b) = r.bytes().await
            {
                tests = crate::cifail::summarize(&String::from_utf8_lossy(&b), 40).tests;
                break;
            }
        }
        out.push((name, tests));
    }
    Some((attempt, out))
}

/// Tests that failed and then passed on a re-run of the same commit in the last `days`, from
/// GitHub Actions. At most `MAX_FLAKY_RUNS` such runs are read, newest first.
pub async fn flaky(path: &Path, days: u64) -> Result<CiFlaky, String> {
    const MAX_FLAKY_RUNS: usize = 80;
    let (owner_name, api, http, token) = github(path).await?;
    let now = now_s();
    let since = now - days as i64 * 86_400;
    let runs = runs_from(&http, &token, &api, &owner_name, "", since, now).await?.runs;
    let mut reruns: Vec<Value> = runs
        .into_iter()
        .filter(|r| r["run_attempt"].as_u64().unwrap_or(1) > 1 && r["conclusion"].as_str() == Some("success"))
        .collect();
    reruns.sort_by_key(|r| std::cmp::Reverse(r["id"].as_u64()));
    let read: Vec<Option<(Value, FailedJobs)>> = futures_util::stream::iter(
        reruns
            .iter()
            .take(MAX_FLAKY_RUNS)
            .cloned()
            .map(|r| failed_attempt(http.clone(), token.clone(), api.clone(), owner_name.clone(), r)),
    )
    .buffer_unordered(6)
    .collect()
    .await;
    let mut out = CiFlaky { repo: owner_name, since: date(since), ..Default::default() };
    let mut tests: BTreeMap<String, CiFlakyTest> = BTreeMap::new();
    let mut jobs: BTreeMap<String, usize> = BTreeMap::new();
    for (attempt, failed) in read.into_iter().flatten() {
        out.runs += 1;
        out.read += usize::from(failed.iter().any(|(_, ts)| !ts.is_empty()));
        let at = attempt["run_started_at"].as_str().and_then(epoch).map(date).unwrap_or_default();
        let url = attempt["html_url"].as_str().unwrap_or("").to_string();
        let mut seen = std::collections::HashSet::new();
        for (job, ts) in failed {
            if ts.is_empty() {
                // A job that only checks the others passed failed because they did.
                if !is_gate(&job) {
                    *jobs.entry(job).or_default() += 1;
                }
                continue;
            }
            for t in ts {
                let key = test_key(&t);
                let e = tests.entry(key.clone()).or_insert_with(|| CiFlakyTest {
                    test: key.clone(),
                    times: 0,
                    jobs: Vec::new(),
                    last: String::new(),
                    url: String::new(),
                });
                if seen.insert(key) {
                    e.times += 1;
                }
                if !e.jobs.contains(&job) {
                    e.jobs.push(job.clone());
                }
                if at > e.last {
                    e.last = at.clone();
                    e.url = url.clone();
                }
            }
        }
    }
    out.tests = tests.into_values().collect();
    out.tests.sort_by(|a, b| b.times.cmp(&a.times).then(b.last.cmp(&a.last)));
    out.jobs = jobs.into_iter().collect();
    out.jobs.sort_by_key(|a| std::cmp::Reverse(a.1));
    Ok(out)
}

/// Flaky tests per project and number of days, read in the last 6 hours.
static FLAKY: std::sync::LazyLock<crate::ttl::Cache<(std::path::PathBuf, u64), CiFlaky>> =
    std::sync::LazyLock::new(|| crate::ttl::Cache::new(Duration::from_secs(6 * 3600)));
static FLAKY_BUSY: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>> =
    std::sync::LazyLock::new(Default::default);
/// The period a CI failure's tests are checked against.
pub const FLAKY_DAYS: u64 = 30;

/// `flaky`, kept for an hour.
pub async fn flaky_cached(path: &Path, days: u64) -> Result<CiFlaky, String> {
    let key = (path.to_path_buf(), days);
    if let Some(f) = FLAKY.get_within(&key, Duration::from_secs(3600)) {
        return Ok(f);
    }
    let f = flaky(path, days).await?;
    FLAKY.put(key, f.clone());
    if days == FLAKY_DAYS
        && let Ok(b) = serde_json::to_vec(&f)
    {
        let file = on_disk(path);
        let _ = std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")));
        crate::files::save(&file, b);
    }
    Ok(f)
}

/// Where the last read is kept for other processes (the command line reads what the hub read).
fn on_disk(path: &Path) -> std::path::PathBuf {
    let repo = crate::parse_cache::repo_id(path);
    crate::sysdetect::gittem_dir()
        .join("cache/ci-flaky")
        .join(format!("{}.json", &blake3::hash(repo.as_bytes()).to_hex()[..20]))
}

/// The copy on disk, when read in the last 6 hours: kept in memory with its age.
fn from_disk(path: &Path) -> Option<CiFlaky> {
    let file = on_disk(path);
    let age = file.metadata().ok()?.modified().ok()?.elapsed().ok()?;
    if age >= Duration::from_secs(6 * 3600) {
        return None;
    }
    let f: CiFlaky = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
    let at = std::time::Instant::now().checked_sub(age).unwrap_or_else(std::time::Instant::now);
    FLAKY.put_at((path.to_path_buf(), FLAKY_DAYS), f.clone(), at);
    Some(f)
}

/// The project's flaky tests in CI over the last `FLAKY_DAYS`, when read in the last 6 hours.
/// Otherwise starts reading them in the background (once at a time) and returns None. A project
/// GitHub can't be read for is remembered as having none, for an hour.
pub fn cached(path: &Path) -> Option<CiFlaky> {
    let known = FLAKY.get(&(path.to_path_buf(), FLAKY_DAYS)).or_else(|| from_disk(path));
    if known.is_none() {
        let p = path.to_path_buf();
        if FLAKY_BUSY.lock().map(|mut b| b.insert(p.clone())).unwrap_or(false) {
            std::thread::spawn(move || {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build()
                    && rt.block_on(flaky_cached(&p, FLAKY_DAYS)).is_err()
                {
                    // Remembered as having none, for an hour of the six hours answers are kept.
                    let at = std::time::Instant::now() - Duration::from_secs(5 * 3600);
                    FLAKY.put_at((p.clone(), FLAKY_DAYS), CiFlaky::default(), at);
                }
                if let Ok(mut b) = FLAKY_BUSY.lock() {
                    b.remove(&p);
                }
            });
        }
    }
    known
}

/// Whether a test id from a local run and one from CI name the same test. CI may run from a
/// subdirectory, so its ids can be a suffix of the local ones, or the other way round.
pub fn same_test(local: &str, ci: &str) -> bool {
    let (a, b) = (test_key(local), test_key(ci));
    a == b
        || a.ends_with(&format!("/{b}"))
        || a.ends_with(&format!("::{b}"))
        || b.ends_with(&format!("/{a}"))
        || b.ends_with(&format!("::{a}"))
}

/// A note for a CI failure whose failing tests are known to be flaky in CI. When the project's
/// flaky tests haven't been read in the last 6 hours, starts reading them and says nothing yet.
pub fn flaky_note(path: &Path, tests: &[String]) -> String {
    if tests.is_empty() {
        return String::new();
    }
    let Some(f) = cached(path) else { return String::new() };
    f.known(tests)
        .iter()
        .map(|(t, n)| format!("\nKnown flaky in CI: `{t}` failed and then passed on a re-run of the same commit {n} time{} since {}. Re-run the job before changing code for it.", if *n == 1 { "" } else { "s" }, f.since))
        .collect()
}

/// A job that only checks that the others passed (`alls-green`, "all required checks").
pub(crate) fn is_gate(job: &str) -> bool {
    let j = job.to_lowercase();
    j.contains("required")
        || j.contains("alls-green")
        || (j.contains("all") && ["check", "pass", "green", "status"].iter().any(|w| j.contains(w)))
}

impl CiFlaky {
    pub fn render(&self) -> String {
        let mut o = format!(
            "{}: {} runs since {} failed and then passed on a re-run of the same commit",
            self.repo, self.runs, self.since
        );
        if self.runs == 0 {
            return o;
        }
        o.push_str(&format!(". In {} of them the failed attempt's logs name the failing tests.\n", self.read));
        if !self.tests.is_empty() {
            o.push_str("\nFlaky tests:\n");
            for t in self.tests.iter().take(20) {
                o.push_str(&format!(
                    "  {}× {} (in {}; last {}: {})\n",
                    t.times,
                    t.test,
                    t.jobs.join(", "),
                    t.last,
                    t.url
                ));
            }
            if self.tests.len() > 20 {
                o.push_str(&format!("  … and {} more, each once (--json lists them all)\n", self.tests.len() - 20));
            }
        }
        if !self.jobs.is_empty() {
            o.push_str("\nJobs that failed then passed with no test named:\n");
            for (j, n) in self.jobs.iter().take(15) {
                o.push_str(&format!("  {n}× {j}\n"));
            }
        }
        o.trim_end().to_string()
    }

    /// The tests of `tests` known to be flaky here, with how often.
    pub fn known(&self, tests: &[String]) -> Vec<(String, usize)> {
        tests
            .iter()
            .filter_map(|t| self.tests.iter().find(|f| same_test(t, &f.test)).map(|f| (t.clone(), f.times)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keys_drop_vitest_lines_and_projects() {
        assert_eq!(
            test_key("build  playground/a/__tests__/a.spec.ts > build tests > works"),
            "playground/a/__tests__/a.spec.ts > build tests > works"
        );
        assert_eq!(
            test_key("packages/vite/src/node/__tests__/build.spec.ts:2431 > watch mode > x"),
            "packages/vite/src/node/__tests__/build.spec.ts > watch mode > x"
        );
        assert_eq!(test_key("tests/test_a.py::test_x[1]"), "tests/test_a.py::test_x[1]");
        assert_eq!(
            test_key("e2e-browser (chromium)  packages/vue/__tests__/e2e/T.spec.ts > e2e: T > x"),
            "packages/vue/__tests__/e2e/T.spec.ts > e2e: T > x"
        );
        let f = CiFlaky {
            tests: vec![CiFlakyTest {
                test: "a.spec.ts > x".into(),
                times: 3,
                jobs: vec![],
                last: String::new(),
                url: String::new(),
            }],
            ..Default::default()
        };
        assert_eq!(
            f.known(&["a.spec.ts:12 > x".to_string(), "b".to_string()]),
            vec![("a.spec.ts:12 > x".to_string(), 3)]
        );
        assert!(same_test("sklearn/callback/tests/test_c.py::test_a", "callback/tests/test_c.py::test_a"));
        assert!(same_test("nu-command::commands::insert::x", "commands::insert::x"));
        assert!(!same_test("tests/test_c.py::test_a", "tests/test_c.py::test_ab"));
    }
}
