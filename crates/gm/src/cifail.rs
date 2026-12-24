//! What a failed CI job's log says, in the lines an agent needs (L8): the failing tests with
//! their assertions and the lines around them, or, when no test failed, the errors that stopped
//! the job. A few hundred lines at most instead of the whole log; the raw log stays one call away.
//!
//! Reads GitHub Actions logs (timestamps, `##[group]`, `##[error]`) and plain ones, with the
//! output of pytest, `go test`, `cargo test`, jest and vitest; anything else by its error lines.

use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct Summary {
    /// The failing tests, as the runner names them.
    pub tests: Vec<String>,
    /// What failed and isn't a test: a package that didn't build, a file that couldn't be loaded.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub broken: Vec<String>,
    /// The lines that say why, grouped by test or by error.
    pub text: String,
    /// Lines in the part of the log that failed, and in the whole log.
    pub step_lines: usize,
    pub log_lines: usize,
}

/// A log without timestamps, colours and GitHub's markers other than errors and step headers.
pub fn clean(log: &str) -> Vec<String> {
    static TS: OnceLock<Regex> = OnceLock::new();
    static ANSI: OnceLock<Regex> = OnceLock::new();
    let ts = TS.get_or_init(|| Regex::new(r"^\u{feff}?\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z ?").unwrap());
    let ansi = ANSI.get_or_init(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]|\x1b\][^\x07]*\x07").unwrap());
    let lines: Vec<String> = log
        .lines()
        .map(|l| ansi.replace_all(&ts.replace(l, ""), "").trim_end().to_string())
        .filter(|l| !l.starts_with("##[debug]"))
        .collect();
    // GitHub opens each step with a group echoing its script, shell and environment: keep only
    // the header, when the group closes before anything else starts.
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        let l = &lines[i];
        if l.starts_with("##[group]Run ") {
            out.push(l.clone());
            let close = lines[i + 1..].iter().position(|x| x.starts_with("##[")).map(|k| i + 1 + k);
            i = match close {
                Some(c) if lines[c].starts_with("##[endgroup]") => c + 1,
                _ => i + 1,
            };
            continue;
        }
        if !l.starts_with("##[endgroup]") {
            out.push(l.clone());
        }
        i += 1;
    }
    out
}

/// The part of the log that failed: from the last step header before the first `##[error]` to that
/// error. The whole log when it has no markers.
fn failed_step(lines: &[String]) -> &[String] {
    let Some(err) = lines.iter().position(|l| l.starts_with("##[error]")) else { return lines };
    // The step's own errors can come before "Process completed": take its last header.
    let start =
        lines[..err].iter().rposition(|l| l.starts_with("##[group]Run ") || l.starts_with("##[group]")).unwrap_or(0);
    // Its errors run on to the last ##[error] before the next step or the job's cleanup.
    let next = lines[err..]
        .iter()
        .position(|l| {
            l.starts_with("##[group]") || l == "Post job cleanup." || l.starts_with("Cleaning up orphan processes")
        })
        .map(|i| err + i)
        .unwrap_or(lines.len());
    &lines[start..next]
}

