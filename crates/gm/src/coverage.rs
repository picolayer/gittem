//! Test coverage from the project's own tools, kept per commit so it can be followed over time,
//! and measured on what a change touched ("patch coverage": which changed lines no test runs).
//!
//! Every supported tool writes LCOV (coverage.py, cargo-llvm-cov, vitest, jest) or Cobertura
//! (.NET); reports go to gittem's data folder, never into the repository.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::toolchain::{Resolved, Toolchain};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileCov {
    /// Executable lines and those run at least once.
    pub lines: u32,
    pub covered: u32,
    /// Lines never run, as inclusive ranges.
    pub missed: Vec<(u32, u32)>,
    /// Executable lines, as inclusive ranges (to tell a changed blank line from an unrun one).
    pub exec: Vec<(u32, u32)>,
}

impl FileCov {
    fn from_hits(hits: &BTreeMap<u32, u64>) -> FileCov {
        let mut f = FileCov {
            lines: hits.len() as u32,
            covered: hits.values().filter(|h| **h > 0).count() as u32,
            ..Default::default()
        };
        f.exec = ranges(hits.keys().copied());
        f.missed = ranges(hits.iter().filter(|(_, h)| **h == 0).map(|(l, _)| *l));
        f
    }
    fn is_exec(&self, line: u32) -> bool {
        self.exec.iter().any(|(a, b)| (*a..=*b).contains(&line))
    }
    fn is_missed(&self, line: u32) -> bool {
        self.missed.iter().any(|(a, b)| (*a..=*b).contains(&line))
    }
}

