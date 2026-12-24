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
    // With no change there is nothing for CI to check, so nothing is planned.
    let p = plan(&repo.0, &Options { base: Some("main".into()), ..Default::default() }).unwrap();
    assert!(p.steps.is_empty() && p.jobs == 0 && p.workflows.is_empty(), "{p:#?}");
    assert!(super::render_plan(&p).starts_with("gm verify: no changes against main"), "{}", super::render_plan(&p));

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

/// A pull request's checks next to jobs with side effects: a scheduled cleanup on the cloud, a
/// settings pull, a stack diff through a script, a server stopped by name, a database service.
const CHECKS: &str = r#"
name: Checks
on:
  pull_request:
  schedule:
    - cron: "0 3 * * *"
env:
  DB_PASSWORD: ${{ secrets.DB_PASSWORD }}
jobs:
  changes:
    runs-on: ubuntu-latest
    outputs:
      app: ${{ steps.f.outputs.app }}
    steps:
      - uses: dorny/paths-filter@v3
        id: f
        with:
          filters: |
            app:
              - 'app/**'
  lint:
    needs: changes
    if: needs.changes.outputs.app == 'true'
    runs-on: ubuntu-latest
    steps:
      - run: ruff check app
      - name: Lint in parallel
        run: make -j"$(nproc)" --output-sync=target lint
  smoke:
    needs: changes
    if: needs.changes.outputs.app == 'true'
    runs-on: ubuntu-latest
    steps:
      - run: python scripts/smoke.py
      - name: Stop the dev server
        run: pkill -f "uvicorn app.main" || true
  integration:
    needs: changes
    runs-on: ubuntu-latest
    services:
      postgres:
        image: postgres:16
        ports: ["5432:5432"]
    steps:
      - run: python scripts/integration.py
  config:
    runs-on: ubuntu-latest
    steps:
      - name: Pull the settings
        run: make settings
      - name: Check the settings
        run: python scripts/check_settings.py
  database:
    runs-on: ubuntu-latest
    steps:
      - name: Reach the database
        run: psql "postgres://app:$DB_PASSWORD@db/app" -c 'select 1'
  infra:
    runs-on: ubuntu-latest
    steps:
      - run: ruff check infra
      - name: Diff the stacks
        run: scripts/stack_diff.sh
      - run: python scripts/report.py
  cleanup:
    if: github.event_name == 'schedule'
    runs-on: ubuntu-latest
    steps:
      - run: aws ecr batch-delete-image --repository-name app --image-ids imageTag=old
      - run: npx cdk gc --unstable=gc --action=full
"#;

fn checks_repo(extra: &[(&str, &str)]) -> Repo {
    let mut files = vec![
        (".github/workflows/checks.yml", CHECKS),
        ("Makefile", "lint:\n\truff check .\nsettings:\n\tuv run app secrets pull --stage dev > .env\n"),
        ("scripts/stack_diff.sh", "#!/bin/sh\nset -e\n# Compare with what's deployed\nnpx cdk diff --all\n"),
        ("app/main.py", "x = 1\n"),
    ];
    files.extend_from_slice(extra);
    Repo::new(&files)
}

fn skip_of<'a>(p: &'a Plan, job: &str, step: &str) -> Option<&'a str> {
    p.steps.iter().find(|s| s.job == job && s.name == step).and_then(|s| s.skip.as_deref())
}

