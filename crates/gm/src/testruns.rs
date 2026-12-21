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

static ANSI: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());
/// A trailing duration: ` 3ms`, ` 1.2s`, ` (5 ms)`.
static JS_TIME: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\s+\(?\d+(\.\d+)?\s?m?s\)?$").unwrap());

/// Runs kept: the newest, by line.
const KEEP_RUNS: usize = 2000;

/// One run of tests, as recorded.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Run {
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

// ---- reading output ----

/// Read a run's output (stdout and stderr together).
pub fn parse(output: &str) -> Parsed {
    let mut p = Parsed::default();
    let mut go_pending: Vec<(String, bool)> = Vec::new();
    let mut cargo_bin = String::new();
    let mut in_doctests = false;
    let mut js_current: Option<String> = None;
    for raw in output.lines() {
        let clean = ANSI.replace_all(raw, "");
        let line = clean.trim_end();
        let t = line.trim_start();
        if js_line(t, &mut js_current, &mut p) {
            continue;
        }
        // go test -json
        if t.starts_with("{\"")
            && t.contains("\"Action\"")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(t)
        {
            let (act, pkg, test) =
                (v["Action"].as_str().unwrap_or(""), v["Package"].as_str().unwrap_or(""), v["Test"].as_str());
            p.runner = "go";
            match (act, test) {
                ("pass", Some(tn)) if !tn.contains('/') => p.passed.push(format!("{pkg}.{tn}")),
                ("fail", Some(tn)) if !tn.contains('/') => p.failed.push(format!("{pkg}.{tn}")),
                ("pass" | "fail", None) => p.complete = true,
                _ => {}
            }
            continue;
        }
        // pytest
        if let Some(rest) = t.strip_prefix("rootdir: ") {
            p.rootdir = Some(rest.split(',').next().unwrap_or(rest).trim().to_string());
            continue;
        }
        if let Some((id, pass)) = pytest_line(t) {
            p.runner = "pytest";
            if pass {
                p.passed.push(id);
            } else {
                p.failed.push(id);
            }
            continue;
        }
        if pytest_summary(t) {
            p.runner = "pytest";
            p.complete = true;
            continue;
        }
        // go test
        if let Some(rest) = t.strip_prefix("--- FAIL: ").or_else(|| t.strip_prefix("--- PASS: ")) {
            let name = rest.split_whitespace().next().unwrap_or("");
            if !name.contains('/') && !name.is_empty() {
                go_pending.push((name.to_string(), t.starts_with("--- PASS")));
            }
            continue;
        }
        let go_pkg = |s: &str| s.split('\t').nth(1).map(|x| x.trim().to_string()).filter(|x| !x.is_empty());
        if line.starts_with("ok  \t") || line.starts_with("FAIL\t") {
            if let Some(pkg) = go_pkg(line) {
                p.runner = "go";
                p.complete = true;
                for (n, pass) in go_pending.drain(..) {
                    if pass { p.passed.push(format!("{pkg}.{n}")) } else { p.failed.push(format!("{pkg}.{n}")) }
                }
                if line.starts_with("ok") {
                    p.ok_pkgs.push(pkg);
                }
            }
            continue;
        }
        // cargo test
        if let Some(rest) = t.strip_prefix("Running ") {
            // "Running unittests src/lib.rs (target/debug/deps/gm-0123abcd)", on Windows
            // "Running tests\main.rs (target\ci\deps\tests-0123abcd.exe)".
            if let Some(b) =
                rest.rsplit(['/', '\\']).next().and_then(|x| x.strip_suffix(')')).map(|x| x.trim_end_matches(".exe"))
            {
                cargo_bin = b.rsplit_once('-').map(|(n, _)| n.to_string()).unwrap_or_else(|| b.to_string());
                in_doctests = false;
            }
            continue;
        }
        if t.starts_with("Doc-tests ") {
            in_doctests = true;
            continue;
        }
        if let Some(rest) = t.strip_prefix("test ") {
            if let Some((name, result)) = rest.rsplit_once(" ... ") {
                if in_doctests || name.contains(' ') {
                    continue;
                }
                let id = if cargo_bin.is_empty() { name.to_string() } else { format!("{cargo_bin}::{name}") };
                match result.trim() {
                    "ok" => p.passed.push(id),
                    "FAILED" => p.failed.push(id),
                    _ => continue,
                }
                p.runner = "cargo";
            }
            continue;
        }
        if t.starts_with("test result: ") {
            p.complete = true;
        }
    }
    for v in [&mut p.failed, &mut p.passed, &mut p.ok_pkgs] {
        let mut seen = HashSet::new();
        v.retain(|x| seen.insert(x.clone()));
        // vitest names a test `file > name` under its file and `file > suite > name` in its
        // summary: keep the longer.
        let all = v.clone();
        v.retain(|x| match x.split_once(" > ") {
            Some((file, name)) if js_file(file) && !name.contains(" > ") => !all.iter().any(|y| {
                y.len() > x.len() && y.starts_with(&format!("{file} > ")) && y.ends_with(&format!(" > {name}"))
            }),
            _ => true,
        });
    }
    // A test both failed and passed in one run: retried by a plugin; count the failure.
    let failed: HashSet<String> = p.failed.iter().cloned().collect();
    p.passed.retain(|x| !failed.contains(x));
    p
}