fn ranges(lines: impl Iterator<Item = u32>) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for l in lines {
        match out.last_mut() {
            Some((_, b)) if *b + 1 == l => *b = l,
            _ => out.push((l, l)),
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ToolRun {
    pub tool: String,
    pub unit: String,
    /// ran | missing | failed (no report) | skipped (no tests to run)
    pub status: String,
    pub exit: Option<i32>,
    pub ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Run {
    pub commit: String,
    #[serde(default)]
    pub branch: Option<String>,
    /// Uncommitted changes were part of the run.
    pub dirty: bool,
    /// full (every test) | affected (the tests a change affects)
    pub scope: String,
    pub at: u64,
    pub ms: u64,
    pub runs: Vec<ToolRun>,
    pub files: BTreeMap<String, FileCov>,
    pub lines: u64,
    pub covered: u64,
}

impl Run {
    pub fn pct(&self) -> f64 {
        if self.lines == 0 { 0.0 } else { 100.0 * self.covered as f64 / self.lines as f64 }
    }
}

/// One line of the history: a run's totals.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Point {
    pub commit: String,
    pub branch: Option<String>,
    pub dirty: bool,
    pub scope: String,
    pub at: u64,
    pub lines: u64,
    pub covered: u64,
    pub pct: f64,
    pub files: usize,
    pub tools: Vec<String>,
}

// ---- parsing ----

/// LCOV: `SF:<path>` … `DA:<line>,<hits>` … `end_of_record`. Paths relative to `cwd`.
pub fn parse_lcov(text: &str, root: &Path, cwd: &Path) -> BTreeMap<String, FileCov> {
    let mut out = BTreeMap::new();
    let mut cur: Option<(String, BTreeMap<u32, u64>)> = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(p) = line.strip_prefix("SF:") {
            cur = Some((rel(root, cwd, p), BTreeMap::new()));
        } else if let Some(d) = line.strip_prefix("DA:") {
            let mut it = d.split(',');
            if let (Some(Ok(l)), Some(Ok(h)), Some((_, hits))) =
                (it.next().map(|x| x.parse::<u32>()), it.next().map(|x| x.trim().parse::<f64>()), cur.as_mut())
            {
                let e = hits.entry(l).or_insert(0);
                *e = (*e).max(h as u64);
            }
        } else if line == "end_of_record" {
            if let Some((p, hits)) = cur.take() {
                if !p.is_empty() && !hits.is_empty() {
                    merge(&mut out, p, hits);
                }
            }
        }
    }
    out
}

/// Cobertura XML (coverlet): `<class filename="…">` … `<line number="12" hits="0"/>`.
pub fn parse_cobertura(text: &str, root: &Path, cwd: &Path) -> BTreeMap<String, FileCov> {
    let mut by_file: HashMap<String, BTreeMap<u32, u64>> = HashMap::new();
    let class = regex::Regex::new(r#"<class\b[^>]*\bfilename="([^"]+)""#).unwrap();
    let line_re = regex::Regex::new(r#"<line\b[^>]*\bnumber="(\d+)"[^>]*\bhits="(\d+)""#).unwrap();
    let mut cur: Option<String> = None;
    for l in text.lines() {
        if let Some(c) = class.captures(l) {
            cur = Some(rel(root, cwd, &c[1]));
        }
        if let (Some(f), Some(c)) = (&cur, line_re.captures(l)) {
            let e = by_file.entry(f.clone()).or_default().entry(c[1].parse().unwrap_or(0)).or_insert(0);
            *e = (*e).max(c[2].parse().unwrap_or(0));
        }
    }
    let mut out = BTreeMap::new();
    for (p, hits) in by_file {
        merge(&mut out, p, hits);
    }
    out
}

fn merge(out: &mut BTreeMap<String, FileCov>, path: String, hits: BTreeMap<u32, u64>) {
    // The same file from two reports (two test units): a line is covered if either ran it.
    let mut all = hits;
    if let Some(prev) = out.get(&path) {
        for (a, b) in &prev.exec {
            for l in *a..=*b {
                let run = !prev.is_missed(l);
                let e = all.entry(l).or_insert(0);
                if run {
                    *e = (*e).max(1);
                }
            }
        }
    }
    out.insert(path, FileCov::from_hits(&all));
}

fn rel(root: &Path, cwd: &Path, p: &str) -> String {
    let pb = Path::new(p.trim());
    let abs = if pb.is_absolute() { pb.to_path_buf() } else { cwd.join(pb) };
    let canon_root = root.canonicalize().unwrap_or(root.to_path_buf());
    // A file that no longer exists: canonicalize its folder.
    let abs = abs.canonicalize().unwrap_or_else(|_| {
        match (abs.parent().and_then(|p| p.canonicalize().ok()), abs.file_name()) {
            (Some(d), Some(n)) => d.join(n),
            _ => abs.clone(),
        }
    });
    abs.strip_prefix(&canon_root)
        .or_else(|_| abs.strip_prefix(root))
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_default()
}

// ---- running ----

fn data_dir(root: &Path) -> PathBuf {
    let repo = crate::parse_cache::repo_id(root);
    crate::sysdetect::gittem_dir().join("coverage").join(&blake3::hash(repo.as_bytes()).to_hex()[..20])
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Run the project's coverage tools. `tests`: repo-relative test files to run (the affected
/// ones), or None for every test. Units with none of the given tests are skipped.
pub fn run(root: &Path, tc: &Toolchain, tests: Option<&[String]>) -> Run {
    let start = Instant::now();
    let mut out = Run {
        commit: git(root, &["rev-parse", "HEAD"]).unwrap_or_default(),
        branch: git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD"),
        dirty: git(root, &["status", "--porcelain", "-uno"]).is_some_and(|s| !s.is_empty()),
        scope: if tests.is_some() { "affected".into() } else { "full".into() },
        at: crate::sysdetect::now_ms(),
        ..Default::default()
    };
    let tmp = data_dir(root).join("tmp").join(format!("{}", std::process::id()));
    // A default tool the project hasn't installed is a suggestion (gm tools, gm up --yes), not a failure.
    for t in tc.tools.iter().filter(|t| t.job == "coverage" && !(t.source == "default" && t.path.is_none())) {
        for unit in &t.units {
            let (r, files) = run_one(
                root,
                t,
                unit,
                tests,
                &tmp.join(format!("{}-{}", t.tool, blake3::hash(unit.as_bytes()).to_hex().get(..8).unwrap_or(""))),
            );
            out.runs.push(r);
            for (p, f) in files {
                let hits: BTreeMap<u32, u64> =
                    f.exec.iter().flat_map(|(a, b)| *a..=*b).map(|l| (l, u64::from(!f.is_missed(l)))).collect();
                merge(&mut out.files, p, hits);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    out.lines = out.files.values().map(|f| f.lines as u64).sum();
    out.covered = out.files.values().map(|f| f.covered as u64).sum();
    out.ms = start.elapsed().as_millis() as u64;
    out
}

fn run_one(
    root: &Path,
    t: &Resolved,
    unit: &str,
    tests: Option<&[String]>,
    outdir: &Path,
) -> (ToolRun, BTreeMap<String, FileCov>) {
    let def = crate::toolchain::def(t.tool).expect("known tool");
    let mut tr = ToolRun { tool: t.tool.into(), unit: unit.into(), status: "ran".into(), ..Default::default() };
    let Some(bin) = crate::toolchain::locate(root, unit, def.bin) else {
        tr.status = "missing".into();
        tr.detail = Some(format!("`{}` isn't installed: {}", def.bin, t.install));
        return (tr, BTreeMap::new());
    };
    let _ = std::fs::create_dir_all(outdir);
    let out_file = outdir.join("lcov.info");
    let unit_dir = root.join(unit);
    // Only the affected tests: a tool that can't be given files runs only when one of them is its.
    if let Some(ts) = tests {
        let mine = ts.iter().any(|f| {
            (unit.is_empty() || f.starts_with(&format!("{unit}/")))
                && crate::diagnostics::file_lang(f) == Some(def.lang)
        });
        if !mine {
            tr.status = "skipped".into();
            return (tr, BTreeMap::new());
        }
    }
    let mut args: Vec<String> = Vec::new();
    for a in def.args {
        match *a {
            "{files}" => {
                if let Some(ts) = tests {
                    let mine: Vec<String> = ts
                        .iter()
                        .filter(|f| unit.is_empty() || f.starts_with(&format!("{unit}/")))
                        .map(|f| if unit.is_empty() { f.clone() } else { f[unit.len() + 1..].to_string() })
                        .collect();
                    if mine.is_empty() {
                        tr.status = "skipped".into();
                        return (tr, BTreeMap::new());
                    }
                    args.extend(mine);
                }
            }
            a => args
                .push(a.replace("{out}", &out_file.to_string_lossy()).replace("{outdir}", &outdir.to_string_lossy())),
        }
    }
    let start = Instant::now();
    // `python -m pytest` puts the project root on the import path, as running tests by hand does.
    let (bin, args) = match bin.parent().map(|d| d.join("python")).filter(|p| def.bin == "pytest" && p.exists()) {
        Some(py) => (py, ["-m".to_string(), "pytest".to_string()].into_iter().chain(args).collect::<Vec<_>>()),
        None => (bin, args),
    };
    // coverage.py's data file goes with the report, not into the repository.
    let res = Command::new(&bin)
        .args(&args)
        .env("PATH", crate::toolchain::path_env())
        .current_dir(&unit_dir)
        .envs(def.env.iter().copied())
        .env("COVERAGE_FILE", outdir.join(".coverage"))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();
    tr.ms = start.elapsed().as_millis() as u64;
    let o = match res {
        Ok(o) => o,
        Err(e) => {
            tr.status = "failed".into();
            tr.detail = Some(e.to_string());
            return (tr, BTreeMap::new());
        }
    };
    tr.exit = o.status.code();
    // Reports: lcov.info where we asked, or any *.info / coverage.cobertura.xml under the folder.
    let mut files = BTreeMap::new();
    for e in walkdir(outdir) {
        let name = e.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let Ok(text) = std::fs::read_to_string(&e) else { continue };
        let parsed = if name.ends_with(".info") {
            parse_lcov(&text, root, &unit_dir)
        } else if name.ends_with(".xml") && text.contains("<coverage") {
            parse_cobertura(&text, root, &unit_dir)
        } else {
            continue;
        };
        for (p, f) in parsed {
            let hits: BTreeMap<u32, u64> =
                f.exec.iter().flat_map(|(a, b)| *a..=*b).map(|l| (l, u64::from(!f.is_missed(l)))).collect();
            merge(&mut files, p, hits);
        }
    }
    if !files.is_empty() && files.values().all(|f| f.covered == 0) && o.status.success() {
        tr.detail = Some("the tests ran, but none of this checkout's code was: they import it from somewhere else (an editable install of another checkout?). Put this checkout first on the import path, e.g. PYTHONPATH=src".into());
    }
    if files.is_empty() {
        tr.status = "failed".into();
        let text = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        tr.detail =
            Some(format!("no coverage report; last output:\n{}", lines[lines.len().saturating_sub(8)..].join("\n")));
    }
    (tr, files)
}

fn walkdir(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push(p);
            }
        }
    }
    out
}

// ---- history ----

/// Keep a run: its file detail, and a point in the history.
pub fn store(root: &Path, r: &Run) -> anyhow::Result<()> {
    let dir = data_dir(root);
    std::fs::create_dir_all(dir.join("runs"))?;
    std::fs::write(
        dir.join("runs").join(format!("{}-{}.json", r.at, r.commit.get(..12).unwrap_or(&r.commit))),
        serde_json::to_vec(r)?,
    )?;
    let p = Point {
        commit: r.commit.clone(),
        branch: r.branch.clone(),
        dirty: r.dirty,
        scope: r.scope.clone(),
        at: r.at,
        lines: r.lines,
        covered: r.covered,
        pct: (r.pct() * 100.0).round() / 100.0,
        files: r.files.len(),
        tools: r.runs.iter().filter(|x| x.status == "ran").map(|x| x.tool.clone()).collect(),
    };
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("history.jsonl"))?;
    writeln!(f, "{}", serde_json::to_string(&p)?)?;
    Ok(())
}

pub fn history(root: &Path) -> Vec<Point> {
    std::fs::read_to_string(data_dir(root).join("history.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// The most recent full run at `commit` (clean tree), if one was kept.
pub fn full_run_at(root: &Path, commit: &str) -> Option<Run> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(data_dir(root).join("runs"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().contains(&commit[..12.min(commit.len())]))
        .collect();
    v.sort();
    v.into_iter()
        .rev()
        .filter_map(|p| serde_json::from_slice::<Run>(&std::fs::read(p).ok()?).ok())
        .find(|r| r.scope == "full" && !r.dirty && r.commit == commit)
}

/// The newest kept run: the newest full one when there is one, else the newest of any scope.
pub fn latest_run(root: &Path) -> Option<Run> {
    let mut v: Vec<PathBuf> =
        std::fs::read_dir(data_dir(root).join("runs")).ok()?.flatten().map(|e| e.path()).collect();
    v.sort();
    let runs = v.iter().rev().take(50).filter_map(|p| serde_json::from_slice::<Run>(&std::fs::read(p).ok()?).ok());
    let mut first = None;
    for r in runs {
        if r.scope == "full" {
            return Some(r);
        }
        first.get_or_insert(r);
    }
    first
}

/// The tests to run for patch coverage: those the change affects (as `gm test --affected`
/// selects them) plus the tests that use a changed file at all. New code that no test calls
/// affects no test, but it must show up as "not run", not as "no test loads this file".
pub fn tests_for_patch(
    root: &Path,
    idx: &crate::index::CodeIndex,
    report: &crate::impact::ImpactReport,
) -> Vec<String> {
    let mut tests = report.runnable_tests(root);
    for f in report.changed.iter().filter(|f| !f.test && f.status != "deleted") {
        for d in idx.dependents(&f.path) {
            if crate::index::is_test_path(d) && root.join(d).is_file() && !tests.iter().any(|t| t == d) {
                tests.push(d.to_string());
            }
        }
    }
    tests
}

// ---- what a change touched ----

#[derive(Debug, Clone, Serialize, Default)]
pub struct Patch {
    pub base: String,
    /// Changed lines that are code (executable), and how many of those a test ran.
    pub lines: u64,
    pub covered: u64,
    /// Per file: changed code lines no test ran, as ranges.
    pub uncovered: Vec<(String, Vec<(u32, u32)>)>,
    /// Changed files the run has no coverage for at all (not loaded by any test run).
    pub not_measured: Vec<String>,
    /// File coverage before (the base's full run, when kept) and now, for changed files.
    pub files: Vec<FileDelta>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileDelta {
    pub path: String,
    pub before: Option<f64>,
    pub now: f64,
}

/// Lines added or modified vs `base` (working tree included): path → line numbers.
pub fn changed_lines(root: &Path, base: &str) -> BTreeMap<String, Vec<u32>> {
    let mut out: BTreeMap<String, Vec<u32>> = BTreeMap::new();
    let diff = git(root, &["diff", "-U0", "--no-color", "--no-ext-diff", base]).unwrap_or_default();
    let mut cur: Option<String> = None;
    let hunk = regex::Regex::new(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@").unwrap();
    for l in diff.lines() {
        if let Some(p) = l.strip_prefix("+++ b/") {
            cur = Some(p.to_string());
        } else if l.starts_with("+++ /dev/null") {
            cur = None;
        } else if let (Some(c), Some(f)) = (hunk.captures(l), &cur) {
            let start: u32 = c[1].parse().unwrap_or(0);
            let n: u32 = c.get(2).map(|m| m.as_str().parse().unwrap_or(1)).unwrap_or(1);
            out.entry(f.clone()).or_default().extend(start..start + n);
        }
    }
    // Untracked files: every line is new.
    for p in git(root, &["ls-files", "--others", "--exclude-standard"]).unwrap_or_default().lines() {
        if let Ok(t) = std::fs::read_to_string(root.join(p)) {
            out.insert(p.to_string(), (1..=t.lines().count() as u32).collect());
        }
    }
    out
}

pub fn patch(root: &Path, base: &str, r: &Run) -> Patch {
    let changed = changed_lines(root, base);
    let before = full_run_at(root, base);
    let mut p = Patch { base: base.to_string(), ..Default::default() };
    for (path, lines) in &changed {
        // Only languages a coverage tool measures.
        if crate::diagnostics::file_lang(path).is_none() || crate::index::is_test_path(path) {
            continue;
        }
        let Some(f) = r.files.get(path) else {
            p.not_measured.push(path.clone());
            continue;
        };
        let code: Vec<u32> = lines.iter().copied().filter(|l| f.is_exec(*l)).collect();
        let missed: Vec<u32> = code.iter().copied().filter(|l| f.is_missed(*l)).collect();
        p.lines += code.len() as u64;
        p.covered += (code.len() - missed.len()) as u64;
        if !missed.is_empty() {
            p.uncovered.push((path.clone(), ranges(missed.into_iter())));
        }
        let pct =
            |f: &FileCov| if f.lines == 0 { 0.0 } else { (1000.0 * f.covered as f64 / f.lines as f64).round() / 10.0 };
        p.files.push(FileDelta {
            path: path.clone(),
            before: before.as_ref().and_then(|b| b.files.get(path)).map(pct),
            now: pct(f),
        });
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lcov_cobertura_and_patch_lines() {
        let root = std::env::temp_dir();
        let lcov = format!("SF:{}/a.py\nDA:1,1\nDA:2,0\nDA:3,0\nDA:5,4\nend_of_record\n", root.display());
        let m = parse_lcov(&lcov, &root, &root);
        let f = &m["a.py"];
        assert_eq!((f.lines, f.covered), (4, 2));
        assert_eq!(f.missed, vec![(2, 3)]);
        assert_eq!(f.exec, vec![(1, 3), (5, 5)]);
        assert!(f.is_exec(5) && !f.is_exec(4) && f.is_missed(3) && !f.is_missed(1));
        let cob = r#"<coverage><packages><package><classes><class name="A" filename="b.cs"><lines><line number="10" hits="0"/><line number="11" hits="3"/></lines></class></classes></package></packages></coverage>"#.replace("><", ">\n<");
        let m = parse_cobertura(&cob, &root, &root);
        assert_eq!((m["b.cs"].lines, m["b.cs"].covered), (2, 1));
        // Two reports for one file: a line either ran counts as run.
        let mut out = BTreeMap::new();
        merge(&mut out, "c.rs".into(), [(1, 0), (2, 1)].into_iter().collect());
        merge(&mut out, "c.rs".into(), [(1, 2), (3, 0)].into_iter().collect());
        assert_eq!((out["c.rs"].lines, out["c.rs"].covered), (3, 2));
    }
}
