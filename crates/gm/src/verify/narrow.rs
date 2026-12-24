//! Test steps narrowed to the tests the change reaches: pytest, go test, cargo test and nextest,
//! vitest and jest, tox and nox.

use std::collections::BTreeSet;
use std::path::Path;

use super::classify::{compound, lines};
use super::{Sel, Step};

/// Byte spans of a command's words, quotes kept: `a "b c" d` → three.
fn words(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let (mut start, mut quote) = (None::<usize>, None::<char>);
    for (i, ch) in s.char_indices() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"') => {
                quote = Some(ch);
                start.get_or_insert(i);
            }
            (None, c) if c.is_whitespace() => {
                if let Some(a) = start.take() {
                    out.push((a, i));
                }
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(a) = start {
        out.push((a, s.len()));
    }
    out
}

impl Sel {
    /// The tests, crates and packages a change reaches.
    pub(super) fn of(report: &crate::impact::ImpactReport, root: &Path, all: bool) -> Sel {
        let files = report.runnable_tests(root);
        let cargo = report.packages.iter().filter(|p| p.kind == "cargo" && p.changed + p.impacted > 0);
        Sel {
            all,
            full: report.full_suite.clone(),
            nothing: files.is_empty()
                && report.full_suite.is_none()
                && report.uncovered.is_empty()
                && report.unfollowed.is_empty(),
            unfollowed: !report.unfollowed.is_empty(),
            total: report.tests_total,
            crates: cargo.filter_map(|p| p.name.clone()).collect(),
            go: report.go_packages.clone(),
            files,
        }
    }
}

enum Narrow {
    Keep(Option<String>),
    To(String, String),
    Skip(String),
}

fn rel_to(dir: &str, f: &str) -> Option<String> {
    if dir.is_empty() {
        return Some(f.to_string());
    }
    f.strip_prefix(&format!("{dir}/")).map(|r| if r.is_empty() { ".".to_string() } else { r.to_string() })
}

fn join(dir: &str, p: &str) -> String {
    let p = p.trim_start_matches("./").trim_end_matches('/');
    match (dir.is_empty(), p.is_empty() || p == ".") {
        (_, true) => dir.to_string(),
        (true, false) => p.to_string(),
        _ => format!("{dir}/{p}"),
    }
}

fn under(f: &str, scope: &str) -> bool {
    scope.is_empty() || f == scope || f.starts_with(&format!("{scope}/"))
}

/// The command with words `drop` removed and `add` put after word `after`.
fn rewrite(seg: &str, w: &[(usize, usize)], drop: &BTreeSet<usize>, after: usize, add: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for (i, (a, b)) in w.iter().enumerate() {
        if drop.contains(&i) {
            out.push_str(seg[last..*a].trim_end());
            last = *b;
        }
        if i == after {
            out.push_str(&seg[last..*b]);
            out.push(' ');
            out.push_str(add);
            last = *b;
        }
    }
    out.push_str(&seg[last..]);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_end(w: &str) -> bool {
    matches!(w, "|" | "||" | "&&" | ";" | "&" | "--") || w.starts_with('>') || w.starts_with("2>") || w.starts_with('<')
}

fn narrow_pytest(seg: &str, w: &[(usize, usize)], at: usize, dir: &str, sel: &Sel) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    let (mut pos, mut drop) = (Vec::new(), BTreeSet::new());
    let mut i = at + 1;
    let mut last = at;
    while i < w.len() {
        let x = word(i);
        if is_end(&x) {
            break;
        }
        last = i;
        let base = x.split('=').next().unwrap_or(&x).to_string();
        match base.as_str() {
            "-k" | "-m" | "--lf" | "--last-failed" | "--deselect" | "--sw" | "--stepwise" | "--co"
            | "--collect-only" => return Narrow::Keep(Some("runs as written: it picks its tests itself".into())),
            "--pyargs" | "--doctest-modules" | "--doctest-glob" => {
                return Narrow::Keep(Some("runs as written: it runs packages or doctests".into()));
            }
            _ if base.starts_with("--cov") => {
                // A coverage floor fails on a subset of the tests.
                drop.insert(i);
                if base == "--cov"
                    && !x.contains('=')
                    && i + 1 < w.len()
                    && !word(i + 1).starts_with('-')
                    && !word(i + 1).ends_with(".py")
                    && !is_end(&word(i + 1))
                {
                    i += 1;
                    drop.insert(i);
                    last = i;
                }
            }
            "-p"
            | "-c"
            | "-o"
            | "-n"
            | "-W"
            | "-r"
            | "--rootdir"
            | "--tb"
            | "--junitxml"
            | "--junit-xml"
            | "--durations"
            | "--timeout"
            | "--basetemp"
            | "--confcutdir"
            | "--dist"
            | "--log-level"
            | "--color"
            | "--import-mode"
            | "--maxfail"
            | "--ignore"
            | "--ignore-glob"
            | "--numprocesses"
            | "--reruns"
            | "--capture"
            | "--override-ini"
            | "--benchmark-columns" => {
                if !x.contains('=') {
                    i += 1;
                    last = i;
                }
            }
            _ if x.starts_with('-') => {}
            _ if x.contains("::") || x.contains('$') => {
                return Narrow::Keep(Some("runs as written: it names its tests".into()));
            }
            _ => pos.push(i),
        }
        i += 1;
    }
    let scopes: Vec<String> =
        if pos.is_empty() { vec![dir.to_string()] } else { pos.iter().map(|&p| join(dir, &word(p))).collect() };
    let picked: Vec<String> = sel
        .files
        .iter()
        .filter(|f| f.ends_with(".py") || f.ends_with('/'))
        .map(|f| f.trim_end_matches('/').to_string())
        .filter(|f| scopes.iter().any(|s| under(f, s) || (s.ends_with(".py") && f == s)))
        .filter_map(|f| rel_to(dir, &f))
        .collect();
    if picked.is_empty() {
        return Narrow::Skip(format!(
            "no test it runs is affected ({})",
            scopes.iter().map(|s| if s.is_empty() { "." } else { s }).collect::<Vec<_>>().join(", ")
        ));
    }
    drop.extend(pos);
    let add: Vec<String> = picked.iter().map(|p| crate::impact::shell_quote(p)).collect();
    Narrow::To(rewrite(seg, w, &drop, last, &add.join(" ")), format!("{} of {} test files", picked.len(), sel.total))
}