#[test]
fn steps_with_side_effects_are_listed_and_left_out() {
    let repo = checks_repo(&[]);
    let p = repo.change(&[("app/main.py", "x = 2\n")], Options::default());
    let effects: Vec<(&str, &str, &str)> =
        p.side_effects.iter().map(|e| (e.job.as_str(), e.step.as_str(), e.what.as_str())).collect();
    assert_eq!(effects.len(), 3, "{effects:#?}");
    assert!(
        effects[0].0 == "smoke" && effects[0].2.starts_with("stops processes on this machine: `pkill"),
        "{effects:?}"
    );
    assert!(
        effects[1].0 == "config"
            && effects[1].2.contains("pulls secrets")
            && effects[1].2.contains("in make settings (Makefile)"),
        "{effects:?}"
    );
    assert!(
        effects[2].0 == "infra"
            && effects[2].2.starts_with("calls a cloud CLI: `npx cdk diff --all` in scripts/stack_diff.sh"),
        "{effects:?}"
    );
    for (job, step, _) in &effects {
        assert_eq!(skip_of(&p, job, step), Some("has side effects (--allow-side-effects runs it)"));
    }
    // What follows a step with side effects works on what it did.
    assert_eq!(
        skip_of(&p, "config", "Check the settings"),
        Some("comes after a step with side effects (Pull the settings)")
    );
    assert_eq!(
        skip_of(&p, "infra", "python scripts/report.py"),
        Some("comes after a step with side effects (Diff the stacks)")
    );
    assert!(
        skip_of(&p, "database", "Reach the database")
            .unwrap()
            .starts_with("needs a secret (${{ secrets.DB_PASSWORD }})")
    );
    assert!(left_out(&p, "cleanup").unwrap().starts_with("its condition is false"));
    let svc = left_out(&p, "integration").unwrap();
    assert!(svc.starts_with("needs services (postgres); `services = true` under `[verify]`"), "{svc}");
    // Nothing that runs has side effects.
    let pat = super::effects::Patterns::new(&[]);
    for s in p.steps.iter().filter(|s| s.skip.is_none()) {
        assert!(pat.find(s.command.as_deref().unwrap_or(""), &repo.0, &s.dir).0.is_none(), "{s:?}");
    }
    let mut ran = jobs(&p);
    ran.sort();
    assert_eq!(ran, ["infra", "lint", "smoke"], "{p:#?}");
    // A GNU-only step is an environment mismatch where the tools are BSD's, and runs elsewhere.
    let gnu = r#"make -j"$(nproc)" --output-sync=target lint"#;
    match super::host::mismatch(gnu, &super::host::Here) {
        Some(why) => assert_eq!(skip_of(&p, "lint", "Lint in parallel"), Some(why.as_str())),
        None => assert_eq!(skip_of(&p, "lint", "Lint in parallel"), None),
    }
    let text = super::render_plan(&p);
    assert!(
        text.contains("Left out, with side effects outside this checkout (3; --allow-side-effects runs them):"),
        "{text}"
    );
    assert!(
        text.contains(
            "checks.yml · infra › Diff the stacks: calls a cloud CLI: `npx cdk diff --all` in scripts/stack_diff.sh"
        ),
        "{text}"
    );
    assert!(!text.contains("has side effects ("), "listed once, in their own section: {text}");
}

#[test]
fn side_effects_run_when_allowed_and_projects_add_patterns() {
    let repo = checks_repo(&[(".gittem/project.yaml", "verify:\n  side_effects: ['scripts/smoke\\.py']\n")]);
    let p = repo.change(&[("app/main.py", "x = 2\n")], Options { allow_side_effects: true, ..Default::default() });
    assert!(p.side_effects_allowed);
    assert_eq!(p.side_effects.len(), 4);
    assert!(
        p.side_effects[0].what.starts_with("matches `scripts/smoke\\.py` (side_effects in gittem.toml)"),
        "{:?}",
        p.side_effects
    );
    assert_eq!(skip_of(&p, "config", "Pull the settings"), None);
    assert_eq!(skip_of(&p, "config", "Check the settings"), None);
    assert!(
        super::render_plan(&p)
            .contains("Steps with side effects outside this checkout (4), run with --allow-side-effects:")
    );
}

#[test]
fn services_run_only_when_asked_and_up() {
    let up = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = up.local_addr().unwrap().port();
    let down = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let wf = |p: u16| {
        format!(
            "on: pull_request\njobs:\n  db:\n    runs-on: ubuntu-latest\n    services:\n      postgres:\n        image: postgres:16\n        ports:\n          - {p}:5432\n    steps:\n      - run: python scripts/db_check.py\n"
        )
    };
    let on = "verify:\n  services: true\n";
    let repo = Repo::new(&[(".github/workflows/db.yml", &wf(port)), (".gittem/project.yaml", on), ("a.py", "x = 1\n")]);
    let p = repo.change(&[("a.py", "x = 2\n")], Options::default());
    assert_eq!(jobs(&p), ["db"], "{p:#?}");
    let repo = Repo::new(&[(".github/workflows/db.yml", &wf(down)), (".gittem/project.yaml", on), ("a.py", "x = 1\n")]);
    let p = repo.change(&[("a.py", "x = 2\n")], Options::default());
    assert_eq!(
        left_out(&p, "db"),
        Some(format!("needs services (postgres); nothing listens on 127.0.0.1:{down} for postgres here").as_str())
    );
    drop(up);
}