pub fn summarize(log: &str, max_lines: usize) -> Summary {
    let all = clean(log);
    let step = failed_step(&all);
    let text = step.join("\n");
    let parsed = crate::testruns::parse(&text);
    let mut tests = parsed.failed;
    let mut blocks: Vec<Vec<String>> = Vec::new();
    // What isn't a test comes first: the tests can be flaky, a build error isn't.
    broken_blocks(step, &parsed.broken, &mut blocks);
    pytest_blocks(step, &mut blocks);
    go_blocks(step, &mut blocks);
    cargo_blocks(step, &mut blocks);
    js_blocks(step, &mut tests, &mut blocks);
    if blocks.is_empty() {
        error_blocks(step, &mut blocks);
    }
    // The command that ran, and how it ended.
    let mut out: Vec<String> = Vec::new();
    if let Some(h) = step.first().filter(|l| l.starts_with("##[group]")) {
        out.push(format!("$ {}", h.trim_start_matches("##[group]").trim_start_matches("Run ")));
    }
    let budget = max_lines.saturating_sub(out.len() + 1);
    let mut used = 0;
    let n = blocks.len();
    for (i, b) in blocks.iter().enumerate() {
        if used >= budget {
            out.push(format!("… and {} more", n - i));
            break;
        }
        let room = budget - used;
        out.extend(b.iter().take(room).cloned());
        if b.len() > room {
            out.push("…".into());
        }
        used += b.len().min(room) + 1;
        out.push(String::new());
    }
    if let Some(e) = step.iter().rev().find(|l| l.starts_with("##[error]")) {
        out.push(e.trim_start_matches("##[error]").to_string());
    }
    tests.dedup();
    Summary {
        tests,
        broken: parsed.broken,
        text: out.join("\n").trim().to_string(),
        step_lines: step.len(),
        log_lines: log.lines().count(),
    }
}

/// pytest's FAILURES section: per test, the failing line and its `E` lines.
fn pytest_blocks(step: &[String], blocks: &mut Vec<Vec<String>>) {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    let head = HEAD.get_or_init(|| Regex::new(r"^_{3,} (.+?) _{3,}$").unwrap());
    let Some(start) = step
        .iter()
        .position(|l| l.starts_with('=') && l.contains(" FAILURES ") || l.starts_with('=') && l.contains(" ERRORS "))
    else {
        return;
    };
    let mut cur: Option<Vec<String>> = None;
    let mut body: Vec<&String> = Vec::new();
    let flush = |cur: &mut Option<Vec<String>>, body: &mut Vec<&String>, blocks: &mut Vec<Vec<String>>| {
        if let Some(mut b) = cur.take() {
            // The line that failed (pytest marks it `>`), its E lines, and where it is.
            let first_e = body.iter().position(|l| l.starts_with("E "));
            let mut keep: Vec<String> = Vec::new();
            if let Some(i) = first_e {
                if let Some(gt) = body[..i].iter().rposition(|l| l.starts_with('>')) {
                    keep.push(body[gt].to_string());
                }
                keep.extend(body[i..].iter().filter(|l| l.starts_with("E ")).take(12).map(|l| l.to_string()));
            } else {
                let mut last: Vec<String> =
                    body.iter().rev().filter(|l| !l.trim().is_empty()).take(8).map(|l| l.to_string()).collect();
                last.reverse();
                keep.extend(last);
            }
            if let Some(loc) = body.iter().rev().find(|l| {
                l.contains(".py:") && l.split(':').nth(1).is_some_and(|n| n.trim().chars().all(|c| c.is_ascii_digit()))
            }) {
                keep.push(loc.to_string());
            }
            b.extend(keep);
            blocks.push(b);
        }
        body.clear();
    };
    for l in &step[start + 1..] {
        if l.starts_with('=') && l.ends_with('=') {
            flush(&mut cur, &mut body, blocks);
            if !l.contains(" FAILURES ") && !l.contains(" ERRORS ") {
                break;
            }
            continue;
        }
        if let Some(c) = head.captures(l) {
            flush(&mut cur, &mut body, blocks);
            cur = Some(vec![format!("FAILED {}", &c[1])]);
            continue;
        }
        if cur.is_some() {
            body.push(l);
        }
    }
    flush(&mut cur, &mut body, blocks);
}

