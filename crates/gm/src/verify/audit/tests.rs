//! Each rule on a workflow it finds something in, and on the same one put right.

use super::*;

struct Repo(std::path::PathBuf);

impl Repo {
    /// A repository with these files, tracked.
    fn new(name: &str, files: &[(&str, &str)]) -> Repo {
        let d = std::env::temp_dir().join(format!("gm-audit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let r = Repo(d);
        assert!(git::command(&r.0).args(["init", "-q", "-b", "main"]).status().unwrap().success());
        files.iter().for_each(|(p, t)| r.write(p, t));
        r
    }

    fn write(&self, p: &str, text: &str) {
        let to = self.0.join(p);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::write(to, text).unwrap();
        assert!(git::command(&self.0).args(["add", "-A"]).status().unwrap().success());
    }

    /// The findings as `rule about`.
    fn found(&self) -> Vec<String> {
        audit(&self.0).findings.iter().map(|f| format!("{} {}", f.rule, f.about)).collect()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const CI: &str = ".github/workflows/ci.yml";

fn one(name: &str, workflow: &str) -> Vec<String> {
    Repo::new(name, &[(CI, workflow), ("src/a.py", "x = 1\n")]).found()
}

const FILTERED: &str = "
on: pull_request
jobs:
  changes:
    runs-on: ubuntu-latest
    outputs: { api: '${{ steps.f.outputs.api }}' }
    steps:
      - uses: actions/checkout@v4
      - uses: dorny/paths-filter@v3
        id: f
        with:
          filters: |
            api: ['api/**']
  api:
    needs: changes
    if: needs.changes.outputs.api == 'true'
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: pytest api
  green:
    needs: [changes, api]
    if: always()
    runs-on: ubuntu-latest
    steps:
      - run: '[[ \"${{ contains(needs.*.result, ''failure'') }}\" == false ]]'
";

#[test]
fn files_that_no_filter_names() {
    let r = Repo::new(
        "unchecked",
        &[
            (CI, FILTERED),
            ("api/a.py", ""),
            ("jobs/b.py", ""),
            ("jobs/deep/c.py", ""),
            ("README.md", ""),
            ("api/d.py", ""),
            ("api/e.py", ""),
        ],
    );
    let a = audit(&r.0);
    assert_eq!(a.findings.iter().map(|f| f.about.as_str()).collect::<Vec<_>>(), ["jobs/**"], "{a:?}");
    assert_eq!((a.files, a.checked, a.exit()), (5, 3, 1));
    // One job for every change: the files are checked, and it says by what.
    r.write(".github/workflows/lint.yml", "on: pull_request\njobs:\n  lint:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - run: ruff check\n");
    let a = audit(&r.0);
    assert!(a.findings.is_empty(), "{a:?}");
    let g = a.only_general.unwrap();
    assert_eq!((g.files, g.jobs, g.folders), (2, vec!["lint.yml: lint".to_string()], vec![("jobs".to_string(), 2)]));
    // A filter for the folder.
    r.write(CI, &FILTERED.replace("api: ['api/**']", "api: ['api/**', 'jobs/**']"));
    assert_eq!(audit(&r.0).only_general, None);
}

#[test]
fn what_ci_works_out_is_said_not_guessed() {
    let w = FILTERED.replace("api: ['api/**']", "${{ vars.FILTERS }}");
    let r = Repo::new("unsure", &[(CI, &w), ("api/a.py", "")]);
    let a = audit(&r.0);
    assert!(
        a.findings.is_empty() && a.not_checked.iter().any(|n| n.contains("job `changes`: it's put together by CI")),
        "{a:?}"
    );
    assert!(a.not_checked.iter().any(|n| n.starts_with("whether a job checks 1 source file")), "{a:?}");
    let none = Repo::new("none", &[("a.py", "")]);
    assert_eq!(audit(&none.0).exit(), 2);
}

#[test]
fn filters_that_match_nothing_or_too_much() {
    let w = "on:\n  pull_request:\n    paths: ['src/**', 'sorce/**', '**.py']\njobs:\n  t:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - run: pytest\n";
    assert_eq!(one("dead", w), ["dead-filter sorce/**"]);
    assert!(one("alive", &w.replace("'sorce/**', ", "")).is_empty());
    assert_eq!(
        one("only-not", &w.replace("['src/**', 'sorce/**', '**.py']", "['!src/**']"))[0],
        "negated-filter !src/**"
    );
    let not = FILTERED.replace("api: ['api/**']", "api: ['src/**', '!src/docs/**']");
    let files = [(CI, not.as_str()), ("src/a.py", ""), ("src/docs/b.md", "")];
    assert_eq!(Repo::new("not", &files).found(), ["negated-filter !src/docs/**"]);
    let every = not.replace("          filters: |", "          predicate-quantifier: every\n          filters: |");
    let r = Repo::new("every", &[(CI, &every), ("src/docs/b.md", "")]);
    assert!(!r.found().iter().any(|f| f.starts_with("negated")), "{:?}", r.found());
}

#[test]
fn text_from_a_pull_request_in_a_script() {
    let w = |run: &str| {
        format!(
            "on: [pull_request, issue_comment]\nenv:\n  BRANCH: ${{{{ github.head_ref }}}}\njobs:\n  t:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - env: {{ TITLE: '${{{{ github.event.pull_request.title }}}}' }}\n        run: |\n          pytest\n          {run}\n"
        )
    };
    let r = Repo::new("inject", &[("src/a.py", "")]);
    let lines = |run: &str| {
        r.write(CI, &w(run));
        audit(&r.0).findings.iter().map(|f| (f.rule.clone(), f.line)).collect::<Vec<_>>()
    };
    for bad in [
        "echo '${{ github.event.pull_request.title }}'",
        "echo ${{ github.head_ref || github.ref_name }}",
        "echo ${{ env.BRANCH }}",
        "echo ${{ toJSON(github.event.comment.body) }}",
    ] {
        assert_eq!(lines(bad), [("injection".to_string(), 12)], "{bad}");
    }
    for good in [
        "echo \"$TITLE\"",
        "echo ${{ contains(github.event.pull_request.title, 'wip') }}",
        "echo ${{ github.head_ref == 'main' }}",
        "echo ${{ github.event.pull_request.number }}",
    ] {
        assert!(lines(good).is_empty(), "{good}: {:?}", lines(good));
    }
}

#[test]
fn a_job_whose_need_is_always_skipped() {
    let w = "
on:
  pull_request: { types: [opened, synchronize, closed] }
jobs:
  build:
    if: github.event.action != 'closed'
    runs-on: ubuntu-latest
    steps: [{ uses: actions/checkout@v4 }, { run: make }]
  preview-down:
    needs: build
    if: github.event.pull_request.merged == true
    runs-on: ubuntu-latest
    steps: [{ run: ./down.sh }]
  tell:
    needs: preview-down
    runs-on: ubuntu-latest
    steps: [{ run: ./tell.sh }]
";
    assert_eq!(one("never", w), ["never-runs preview-down"]);
    assert!(
        one(
            "runs",
            &w.replace("if: github.event.pull_request.merged", "if: always() && github.event.pull_request.merged")
        )
        .is_empty()
    );
    assert!(one("runs2", &w.replace("    needs: build\n", "")).is_empty());
    // What the condition says can't be known: nothing is claimed.
    assert!(one("maybe", &w.replace("github.event.action != 'closed'", "vars.BUILD == 'yes'")).is_empty());
}

#[test]
fn gates_that_pass_on_a_failure() {
    let w = |needs: &str, script: &str| {
        format!(
            "
on: pull_request
jobs:
  build:
    runs-on: ubuntu-latest
    steps: [{{ uses: actions/checkout@v4 }}, {{ run: make }}]
  test:
    needs: build
    runs-on: ubuntu-latest
    steps: [{{ uses: actions/checkout@v4 }}, {{ run: make test }}]
  green:
    needs: [{needs}]
    if: always()
    runs-on: ubuntu-latest
    steps:
      - run: {script}
"
        )
    };
    let lax = "\"echo '${{ toJSON(needs) }}' | jq -e 'all(.result == \\\"success\\\" or .result == \\\"skipped\\\")'\"";
    let strict = "\"echo '${{ toJSON(needs) }}' | jq -e 'all(.result == \\\"success\\\")'\"";
    assert_eq!(one("gate", &w("test", lax)), ["weak-gate green"]);
    assert!(one("gate-all", &w("build, test", lax)).is_empty());
    assert!(one("gate-strict", &w("test", strict)).is_empty());
    let fails = "exit ${{ contains(needs.*.result, 'failure') && 1 || 0 }}";
    assert_eq!(one("gate-fail", &w("test", fails)), ["weak-gate green"]);
    assert!(
        one(
            "gate-both",
            &w(
                "test",
                "exit ${{ (contains(needs.*.result, 'failure') || contains(needs.*.result, 'skipped')) && 1 || 0 }}"
            )
        )
        .is_empty()
    );
    let says = w("build, test", "echo all passed").replace("    if: always()\n", "");
    assert_eq!(one("gate-says", &says), ["weak-gate green"]);
}

#[test]
fn a_scheduled_job_that_uses_what_it_never_installs() {
    let w = "on:\n  schedule: [{ cron: '0 3 * * *' }]\njobs:\n  nightly:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - run: uv run report.py\n";
    let gap = |w: &str| one("tool", w).into_iter().filter(|f| f.starts_with("missing-tool")).collect::<Vec<_>>();
    assert_eq!(gap(w), ["missing-tool uv"]);
    for install in ["uses: astral-sh/setup-uv@v6", "run: pip install uv", "uses: ./.github/actions/setup"] {
        assert!(
            gap(&w.replace("      - run: uv", &format!("      - {install}\n      - run: uv"))).is_empty(),
            "{install}"
        );
    }
    assert!(
        gap(&w.replace("on:\n", "on:\n  pull_request:\n")).is_empty(),
        "a pull request runs it, so it would have failed there"
    );
}

#[test]
fn exceptions_need_a_reason_and_a_use() {
    let r = Repo::new("allow", &[(CI, FILTERED), ("api/a.py", ""), ("jobs/b.py", "")]);
    let project = |reason: &str| {
        format!(
            "ci:\n  allow:\n    - rule: unchecked-files\n      path: jobs\n      reason: '{reason}'\n    - {{ rule: injection, reason: old }}\n"
        )
    };
    r.write(".gittem/project.yaml", &project("run by hand"));
    let a = audit(&r.0);
    assert_eq!((a.exit(), a.allowed.len(), a.allowed[0].1.as_str()), (0, 1, "run by hand"));
    assert!(a.notes.iter().any(|n| n.contains("injection covers nothing now")), "{:?}", a.notes);
    r.write(".gittem/project.yaml", &project(""));
    let a = audit(&r.0);
    assert!(a.exit() == 1 && a.notes.iter().any(|n| n.contains("gives no `reason:`")), "{a:?}");
}