/// A JS/TS file a test runner runs.
fn js_file(f: &str) -> bool {
    [".js", ".ts", ".jsx", ".tsx", ".mjs", ".cjs", ".mts", ".cts"].iter().any(|e| f.ends_with(e)) && !f.contains(' ')
}

/// vitest and jest lines. `current` is the file whose tests are being listed.
fn js_line(t: &str, current: &mut Option<String>, p: &mut Parsed) -> bool {
    // vitest workspaces prefix a project: `|unit| src/a.test.ts`.
    // or with a plain label: `build  playground/a.spec.ts`.
    let unproject = |s: &str| -> String {
        let s = s.trim();
        if let Some((_, rest)) = s.strip_prefix('|').and_then(|r| r.split_once("| ")) {
            return rest.trim().to_string();
        }
        match s.split_once("  ") {
            Some((label, rest))
                if !label.contains('/') && rest.trim_start().split([' ', ':']).next().is_some_and(js_file) =>
            {
                rest.trim_start().to_string()
            }
            _ => s.to_string(),
        }
    };
    let untime = |s: &str| JS_TIME.replace(s.trim(), "").trim().to_string();
    // vitest file lines: `✓ src/a.test.ts (3 tests) 5ms`, `❯ src/b.test.ts (2 tests | 1 failed) 7ms`.
    for (mark, ok) in [("✓ ", true), ("❯ ", false), ("× ", false)] {
        if let Some(rest) = t.strip_prefix(mark) {
            let rest = unproject(rest);
            if let Some((path, counts)) = rest.split_once(" (")
                && js_file(path)
                && counts.starts_with(|c: char| c.is_ascii_digit())
                && counts.contains("test")
            {
                p.runner = "vitest";
                *current = Some(path.to_string());
                if ok && !counts.contains("failed") {
                    p.ok_pkgs.push(path.to_string());
                }
                return true;
            }
            // A test under the current file: `× suite > name 3ms` (or `✓ …` when verbose).
            if p.runner == "vitest"
                && mark != "❯ "
                && let Some(f) = current.as_ref()
            {
                let id = format!("{f} > {}", untime(&rest));
                if ok {
                    p.passed.push(id)
                } else {
                    p.failed.push(id)
                }
                return true;
            }
        }
    }
    // jest: `✕ name (2 ms)` under a describe: the name alone isn't an id; `●` lines give it.
    // `FAIL  src/b.test.ts > suite > name` (vitest), `FAIL src/b.test.js` / `PASS src/a.test.js (5 s)` (jest).
    for (word, ok) in [("FAIL ", false), ("PASS ", true)] {
        if let Some(rest) = t.strip_prefix(word) {
            let rest = unproject(rest);
            if let Some((file, _)) = rest.split_once(" > ")
                && js_file(file)
                && !ok
            {
                p.runner = "vitest";
                p.failed.push(untime(&rest));
                return true;
            }
            let path = rest.split(" (").next().unwrap_or(&rest).trim();
            if js_file(path) {
                if p.runner != "vitest" {
                    p.runner = "jest";
                }
                *current = Some(path.to_string());
                if ok {
                    p.ok_pkgs.push(path.to_string());
                }
                return true;
            }
        }
    }
    if let Some(name) = t.strip_prefix("● ")
        && p.runner == "jest"
        && !name.starts_with("Test suite failed to run")
        && !name.starts_with("Console")
        && let Some(f) = current.as_ref()
    {
        p.failed.push(format!("{f} > {}", name.trim().replace(" › ", " > ")));
        return true;
    }
    // Summaries: vitest `Test Files  1 failed | 1 passed (2)`, jest `Tests:       1 failed, 4 passed, 5 total`.
    let vitest_summary =
        t.starts_with("Test Files ") && t.ends_with(')') && (t.contains("passed") || t.contains("failed"));
    let jest_summary = t.starts_with("Tests:") && t.ends_with("total");
    if vitest_summary || jest_summary {
        p.complete = true;
        if p.runner.is_empty() || p.runner == "jest" {
            p.runner = if jest_summary { "jest" } else { "vitest" };
        }
        return true;
    }
    false
}

