//! Reading a test run's output: which tests passed and failed, as pytest, `go test` (plain or
//! `-json`), `cargo test`, vitest and jest print them, which tests a command selected, and how
//! long the run took.

use std::collections::HashSet;

use super::Parsed;

static ANSI: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").unwrap());
/// A trailing duration: ` 3ms`, ` 1.2s`, ` (5 ms)`.
static JS_TIME: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\s+\(?\d+(\.\d+)?\s?m?s\)?$").unwrap());

/// Read a run's output (stdout and stderr together).
pub fn parse(output: &str) -> Parsed {
    let mut p = Parsed::default();
    let mut go_pending: Vec<(String, bool)> = Vec::new();
    let mut cargo_bin = String::new();
    let mut in_doctests = false;
    let mut js_current: Option<String> = None;
    let mut js_failed: Vec<String> = Vec::new();
    let mut panicked = false;
    for raw in output.lines() {
        let clean = ANSI.replace_all(raw, "");
        let line = clean.trim_end();
        let t = line.trim_start();
        if let Some(what) = broken(t, &p) {
            p.broken.push(what);
        }
        if let Some(f) = js_failed_file(t) {
            js_failed.push(f);
        }
        panicked |= line.starts_with("panic: ");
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
                ("pass" | "fail", None) => {
                    p.complete = true;
                    if act == "fail" && !p.failed.iter().any(|t| in_package(t, pkg)) {
                        p.broken.push(match v.get("FailedBuild") {
                            Some(_) => format!("{pkg} didn't build"),
                            None => format!("{pkg} failed outside its tests"),
                        });
                    }
                }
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
                if line.starts_with("FAIL") {
                    let test = go_pending.iter().any(|(_, pass)| !pass);
                    if line.contains(" failed]") {
                        p.broken.push(format!("{} didn't build", pkg.split(" [").next().unwrap_or(&pkg)));
                    } else if panicked {
                        p.broken.push(format!("{pkg} panicked, and the tests after that didn't run"));
                    } else if !test {
                        p.broken.push(format!("{pkg} failed outside its tests"));
                    }
                }
                panicked = false;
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
                    // Not kept as a test: its name has a line number, which moves.
                    if result.trim() == "FAILED" {
                        p.broken.push(format!("the doc test {name}"));
                    }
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
    // A JS file that failed with no failed test in it couldn't be loaded.
    for f in js_failed {
        if !p.failed.iter().any(|t| t.starts_with(&format!("{f} > "))) {
            p.broken.push(format!("{f} couldn't be run"));
        }
    }
    let mut seen = HashSet::new();
    p.broken.retain(|x| seen.insert(x.clone()));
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

/// Whether a Go test id (`path/pkg.TestX`) is of `pkg`.
fn in_package(id: &str, pkg: &str) -> bool {
    id.strip_prefix(pkg).is_some_and(|r| r.starts_with('.') && !r[1..].contains(['.', '/']))
}

/// What a line says failed that no test's result says.
fn broken(t: &str, p: &Parsed) -> Option<String> {
    static COLLECT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^ERROR (\S+\.py)(?: - (.*))?$").unwrap());
    static STOPPED: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^!{5,} (.+?) !{5,}$").unwrap());
    static COVERAGE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"^(?:FAIL Required test coverage of .+ not reached|ERROR: Coverage (?:failure: |for )|(?:Jest: )?.*coverage threshold for .+ not met)",
        )
        .unwrap()
    });
    // pytest: a file it couldn't import, and a run that ended early.
    if let Some(c) = COLLECT.captures(t) {
        let why = c.get(2).map(|w| format!(" ({})", w.as_str())).unwrap_or_default();
        return Some(format!("{} couldn't be collected{why}", &c[1]));
    }
    if let Some(c) = STOPPED.captures(t) {
        return Some(format!("pytest: {}", &c[1]));
    }
    if t.starts_with("INTERNALERROR> ") {
        return Some("pytest itself failed".into());
    }
    if COVERAGE.is_match(t) {
        return Some(t.to_string());
    }
    // vitest: an error no test caught fails the run.
    if p.runner == "vitest" && t.starts_with("Errors ") && t.trim_end_matches('s').ends_with(" error") {
        return Some("vitest: errors outside the tests".into());
    }
    // cargo: a test program that didn't compile, or that a signal ended.
    if let Some(rest) = t.strip_prefix("error: could not compile ") {
        return Some(format!("{} didn't compile", rest.split(" due to").next().unwrap_or(rest)));
    }
    if t.starts_with("process didn't exit successfully: ") && t.contains("(signal: ") {
        return Some("a test program crashed, and the tests after that didn't run".into());
    }
    None
}

/// `FAIL src/a.test.ts` (jest), ` FAIL  src/a.test.ts [ src/a.test.ts ]` (vitest): the file.
fn js_failed_file(t: &str) -> Option<String> {
    let rest = unproject(t.strip_prefix("FAIL ")?);
    let path = rest.split(" (").next().unwrap_or(&rest).split(" [").next().unwrap_or("").trim();
    js_file(path).then(|| path.to_string())
}

/// A JS/TS file a test runner runs.
pub(super) fn js_file(f: &str) -> bool {
    [".js", ".ts", ".jsx", ".tsx", ".mjs", ".cjs", ".mts", ".cts"].iter().any(|e| f.ends_with(e)) && !f.contains(' ')
}

/// A vitest line without its workspace project: `|unit| src/a.test.ts`, or with a plain label,
/// `build  playground/a.spec.ts`.
fn unproject(s: &str) -> String {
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
}

/// vitest and jest lines. `current` is the file whose tests are being listed.
fn js_line(t: &str, current: &mut Option<String>, p: &mut Parsed) -> bool {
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
pub(super) fn js_filtered(cmd: &str) -> bool {
    cmd.split_whitespace()
        .any(|w| w == "-t" || w.starts_with("--testNamePattern") || w.starts_with("--grep") || w.starts_with("-t="))
}

/// What a vitest or jest command narrows its files to: the filters it names (substrings of a
/// path), or None for every file.
#[cfg(test)]
pub fn js_selection(cmd: &str) -> Option<Vec<String>> {
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let start = words.iter().position(|w| w.ends_with("vitest") || w.ends_with("jest"))?;
    js_files(&words[start + 1..])
}

/// [`js_selection`], from the runner's arguments.
pub fn js_files(args: &[&str]) -> Option<Vec<String>> {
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
    let mut out = Vec::new();
    let mut skip = false;
    for w in args {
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

pub(super) fn go_filtered(cmd: &str) -> bool {
    cmd.split_whitespace()
        .any(|w| w == "-run" || w.starts_with("-run=") || w == "-skip" || w.starts_with("-skip=") || w == "-failfast")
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
