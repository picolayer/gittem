//! Test outcomes over time (X13): which tests failed and which passed, on exactly which code.
//! A test that failed and passed on the same code is flaky, and saying so before an agent
//! "fixes" its failure saves the attempt.
//!
//! Runs come from `gm test` and, through the after-the-run hook, from the test commands agents run
//! themselves. Their output is read as pytest, `go test` (plain or `-json`), `cargo test`, vitest
//! and jest print it. A pass is either named (pytest `-v` or `-rA`, `go test -v`, `cargo test`,
//! vitest's verbose lines) or implied: a pytest run that finished, with no filter, over a selection
//! that holds the test and didn't name it failed; a `go test` package reported `ok` with no `-run`;
//! a vitest or jest file that passed whole, with no `-t` name filter.
//!
//! "The same code" is the commit plus the content of every changed or untracked file, read with
//! `git status`; nothing is written to the repository.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};

pub mod folder;
mod output;
mod selects;
#[cfg(test)]
use output::js_selection;
use output::{go_filtered, js_file, js_filtered};
pub use output::{js_files, parse, pytest_selection, timing};
pub use selects::selects;

/// Runs kept: the newest, by line.
const KEEP_RUNS: usize = 2000;

/// How runs are kept. Those before 1 were kept for the checkout an agent was in, even when its
/// command ran the tests of another: they say how long tests take, and nothing about any code.
const VERSION: u8 = 1;

/// One run of tests, as recorded.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Run {
    #[serde(default)]
    pub v: u8,
    pub at: u64,
    /// The code the run saw: see the module doc.
    pub tree: String,
    pub head: String,
    pub cmd: String,
    /// `gm test`, or the agent that ran it.
    pub source: String,
    pub runner: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passed: Vec<String>,
    /// Go packages that passed as a whole (`ok`), with no `-run` filter.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ok_pkgs: Vec<String>,
    /// pytest: what the run selected, repo-relative ("" for everything), when nothing filtered it
    /// and it ran to the end. Tests in it that didn't fail passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<Vec<String>>,
    /// The folder it ran in, repository-relative ("" for the top): where to run it again.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cwd: String,
    /// Failing tests whose output says this machine lacks something (a service, a program, a
    /// port): what, with the line that says so.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub environment: BTreeMap<String, String>,
    /// How long the tests took and how many ran, from the runner's summary, when it gives both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cases: Option<usize>,
}

/// What a run's output says.
#[derive(Debug, Default, PartialEq)]
pub struct Parsed {
    pub runner: &'static str,
    pub failed: Vec<String>,
    pub passed: Vec<String>,
    pub ok_pkgs: Vec<String>,
    /// What failed and isn't a test: a package that didn't build, a suite or a file that couldn't
    /// be loaded, tests that weren't reached, coverage under its limit. Each as a few words.
    pub broken: Vec<String>,
    /// pytest's rootdir, when its header names it.
    pub rootdir: Option<String>,
    /// The run reached its summary.
    pub complete: bool,
}

/// A test that failed and passed on the same code.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Flaky {
    pub id: String,
    pub fails: usize,
    pub passes: usize,
    pub last_fail: u64,
    pub last_pass: u64,
}

impl Flaky {
    /// The test's file, when its id names one (pytest, vitest, jest).
    pub fn file(&self) -> Option<&str> {
        self.id
            .split_once("::")
            .map(|(f, _)| f)
            .filter(|f| f.ends_with(".py"))
            .or_else(|| self.id.split_once(" > ").map(|(f, _)| f).filter(|f| js_file(f)))
    }

    /// The test function's name: see [`short_name`].
    pub fn name(&self) -> &str {
        short_name(&self.id)
    }

    /// "`id`: on unchanged code it failed 2 times and passed once (last failure 3 min ago)".
    pub fn describe(&self) -> String {
        format!("`{}`: {}", self.id, self.counts())
    }