/// A vitest or jest command that picks tests by name (`-t`), so a passing file doesn't say each of
/// its tests passed.
fn js_filtered(cmd: &str) -> bool {
    cmd.split_whitespace()
        .any(|w| w == "-t" || w.starts_with("--testNamePattern") || w.starts_with("--grep") || w.starts_with("-t="))
}

/// What a vitest or jest command narrows its files to: the filters it names (substrings of a
/// path), or None for every file.
pub fn js_selection(cmd: &str) -> Option<Vec<String>> {
    const TAKES: &[&str] = &[
        "-t",
        "-c",
        "--config",
        "--project",
        "--reporter",
        "--root",
        "-r",
        "--dir",
        "--environment",
        "--shard",
        "--maxWorkers",
        "--testTimeout",
        "--testNamePattern",
        "--outputFile",
        "--pool",
        "--mode",
    ];
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let start = words.iter().position(|w| w.ends_with("vitest") || w.ends_with("jest"))?;
    let mut out = Vec::new();
    let mut skip = false;
    for w in &words[start + 1..] {
        if skip {
            skip = false;
            continue;
        }
        if matches!(*w, "&&" | "||" | ";" | "|") {
            break;
        }
        if w.starts_with('-') {
            skip = TAKES.contains(w);
            continue;
        }
        if matches!(*w, "run" | "watch" | "dev" | "related") {
            continue;
        }
        out.push(w.trim_matches(|c| c == '"' || c == '\'').to_string());
    }
    (!out.is_empty()).then_some(out)
}

/// pytest's last line: `==== 1 failed, 2 passed in 0.12s ====`, or `2 passed in 0.01s` with -q.
fn pytest_summary(t: &str) -> bool {
    let s = t.trim_matches(|c| c == '=' || c == ' ');
    let Some((counts, time)) = s.rsplit_once(" in ") else { return false };
    let time = time.split(" (").next().unwrap_or(time);
    time.ends_with('s')
        && time.trim_end_matches('s').replace(['.', ':'], "").chars().all(|c| c.is_ascii_digit())
        && counts.split(", ").all(|c| {
            c.split_once(' ').is_some_and(|(n, w)| {
                n.chars().all(|d| d.is_ascii_digit())
                    && matches!(
                        w,
                        "passed"
                            | "failed"
                            | "error"
                            | "errors"
                            | "skipped"
                            | "deselected"
                            | "xfailed"
                            | "xpassed"
                            | "warning"
                            | "warnings"
                            | "rerun"
                    )
            })
        })
}

/// A pytest result line: `tests/a.py::test_x PASSED [ 50%]`, `PASSED tests/a.py::test_x`,
/// `FAILED tests/a.py::test_x - AssertionError`, `[gw0] [ 50%] PASSED tests/a.py::test_x`.
fn pytest_line(t: &str) -> Option<(String, bool)> {
    let word = |w: &str| match w {
        "PASSED" => Some(true),
        "FAILED" | "ERROR" => Some(false),
        _ => None,
    };
    let id_of = |s: &str| -> Option<String> {
        let s = s.trim();
        let i = s.find(".py::")?;
        // The id runs to the end of its parameters, or the first space outside them.
        let mut depth = 0;
        let mut end = s.len();
        for (j, c) in s.char_indices().skip(i) {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                ' ' if depth <= 0 => {
                    end = j;
                    break;
                }
                _ => {}
            }
        }
        let id = &s[..end];
        (!id.contains(' ') || id.contains('[')).then(|| id.to_string())
    };
    // "<id> PASSED …"
    if let Some(i) = t.find(".py::") {
        let head = &t[..i];
        if !head.contains(' ') {
            let id = id_of(t)?;
            let after = t[id.len()..].trim_start();
            let w = after.split_whitespace().next()?;
            return word(w).map(|pass| (id, pass));
        }
    }
    // "[gw0] [ 50%] PASSED <id>", "PASSED <id>", "FAILED <id> - msg"
    let mut s = t;
    while s.starts_with('[') {
        s = s.find(']').map(|i| s[i + 1..].trim_start())?;
    }
    let (w, rest) = s.split_once(' ')?;
    let pass = word(w)?;
    Some((id_of(rest)?, pass))
}

