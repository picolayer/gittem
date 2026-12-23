//! Baseline before blame (I4, AS12): whether each failing test is the change's doing, said
//! before an agent starts on it.
//!
//! Each failing test gets one label, from the first evidence that holds:
//! - `environment`: its output says this machine lacks something the run needs (a service, a
//!   program, a free port, a browser, an environment variable, an installed package);
//! - `flaky`: it failed and passed on the same code here or in CI, or the team quarantined it;
//! - `base`: it fails on the base too: in a run on the unchanged base commit here, or in the base
//!   branch's CI (with the run);
//! - `introduced`: it passed on the base commit here, or every CI run on the base commit passed;
//! - `unknown`: nothing says yet. `gm failures --baseline` runs it on the base.
//!
//! The base is what the change is measured against ([`crate::checks::resolve_base`]): the commit
//! it started from and the base branch's tip.

mod baseline;
mod ci;
mod env;
mod exists;

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

pub use baseline::run_on_base;
pub use ci::{BaseCi, CiRun};
pub use env::environment;

use crate::testruns::{self, Run};

/// The source of runs on the base that `gm failures --baseline` keeps.
pub const BASELINE: &str = "gm failures --baseline";

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Label {
    Introduced,
    Base,
    Flaky,
    Environment,
    Unknown,
}

impl Label {
    pub fn words(self) -> &'static str {
        match self {
            Label::Introduced => "this change's",
            Label::Base => "fails on the base too",
            Label::Flaky => "flaky",
            Label::Environment => "this machine",
            Label::Unknown => "not checked on the base yet",
        }
    }
}

/// A failing test and what it is.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Labelled {
    pub test: String,
    pub label: Label,
    /// What says so.
    pub why: String,
    /// The run that shows it, when it's on CI.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl Labelled {
    /// "`test`: label: why (url)".
    pub fn line(&self) -> String {
        let mut s = format!("`{}`: {}", self.test, self.label.words());
        if !self.why.is_empty() {
            s.push_str(&format!(": {}", self.why));
        }
        if let Some(u) = &self.url {
            s.push_str(&format!(" ({u})"));
        }
        s
    }
}

/// What the failing tests are measured against.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Base {
    /// The base branch (`origin/main`), and why that one.
    pub name: String,
    pub reason: String,
    /// The commit the change started from: the merge-base of the branch and HEAD.
    pub commit: String,
    /// The branch's newest commit.
    pub tip: String,
    /// The branch on GitHub, when it's a remote's branch: `main`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_branch: Option<String>,
}

impl Base {
    pub fn of(root: &Path) -> Option<Base> {
        let b = crate::checks::resolve_base(root, None, None);
        let (name, commit) = (b.base?, b.base_sha?);
        let tip = crate::git::read_trimmed(root, &["rev-parse", &format!("{name}^{{commit}}")])
            .unwrap_or_else(|| commit.clone());
        let remote_branch = crate::branches::remote(root)
            .and_then(|r| name.strip_prefix(&format!("{r}/")).map(String::from))
            .filter(|b| b != "HEAD");
        Some(Base { name, reason: b.reason.unwrap_or_default(), commit, tip, remote_branch })
    }

    fn short(sha: &str) -> &str {
        &sha[..sha.len().min(7)]
    }

    /// How a run on `head` is named: the base commit, or the branch's tip.
    fn names(&self, head: &str) -> String {
        if head == self.commit {
            format!("the base commit `{}`", Base::short(&self.commit))
        } else {
            format!("`{}`'s tip `{}`", self.name, Base::short(head))
        }
    }
}

/// Everything known about the failing tests.
pub struct Evidence<'a> {
    /// The repository's recorded test runs, oldest first.
    pub runs: &'a [Run],
    /// The base branch's CI, when read.
    pub ci: Option<&'a BaseCi>,
    /// Tests that failed and passed on a re-run of the same commit in CI.
    pub ci_flaky: Option<&'a crate::cireport::CiFlaky>,
    pub quarantine: &'a crate::quarantine::Quarantine,
    /// Failing tests whose output says this machine lacks something.
    pub environment: &'a BTreeMap<String, String>,
    /// Whether a commit has a test, None when that can't be told. Asked only before saying that a
    /// test fails there.
    pub exists: &'a dyn Fn(&str, &str) -> Option<bool>,
}