    pub fn counts(&self) -> String {
        format!(
            "on unchanged code it failed {} time{} and passed {} time{} (last failure {})",
            self.fails,
            if self.fails == 1 { "" } else { "s" },
            self.passes,
            if self.passes == 1 { "" } else { "s" },
            ago(self.last_fail)
        )
    }
}

/// A test's own name: `test_x` in `a/test_b.py::TestC::test_x[1]`, `TestX` in `pkg/path.TestX`,
/// `name` in `crate::mod::name` and `a.test.ts > suite > name`.
pub fn short_name(id: &str) -> &str {
    if let Some((_, name)) = id.rsplit_once(" > ") {
        return name;
    }
    let id = id.split('[').next().unwrap_or(id);
    if id.contains("::") {
        return id.rsplit("::").next().unwrap_or(id);
    }
    id.rsplit('.').next().unwrap_or(id)
}

/// "3 min ago", "2 h ago", "4 days ago".
pub(crate) fn ago(at_ms: u64) -> String {
    let s = crate::sysdetect::now_ms().saturating_sub(at_ms) / 1000;
    match s {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} min ago", (s + 30) / 60),
        5400..=129_599 => format!("{} h ago", (s + 1800) / 3600),
        _ => format!("{} days ago", (s + 43_200) / 86_400),
    }
}

// ---- the code a run saw ----

/// The id of a checkout of `head` with nothing changed: what [`tree_id`] gives for it.
pub fn clean_tree_id(head: &str) -> String {
    blake3::hash(head.as_bytes()).to_hex()[..16].to_string()
}

/// The commit plus every changed or untracked file's content, as one id. None outside git.
pub fn tree_id(root: &Path) -> Option<(String, String)> {
    let git = |args: &[&str]| -> Option<Vec<u8>> {
        let o = crate::git::read_command(root).args(args).stderr(Stdio::null()).output().ok()?;
        o.status.success().then_some(o.stdout)
    };
    let head = String::from_utf8(git(&["rev-parse", "HEAD"])?).ok()?.trim().to_string();
    let status = git(&["status", "--porcelain=v1", "-z", "--untracked-files=all", "--no-renames"])?;
    // What test runs write themselves (caches, bytecode, coverage data) isn't the code.
    let made_by_runs = |p: &[u8]| {
        let p = String::from_utf8_lossy(p);
        p.split('/').any(|s| {
            matches!(
                s,
                "__pycache__"
                    | ".pytest_cache"
                    | ".mypy_cache"
                    | ".ruff_cache"
                    | ".hypothesis"
                    | ".tox"
                    | ".nox"
                    | "node_modules"
                    | ".coverage"
                    | "htmlcov"
                    | "coverage"
                    | ".nyc_output"
            )
        }) || p.ends_with(".pyc")
            || p.starts_with("target/")
            || p.rsplit('/').next().is_some_and(|f| f.starts_with(".coverage") || f == "junit.xml")
    };
    let mut entries: Vec<&[u8]> = status.split(|b| *b == 0).filter(|e| e.len() > 3 && !made_by_runs(&e[3..])).collect();
    entries.sort();
    let mut h = blake3::Hasher::new();
    h.update(head.as_bytes());
    for (i, e) in entries.iter().enumerate() {
        let path = String::from_utf8_lossy(&e[3..]).to_string();
        h.update(b"\0");
        h.update(path.as_bytes());
        let abs = root.join(&path);
        // Content for the first files; past that, size and time, which is cheaper.
        if i < 2000 {
            match std::fs::read(&abs) {
                Ok(b) => {
                    h.update(b"=");
                    h.update(blake3::hash(&b).as_bytes());
                }
                Err(_) => {
                    h.update(b"-");
                }
            }
        } else if let Ok(m) = std::fs::metadata(&abs) {
            h.update(format!("{}:{:?}", m.len(), m.modified().ok()).as_bytes());
        }
    }
    Some((h.finalize().to_hex()[..16].to_string(), head))
}