/// What stopped a package or a suite: the compiler's lines, or else what is known of it.
fn broken_blocks(step: &[String], broken: &[String], blocks: &mut Vec<Vec<String>>) {
    for what in broken {
        // `# example.com/shop/price [example.com/shop/price.test]`, then go's errors.
        let go = what.strip_suffix(" didn't build").and_then(|pkg| {
            let head = |l: &String| l.strip_prefix("# ").is_some_and(|r| r.split(' ').next() == Some(pkg));
            let i = step.iter().position(head)?;
            let ends =
                |l: &&String| !["# ", "FAIL", "ok  \t", "--- ", "?   \t", "##["].iter().any(|p| l.starts_with(p));
            Some(step[i..].iter().take(1).chain(step[i + 1..].iter().take_while(ends).take(11)).cloned().collect())
        });
        // rustc's errors: each with where it is.
        let rust = what.ends_with(" didn't compile").then(|| {
            let at = |l: &&String| l.starts_with("error[") || l.starts_with("error: ") || l.trim().starts_with("--> ");
            step.iter().filter(at).take(12).cloned().collect::<Vec<_>>()
        });
        blocks.push(go.or(rust).filter(|b: &Vec<String>| !b.is_empty()).unwrap_or_else(|| vec![what.clone()]));
    }
    blocks.dedup();
}

/// `go test`: each `--- FAIL` with the lines the test logged under it, and panics.
fn go_blocks(step: &[String], blocks: &mut Vec<Vec<String>>) {
    let mut i = 0;
    while i < step.len() {
        let t = step[i].trim_start();
        if t.starts_with("--- FAIL: ") && !t[10..].split_whitespace().next().unwrap_or("").contains('/') {
            let mut b = vec![t.to_string()];
            let mut j = i + 1;
            while j < step.len() && (step[j].starts_with("    ") || step[j].starts_with('\t')) && b.len() < 16 {
                b.push(step[j].to_string());
                j += 1;
            }
            blocks.push(b);
            i = j;
            continue;
        }
        if t.starts_with("panic: ") {
            let b: Vec<String> = step[i..].iter().take(14).cloned().collect();
            blocks.push(b);
            i += 14;
            continue;
        }
        i += 1;
    }
}

/// `cargo test`: each failing test's captured output, and where it panicked.
fn cargo_blocks(step: &[String], blocks: &mut Vec<Vec<String>>) {
    let mut i = 0;
    while i < step.len() {
        let t = step[i].trim();
        if t.starts_with("---- ") && t.ends_with(" stdout ----") {
            let mut b = vec![t.to_string()];
            let mut j = i + 1;
            while j < step.len()
                && !step[j].trim().starts_with("---- ")
                && step[j].trim() != "failures:"
                && b.len() < 16
            {
                if !step[j].trim().is_empty() && !step[j].contains("note: run with `RUST_BACKTRACE") {
                    b.push(step[j].to_string());
                }
                j += 1;
            }
            blocks.push(b);
            i = j;
            continue;
        }
        i += 1;
    }
}

/// jest (`● Suite › test`) and vitest (` FAIL  file > test` in "Failed Tests").
fn js_blocks(step: &[String], tests: &mut Vec<String>, blocks: &mut Vec<Vec<String>>) {
    let mut i = 0;
    while i < step.len() {
        let t = step[i].trim_start();
        let jest = t.starts_with("● ") && !t.starts_with("● Console");
        let vitest = t.starts_with("FAIL ") && t.contains(" > ");
        // `● Test suite failed to run`, ` FAIL  src/a.test.ts [ src/a.test.ts ]`: a file, not a test.
        let suite = jest && t.contains("Test suite failed to run")
            || t.starts_with("FAIL ") && t.ends_with(" ]") && t.contains(" [ ");
        if jest || vitest || suite {
            let name = t.trim_start_matches("● ").trim_start_matches("FAIL ").trim().to_string();
            // Already read, with its file, from the runner's output.
            let short = name.replace(" › ", " > ");
            if !suite
                && !tests
                    .iter()
                    .any(|x| x.ends_with(&short) || crate::cireport::test_key(x) == crate::cireport::test_key(&short))
            {
                tests.push(name.clone());
            }
            let mut b = vec![format!("FAILED {name}")];
            let mut j = i + 1;
            let mut frames = 0;
            while j < step.len() {
                let u = step[j].trim_start();
                if u.starts_with("● ")
                    || (u.starts_with("FAIL ") && u.contains(" > "))
                    || u.starts_with("Test Suites:")
                    || u.starts_with("⎯⎯")
                    || u.starts_with("Test Files ")
                {
                    break;
                }
                let frame = u.starts_with("at ") || u.starts_with("❯ ");
                if frame {
                    frames += 1;
                }
                // The message and the first frames in the project; not node_modules.
                if !u.is_empty() && !(frame && (frames > 2 || u.contains("node_modules"))) && b.len() < 18 {
                    b.push(step[j].to_string());
                }
                j += 1;
            }
            blocks.push(b);
            i = j;
            continue;
        }
        i += 1;
    }
}