/// What a pytest command line selects, repo-relative, when nothing filters it: None for `-k`,
/// `-m`, `--lf`, `--deselect`, `-x`, `--maxfail`, `--sw` and the like.
pub fn pytest_selection(cmd: &str, cwd_rel: &str) -> Option<Vec<String>> {
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let at = words.iter().position(|w| w.rsplit('/').next().is_some_and(|b| b == "pytest" || b == "py.test"))?;
    // One pytest among other commands: its own words run to the next separator.
    let mut sel = Vec::new();
    let mut it = words[at + 1..].iter().take_while(|w| !matches!(**w, "|" | "&&" | "||" | ";"));
    while let Some(w) = it.next() {
        let w = w.trim_matches(|c| c == '"' || c == '\'');
        let base = w.split('=').next().unwrap_or(w);
        match base {
            "-k" | "-m" | "--lf" | "--last-failed" | "--deselect" | "-x" | "--exitfirst" | "--maxfail" | "--sw"
            | "--stepwise" | "--sw-skip" | "--co" | "--collect-only" | "--ignore" | "--ignore-glob" => return None,
            _ if w.starts_with("-k") || w.starts_with("-m") && w.len() > 2 => return None,
            // Options that take a value as the next word.
            "-p" | "-c" | "-o" | "-n" | "-W" | "--rootdir" | "--tb" | "--junitxml" | "--junit-xml" | "--cov"
            | "--cov-report" | "--durations" | "--timeout" | "-r" | "--basetemp" | "--confcutdir" | "--dist"
            | "--log-level" | "--color" | "--import-mode" => {
                if !w.contains('=') {
                    it.next();
                }
            }
            _ if w.starts_with('-') => {}
            _ => {
                let p = if cwd_rel.is_empty() { w.to_string() } else { format!("{cwd_rel}/{w}") };
                sel.push(p.trim_start_matches("./").trim_end_matches('/').to_string());
            }
        }
    }
    if sel.is_empty() {
        sel.push(cwd_rel.to_string());
    }
    Some(sel)
}

fn go_filtered(cmd: &str) -> bool {
    cmd.split_whitespace()
        .any(|w| w == "-run" || w.starts_with("-run=") || w == "-skip" || w.starts_with("-skip=") || w == "-failfast")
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

/// A number followed by a word, as summaries count tests: `5 passed`, `1 failed`.
static COUNTED: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"(\d+) (passed|failed|errors?|xfailed|xpassed)\b").unwrap());
/// A duration: `1.23s`, `1.234 s`, `850ms`, `0:01:02`.
static SECS: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"(\d+(?:\.\d+)?)\s?(ms|s)\b").unwrap());

fn secs_in(t: &str) -> Option<f64> {
    let c = SECS.captures(t)?;
    let n: f64 = c[1].parse().ok()?;
    Some(if &c[2] == "ms" { n / 1000.0 } else { n })
}

fn counted(t: &str) -> usize {
    COUNTED.captures_iter(t).filter_map(|c| c[1].parse::<usize>().ok()).sum()
}