/// Seconds per test, from the recorded runs that said both how long they took and how many tests
/// ran (the newest 30): their total time over their total tests, so long runs weigh most. With how
/// many runs that is.
pub fn per_test_secs(root: &Path) -> Option<(f64, usize)> {
    let timed: Vec<(f64, usize)> = kept(root)
        .into_iter()
        .rev()
        .filter_map(|r| r.secs.zip(r.cases))
        .filter(|(s, n)| *n > 0 && *s >= 0.0)
        .take(30)
        .collect();
    let (s, n) = timed.iter().fold((0.0, 0), |(s, n), (a, b)| (s + a, n + b));
    (n > 0).then(|| (s / n as f64, timed.len()))
}

// ---- keeping runs ----

fn dir(root: &Path) -> PathBuf {
    let repo = crate::parse_cache::repo_id(root);
    crate::sysdetect::gittem_dir().join("testruns").join(&blake3::hash(repo.as_bytes()).to_hex()[..20])
}

/// The runs that say something about the code they ran on, oldest first.
pub fn runs(root: &Path) -> Vec<Run> {
    kept(root).into_iter().filter(|r| r.v >= VERSION).collect()
}

fn kept(root: &Path) -> Vec<Run> {
    std::fs::read_to_string(dir(root).join("runs.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// What recording a run found.
#[derive(Debug, Default)]
pub struct Recorded {
    pub run: Option<Run>,
    /// The top of the checkout the run is about, when that isn't the one it was started from.
    pub elsewhere: Option<PathBuf>,
    /// Tests that passed in this run after failing in the run before it on this same code: the
    /// failure that may still be being fixed was chance.
    pub flaky_passed: Vec<Flaky>,
}

/// Record a run of `cmd`, started in `cwd` of the checkout `root`, that printed `output`: for the
/// checkout its tests ran in. Nothing is kept when the output says nothing about any test, or when
/// it isn't sure which code of this repository ran.
pub fn record(root: &Path, cwd: &Path, cmd: &str, output: &str, source: &str) -> Recorded {
    let p = parse(output);
    if !says_something(&p) {
        return Recorded::default();
    }
    let Some(ran) = folder::of(cmd, cwd) else { return Recorded::default() };
    let Some(code) = folder::code(root, &ran) else { return Recorded::default() };
    let Some((tree, head)) = tree_id(&code) else { return Recorded::default() };
    let at = Ran { store: &code, code: &code, tree, head };
    let canon = |d: &Path| d.canonicalize().unwrap_or_else(|_| d.to_path_buf());
    if code == root && canon(cwd).starts_with(canon(root)) {
        return keep(at, cwd, &ran, cmd, output, p, source);
    }
    // Started elsewhere: kept so that it can run again from its own folder.
    let cmd = folder::tests_only(cmd);
    let r = keep(at, &ran, &ran, &cmd, output, p, source);
    Recorded { elsewhere: Some(code), ..r }
}

/// Record a run on an unchanged checkout of `commit` at `code` (a snapshot outside the
/// repository), in `store`'s runs: [`record`] for code that isn't a git checkout.
pub fn record_clean(
    store: &Path,
    code: &Path,
    commit: &str,
    cwd: &Path,
    cmd: &str,
    output: &str,
    source: &str,
) -> Recorded {
    let p = parse(output);
    if !says_something(&p) {
        return Recorded::default();
    }
    let at = Ran { store, code, tree: clean_tree_id(commit), head: commit.to_string() };
    let ran = folder::of(cmd, cwd).unwrap_or_else(|| cwd.to_path_buf());
    keep(at, cwd, &ran, cmd, output, p, source)
}

fn says_something(p: &Parsed) -> bool {
    !(p.failed.is_empty() && p.passed.is_empty() && p.ok_pkgs.is_empty() && !(p.runner == "pytest" && p.complete))
}

/// Where a run's code was and whose runs it joins.
struct Ran<'a> {
    /// The repository whose runs it joins.
    store: &'a Path,
    /// The top of the code it ran on.
    code: &'a Path,
    tree: String,
    head: String,
}

/// Keep a run started in `cwd` whose tests ran in `ran`.
fn keep(at: Ran, cwd: &Path, ran: &Path, cmd: &str, output: &str, p: Parsed, source: &str) -> Recorded {
    let pytest_finished = p.runner == "pytest" && p.complete;
    let canon = at.code.canonicalize().unwrap_or_else(|_| at.code.to_path_buf());
    let rel_of = |abs: &Path| -> String {
        let a = abs.canonicalize().unwrap_or_else(|_| abs.to_path_buf());
        a.strip_prefix(&canon).map(|x| x.to_string_lossy().to_string()).unwrap_or_default()
    };
    let (cwd_rel, ran_rel) = (rel_of(cwd), rel_of(ran));
    // pytest ids are relative to its rootdir: make them repo-relative.
    let js = matches!(p.runner, "vitest" | "jest");
    let base = if p.runner == "pytest" {
        p.rootdir.as_ref().map(|r| rel_of(Path::new(r))).unwrap_or_else(|| ran_rel.clone())
    } else if js {
        ran_rel.clone()
    } else {
        String::new()
    };
    let fix = |id: &String| if base.is_empty() { id.clone() } else { format!("{base}/{id}") };
    let selected = if pytest_finished { pytest_selection(cmd, &ran_rel) } else { None };
    if p.failed.is_empty() && p.passed.is_empty() && selected.is_none() && p.ok_pkgs.is_empty() {
        return Recorded::default();
    }
    let failed: Vec<String> = p.failed.iter().map(fix).collect();
    let environment = crate::failures::environment(at.code, cmd, output, &p.failed)
        .into_iter()
        .map(|(id, why)| (fix(&id), why))
        .collect();
    let run = Run {
        v: VERSION,
        at: crate::sysdetect::now_ms(),
        tree: at.tree,
        head: at.head,
        cmd: cmd.chars().take(500).collect(),
        source: source.to_string(),
        runner: p.runner.to_string(),
        failed,
        passed: p.passed.iter().map(fix).collect(),
        ok_pkgs: if p.runner == "go" && !go_filtered(cmd) {
            p.ok_pkgs.clone()
        } else if js && !js_filtered(cmd) {
            p.ok_pkgs.iter().map(fix).collect()
        } else {
            Vec::new()
        },
        selected,
        cwd: cwd_rel,
        environment,
        secs: None,
        cases: None,
    };
    let (secs, cases) = timing(output);
    let run = Run { secs: secs.filter(|_| cases.is_some()), cases: cases.filter(|_| secs.is_some()), ..run };
    let d = dir(at.store);
    let _ = std::fs::create_dir_all(&d);
    let file = d.join("runs.jsonl");
    let mut all = runs(at.store);
    all.push(run.clone());
    if all.len() > KEEP_RUNS {
        all.drain(..all.len() - KEEP_RUNS);
        let text: String = all.iter().filter_map(|r| serde_json::to_string(r).ok()).map(|l| l + "\n").collect();
        let _ = std::fs::write(&file, text);
    } else {
        append(at.store, &run);
    }
    let flaky = flaky_in(&all);
    let before = all.iter().rev().skip(1).find(|r| r.tree == run.tree);
    let passed_now: Vec<Flaky> = flaky
        .iter()
        .filter(|f| passed_in(&run, &f.id) && before.is_some_and(|b| b.failed.contains(&f.id)))
        .cloned()
        .collect();
    Recorded { flaky_passed: passed_now, run: Some(run), elsewhere: None }
}

/// Add a run to those kept for the repository at `store`.
pub(crate) fn append(store: &Path, run: &Run) {
    use std::io::Write;
    let file = std::fs::OpenOptions::new().create(true).append(true).open(dir(store).join("runs.jsonl"));
    if let (Ok(mut f), Ok(line)) = (file, serde_json::to_string(run)) {
        let _ = writeln!(f, "{line}");
    }
}

/// Whether `run` shows `id` passing: named, or implied by its selection or its package.
pub(crate) fn passed_in(run: &Run, id: &str) -> bool {
    if run.failed.iter().any(|f| f == id) {
        return false;
    }
    if run.passed.iter().any(|p| p == id) {
        return true;
    }
    if let Some(sel) = &run.selected {
        let file = id.split("::").next().unwrap_or(id);
        return sel.iter().any(|s| {
            s.is_empty()
                || id == s
                || id.starts_with(&format!("{s}::"))
                || id.starts_with(&format!("{s}["))
                || file == s
                || file.starts_with(&format!("{s}/"))
        });
    }
    // vitest, jest: the file passed whole.
    if let Some((file, _)) = id.split_once(" > ") {
        return run.ok_pkgs.iter().any(|p| p == file);
    }
    if let Some((pkg, _)) = id.rsplit_once('.') {
        return run.ok_pkgs.iter().any(|p| p == pkg);
    }
    false
}

/// Tests that failed and passed on the same code, in these runs; most recently failed first.
pub fn flaky_in(runs: &[Run]) -> Vec<Flaky> {
    let mut by_tree: HashMap<&str, Vec<&Run>> = HashMap::new();
    for r in runs {
        by_tree.entry(r.tree.as_str()).or_default().push(r);
    }
    let mut out: BTreeMap<String, Flaky> = BTreeMap::new();
    for rs in by_tree.values() {
        if rs.len() < 2 {
            continue;
        }
        let failed: HashSet<&String> = rs.iter().flat_map(|r| r.failed.iter()).collect();
        for id in failed {
            let fails: Vec<u64> = rs.iter().filter(|r| r.failed.contains(id)).map(|r| r.at).collect();
            let passes: Vec<u64> = rs.iter().filter(|r| passed_in(r, id)).map(|r| r.at).collect();
            if passes.is_empty() {
                continue;
            }
            let e = out.entry(id.clone()).or_insert(Flaky {
                id: id.clone(),
                fails: 0,
                passes: 0,
                last_fail: 0,
                last_pass: 0,
            });
            e.fails += fails.len();
            e.passes += passes.len();
            e.last_fail = e.last_fail.max(fails.iter().copied().max().unwrap_or(0));
            e.last_pass = e.last_pass.max(passes.iter().copied().max().unwrap_or(0));
        }
    }
    let mut v: Vec<Flaky> = out.into_values().collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.last_fail));
    v
}

