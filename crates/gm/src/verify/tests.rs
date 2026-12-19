//! The plan for a whole repository: a monorepo's CI with path filters, jobs that only scheduled
//! or dispatched runs start, and jobs that need others.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Options, Plan, plan};

pub(super) struct Repo(pub(super) PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    pub(super) fn new(files: &[(&str, &str)]) -> Repo {
        let r = Repo(std::env::temp_dir().join(format!("gm-verify-{}", uuid::Uuid::new_v4().simple())));
        std::fs::create_dir_all(&r.0).unwrap();
        r.git(&["init", "-q", "-b", "main"]);
        r.write(files);
        r.git(&["add", "-A"]);
        r.git(&["commit", "-q", "-m", "base"]);
        r
    }

    pub(super) fn write(&self, files: &[(&str, &str)]) {
        for (p, text) in files {
            let f = self.0.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, text).unwrap();
        }
    }

    pub(super) fn git(&self, a: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(&self.0)
            .args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false"])
            .args(a)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {a:?}");
    }

    /// A branch off main that changes `files`, and its plan against main.
    pub(super) fn change(&self, files: &[(&str, &str)], opts: Options) -> Plan {
        self.git(&["checkout", "-q", "-b", "change-1"]);
        self.write(files);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "change"]);
        plan(&self.0, &Options { base: Some("main".into()), ..opts }).unwrap()
    }
}

/// The jobs with steps that run here.
pub(super) fn jobs(p: &Plan) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in p.steps.iter().filter(|s| s.skip.is_none()) {
        if !out.contains(&s.job) {
            out.push(s.job.clone());
        }
    }
    out
}

pub(super) fn left_out<'a>(p: &'a Plan, job: &str) -> Option<&'a str> {
    p.jobs_left_out.iter().find(|(j, _)| j == job).map(|(_, w)| w.as_str())
}

pub(super) const CI: &str = r#"
name: CI
on:
  pull_request:
    branches: [main]
  schedule:
    - cron: "0 4 * * 0"
  workflow_dispatch:
jobs:
  changes:
    runs-on: ubuntu-latest
    outputs:
      api: ${{ steps.filter.outputs.api }}
      web: ${{ steps.filter.outputs.web }}
      any: ${{ steps.filter.outputs.changes }}
    steps:
      - uses: actions/checkout@v4
      - uses: dorny/paths-filter@v3
        id: filter
        with:
          filters: |
            api:
              - 'api/**'
            web:
              - 'web/**'
  api-lint:
    needs: changes
    if: needs.changes.outputs.api == 'true'
    runs-on: ubuntu-latest
    steps:
      - run: ruff check api
  web-lint:
    needs: changes
    if: ${{ needs.changes.outputs.web == 'true' }}
    runs-on: ubuntu-latest
    steps:
      - run: eslint web
  web-e2e:
    needs: web-lint
    runs-on: ubuntu-latest
    steps:
      - run: playwright test web/e2e
  any-api:
    needs: changes
    if: contains(fromJSON(needs.changes.outputs.any), 'api')
    runs-on: ubuntu-latest
    steps:
      - run: mypy api
  gate:
    needs: [api-lint, web-lint]
    if: always() && needs.web-lint.result == 'skipped'
    runs-on: ubuntu-latest
    steps:
      - run: python scripts/gate.py
  scope:
    runs-on: ubuntu-latest
    outputs:
      docs: ${{ steps.decide.outputs.docs }}
    steps:
      - id: decide
        run: python scripts/scope.py >> "$GITHUB_OUTPUT"
  docs:
    needs: scope
    if: needs.scope.outputs.docs == 'true'
    runs-on: ubuntu-latest
    steps:
      - run: mkdocs build --strict
  cleanup:
    if: github.event_name == 'workflow_dispatch' || github.event.schedule == '0 4 * * 0'
    runs-on: ubuntu-latest
    steps:
      - run: python scripts/cleanup.py
"#;

/// Runs on pushes to main only, and on its schedule.
const NIGHTLY: &str = r#"
on:
  push:
    branches: [main]
  schedule:
    - cron: "0 1 * * *"
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: make all
"#;