fn narrow_go(seg: &str, w: &[(usize, usize)], at: usize, dir: &str, sel: &Sel) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    let mut pos = Vec::new();
    let mut i = at + 1;
    let mut last = at;
    // `go test -C tools ./...`: its packages are under that folder.
    let mut dir = dir.to_string();
    while i < w.len() {
        let x = word(i);
        if is_end(&x) || x == "-args" {
            break;
        }
        last = i;
        let flag = x.trim_start_matches('-').split('=').next().unwrap_or("").to_string();
        if x.starts_with('-') {
            if matches!(flag.as_str(), "run" | "skip") {
                return Narrow::Keep(Some("runs as written: it picks its tests itself".into()));
            }
            if flag == "C" {
                let to = x.split_once('=').map(|(_, d)| d.to_string());
                dir = join(&dir, &to.unwrap_or_else(|| if i + 1 < w.len() { word(i + 1) } else { String::new() }));
            }
            if !x.contains('=')
                && matches!(
                    flag.as_str(),
                    "timeout"
                        | "count"
                        | "p"
                        | "parallel"
                        | "tags"
                        | "coverprofile"
                        | "covermode"
                        | "coverpkg"
                        | "bench"
                        | "benchtime"
                        | "cpu"
                        | "exec"
                        | "ldflags"
                        | "gcflags"
                        | "mod"
                        | "o"
                        | "outputdir"
                        | "shuffle"
                        | "vet"
                        | "C"
                        | "json"
                )
                && flag != "json"
            {
                i += 1;
                last = i;
            }
        } else if x.contains('$') || x.contains('`') || !(x.starts_with('.') || !x.contains('.')) {
            return Narrow::Keep(Some("runs as written: its packages are computed or named by import path".into()));
        } else {
            pos.push(i);
        }
        i += 1;
    }
    // Package patterns: `./...`, `./x/...`, `./x`, `.`.
    let dir = dir.as_str();
    let scopes: Vec<(String, bool)> = if pos.is_empty() {
        vec![(dir.to_string(), false)]
    } else {
        pos.iter()
            .map(|&p| {
                let x = word(p);
                match x.strip_suffix("...") {
                    Some(r) => (join(dir, r.trim_end_matches('/')), true),
                    None => (join(dir, &x), false),
                }
            })
            .collect()
    };
    // The packages `gm test --affected` runs, not those of the selected test files: an embedded
    // file or type reaches a package without naming it.
    let dirs: BTreeSet<&String> =
        sel.go.iter().filter(|d| scopes.iter().any(|(s, deep)| if *deep { under(d, s) } else { *d == s })).collect();
    let picked: Vec<String> = dirs
        .iter()
        .filter_map(|d| if *d == dir { Some(".".into()) } else { rel_to(dir, d) })
        .map(|r| if r == "." { r } else { crate::impact::shell_quote(&format!("./{r}")) })
        .collect();
    if picked.is_empty() {
        return Narrow::Skip("no package it tests is affected".into());
    }
    let drop: BTreeSet<usize> = pos.into_iter().collect();
    Narrow::To(
        rewrite(seg, w, &drop, last, &picked.join(" ")),
        format!("{} package{}", picked.len(), if picked.len() == 1 { "" } else { "s" }),
    )
}