#[test]
fn the_repository_own_checks_run_after_ci_steps() {
    let ci = "on: pull_request\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo ok\n";
    let checks = "checks:\n  - id: naming\n    kind: command\n    run: python3 scripts/check_naming.py\n  - id: web-lint\n    kind: command\n    paths: 'web/**'\n    run: pnpm lint\n";
    let repo = Repo::new(&[
        (".github/workflows/ci.yml", ci),
        (".pre-commit-config.yaml", "ci:\n  autofix_prs: false\nrepos: []\n"),
        (".gittem/checks.yaml", checks),
        ("app/main.py", "x = 1\n"),
        ("app/old.py", "x = 1\n"),
    ]);
    repo.git(&["rm", "-q", "app/old.py"]);
    let p = repo.change(&[("app/main.py", "x = 2\n"), ("app/new file.py", "y = 1\n")], Options::default());
    let steps: Vec<(&str, &str)> =
        p.steps.iter().map(|s| (s.workflow.as_str(), s.command.as_deref().unwrap_or(""))).collect();
    // A command check runs when the change touches its paths; `web-lint` doesn't.
    assert!(steps.contains(&("gittem.toml", "python3 scripts/check_naming.py")), "{steps:?}");
    assert!(!steps.iter().any(|(_, c)| *c == "pnpm lint"), "{steps:?}");
    // The pre-commit hooks, on the files the change keeps, since no workflow runs them.
    let hooks = p.steps.iter().find(|s| s.workflow == ".pre-commit-config.yaml").expect("pre-commit step");
    let cmd = hooks.command.as_deref().unwrap();
    assert!(
        cmd.ends_with(" run --show-diff-on-failure --files app/main.py 'app/new file.py'"),
        "{cmd} {:?}",
        p.changed
    );
    assert!(hooks.note.as_deref().unwrap().contains("pre-commit.ci does"));
    let here = crate::sysdetect::on_path("pre-commit") || crate::sysdetect::on_path("prek");
    assert_eq!(hooks.skip.is_none(), here, "{:?}", hooks.skip);

    // A workflow that runs them already: no second copy.
    let ci = "on: pull_request\njobs:\n  lint:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: pre-commit/action@v3.0.1\n";
    let repo = Repo::new(&[
        (".github/workflows/ci.yml", ci),
        (".pre-commit-config.yaml", "repos: []\n"),
        ("app/main.py", "x = 1\n"),
    ]);
    let p = repo.change(&[("app/main.py", "x = 2\n")], Options::default());
    assert!(!p.steps.iter().any(|s| s.workflow == ".pre-commit-config.yaml"), "{:#?}", p.steps);
}

#[test]
fn nothing_runs_while_the_verify_settings_have_a_mistake() {
    let wf = "on: pull_request\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - run: ./scripts/seed-shared.sh\n";
    let with = |settings: &str| {
        let repo = Repo::new(&[(".github/workflows/ci.yml", wf), ("gittem.toml", settings), ("a.py", "x = 1\n")]);
        repo.write(&[("a.py", "x = 2\n")]);
        plan(&repo.0, &Options { base: Some("main".into()), ..Default::default() }).map_err(|e| format!("{e:#}"))
    };
    let p = with("[verify]\nside_effects = ['seed-shared']\n").unwrap();
    assert_eq!(p.side_effects.len(), 1);
    // A mistake in another section doesn't stop it.
    assert!(with("[verify]\nside_effects = ['seed-shared']\n[context]\nhint = 'off'\n").is_ok());
    for (settings, says) in [
        ("[verify]\nside_effect = ['seed-shared']\n", "did you mean `side_effects`?"),
        ("[verfy]\nside_effects = ['seed-shared']\n", "did you mean `verify`?"),
        ("[verify]\nside_effects = 'seed-shared'\n", "takes a list"),
        ("[verify]\nside_effects = ['seed-(shared']\n", "isn't a regular expression"),
        ("[verify\nside_effects = ['seed-shared']\n", "gittem.toml: line 1"),
    ] {
        let e = with(settings).unwrap_err();
        assert!(e.starts_with("nothing was run") && e.contains(says), "{e}");
    }
}