pub fn flaky(root: &Path) -> Vec<Flaky> {
    flaky_in(&runs(root))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How long a run took and how many tests ran, from each runner's summary.
    #[test]
    fn reads_how_long_a_run_took() {
        assert_eq!(timing("=========== 5 passed, 1 failed, 2 skipped in 1.50s ==========="), (Some(1.5), Some(6)));
        let cargo = "test result: ok. 6 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.25s\n\
                     test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.75s";
        assert_eq!(timing(cargo), (Some(1.0), Some(10)));
        let jest = "Tests:       1 failed, 5 passed, 6 total\nSnapshots:   0 total\nTime:        2.5 s";
        assert_eq!(timing(jest), (Some(2.5), Some(6)));
        let vitest = " Test Files  2 passed (2)\n      Tests  12 passed (12)\n   Start at  10:00:01\n   Duration  850ms (transform 20ms)";
        assert_eq!(timing(vitest), (Some(0.85), Some(12)));
        assert_eq!(timing("ok  \texample.com/pkg\t0.123s"), (None, None), "go says no count");
    }

    #[test]
    fn reads_vitest_and_jest_output() {
        let twice =
            parse(" ❯ src/a.test.ts (2 tests | 1 failed) 5ms\n   × works 3ms\n FAIL  src/a.test.ts > suite > works\n");
        assert_eq!(twice.failed, vec!["src/a.test.ts > suite > works".to_string()]);
        let labelled = parse(
            " FAIL  build  playground/a/__tests__/a.spec.ts > build tests > works\n FAIL  e2e-browser (chromium)  packages/vue/e2e/T.spec.ts > T > x\n",
        );
        assert_eq!(
            labelled.failed,
            vec![
                "playground/a/__tests__/a.spec.ts > build tests > works".to_string(),
                "packages/vue/e2e/T.spec.ts > T > x".to_string()
            ]
        );
        let win = parse(
            "     Running tests\\main.rs (target\\ci\\deps\\tests-0123abcd.exe)\ntest commands::job::spawn ... FAILED\n",
        );
        assert_eq!(win.failed, vec!["tests::commands::job::spawn".to_string()]);
        let vitest = " \u{1b}[32m✓\u{1b}[39m src/a.test.ts (3 tests) 5ms\n ❯ |unit| src/b.test.ts (2 tests | 1 failed) 7ms\n   × math > adds 3ms\n     → expected 1 to be 2\n   ✓ math > subtracts 1ms\n\n⎯⎯⎯ Failed Tests 1 ⎯⎯⎯\n\n FAIL  |unit| src/b.test.ts > math > adds\nAssertionError: expected 1 to be 2\n\n Test Files  1 failed | 1 passed (2)\n      Tests  1 failed | 4 passed (5)\n";
        let p = parse(vitest);
        assert_eq!((p.runner, p.complete), ("vitest", true));
        assert_eq!(p.failed, vec!["src/b.test.ts > math > adds".to_string()]);
        assert_eq!(p.passed, vec!["src/b.test.ts > math > subtracts".to_string()]);
        assert_eq!(p.ok_pkgs, vec!["src/a.test.ts".to_string()]);
        let jest = "PASS src/a.test.js\nFAIL src/b.test.js (5.2 s)\n  math\n    ✓ subtracts (1 ms)\n    ✕ adds (2 ms)\n\n  ● math › adds\n\n    expect(received).toBe(expected)\n\n  ● Console\n\nTest Suites: 1 failed, 1 passed, 2 total\nTests:       1 failed, 4 passed, 5 total\n";
        let p = parse(jest);
        assert_eq!((p.runner, p.complete), ("jest", true));
        assert_eq!(p.failed, vec!["src/b.test.js > math > adds".to_string()]);
        assert_eq!(p.ok_pkgs, vec!["src/a.test.js".to_string()]);
        let f = Flaky { id: "web/src/b.test.ts > math > adds".into(), fails: 1, passes: 1, last_fail: 0, last_pass: 0 };
        assert_eq!((f.file(), f.name()), (Some("web/src/b.test.ts"), "adds"));
        assert_eq!(js_selection("pnpm exec vitest run src/b -t adds"), Some(vec!["src/b".to_string()]));
        assert_eq!(js_selection("npx jest --config jest.config.js"), None);
        assert!(js_filtered("vitest run -t adds"));
    }

    #[test]
    fn reads_pytest_go_and_cargo_output() {
        let py = "rootdir: /r/app\nconfigfile: pyproject.toml\ntests/test_a.py::test_x PASSED [ 50%]\ntests/test_a.py::TestB::test_y[a b-1] FAILED [100%]\n=== short test summary info ===\nFAILED tests/test_a.py::TestB::test_y[a b-1] - AssertionError: no\n==== 1 failed, 1 passed in 0.12s ====\n";
        let p = parse(py);
        assert_eq!(p.runner, "pytest");
        assert_eq!(p.passed, vec!["tests/test_a.py::test_x"]);
        assert_eq!(p.failed, vec!["tests/test_a.py::TestB::test_y[a b-1]"]);
        assert!(p.complete);
        assert_eq!(p.rootdir.as_deref(), Some("/r/app"));
        let p = parse("[gw1] [ 50%] PASSED tests/t.py::test_q \n");
        assert_eq!(p.passed, vec!["tests/t.py::test_q"]);
        assert!(parse("..F\n1 failed, 2 passed in 0.01s\n").complete);
        assert!(parse("==== 3 passed, 1 warning in 1.20s (0:00:01) ====").complete);
        assert!(!parse("all 3 passed in time\n").complete);

        let go = "--- FAIL: TestAdd (0.00s)\n    calc_test.go:9: want 3\n    --- FAIL: TestAdd/neg (0.00s)\nFAIL\nFAIL\texample.com/m/calc\t0.01s\nok  \texample.com/m/str\t(cached)\n";
        let p = parse(go);
        assert_eq!(
            (p.runner, p.failed.clone(), p.ok_pkgs.clone()),
            ("go", vec!["example.com/m/calc.TestAdd".to_string()], vec!["example.com/m/str".to_string()])
        );
        let p = parse(
            "{\"Action\":\"fail\",\"Package\":\"m/a\",\"Test\":\"TestZ\"}\n{\"Action\":\"pass\",\"Package\":\"m/a\",\"Test\":\"TestW\"}\n",
        );
        assert_eq!((p.failed, p.passed), (vec!["m/a.TestZ".to_string()], vec!["m/a.TestW".to_string()]));

        let cargo = "     Running unittests src/main.rs (target/debug/deps/gm-2e763d0104ba2e56)\n\nrunning 2 tests\ntest history::tests::reads ... ok\ntest notes::tests::x ... FAILED\ntest slow ... ignored\n\ntest result: FAILED. 1 passed; 1 failed\n   Doc-tests gm\ntest src/lib.rs - f (line 3) ... ok\n";
        let p = parse(cargo);
        assert_eq!(
            (p.passed, p.failed),
            (vec!["gm::history::tests::reads".to_string()], vec!["gm::notes::tests::x".to_string()])
        );
    }

    #[test]
    fn what_failed_besides_tests() {
        let broken = |log: &str| parse(log).broken;
        let flaky = "--- FAIL: TestFlaky (0.00s)\n    a_test.go:3: x\nFAIL\nFAIL\tshop/cart\t0.1s\n";
        assert!(broken(&format!("{flaky}ok  \tshop/price\t0.1s\nFAIL\n")).is_empty());
        for (line, says) in [
            ("FAIL\tshop/price [build failed]\n", "shop/price didn't build"),
            ("FAIL\tshop/price [setup failed]\n", "shop/price didn't build"),
            ("exit status 3\nFAIL\tshop/price\t0.1s\n", "shop/price failed outside its tests"),
        ] {
            assert_eq!(broken(&format!("{flaky}{line}")), [says]);
        }
        let panics = "--- FAIL: TestFlaky (0.00s)\npanic: boom [recovered]\n\tpanic: boom\n\ngoroutine 7 [running]:\nFAIL\tshop/cart\t0.1s\n";
        assert_eq!(broken(panics), ["shop/cart panicked, and the tests after that didn't run"]);
        let json = |more: &str| {
            format!(
                "{{\"Action\":\"fail\",\"Package\":\"shop/cart\",\"Test\":\"TestFlaky\"}}\n{{\"Action\":\"fail\",\"Package\":\"shop/cart\"}}\n{more}"
            )
        };
        assert!(broken(&json("")).is_empty());
        assert_eq!(
            broken(&json(
                "{\"Action\":\"fail\",\"Package\":\"shop/price\",\"FailedBuild\":\"shop/price [shop/price.test]\"}\n"
            )),
            ["shop/price didn't build"]
        );

        let vitest = " ❯ src/a.test.ts (2 tests | 1 failed) 7ms\n   × flaky 3ms\n FAIL  src/a.test.ts > flaky\nAssertionError: x\n";
        assert!(broken(&format!("{vitest} Test Files  1 failed (1)\n")).is_empty());
        let suite = " FAIL  src/price.test.ts [ src/price.test.ts ]\nError: Cannot find module './price'\n";
        assert_eq!(broken(&format!("{suite}{vitest}")), ["src/price.test.ts couldn't be run"]);
        assert_eq!(broken(&format!("{vitest} Test Files  1 failed (1)\n     Errors  1 error\n")).len(), 1);
        assert_eq!(
            broken(&format!("{vitest}ERROR: Coverage for lines (50%) does not meet global threshold (80%)\n")).len(),
            1
        );

        let jest = "FAIL src/a.test.js\n  ● math › flaky\n\n    expect(x)\n";
        assert!(broken(jest).is_empty());
        let suite = "FAIL src/price.test.js\n  ● Test suite failed to run\n\n    Cannot find module './price'\n";
        assert_eq!(broken(&format!("{jest}{suite}")), ["src/price.test.js couldn't be run"]);

        let pytest = "=== short test summary info ===\nFAILED tests/test_a.py::test_flaky - x\n";
        assert!(broken(&format!("{pytest}=== 1 failed, 2 passed in 0.1s ===\n")).is_empty());
        assert!(broken("ERROR tests/test_a.py::test_flaky - fixture\n=== 1 error in 0.1s ===\n").is_empty());
        assert_eq!(
            broken(&format!("{pytest}ERROR tests/test_price.py - ModuleNotFoundError: No module named 'x'\n")),
            ["tests/test_price.py couldn't be collected (ModuleNotFoundError: No module named 'x')"]
        );
        assert_eq!(broken(&format!("{pytest}!!!!!!!!!!! stopping after 1 failures !!!!!!!!!!!\n")).len(), 1);
        assert_eq!(broken(&format!("{pytest}FAIL Required test coverage of 80% not reached. Total: 50%\n")).len(), 1);

        let cargo = "     Running unittests src/lib.rs (target/debug/deps/shop-0123abcd)\ntest flaky ... FAILED\ntest result: FAILED. 0 passed; 1 failed\nerror: test failed, to rerun pass `--lib`\n";
        assert!(broken(cargo).is_empty());
        assert_eq!(
            broken(&format!("{cargo}error: could not compile `price` (test \"x\") due to 1 previous error\n")),
            ["`price` (test \"x\") didn't compile"]
        );
        assert_eq!(broken(&format!("{cargo}   Doc-tests shop\ntest src/lib.rs - f (line 3) ... FAILED\n")).len(), 1);
        assert_eq!(
            broken(&format!(
                "{cargo}  process didn't exit successfully: `t/shop-0` (signal: 11, SIGSEGV: invalid memory reference)\n"
            ))
            .len(),
            1
        );
    }

    #[test]
    fn finds_what_a_pytest_command_selects() {
        assert_eq!(
            pytest_selection("uv run pytest -n 4 tests/a.py tests/b/", "").unwrap(),
            vec!["tests/a.py", "tests/b"]
        );
        assert_eq!(pytest_selection("pytest -q", "sub").unwrap(), vec!["sub"]);
        assert_eq!(pytest_selection("cd x && pytest tests/t.py::test_q -v", "").unwrap(), vec!["tests/t.py::test_q"]);
        assert!(pytest_selection("pytest -k slow tests", "").is_none());
        assert!(pytest_selection("pytest -x", "").is_none());
    }

    #[test]
    fn a_test_that_failed_and_passed_on_the_same_code_is_flaky() {
        let run = |at, tree: &str, failed: &[&str], passed: &[&str], selected: Option<Vec<String>>| Run {
            at,
            tree: tree.into(),
            failed: failed.iter().map(|s| s.to_string()).collect(),
            passed: passed.iter().map(|s| s.to_string()).collect(),
            selected,
            ..Default::default()
        };
        let runs = vec![
            run(1, "t1", &["tests/a.py::test_x"], &[], None),
            // Changed code: a pass there says nothing.
            run(2, "t2", &[], &["tests/a.py::test_x"], None),
            // Same code, implied pass: the whole file ran and only test_y failed.
            run(3, "t1", &["tests/a.py::test_y"], &[], Some(vec!["tests/a.py".into()])),
            run(4, "t3", &["m/calc.TestAdd"], &[], None),
            Run { at: 5, tree: "t3".into(), ok_pkgs: vec!["m/calc".into()], ..Default::default() },
        ];
        let f = flaky_in(&runs);
        let ids: Vec<&str> = f.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, vec!["m/calc.TestAdd", "tests/a.py::test_x"]);
        assert_eq!((f[1].fails, f[1].passes), (1, 1));
        assert_eq!(f[1].file(), Some("tests/a.py"));
        assert_eq!((f[0].name(), f[1].name()), ("TestAdd", "test_x"));
    }
}