fn narrow_cargo(seg: &str, w: &[(usize, usize)], at: usize, sel: &Sel) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    if sel.crates.is_empty() {
        return Narrow::Skip("no Rust crate is affected".into());
    }
    let (mut named, mut drop, mut excluded) = (Vec::new(), BTreeSet::new(), Vec::new());
    let mut i = at + 1;
    while i < w.len() {
        let x = word(i);
        if is_end(&x) {
            break;
        }
        match x.split('=').next().unwrap_or("") {
            "-p" | "--package" => {
                let v = if x.contains('=') {
                    x.split_once('=').map(|(_, v)| v.to_string()).unwrap_or_default()
                } else {
                    i += 1;
                    word(i)
                };
                named.push((v, i, x.contains('=')));
            }
            "--workspace" | "--all" => {
                drop.insert(i);
            }
            "--exclude" => {
                drop.insert(i);
                if !x.contains('=') {
                    i += 1;
                    drop.insert(i);
                    excluded.push(word(i));
                } else {
                    excluded.push(x.split_once('=').map(|(_, v)| v.to_string()).unwrap_or_default());
                }
            }
            _ => {}
        }
        i += 1;
    }
    if !named.is_empty() {
        let keep: Vec<&String> = named.iter().map(|(n, _, _)| n).filter(|n| sel.crates.contains(n)).collect();
        if keep.is_empty() {
            return Narrow::Skip(format!(
                "no crate it tests is affected ({})",
                named.iter().map(|(n, _, _)| n.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        let mut drop = BTreeSet::new();
        for (n, at, eq) in &named {
            if !sel.crates.contains(n) {
                drop.insert(*at);
                if !eq {
                    drop.insert(at - 1);
                }
            }
        }
        if drop.is_empty() {
            return Narrow::Keep(Some("its crates are all affected".into()));
        }
        return Narrow::To(rewrite(seg, w, &drop, usize::MAX, ""), format!("{} of {} crates", keep.len(), named.len()));
    }
    let crates: Vec<&String> = sel.crates.iter().filter(|c| !excluded.contains(c)).collect();
    if crates.is_empty() {
        return Narrow::Skip("no crate it tests is affected".into());
    }
    let add: Vec<String> = crates.iter().map(|c| format!("-p {c}")).collect();
    // Before a `--`, after the subcommand.
    let after = if seg[w[at].0..w[at].1].ends_with("nextest") { at + 1 } else { at };
    Narrow::To(
        rewrite(seg, w, &drop, after, &add.join(" ")),
        format!(
            "{} crate{}: {}",
            crates.len(),
            if crates.len() == 1 { "" } else { "s" },
            crates.iter().map(|c| c.as_str()).collect::<Vec<_>>().join(", ")
        ),
    )
}

fn js_test(f: &str) -> bool {
    let name = f.rsplit('/').next().unwrap_or(f);
    [".test.", ".spec.", "_test.", "-test."].iter().any(|m| name.contains(m))
        && [".js", ".ts", ".jsx", ".tsx", ".mjs", ".cjs", ".mts", ".cts"].iter().any(|e| name.ends_with(e))
        || (f.contains("__tests__/") && [".js", ".ts", ".jsx", ".tsx"].iter().any(|e| name.ends_with(e)))
}

/// The JS test files a step's command names, by their path in the repository.
pub(super) fn given(s: &Step) -> Vec<String> {
    let words = s.command.as_deref().unwrap_or("").split_whitespace();
    let files = words.map(|w| w.trim_matches(['"', '\''])).filter(|w| js_test(w));
    files
        .map(|f| if s.dir.is_empty() { f.to_string() } else { format!("{}/{f}", s.dir.trim_end_matches('/')) })
        .collect()
}

/// `script`: the runner's own command (`vitest run`, a package.json script), which says whether it
/// is jest.
fn narrow_js(seg: &str, w: &[(usize, usize)], at: usize, dir: &str, sel: &Sel, script: &str, npm: bool) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    let mut pos = Vec::new();
    let mut i = at + 1;
    let mut last = at;
    while i < w.len() {
        let x = word(i);
        if is_end(&x) {
            break;
        }
        last = i;
        let flag = x.split('=').next().unwrap_or("");
        match flag {
            "-t" | "--testNamePattern" | "--grep" | "-g" | "--changed" | "--related" | "--findRelatedTests"
            | "--onlyChanged" | "-o" => return Narrow::Keep(Some("runs as written: it picks its tests itself".into())),
            "-c"
            | "--config"
            | "--project"
            | "--reporter"
            | "--shard"
            | "--testTimeout"
            | "--pool"
            | "--environment"
            | "-r"
            | "--root"
            | "--dir"
            | "--maxWorkers"
            | "-w"
            | "--workspace"
            | "--outputFile"
            | "--coverage.reporter"
            | "--mode"
            | "--selectProjects" => {
                if !x.contains('=') {
                    i += 1;
                    last = i;
                }
            }
            _ if x.starts_with('-') => {}
            "run" | "watch" if i == at + 1 => {}
            _ => pos.push(i),
        }
        i += 1;
    }
    let filters: Vec<String> = pos.iter().map(|&p| word(p)).collect();
    let picked: Vec<String> = sel
        .files
        .iter()
        .filter(|f| js_test(f))
        .filter_map(|f| rel_to(dir, f))
        .filter(|f| filters.is_empty() || filters.iter().any(|x| f.contains(x.trim_start_matches("./"))))
        .collect();
    if picked.is_empty() {
        return Narrow::Skip("no test it runs is affected".into());
    }
    let drop: BTreeSet<usize> = pos.into_iter().collect();
    let add: Vec<String> = picked.iter().map(|p| crate::impact::shell_quote(p)).collect();
    // jest reads a path as a regular expression (`[slug]` matches one letter) unless told not to.
    let by_path = script.contains("jest") && !script.contains("vitest") && !seg.contains("--runTestsByPath");
    // A config whose own include matches none of them still passes; the run says so.
    let add = format!(
        "{}{}{} --passWithNoTests",
        if npm { "-- " } else { "" },
        if by_path { "--runTestsByPath " } else { "" },
        add.join(" ")
    );
    Narrow::To(rewrite(seg, w, &drop, last, &add), format!("{} of {} test files", picked.len(), sel.total))
}

/// A package.json script, when it's one vitest or jest command.
fn js_script(root: &Path, dir: &str, name: &str) -> Option<String> {
    let text = std::fs::read_to_string(root.join(dir).join("package.json")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let s = v["scripts"][name].as_str()?.to_string();
    (!s.contains("&&") && !s.contains(';') && (s.contains("vitest") || s.contains("jest"))).then_some(s)
}

/// Whether tox or nox passes the words after `--` on to the test runner.
fn passes_posargs(root: &Path, dir: &str, runner: &str) -> bool {
    let files: &[&str] =
        if runner == "nox" { &["noxfile.py"] } else { &["tox.ini", "tox.toml", "pyproject.toml", "setup.cfg"] };
    files.iter().any(|f| std::fs::read_to_string(root.join(dir).join(f)).is_ok_and(|t| t.contains("posargs")))
}

/// `tox -e py313` and `nox -s tests`: the affected test files after `--`.
fn narrow_tox(seg: &str, w: &[(usize, usize)], dir: &str, root: &Path, sel: &Sel, runner: &str) -> Narrow {
    let word = |i: usize| seg[w[i].0..w[i].1].trim_matches(['"', '\'']).to_string();
    if (0..w.len()).any(|i| word(i) == "--") {
        return Narrow::Keep(Some("runs as written: it passes its own test arguments".into()));
    }
    if !passes_posargs(root, dir, runner) {
        return Narrow::Keep(Some(format!("runs as written: {runner} doesn't pass arguments on")));
    }
    let last = (0..w.len()).take_while(|&i| !is_end(&word(i)) || word(i) == "--").last().unwrap_or(0);
    let picked: Vec<String> = sel
        .files
        .iter()
        .filter(|f| f.ends_with(".py") || f.ends_with('/'))
        .filter_map(|f| rel_to(dir, f.trim_end_matches('/')))
        .collect();
    if picked.is_empty() {
        return Narrow::Skip("no test it runs is affected".into());
    }
    let add: Vec<String> = picked.iter().map(|p| crate::impact::shell_quote(p)).collect();
    Narrow::To(
        rewrite(seg, w, &BTreeSet::new(), last, &format!("-- {}", add.join(" "))),
        format!("{} of {} test files", picked.len(), sel.total),
    )
}

/// One simple command of a test step, narrowed.
fn narrow_one(seg: &str, dir: &str, root: &Path, sel: &Sel) -> Narrow {
    let w = words(seg);
    let word = |i: usize| -> String {
        w.get(i)
            .map(|(a, b)| seg[*a..*b].trim_matches(['"', '\'']).rsplit('/').next().unwrap_or("").to_string())
            .unwrap_or_default()
    };
    for i in 0..w.len() {
        let (a, b) = (word(i), word(i + 1));
        if a == "pytest" || a == "py.test" {
            return narrow_pytest(seg, &w, i, dir, sel);
        }
        if a == "go" && b == "test" {
            return narrow_go(seg, &w, i + 1, dir, sel);
        }
        if a == "cargo" && b == "test" {
            return narrow_cargo(seg, &w, i + 1, sel);
        }
        if a == "cargo" && b == "nextest" {
            return narrow_cargo(seg, &w, i + 1, sel);
        }
        if a == "vitest" || a == "jest" {
            return narrow_js(seg, &w, i, dir, sel, &a, false);
        }
        if a == "tox" || a == "nox" {
            return narrow_tox(seg, &w, dir, root, sel, &a);
        }
        if matches!(a.as_str(), "npm" | "pnpm" | "yarn" | "bun") {
            // `npm test`, `npm run test:unit`, `pnpm test-unit`: a script that's one vitest or jest.
            let at = if b == "run" { i + 2 } else { i + 1 };
            let name = w.get(at).map(|(x, y)| seg[*x..*y].to_string()).unwrap_or_default();
            if !name.starts_with('-')
                && let Some(script) = js_script(root, dir, &name)
            {
                return narrow_js(seg, &w, at, dir, sel, &script, a == "npm");
            }
        }
    }
    if sel.nothing {
        return Narrow::Skip("no test is affected".into());
    }
    Narrow::Keep(Some("runs as written".into()))
}

/// A test step's script, narrowed: Ok(script, note), or Err(why it needn't run).
pub(super) fn narrow(script: &str, dir: &str, root: &Path, sel: &Sel) -> Result<(String, Option<String>), String> {
    if sel.all {
        return Ok((script.to_string(), None));
    }
    if let Some(why) = &sel.full {
        return Ok((script.to_string(), Some(format!("the full suite: {why}"))));
    }
    if compound(script) {
        return Ok((script.to_string(), Some("runs as written: a script".into())));
    }
    let mut notes = Vec::new();
    let mut out = Vec::new();
    let mut any_test = false;
    let mut all_skipped = true;
    for line in lines(script) {
        let mut segs = Vec::new();
        for seg in line {
            if !crate::context_cli::is_test_command(&seg) {
                segs.push(seg);
                continue;
            }
            any_test = true;
            match narrow_one(&seg, dir, root, sel) {
                Narrow::Keep(note) => {
                    all_skipped = false;
                    notes.extend(note);
                    segs.push(seg);
                }
                Narrow::To(s, note) => {
                    all_skipped = false;
                    notes.push(note);
                    segs.push(s);
                }
                Narrow::Skip(why) if sel.unfollowed => {
                    notes.push(format!("{why}, but part of the change couldn't be followed"))
                }
                Narrow::Skip(why) => notes.push(why),
            }
        }
        if !segs.is_empty() {
            out.push(segs.join(" && "));
        }
    }
    if any_test && all_skipped {
        return Err(notes.join("; "));
    }
    Ok((out.join("\n"), (!notes.is_empty()).then(|| notes.join("; "))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify::classify::localize;
    use crate::verify::plan::{py_versions, unversioned};

    #[test]
    fn test_commands_narrow_to_what_the_change_reaches() {
        let sel = Sel {
            all: false,
            full: None,
            files: vec!["tests/test_a.py".into(), "pkg/b/b_test.go".into(), "web/src/x.test.ts".into()],
            total: 40,
            crates: vec!["core".into()],
            go: vec!["pkg/b".into()],
            nothing: false,
            unfollowed: false,
        };
        let root = Path::new("/nonexistent");
        let n = |s: &str, dir: &str| narrow(s, dir, root, &sel);
        assert_eq!(
            n("pytest -n auto --cov=src --cov-fail-under=90 tests", "").unwrap().0,
            "pytest -n auto tests/test_a.py"
        );
        assert_eq!(n("python -m pytest -q", "").unwrap().0, "python -m pytest -q tests/test_a.py");
        assert!(n("pytest other/", "").is_err());
        assert_eq!(n("pytest -k slow", "").unwrap().0, "pytest -k slow");
        assert_eq!(n("go test -race ./...", "").unwrap().0, "go test -race ./pkg/b");
        assert_eq!(n("go test ./...", "pkg").unwrap().0, "go test ./b");
        assert!(n("go test ./cmd/...", "").is_err());
        assert_eq!(n("cargo test --workspace --all-features", "").unwrap().0, "cargo test -p core --all-features");
        assert_eq!(n("cargo test -p core -p cli", "").unwrap().0, "cargo test -p core");
        assert!(n("cargo test -p cli", "").is_err());
        assert_eq!(n("cargo nextest run --workspace", "").unwrap().0, "cargo nextest run -p core");
        assert_eq!(n("npx vitest run", "web").unwrap().0, "npx vitest run src/x.test.ts --passWithNoTests");
        assert_eq!(
            n("npx jest --ci", "web").unwrap().0,
            "npx jest --ci --runTestsByPath src/x.test.ts --passWithNoTests"
        );
        assert_eq!(n("go test -C pkg ./...", "").unwrap().0, "go test -C pkg ./b");
        assert_eq!(n("make test", "").unwrap().0, "make test");
        assert_eq!(localize("tox run -e py313 --installpkg `find dist/*.tar.gz`"), "tox run -e py313");
        assert_eq!(py_versions("tox run -e py313-xdist; python3.10 -m x; PY=3.12"), vec![(3, 13), (3, 10), (3, 12)]);
        assert_eq!(unversioned("tox -e py313-xdist"), unversioned("tox -e py310-xdist"));
    }

    /// `gm verify` runs the Go packages `gm test --affected` does: with an embedded template or an
    /// embedded struct too.
    #[test]
    fn go_packages_are_those_of_the_affected_tests() {
        let t = std::env::temp_dir().join(format!("gm-verify-go-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), s).unwrap();
        };
        let git = |args: &[&str]| {
            let out = std::process::Command::new(crate::sysdetect::git()).arg("-C").arg(&t).args(args).output();
            assert!(out.unwrap().status.success());
        };
        w("go.mod", "module example.invalid/shop\n\ngo 1.24\n");
        w("mail/hello.tmpl", "hi\n");
        w("mail/bye.txt", "bye\n");
        w(
            "mail/mail.go",
            "package mail\n\nimport _ \"embed\"\n\n//go:embed hello.tmpl\nvar hello string\n\n//go:embed *.txt\nvar bye string\n",
        );
        w("mail/mail_test.go", "package mail\n\nimport \"testing\"\n\nfunc TestHello(t *testing.T) {}\n");
        w("base/base.go", "package base\n\ntype ID struct{}\n\nfunc (ID) String() string { return \"a\" }\n");
        w("order/order.go", "package order\n\nimport \"example.invalid/shop/base\"\n\ntype Order struct{ base.ID }\n");
        w("order/order_test.go", "package order\n\nimport \"testing\"\n\nfunc TestOrder(t *testing.T) {}\n");
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
        for (path, text, want) in [
            ("mail/hello.tmpl", "hello\n", "go test ./mail"),
            ("mail/bye.txt", "so long\n", "go test ./mail"),
            (
                "base/base.go",
                "package base\n\ntype ID struct{}\n\nfunc (ID) String() string { return \"b\" }\n",
                "go test ./base ./order",
            ),
        ] {
            w(path, text);
            let req = crate::impact::Request {
                base: Some("HEAD"),
                configured_base: None,
                rev: None,
                depth: 2,
                sources_only: false,
                mentions: true,
                exact_base: false,
                tree_index: false,
            };
            let rep = crate::impact::analyze(&t, &crate::index::CodeIndex::build(&t).unwrap(), &req).unwrap();
            assert_eq!(rep.commands, [want], "{path}");
            assert_eq!(narrow("go test ./...", "", &t, &Sel::of(&rep, &t, false)).unwrap().0, want, "{path}");
            git(&["checkout", "-q", "--", "."]);
        }
        let _ = std::fs::remove_dir_all(&t);
    }
}
