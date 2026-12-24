//! `gm verify`: run what CI would run for this change, here, before the push.
//!
//! It reads the repository's GitHub Actions workflows and keeps the jobs a pull request with this
//! change would start: workflows that run on pull requests, or on pushes to any branch, whose
//! path filters the change matches. Their steps run in this worktree, job after job. Lint and type
//! checks run as CI writes them. Test steps are narrowed to the tests the change reaches, as
//! `gm test --affected` finds them. Setup (installs, caches, checkouts, toolchains) and steps that
//! need CI itself (secrets, uploads, other jobs' outputs) are left out, each with its reason. A
//! matrix runs on the values that suit this machine: one OS and one version of each toolchain,
//! and every value of the other axes (features, shards, packages). Steps with side effects outside
//! the worktree (cloud CLIs, deploys, secret pulls, stopping processes) run only on request, and
//! steps that need tools this machine lacks (GNU-only flags on macOS) are reported as an
//! environment mismatch, not a failure.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

pub mod audit;
mod classify;
mod effects;
mod expr;
mod filters;
mod host;
mod jobs;
mod matrix;
mod narrow;
mod plan;
mod render;
mod repo_checks;
mod run;
#[cfg(test)]
mod tests;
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
    /// `continue-on-error`, its own or its job's: its failure doesn't fail the run.
    pub may_fail: bool,
    #[serde(skip)]
    env: Vars,
    /// As the workflow names it; empty when it doesn't.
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
    /// Jobs that run here though CI may skip them: their condition depends on what only CI
    /// works out (these context paths).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub undecided: Vec<(String, String)>,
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
    /// Steps with side effects outside the worktree, and what they do. They're left out unless
    /// `--allow-side-effects`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub side_effects: Vec<SideEffect>,
    /// `--allow-side-effects`: those steps run.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub side_effects_allowed: bool,
}

/// A step with side effects outside the worktree.
#[derive(Debug, Clone, Serialize)]
pub struct SideEffect {
    pub workflow: String,
    pub job: String,
    pub step: String,
    /// What it does and the command that does it, e.g. "calls a cloud CLI: `aws s3 sync …`".
    pub what: String,
}

/// The skip reason of a step with side effects (it starts so).
const SIDE_EFFECTS: &str = "has side effects";
/// The skip reason of a step this machine lacks the tools for (it starts so).
const MISMATCH: &str = "environment mismatch";

/// What a failed command's output says this machine lacks of CI's runner (GNU tools, a newer
/// make), with the line that says so.
pub(crate) fn machine_lacks(output: &str) -> Option<String> {
    host::failed_for(output).map(|w| w.trim_start_matches(MISMATCH).trim_start_matches(": ").to_string())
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
    /// Run steps with side effects outside the worktree too.
    pub allow_side_effects: bool,
}

/// The tests to narrow to.
struct Sel {
    all: bool,
    full: Option<String>,
    /// Test files and directories (ending in `/`), repository-relative.
    files: Vec<String>,
    total: usize,
    crates: Vec<String>,
    /// Folders of the Go packages to test.
    go: Vec<String>,
    /// Part of the change couldn't be followed to its tests.
    unfollowed: bool,
    /// No test is reached, nothing changed outside what the index reads, and all of it was
    /// followed.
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
    /// The changed files and how (added, modified, deleted), for path filters.
    changes: &'a [filters::Change],
    settings: &'a Settings,
    effects: &'a effects::Patterns,
}

/// `[verify]` in gittem.toml.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Jobs whose condition depends on what only CI works out (a script's outputs, repository
    /// variables): `run` them here (the default) or `skip` them.
    pub undecided_jobs: Option<String>,
    /// More patterns (regular expressions) for commands with side effects, on top of gittem's.
    pub side_effects: Vec<String>,
    /// Run jobs with `services:` when each service's port is open here. Off by default: such
    /// jobs often write to the databases they find.
    pub services: bool,
}

impl Settings {
    fn skip_undecided(&self) -> bool {
        self.undecided_jobs.as_deref().is_some_and(|v| v.trim().eq_ignore_ascii_case("skip"))
    }
}

#[derive(Deserialize, Default)]
struct ProjectFile {
    #[serde(default)]
    verify: Option<Settings>,
}

/// The `verify:` settings of the repository at `root`.
pub fn settings(root: &Path) -> Settings {
    let y = crate::config::project(root, "verify");
    serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.verify).unwrap_or_default()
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
    /// It failed because this machine lacks a tool or a flag CI's runner has (GNU-only flags on
    /// macOS): an environment mismatch, not a failure of the change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mismatch: Option<String>,
    /// The runner found no test in the files it was given, and no other step has them: it exited
    /// with 0 and verified nothing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ran_none: bool,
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