#[test]
fn a_shell_and_continue_on_error_count_as_on_github() {
    let ci = r#"
on: [pull_request]
jobs:
  pipe:
    runs-on: ubuntu-latest
    steps:
      - run: exit 3 | true
      - run: exit 4 | true
        shell: bash
      - run: exit 5 | true
        shell: bash -e {0}
  optional:
    runs-on: ubuntu-latest
    continue-on-error: true
    steps:
      - run: exit 6
  matrix:
    runs-on: ubuntu-latest
    continue-on-error: ${{ matrix.experimental }}
    strategy:
      matrix:
        include:
          - { stock: old, experimental: false }
          - { stock: new, experimental: true }
    steps:
      - run: test ${{ matrix.stock }} = none
      - run: echo both && exit 7
"#;
    let r = Repo::new(&[(".github/workflows/ci.yml", ci), ("a.txt", "a")]);
    let p = r.change(&[("a.txt", "b")], Options::default());
    let out = super::run::run(&r.0, p, std::time::Duration::from_secs(60), false, None, |_, _| {});
    let got: Vec<(String, bool, bool)> = out
        .ran
        .iter()
        .map(|x| (&out.plan.steps[x.step], x.ok))
        .map(|(s, ok)| (s.command.clone().unwrap_or_default(), ok, s.may_fail))
        .collect();
    let want = [
        ("exit 3 | true", true, false),
        ("exit 4 | true", false, false),
        ("exit 5 | true", true, false),
        ("exit 6", false, true),
        ("test old = none", false, false),
        // The same step in both copies runs once, in the one that has to pass.
        ("echo both && exit 7", false, false),
        ("test new = none", false, true),
    ];
    let want: Vec<(String, bool, bool)> = want.iter().map(|(c, ok, m)| (c.to_string(), *ok, *m)).collect();
    assert_eq!(got, want);
}

/// A runner that finds none of the tests it was given exits with 0: nothing was verified, unless
/// another step has the same files (a second config).
#[test]
fn a_step_that_ran_none_of_its_tests_is_not_verified() {
    let step = |job: &str, dir: &str, run: &str| {
        format!(
            "  {job}:\n    runs-on: ubuntu-latest\n    steps:\n      - run: {run}\n        working-directory: {dir}\n"
        )
    };
    let outcome = |jobs: &[String]| {
        let none = "#!/bin/sh\necho 'No test files found, exiting with code 0'\n";
        let ci = format!("on: pull_request\njobs:\n{}", jobs.concat());
        let repo = Repo::new(&[
            (".github/workflows/ci.yml", ci.as_str()),
            ("web/package.json", "{\"devDependencies\": {\"vitest\": \"3\"}}"),
            ("web/src/price.ts", "export const price = () => 1;\n"),
            ("web/src/price.test.ts", "import { price } from './price';\nit('p', () => price());\n"),
            ("web/node_modules/.bin/vitest", none),
        ]);
        let p = repo.change(&[("web/src/price.ts", "export const price = () => 2;\n")], Options::default());
        let mut p = p;
        for s in &mut p.steps {
            // The stub says what vitest says; `npx` isn't needed for it.
            s.command = s.command.take().map(|c| c.replace("npx vitest", "sh node_modules/.bin/vitest"));
        }
        super::run(&repo.0, p, std::time::Duration::from_secs(20), false, None, |_, _| ())
    };
    let o = outcome(&[step("unit", "web", "npx vitest run")]);
    assert!(!o.ok && !o.ran[0].ok && o.ran[0].ran_none, "{:#?}", o.ran);
    let said = o.ran[0].summary.as_deref().unwrap();
    assert!(said.contains("web/src/price.test.ts"), "{said}");
    let end = super::render_end(&o);
    assert!(
        end.contains("0 steps passed") && end.contains("1 step ran none of the tests given: not verified"),
        "{end}"
    );
    let o = outcome(&[step("unit", "web", "npx vitest run"), step("e2e", "web", "npx vitest run --config e2e.ts")]);
    assert!(o.ok, "{:#?}", o.ran);
}
