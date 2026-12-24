//! Where the time goes between push and merge (L1): for the pull requests merged in a period,
//! how long each waited on CI, how many runs it took, which failed, which passed only on a
//! re-run of the same commit, and which merged while checks were still running or red. Read from
//! GitHub's REST API with the hub's credentials.
//!
//! "Waiting on CI" is the wall-clock time while at least one of the PR's runs was going, over every
//! commit pushed to it. A PR's runs are those of its head repository and branch from when it was
//! opened to when it merged. GitHub stops linking runs to a PR once its branch is deleted, and it
//! moves such a run's `updated_at` to that moment, so the end of a run updated just after the merge
//! is read from its jobs.

use serde::Serialize;

mod compute;
mod flaky;
mod github;
mod render;
mod runner;
mod time;

pub use compute::critical_path;
pub(crate) use flaky::is_gate;
pub use flaky::{FLAKY_DAYS, cached, flaky_cached, flaky_note, same_test, test_key};
pub use github::report;
pub(crate) use github::runs_from;
pub(crate) use runner::{NO_RUNNER, mark as mark_no_runner, unclaimed};
pub use time::{date, epoch, timestamp};

#[derive(Debug, Clone, Serialize, Default)]
pub struct Report {
    pub repo: String,
    pub since: String,
    pub prs: usize,
    pub runs_read: usize,
    /// Runs GitHub counted in the period's list, and how many of them were read. Fewer read than
    /// counted: the report is partial, and its headline says so.
    pub runs_counted: usize,
    pub runs_listed: usize,
    /// PRs none of whose runs were found: their wait and run count are unknown (`null`), and the
    /// medians leave them out.
    pub prs_without_runs: usize,
    /// The ids of the runs counted for the PRs.
    #[serde(skip)]
    pub pr_runs: Vec<u64>,
    /// GitHub had more runs in the period than were read: some PRs may miss runs.
    pub truncated: bool,
    /// Runs whose end or earlier attempt wasn't read (past the limits): counted as finished by
    /// the merge, and not as flaky.
    pub unread: usize,
    pub wait_median_s: u64,
    pub wait_p90_s: u64,
    pub wait_total_s: u64,
    pub runs_per_pr_median: f64,
    pub prs_with_failure: usize,
    /// Runs that failed and then passed on a re-run of the same commit: flakiness, not a fix.
    pub passed_on_rerun: usize,
    /// Runs GitHub ended because no runner picked up a job, counted in no other failure here, and
    /// how often each label had none.
    pub no_runner: usize,
    pub no_runner_labels: Vec<(String, usize)>,
    pub merged_while_running: usize,
    pub merged_while_red: usize,
    /// Pushes to a PR's base branch between its first run and its merge: median over the PRs.
    pub base_moves_median: f64,
    /// PRs whose branch took in the base during the wait (a merge of the base, or a rebase).
    pub prs_updated_from_base: usize,
    /// Runs started for those updates.
    pub runs_after_base_updates: usize,
    pub by_author: Vec<AuthorRow>,
    /// Every PR, longest wait first.
    pub pulls: Vec<PrRow>,
    pub workflows: Vec<WorkflowRow>,
    /// The slowest runs, and the job each waited on last.
    pub slowest: Vec<SlowRun>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthorRow {
    pub author: String,
    /// person, bot, or the agent that wrote the PR (from its branch or description).
    pub kind: String,
    pub prs: usize,
    pub wait_median_s: u64,
    pub runs: usize,
    pub prs_with_failure: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrRow {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
    /// Unknown (`null`) when none of its runs were found.
    pub wait_s: Option<u64>,
    /// From opening to merge.
    pub open_s: u64,
    /// Unknown (`null`) when none were found.
    pub runs: Option<usize>,
    pub failed_runs: usize,
    pub reruns: usize,
    pub merged_while_running: bool,
    pub merged_while_red: bool,
    /// Pushes to the base branch between the first run and the merge.
    pub base_moves: usize,
    /// Times the branch took in the base during the wait.
    pub base_updates: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkflowRow {
    pub workflow: String,
    pub runs: usize,
    pub failed: usize,
    pub duration_median_s: u64,
    pub passed_on_rerun: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlowRun {
    pub workflow: String,
    pub url: String,
    pub duration_s: u64,
    /// The job the run waited on: the longest on its critical path (the job that finished last,
    /// and before it the job that finished last before that one started, and so on).
    pub job: String,
    pub job_s: u64,
    /// The job's time in steps that check out, set up, install, or restore and save caches.
    pub job_setup_s: u64,
    /// The jobs on the critical path, first to last.
    pub path: Vec<String>,
}

// ---- flaky tests from CI history (L10) ----

/// A test that failed in a run that then passed on a re-run of the same commit.
#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct CiFlakyTest {
    pub test: String,
    /// Runs it failed in and that passed on a re-run.
    pub times: usize,
    pub jobs: Vec<String>,
    pub last: String,
    /// The failed attempt, last time.
    pub url: String,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, Default)]
pub struct CiFlaky {
    pub repo: String,
    pub since: String,
    /// Runs that failed and then passed on a re-run.
    pub runs: usize,
    /// Of those, the ones whose failed jobs' logs were read.
    pub read: usize,
    pub tests: Vec<CiFlakyTest>,
    /// Jobs that failed and passed on a re-run without a test named in their log: (job, times).
    pub jobs: Vec<(String, usize)>,
}