#[test]
fn plans_only_the_jobs_a_pull_request_runs() {
    let repo = Repo::new(&[
        (".github/workflows/ci.yml", CI),
        (".github/workflows/nightly.yml", NIGHTLY),
        ("api/app.py", "def f():\n    return 1\n"),
        ("web/app.ts", "export const x = 1;\n"),
    ]);
    // On main itself, the change would go up from a branch of its own: no push to main.
    repo.write(&[("api/app.py", "def f():\n    return 2\n")]);
    let p = plan(&repo.0, &Options { base: Some("main".into()), ..Default::default() }).unwrap();
    assert!(p.not_started.iter().any(|(w, why)| w == "nightly.yml" && why.contains("pushes to main")), "{p:#?}");
    repo.git(&["checkout", "-q", "--", "."]);

    let p = repo.change(&[("api/app.py", "def f():\n    return 2\n")], Options::default());
    assert_eq!(jobs(&p), ["api-lint", "any-api", "gate", "docs"], "{p:#?}");
    assert!(left_out(&p, "web-lint").unwrap().starts_with("its condition is false"), "{p:#?}");
    assert_eq!(left_out(&p, "web-e2e"), Some("runs only when the jobs it needs run (web-lint doesn't)"));
    assert!(left_out(&p, "cleanup").unwrap().contains("github.event.schedule"), "{p:#?}");
    // What a script works out can't be known here: the job runs, marked.
    assert_eq!(p.undecided, [("docs".to_string(), "needs.scope.outputs.docs".to_string())]);
    let text = super::render_plan(&p);
    assert!(text.contains("CI may skip it: it runs only if needs.scope.outputs.docs says so"), "{text}");
    assert!(text.contains("(1 of them only if what CI works out says so"), "{text}");
    // The filter's own step is worked out, not run.
    assert!(
        p.steps.iter().any(|s| s.job == "changes"
            && s.skip.as_deref().is_some_and(|w| w.starts_with("its outputs are worked out here")))
    );
}

#[test]
fn undecided_jobs_can_be_left_to_ci() {
    let repo = Repo::new(&[
        (".github/workflows/ci.yml", CI),
        (".gittem/project.yaml", "verify:\n  undecided_jobs: skip\n"),
        ("api/app.py", "x = 1\n"),
    ]);
    let p = repo.change(&[("api/app.py", "x = 2\n")], Options::default());
    assert!(!jobs(&p).contains(&"docs".to_string()));
    assert_eq!(left_out(&p, "docs"), Some("CI decides whether it runs, from needs.scope.outputs.docs"));
    assert!(p.undecided.is_empty());
}

#[test]
fn a_web_change_runs_the_web_jobs() {
    let repo = Repo::new(&[(".github/workflows/ci.yml", CI), ("web/app.ts", "export const x = 1;\n")]);
    let p = repo.change(&[("web/app.ts", "export const x = 2;\n")], Options::default());
    let j = jobs(&p);
    assert!(j.contains(&"web-lint".to_string()) && j.contains(&"web-e2e".to_string()), "{p:#?}");
    assert!(!j.contains(&"api-lint".to_string()) && !j.contains(&"gate".to_string()), "{p:#?}");
}

#[test]
fn paths_filter_reads_a_filters_file() {
    let wf = r#"
on: pull_request
jobs:
  changes:
    runs-on: ubuntu-latest
    outputs:
      svc: ${{ steps.f.outputs.svc }}
    steps:
      - uses: dorny/paths-filter@v3
        id: f
        with:
          filters: .github/filters.yml
  svc:
    needs: changes
    if: needs.changes.outputs.svc == 'true'
    runs-on: ubuntu-latest
    steps:
      - run: ruff check svc
"#;
    let repo = Repo::new(&[
        (".github/workflows/ci.yml", wf),
        (".github/filters.yml", "svc:\n  - 'svc/**'\n"),
        ("svc/a.py", "x = 1\n"),
        ("other/b.py", "x = 1\n"),
    ]);
    let p = repo.change(&[("other/b.py", "x = 2\n")], Options::default());
    assert!(jobs(&p).is_empty(), "{p:#?}");
    assert!(Path::new(&repo.0).join(".github/filters.yml").is_file());
}