/// Label each failing test: see the module doc for the order the evidence counts in.
pub fn label(base: Option<&Base>, failing: &[String], ev: &Evidence) -> Vec<Labelled> {
    let flaky = testruns::flaky_in(ev.runs);
    // Runs on an unchanged checkout of the base commit or the branch's tip, newest first.
    let on_base: Vec<&Run> = match base {
        Some(b) => ev
            .runs
            .iter()
            .rev()
            .filter(|r| (r.head == b.commit || r.head == b.tip) && r.tree == testruns::clean_tree_id(&r.head))
            .collect(),
        None => Vec::new(),
    };
    let mut out = Vec::new();
    for test in failing {
        let mut l = |label: Label, why: String, url: Option<String>| {
            out.push(Labelled { test: test.clone(), label, why, url });
        };
        if let Some(why) = ev.environment.get(test) {
            l(Label::Environment, why.clone(), None);
            continue;
        }
        if let Some(e) = ev.quarantine.find(test) {
            let issue = e.issue.as_deref().map(|i| format!(", {i}")).unwrap_or_default();
            l(Label::Flaky, format!("quarantined by the team (owner {}{issue})", e.owner), None);
            continue;
        }
        if let Some(f) = flaky.iter().find(|f| &f.id == test) {
            l(Label::Flaky, f.counts(), None);
            continue;
        }
        if let Some((_, n)) = ev.ci_flaky.and_then(|c| c.known(std::slice::from_ref(test)).into_iter().next()) {
            let since = ev.ci_flaky.map(|c| c.since.as_str()).unwrap_or("");
            let times = if n == 1 { "once".to_string() } else { format!("{n} times") };
            l(
                Label::Flaky,
                format!("in CI it failed and then passed on a re-run of the same commit {times} since {since}"),
                None,
            );
            continue;
        }
        let here = on_base.iter().find_map(|r| {
            if r.failed.contains(test) {
                Some((Label::Base, r))
            } else if testruns::passed_in(r, test) {
                Some((Label::Introduced, r))
            } else {
                None
            }
        });
        if let (Some((label, r)), Some(b)) = (here, base) {
            if label == Label::Base && (ev.exists)(&r.head, test) == Some(false) {
                l(new_here(test), format!("{} has no test of that name", b.names(&r.head)), None);
                continue;
            }
            let verb = if label == Label::Base { "failed" } else { "passed" };
            l(label, format!("it {verb} on {} here {}", b.names(&r.head), testruns::ago(r.at)), None);
            continue;
        }
        if let Some(r) = ev.ci.and_then(|c| c.failing(test)) {
            let branch = ev.ci.map(|c| c.branch.as_str()).unwrap_or("");
            // CI runs newer commits of the branch than the one the change started from.
            if let Some(b) = base
                && [&b.commit, &b.tip].iter().all(|c| (ev.exists)(c, test) == Some(false))
            {
                l(new_here(test), format!("`{}` has no test of that name", b.name), None);
                continue;
            }
            l(
                Label::Base,
                format!("CI on `{branch}` failed it: `{}` at `{}` ({})", r.workflow, r.sha, r.date),
                Some(r.url.clone()),
            );
            continue;
        }
        if let Some(r) = ev.ci.and_then(BaseCi::green_at_commit) {
            l(
                Label::Introduced,
                format!(
                    "CI passed on the base commit `{}` (`{}` and the rest), if CI runs this test: CI doesn't list the tests it passed, and one only a local setup runs gets this label too. `gm failures --baseline` runs it on the base here to be sure",
                    r.sha, r.workflow
                ),
                Some(r.url.clone()),
            );
            continue;
        }
        l(Label::Unknown, String::new(), None);
    }
    out
}

/// What a failing test that the base doesn't have is: new with this change. A Rust test may be
/// made by a macro, which says its name nowhere, so that one stays unknown.
fn new_here(test: &str) -> Label {
    if test.contains("::") && !test.contains(".py::") { Label::Unknown } else { Label::Introduced }
}

/// The failing tests with their labels, and what was measured against.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<Base>,
    pub failures: Vec<Labelled>,
    /// About the evidence: what wasn't read, and how to get more.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The newest recorded run on exactly this code that has failures: the run to label.
pub fn last_failing_run(root: &Path) -> Option<Run> {
    let (tree, _) = testruns::tree_id(root)?;
    testruns::runs(root).into_iter().rev().find(|r| r.tree == tree && !r.failed.is_empty())
}

/// How much to wait for the base's CI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ci {
    /// Read it now when it wasn't read in the last 10 minutes.
    Read,
    Skip,
}

