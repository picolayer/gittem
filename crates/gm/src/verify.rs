//! `gm verify`: run what CI would run for this change, here, before the push.
//!
//! It reads the repository's GitHub Actions workflows and keeps the jobs a pull request with this
//! change would start: workflows that run on pull requests, or on pushes to any branch, whose
//! path filters the change matches. Their steps run in this worktree, job after job. Lint and type
//! checks run as CI writes them. Test steps are narrowed to the tests the change reaches, as
//! `gm test --affected` finds them. Setup (installs, caches, checkouts, toolchains) and steps that
//! need CI itself (secrets, uploads, other jobs' outputs) are left out, each with its reason. A
//! matrix runs on the values that suit this machine: one OS and one version of each toolchain,
//! and every value of the other axes (features, shards, packages).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

mod classify;
mod expr;
mod jobs;
mod matrix;
mod narrow;
mod plan;
mod render;
mod run;
mod triggers;

pub use plan::plan;
pub use render::{render_end, render_header, render_plan, render_ran};
pub use run::run;

type Vars = BTreeMap<String, String>;

/// A YAML value from a test's literal.
#[cfg(test)]
fn yaml(s: &str) -> serde_yaml_ng::Value {
    serde_yaml_ng::from_str(s).unwrap()
}

#[derive(Debug, Clone, Serialize)]
pub struct Step {
    pub workflow: String,
    pub job: String,
    /// The job's key in the workflow (`github.job` in CI).
    pub job_id: String,
    /// The matrix values this copy of the job runs with.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub matrix: Vars,
    pub name: String,
    /// check, test, build or run. setup and ci steps don't run here.
    pub kind: &'static str,
    pub command: Option<String>,
    /// Where it runs, relative to the repository; empty for its root.
    pub dir: String,
    /// Why it doesn't run here.
    pub skip: Option<String>,
    /// How a test step was narrowed, or why it wasn't.
    pub note: Option<String>,
    /// `continue-on-error`: its failure doesn't fail the job.
    pub may_fail: bool,
    #[serde(skip)]
    env: Vars,
    #[serde(skip)]
    shell: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Plan {
    pub base: Option<String>,
    pub base_sha: Option<String>,
    /// Why that base (when gm picked it).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_reason: Option<String>,
    pub changed: Vec<String>,
    /// Workflows a pull request with this change starts.
    pub workflows: Vec<String>,
    /// The others, and why not.
    pub not_started: Vec<(String, String)>,
    /// Jobs left out, and why.
    pub jobs_left_out: Vec<(String, String)>,
    pub jobs: usize,
    pub steps: Vec<Step>,
    /// The tests the change reaches, e.g. "4 of 210 test files".
    pub selection: String,
    /// The verified commit test steps build on (`--since`): those that passed there run only
    /// the tests the diff since reaches.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<String>,
    /// Test steps that passed in that commit's result and that nothing since reaches.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub carried: Vec<String>,
}

/// How a test step carried over from a verified result is marked (its skip reason starts so).
const CARRIED: &str = "passed in the verified";

/// A step's identity across runs: workflow, job and step name.
pub fn step_key(workflow: &str, job: &str, name: &str) -> String {
    format!("{workflow} · {job} · {name}")
}

/// A verified result to build on: its commit, and the test steps that passed in it.
#[derive(Debug, Default, Clone)]
pub struct Since {
    pub commit: String,
    pub passed: BTreeSet<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Options {
    pub base: Option<String>,
    /// Run test steps as written.
    pub all: bool,
    /// Also run install steps.
    pub setup: bool,
    /// Only these kinds.
    pub only: Vec<String>,
    /// Only jobs whose name contains this.
    pub job: Option<String>,
    /// Build on this verified result.
    pub since: Option<Since>,
}

/// The tests to narrow to.
struct Sel {
    all: bool,
    full: Option<String>,
    /// Test files and directories (ending in `/`), repository-relative.
    files: Vec<String>,
    total: usize,
    crates: Vec<String>,
    /// No test is reached, and nothing changed outside what the index reads.
    nothing: bool,
}

struct Cx<'a> {
    root: &'a Path,
    file: String,
    sel: &'a Sel,
    /// The selection since a verified commit, for test steps that passed there.
    inc: Option<&'a Sel>,
    opts: &'a Options,
    changed: &'a [String],
    /// Paths the workflow's jobs upload for other jobs (`upload-artifact`, `…/save`).
    uploaded: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Ran {
    /// Index into the plan's steps.
    pub step: usize,
    pub ok: bool,
    pub code: Option<i32>,
    pub secs: f64,
    pub timed_out: bool,
    pub failing_tests: Vec<String>,
    /// The failing tests and the lines that say why, as `gm ci` shows a CI failure.
    pub summary: Option<String>,
    /// A test step whose only failures were quarantined tests: it counts as passed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quarantined: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub plan: Plan,
    pub ran: Vec<Ran>,
    pub ok: bool,
    pub secs: f64,
    /// Files the steps changed here (formatters that write, generators).
    pub wrote: Vec<String>,
}