/// How long a run's tests took and how many ran, from the summaries pytest, cargo test, vitest and
/// jest print (cargo's binaries add up). None for what the output doesn't say.
pub fn timing(output: &str) -> (Option<f64>, Option<usize>) {
    let (mut secs, mut cases) = (None::<f64>, None::<usize>);
    let mut add = |s: Option<f64>, n: Option<usize>| {
        if let Some(s) = s {
            secs = Some(secs.unwrap_or(0.0) + s);
        }
        if let Some(n) = n {
            cases = Some(cases.unwrap_or(0) + n);
        }
    };
    for raw in output.lines() {
        let clean = ANSI.replace_all(raw, "");
        let t = clean.trim();
        if let Some(rest) = t.strip_prefix("test result: ") {
            // cargo: `test result: ok. 6 passed; 0 failed; …; finished in 0.03s`
            let n = counted(rest);
            add(rest.rsplit_once("finished in ").and_then(|(_, x)| secs_in(x)), Some(n));
        } else if pytest_summary(t) {
            let s = t.trim_matches(|c| c == '=' || c == ' ');
            if let Some((counts, time)) = s.rsplit_once(" in ") {
                add(secs_in(time), Some(counted(counts)));
            }
        } else if let Some(rest) = t.strip_prefix("Tests:") {
            // jest: `Tests:       1 failed, 5 passed, 6 total`
            add(None, Some(counted(rest)));
        } else if let Some(rest) = t.strip_prefix("Time:") {
            add(secs_in(rest), None);
        } else if let Some(rest) = t.strip_prefix("Tests ").filter(|r| r.contains(" passed") || r.contains(" failed")) {
            // vitest: `Tests  5 passed (5)`
            add(None, Some(counted(rest.split(" (").next().unwrap_or(rest))));
        } else if let Some(rest) = t.strip_prefix("Duration ") {
            add(secs_in(rest), None);
        }
    }
    (secs, cases)
}

/// Seconds per test, from the recorded runs that said both how long they took and how many tests
/// ran (the newest 30): their total time over their total tests, so long runs weigh most. With how
/// many runs that is.
pub fn per_test_secs(root: &Path) -> Option<(f64, usize)> {
    let timed: Vec<(f64, usize)> = runs(root)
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

pub fn runs(root: &Path) -> Vec<Run> {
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
    /// Tests that passed in this run after failing in the run before it on this same code: the
    /// failure that may still be being fixed was chance.
    pub flaky_passed: Vec<Flaky>,
}

/// Record a run of `cmd` in `cwd` (inside `root`) that printed `output`. Nothing is kept when the
/// output says nothing about any test.
pub fn record(root: &Path, cwd: &Path, cmd: &str, output: &str, source: &str) -> Recorded {
    let p = parse(output);
    if !says_something(&p) {
        return Recorded::default();
    }
    let Some((tree, head)) = tree_id(root) else { return Recorded::default() };
    keep(Ran { store: root, code: root, tree, head }, cwd, cmd, output, p, source)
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
    keep(at, cwd, cmd, output, p, source)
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

fn keep(at: Ran, cwd: &Path, cmd: &str, output: &str, p: Parsed, source: &str) -> Recorded {
    let pytest_finished = p.runner == "pytest" && p.complete;
    let canon = at.code.canonicalize().unwrap_or_else(|_| at.code.to_path_buf());
    let rel_of = |abs: &Path| -> String {
        let a = abs.canonicalize().unwrap_or_else(|_| abs.to_path_buf());
        a.strip_prefix(&canon).map(|x| x.to_string_lossy().to_string()).unwrap_or_default()
    };
    let cwd_rel = rel_of(cwd);
    // pytest ids are relative to its rootdir: make them repo-relative.
    let js = matches!(p.runner, "vitest" | "jest");
    let base = if p.runner == "pytest" {
        p.rootdir.as_ref().map(|r| rel_of(Path::new(r))).unwrap_or_else(|| cwd_rel.clone())
    } else if js {
        cwd_rel.clone()
    } else {
        String::new()
    };
    let fix = |id: &String| if base.is_empty() { id.clone() } else { format!("{base}/{id}") };
    let selected = if pytest_finished { pytest_selection(cmd, &cwd_rel) } else { None };
    if p.failed.is_empty() && p.passed.is_empty() && selected.is_none() && p.ok_pkgs.is_empty() {
        return Recorded::default();
    }
    let failed: Vec<String> = p.failed.iter().map(fix).collect();
    let environment =
        crate::failures::environment(at.code, output, &p.failed).into_iter().map(|(id, why)| (fix(&id), why)).collect();
    let run = Run {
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
    } else if let Ok(line) = serde_json::to_string(&run) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) {
            let _ = writeln!(f, "{line}");
        }
    }
    let flaky = flaky_in(&all);
    let before = all.iter().rev().skip(1).find(|r| r.tree == run.tree);
    let passed_now: Vec<Flaky> = flaky
        .iter()
        .filter(|f| passed_in(&run, &f.id) && before.is_some_and(|b| b.failed.contains(&f.id)))
        .cloned()
        .collect();
    Recorded { flaky_passed: passed_now, run: Some(run) }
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