/// Label `failing` in the checkout at `root`. `project` is the hub project's folder when there is
/// one (its CI reads are shared); `environment` comes from the run that failed.
pub async fn report(
    root: &Path,
    project: &Path,
    failing: &[String],
    environment: &BTreeMap<String, String>,
    ci: Ci,
) -> Report {
    let base = Base::of(root);
    let base_ci = match (&base, ci) {
        (Some(b), Ci::Read) => match &b.remote_branch {
            Some(rb) => Some(ci::get(project, rb, &b.commit).await),
            None => None,
        },
        _ => None,
    };
    gather(root, project, base, failing, environment, base_ci.as_ref())
}

/// The base branch's CI as read in the last 10 minutes, for the project at `project` and the
/// checkout at `root`; otherwise a read starts in the background. None without a remote base.
pub fn base_ci_now(root: &Path, project: &Path) -> Option<(Base, BaseCi)> {
    let b = Base::of(root)?;
    let c = ci::cached(project, b.remote_branch.as_deref()?, &b.commit)?;
    Some((b, c))
}

/// For a CI failure's tests: those that fail on the default branch's newest CI runs too (read
/// now when not read in the last 10 minutes). Nothing when the failure is on that branch itself.
pub async fn ci_note(project: &Path, run: u64, tests: &[String]) -> String {
    if tests.is_empty() {
        return String::new();
    }
    let Some(def) = crate::branches::default_ref(project) else { return String::new() };
    let Some(branch) =
        crate::branches::remote(project).and_then(|r| def.name.strip_prefix(&format!("{r}/")).map(String::from))
    else {
        return String::new();
    };
    let Some(tip) = crate::git::read_trimmed(project, &["rev-parse", &def.name]) else { return String::new() };
    let c = ci::get(project, &branch, &tip).await;
    if c.tip.iter().chain(c.at_commit.iter()).any(|r| r.id == run) {
        return String::new();
    }
    let mut o = String::new();
    let mut seen = std::collections::HashSet::new();
    for t in tests.iter().filter(|t| seen.insert(t.as_str())) {
        if let Some(r) = c.failing(t) {
            o.push_str(&format!(
                "\nFails on `{branch}` too: `{t}` failed in `{}` at `{}` ({}: {}). It isn't this change's: rebase once `{branch}` is fixed, or leave it.",
                r.workflow, r.sha, r.date, r.url
            ));
        }
    }
    o
}

/// [`report`] with what's already known, without waiting on anything: for hooks.
pub fn report_now(root: &Path, project: &Path, failing: &[String], environment: &BTreeMap<String, String>) -> Report {
    let base = Base::of(root);
    let base_ci =
        base.as_ref().and_then(|b| b.remote_branch.as_ref().and_then(|rb| ci::cached(project, rb, &b.commit)));
    gather(root, project, base, failing, environment, base_ci.as_ref())
}

fn gather(
    root: &Path,
    project: &Path,
    base: Option<Base>,
    failing: &[String],
    environment: &BTreeMap<String, String>,
    base_ci: Option<&BaseCi>,
) -> Report {
    let runs = testruns::runs(root);
    let ci_flaky = crate::cireport::cached(project);
    let quarantine = crate::quarantine::trusted(root).0;
    let exists = |commit: &str, test: &str| exists::on_commit(root, commit, test);
    let ev = Evidence {
        runs: &runs,
        ci: base_ci,
        ci_flaky: ci_flaky.as_ref(),
        quarantine: &quarantine,
        environment,
        exists: &exists,
    };
    let failures = label(base.as_ref(), failing, &ev);
    let mut notes = Vec::new();
    if let Some(e) = base_ci.and_then(|c| c.error.as_ref()) {
        notes.push(format!("CI on the base wasn't read: {e}"));
    }
    let unknown = failures.iter().filter(|f| f.label == Label::Unknown).count();
    if unknown > 0
        && let Some(b) = &base
    {
        notes.push(format!(
            "`gm failures --baseline` runs the {unknown} not checked on the base commit `{}` of `{}`, outside this checkout",
            Base::short(&b.commit),
            b.name
        ));
    }
    Report { base, failures, notes }
}

impl Report {
    pub fn render(&self) -> String {
        if self.failures.is_empty() {
            return "No failing tests.".into();
        }
        let mut o = match &self.base {
            Some(b) => format!(
                "Failing tests, against `{}` (from the base commit `{}`; {}):\n",
                b.name,
                Base::short(&b.commit),
                b.reason
            ),
            None => "Failing tests (no base to compare with):\n".into(),
        };
        for f in &self.failures {
            o.push_str(&format!("- {}\n", f.line()));
        }
        for n in &self.notes {
            o.push_str(n);
            o.push('\n');
        }
        o.trim_end().to_string()
    }