/// No test failed: the error lines, with two lines before and three after, the last ones first
/// in importance but in their order.
fn error_blocks(step: &[String], blocks: &mut Vec<Vec<String>>) {
    static ERR: OnceLock<Regex> = OnceLock::new();
    let err = ERR.get_or_init(|| {
        Regex::new(r"(?i)\berror\b[\[:(]|\berror TS\d+|^\s*error\b|\bERR!|\bfatal:|^panic:|Traceback \(most recent call last\)|\bFAILED\b|\bfailed to\b|Exception:|\bundefined reference\b|cannot find|not found\b|exited with code [1-9]|No such file").unwrap()
    });
    // Linters and compilers that annotate the run (golangci-lint, eslint, ruff, …) print each error
    // as `##[error]path:line:col: message`: those lines are the errors themselves.
    static AT: OnceLock<Regex> = OnceLock::new();
    let at = AT.get_or_init(|| Regex::new(r"^##\[error\][^\s:]+:\d+(:\d+)?:? ").unwrap());
    let hits: Vec<usize> = step
        .iter()
        .enumerate()
        .filter(|(_, l)| at.is_match(l) || !l.starts_with("##[") && !l.starts_with("[command]") && err.is_match(l))
        .map(|(i, _)| i)
        .collect();
    // The last 12 hits: what stopped the job is usually near its end.
    let hits = &hits[hits.len().saturating_sub(12)..];
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for &h in hits {
        let (a, b) = (h.saturating_sub(2), (h + 4).min(step.len()));
        match ranges.last_mut() {
            Some(r) if a <= r.1 => r.1 = b,
            _ => ranges.push((a, b)),
        }
    }
    if ranges.is_empty() {
        // Nothing looks like an error: a short step whole, else its first and last lines.
        let body: Vec<&String> = step.iter().filter(|l| !l.starts_with("##[")).collect();
        let b: Vec<String> = if body.len() <= 40 {
            body.iter().map(|l| l.to_string()).collect()
        } else {
            body[..5]
                .iter()
                .map(|l| l.to_string())
                .chain(std::iter::once("…".to_string()))
                .chain(body[body.len() - 25..].iter().map(|l| l.to_string()))
                .collect()
        };
        if !b.is_empty() {
            blocks.push(b);
        }
        return;
    }
    for (a, b) in ranges {
        blocks.push(
            step[a..b]
                .iter()
                .filter_map(|l| {
                    if at.is_match(l) {
                        return Some(l.trim_start_matches("##[error]").to_string());
                    }
                    (!l.starts_with("##[") && !l.starts_with("[command]") && l.as_str() != "Post job cleanup.")
                        .then(|| l.clone())
                })
                .collect(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PYTEST: &str = "2026-12-01T10:00:00.0000000Z ##[group]Run actions/checkout@v4
2026-12-01T10:00:01.0000000Z Syncing repository
2026-12-01T10:00:02.0000000Z ##[endgroup]
2026-12-01T10:00:03.0000000Z ##[group]Run pytest -q
2026-12-01T10:00:03.1000000Z \u{1b}[32mpytest -q\u{1b}[0m
2026-12-01T10:00:04.0000000Z ..F.                                                                     [100%]
2026-12-01T10:00:04.0000000Z =================================== FAILURES ===================================
2026-12-01T10:00:04.0000000Z _________________________________ test_total __________________________________
2026-12-01T10:00:04.0000000Z
2026-12-01T10:00:04.0000000Z     def test_total():
2026-12-01T10:00:04.0000000Z         cart = Cart()
2026-12-01T10:00:04.0000000Z >       assert cart.total() == 10
2026-12-01T10:00:04.0000000Z E       assert 0 == 10
2026-12-01T10:00:04.0000000Z E        +  where 0 = <bound method Cart.total>()
2026-12-01T10:00:04.0000000Z
2026-12-01T10:00:04.0000000Z tests/test_cart.py:12: AssertionError
2026-12-01T10:00:04.0000000Z =========================== short test summary info ============================
2026-12-01T10:00:04.0000000Z FAILED tests/test_cart.py::test_total - assert 0 == 10
2026-12-01T10:00:04.0000000Z 1 failed, 3 passed in 0.05s
2026-12-01T10:00:05.0000000Z ##[error]Process completed with exit code 1.
2026-12-01T10:00:06.0000000Z ##[group]Run actions/upload-artifact@v4
2026-12-01T10:00:06.0000000Z uploading
";

    #[test]
    fn pytest_failures_with_their_assertions() {
        let s = summarize(PYTEST, 150);
        assert_eq!(s.tests, vec!["tests/test_cart.py::test_total"]);
        assert_eq!(
            s.text,
            "$ pytest -q\nFAILED test_total\n>       assert cart.total() == 10\nE       assert 0 == 10\nE        +  where 0 = <bound method Cart.total>()\ntests/test_cart.py:12: AssertionError\n\nProcess completed with exit code 1."
        );
        assert!(s.step_lines < s.log_lines);
        // The step's echo of its script, shell and environment isn't output.
        let echo = "##[group]Run ruff check .\nruff check .\nshell: /usr/bin/bash -e {0}\nenv:\n  PY: 3.12\n##[endgroup]\nF402 shadowed import\n##[error]Process completed with exit code 1.\n";
        assert_eq!(
            summarize(echo, 50).text,
            "$ ruff check .\nF402 shadowed import\n\nProcess completed with exit code 1."
        );
    }

    #[test]
    fn go_cargo_and_js_failures() {
        let go = "##[group]Run go test ./...\n--- FAIL: TestAdd (0.00s)\n    calc_test.go:9: Add(1, 2) = 4, want 3\nFAIL\nFAIL\texample.com/m/calc\t0.01s\n##[error]Process completed with exit code 1.\n";
        let s = summarize(go, 150);
        assert_eq!(s.tests, vec!["example.com/m/calc.TestAdd"]);
        assert!(s.text.contains("--- FAIL: TestAdd (0.00s)\n    calc_test.go:9: Add(1, 2) = 4, want 3"), "{}", s.text);

        let cargo = "running 2 tests\ntest calc::adds ... FAILED\ntest calc::subs ... ok\n\nfailures:\n\n---- calc::adds stdout ----\n\nthread 'calc::adds' panicked at src/calc.rs:9:5:\nassertion `left == right` failed\n  left: 4\n right: 3\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\nfailures:\n    calc::adds\n\ntest result: FAILED. 1 passed; 1 failed\n";
        let s = summarize(cargo, 150);
        assert_eq!(s.tests, vec!["calc::adds"]);
        assert!(
            s.text.contains("panicked at src/calc.rs:9:5:\nassertion `left == right` failed\n  left: 4\n right: 3"),
            "{}",
            s.text
        );
        assert!(!s.text.contains("RUST_BACKTRACE"));

        let jest = "FAIL src/cart.test.ts\n  ● Cart › totals items\n\n    expect(received).toBe(expected) // Object.is equality\n\n    Expected: 10\n    Received: 0\n\n      at Object.<anonymous> (src/cart.test.ts:8:27)\n      at Promise.then.completed (node_modules/jest-circus/build/utils.js:298:28)\n\nTest Suites: 1 failed, 1 total\n";
        let s = summarize(jest, 150);
        assert_eq!(s.tests, vec!["src/cart.test.ts > Cart > totals items"]);
        assert!(
            s.text.contains("Expected: 10")
                && s.text.contains("src/cart.test.ts:8:27")
                && !s.text.contains("node_modules"),
            "{}",
            s.text
        );
    }

    #[test]
    fn a_build_error_is_shown_before_the_failing_tests() {
        let go = "##[group]Run go test ./...\n# shop/price [shop/price.test]\nprice/price_test.go:6:11: not enough arguments in call to Total\n\thave (number)\n--- FAIL: TestFlaky (0.00s)\n    cart_test.go:3: x\nFAIL\nFAIL\tshop/cart\t0.1s\nFAIL\tshop/price [build failed]\nFAIL\n##[error]Process completed with exit code 1.\n";
        let s = summarize(go, 150);
        assert_eq!((s.tests, s.broken), (vec!["shop/cart.TestFlaky".into()], vec!["shop/price didn't build".into()]));
        assert!(
            s.text.starts_with("$ go test ./...\n# shop/price [shop/price.test]\nprice/price_test.go:6:11: not enough arguments in call to Total\n\thave (number)\n\n--- FAIL: TestFlaky"),
            "{}",
            s.text
        );
        let jest = "FAIL src/a.test.js\n  ● math › flaky\n\n    expect(x)\n\nFAIL src/price.test.js\n  ● Test suite failed to run\n\n    Cannot find module './price'\n\nTest Suites: 2 failed, 2 total\n";
        let s = summarize(jest, 150);
        assert_eq!(s.tests, ["src/a.test.js > math > flaky"]);
        assert!(
            s.text.starts_with("src/price.test.js couldn't be run") && s.text.contains("Cannot find module"),
            "{}",
            s.text
        );
    }

    #[test]
    fn build_errors_when_no_test_failed() {
        let tsc = "##[group]Run pnpm build\n> tsc -p .\nsrc/cart.ts(10,5): error TS2322: Type 'string' is not assignable to type 'number'.\n\n Found 1 error.\n ELIFECYCLE  Command failed with exit code 2.\n##[error]Process completed with exit code 2.\n";
        let s = summarize(tsc, 150);
        assert!(s.tests.is_empty());
        assert!(s.text.starts_with("$ pnpm build\n> tsc -p .\nsrc/cart.ts(10,5): error TS2322"), "{}", s.text);
        assert!(s.text.ends_with("Process completed with exit code 2."));
        // Long output stays within the budget.
        let many: String = (0..500).map(|i| format!("src/f{i}.ts(1,1): error TS1: bad\n")).collect();
        let s = summarize(&format!("##[group]Run tsc\n{many}##[error]Process completed with exit code 2.\n"), 40);
        assert!(s.text.lines().count() <= 42, "{}", s.text.lines().count());
    }

    #[test]
    fn annotated_lint_errors_keep_their_location() {
        // golangci-lint on GitHub Actions: each issue is an `##[error]path:line:col:` annotation,
        // then the code and a caret.
        let log = "##[group]Run golangci-lint\nRunning [golangci-lint run] in [/w] ...\n##[error]pkg/server.go:672:27: embedlit: embedded field type can be removed (modernize)\n\t\tw = &wrapper{Inner: Inner{W: w}}\n\t\t        ^\n##[error]pkg/addr.go:82:14: stringscut: strings.LastIndex can be simplified (modernize)\n\t\tindex := strings.LastIndex(a, \":\")\n\t\t         ^\n2 issues:\n* modernize: 2\n##[error]issues found\n##[group]Run actions/cache/save\n";
        let s = summarize(log, 150);
        assert!(s.text.contains("pkg/server.go:672:27: embedlit"), "{}", s.text);
        assert!(s.text.contains("pkg/addr.go:82:14: stringscut"), "{}", s.text);
        assert!(!s.text.contains("##[error]"), "{}", s.text);
    }
}