    /// One paragraph for an agent that just ran its tests: what isn't its change's, first.
    pub fn brief(&self, max: usize) -> String {
        let order = [Label::Base, Label::Flaky, Label::Environment, Label::Introduced, Label::Unknown];
        let mut lines: Vec<String> = Vec::new();
        for label in order {
            lines.extend(self.failures.iter().filter(|f| f.label == label).map(Labelled::line));
        }
        let more = lines.len().saturating_sub(max);
        lines.truncate(max);
        if more > 0 {
            lines.push(format!("… and {more} more (`gm failures` lists them all)"));
        }
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(at: u64, head: &str, failed: &[&str], passed: &[&str]) -> Run {
        Run {
            at,
            head: head.into(),
            tree: testruns::clean_tree_id(head),
            failed: failed.iter().map(|s| s.to_string()).collect(),
            passed: passed.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn labels_each_failure_by_the_first_evidence_that_holds() {
        let base = Base {
            name: "origin/main".into(),
            commit: "b".repeat(40),
            tip: "c".repeat(40),
            remote_branch: Some("main".into()),
            ..Default::default()
        };
        let (b, c) = (base.commit.clone(), base.tip.clone());
        let mut changed = run(5, &b, &["t/flaky"], &[]);
        changed.tree = "with-changes".into();
        let runs = vec![
            run(1, &b, &["t/broken", "t/new"], &["t/mine", "t/flaky"]),
            run(2, &c, &["t/tip"], &[]),
            // The same code twice: once failed, once passed.
            changed.clone(),
            Run { at: 6, failed: vec![], passed: vec!["t/flaky".into()], ..changed },
            // A run on another commit says nothing about the base.
            run(7, "d", &[], &["t/other"]),
        ];
        let ci = BaseCi {
            branch: "main".into(),
            tip: vec![CiRun {
                workflow: "tests".into(),
                url: "https://ci/1".into(),
                sha: "ccccccc".into(),
                conclusion: "failure".into(),
                tests: vec!["t/ci-red".into()],
                ..Default::default()
            }],
            ..Default::default()
        };
        let env = BTreeMap::from([("t/db".to_string(), "a service it connects to isn't reachable".to_string())]);
        let q = crate::quarantine::Quarantine {
            tests: vec![crate::quarantine::Entry {
                test: "t/q".into(),
                owner: "@a".into(),
                issue: None,
                since: None,
                why: None,
            }],
        };
        let failing: Vec<String> =
            ["t/db", "t/q", "t/flaky", "t/broken", "t/tip", "t/mine", "t/ci-red", "t/other", "t/new"]
                .iter()
                .map(|s| s.to_string())
                .collect();
        let ev = Evidence {
            runs: &runs,
            ci: Some(&ci),
            ci_flaky: None,
            quarantine: &q,
            environment: &env,
            exists: &|_, t| (t == "t/new").then_some(false),
        };
        let l = label(Some(&base), &failing, &ev);
        let got: Vec<(&str, Label)> = l.iter().map(|l| (l.test.as_str(), l.label)).collect();
        assert_eq!(
            got,
            vec![
                ("t/db", Label::Environment),
                ("t/q", Label::Flaky),
                ("t/flaky", Label::Flaky),
                ("t/broken", Label::Base),
                ("t/tip", Label::Base),
                ("t/mine", Label::Introduced),
                ("t/ci-red", Label::Base),
                ("t/other", Label::Unknown),
                ("t/new", Label::Introduced),
            ]
        );
        assert!(l[4].why.contains("`origin/main`'s tip `ccccccc`"), "{}", l[4].why);
        assert!(l[5].why.starts_with("it passed on the base commit `bbbbbbb` here"), "{}", l[5].why);
        assert_eq!(l[6].url.as_deref(), Some("https://ci/1"));

        // Every CI run on the base commit passed: probably the change.
        let green = BaseCi {
            at_commit: vec![CiRun {
                workflow: "tests".into(),
                sha: "bbbbbbb".into(),
                conclusion: "success".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let ev = Evidence {
            runs: &[],
            ci: Some(&green),
            ci_flaky: None,
            quarantine: &q,
            environment: &env,
            exists: &|_, t| (t == "t/new").then_some(false),
        };
        assert_eq!(label(Some(&base), &["t/x".to_string()], &ev)[0].label, Label::Introduced);
    }
}
