//! Change impact: which symbols a change touches, who uses them, and which tests and packages
//! to run. Works on the working tree vs a base (default) or on a single commit (`rev`).
//!
//! Matching is name-based like the rest of the index: a file is impacted when it uses the name of
//! a changed symbol. Names with many definitions only count in files that already depend on the
//! changed file, so common names don't pull in the whole repo.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::checks::{BaseInfo, resolve_base};
use crate::index::{CodeIndex, STOP_NAMES};

/// Above this many definitions a name is too common to trust on its own.
const AMBIGUOUS_DEFS: usize = 3;
const MAX_LISTED: usize = 300;

#[derive(Debug, Clone, Serialize)]
pub struct ChangedSymbol {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangedFile {
    pub path: String,
    /// added, modified, deleted
    pub status: String,
    /// Changed line ranges in the new version (1-based, inclusive).
    pub ranges: Vec<(usize, usize)>,
    pub symbols: Vec<ChangedSymbol>,
    pub test: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Impacted {
    pub path: String,
    /// 1 = uses a changed symbol directly; 2+ = uses a file at the previous depth.
    pub depth: usize,
    /// The changed symbol name (depth 1) or the file it depends on (depth 2+).
    pub via: String,
    pub test: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContractLink {
    /// The changed file that provides the contract.
    pub from: String,
    /// A consumer (operation document or code) in another language.
    pub to: String,
    /// `graphql:aggregatedData (operation aggregatedData)`, `http:POST /api/otp/verify (calls the route)`
    pub via: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Package {
    pub dir: String,
    pub kind: String,
    pub name: Option<String>,
    /// Suggested command to test this package, run from the project root.
    pub command: Option<String>,
    pub changed: usize,
    pub impacted: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImpactReport {
    #[serde(flatten)]
    pub base: BaseInfo,
    pub rev: Option<String>,
    pub depth: usize,
    pub changed: Vec<ChangedFile>,
    pub impacted_total: usize,
    /// Closest first, capped at 300.
    pub impacted: Vec<Impacted>,
    /// Test files to run: changed tests plus tests that use changed code (directly or transitively).
    pub tests: Vec<String>,
    /// Test files in the index, for comparison with `tests`.
    pub tests_total: usize,
    pub packages: Vec<Package>,
    /// Commands that run the selected tests.
    pub commands: Vec<String>,
    /// Set when the change can affect every test (dependencies, root test setup or test
    /// config): a run should then be the full suite, whatever `tests` says.
    pub full_suite: Option<String>,
    /// Changed code files in languages the index doesn't parse (e.g. Java, Kotlin): their tests
    /// are not selected here and need their own suite.
    pub uncovered: Vec<String>,
    /// Cross-language links the change crosses (API provider → consumer in another language).
    pub contract_links: Vec<ContractLink>,
    pub duration_ms: u64,
}

/// Source extensions the index doesn't parse: a change there can't be traced to tests.
const UNCOVERED_EXT: &[&str] = &[
    "fs", "java", "kt", "kts", "scala", "swift", "m", "mm", "c", "cc", "cpp", "cxx", "h", "hpp", "rb", "php", "dart",
    "ex", "exs", "erl", "hs", "lua", "clj", "vb", "r", "jl", "zig", "sol",
];

/// Root-level files whose change can affect any test.
const GLOBAL_FILES: &[&str] = &[
    "pyproject.toml",
    "uv.lock",
    "poetry.lock",
    "Pipfile.lock",
    "setup.py",
    "setup.cfg",
    "pytest.ini",
    "tox.ini",
    "package.json",
    "pnpm-lock.yaml",
    "package-lock.json",
    "yarn.lock",
    "pnpm-workspace.yaml",
    "Cargo.toml",
    "Cargo.lock",
    "go.mod",
    "go.sum",
    "rust-toolchain.toml",
];

/// The folders pytest collects from by default (`testpaths` in pyproject.toml, pytest.ini,
/// tox.ini or setup.cfg), each ending in `/`. None when no config names them.
fn pytest_testpaths(root: &Path) -> Option<Vec<String>> {
    let norm = |v: Vec<String>| -> Option<Vec<String>> {
        let v: Vec<String> = v
            .into_iter()
            .map(|d| d.trim().trim_start_matches("./").trim_end_matches('/').to_string())
            .filter(|d| !d.is_empty() && !d.contains('*'))
            .map(|d| format!("{d}/"))
            .collect();
        (!v.is_empty()).then_some(v)
    };
    if let Ok(t) = std::fs::read_to_string(root.join("pyproject.toml")) {
        if let Ok(v) = t.parse::<toml::Table>() {
            let tp = v
                .get("tool")
                .and_then(|t| t.get("pytest"))
                .and_then(|p| p.get("ini_options").or(Some(p)))
                .and_then(|o| o.get("testpaths"));
            match tp {
                Some(toml::Value::Array(a)) => {
                    return norm(a.iter().filter_map(|x| x.as_str().map(String::from)).collect());
                }
                Some(toml::Value::String(s)) => return norm(s.split_whitespace().map(String::from).collect()),
                _ => {}
            }
        }
    }
    for (file, section) in [("pytest.ini", "[pytest]"), ("tox.ini", "[pytest]"), ("setup.cfg", "[tool:pytest]")] {
        let Ok(t) = std::fs::read_to_string(root.join(file)) else { continue };
        let mut inside = false;
        let mut found: Option<Vec<String>> = None;
        for line in t.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                if found.is_some() {
                    break;
                }
                inside = l == section;
                continue;
            }
            if !inside {
                continue;
            }
            if let Some(f) = found.as_mut() {
                // Continuation lines are indented.
                if line.starts_with(|c: char| c.is_whitespace()) && !l.is_empty() {
                    f.extend(l.split_whitespace().map(String::from));
                    continue;
                }
                break;
            }
            if let Some((k, v)) = l.split_once('=') {
                if k.trim() == "testpaths" {
                    found = Some(v.split_whitespace().map(String::from).collect());
                }
            }
        }
        if let Some(f) = found {
            return norm(f);
        }
    }
    None
}

fn global_change(path: &str) -> bool {
    GLOBAL_FILES.contains(&path) || (path.starts_with("requirements") && path.ends_with(".txt") && !path.contains('/'))
}

/// What an affected-tests run executes, recorded on the job.
#[derive(Debug, Clone, Serialize)]
pub struct Selection {
    pub base: Option<String>,
    pub base_sha: Option<String>,
    pub rev: Option<String>,
    pub changed_files: usize,
    /// Test paths run (files, or directories for a changed conftest.py); 0 on a full run.
    pub tests: usize,
    pub tests_total: usize,
    pub full_suite: Option<String>,
    pub uncovered: usize,
    pub analyze_ms: u64,
}

impl ImpactReport {
    pub fn selection(&self, run: &[String]) -> Selection {
        Selection {
            base: self.base.base.clone(),
            base_sha: self.base.base_sha.clone(),
            rev: self.rev.clone(),
            changed_files: self.changed.len(),
            tests: if self.full_suite.is_some() { 0 } else { run.len() },
            tests_total: self.tests_total,
            full_suite: self.full_suite.clone(),
            uncovered: self.uncovered.len(),
            analyze_ms: self.duration_ms,
        }
    }

    /// Paths to hand a test runner: selected test files that exist, with a changed non-root
    /// conftest.py standing for its whole directory.
    pub fn runnable_tests(&self, root: &Path) -> Vec<String> {
        let mut out: BTreeSet<String> = BTreeSet::new();
        for t in &self.tests {
            let name = t.rsplit('/').next().unwrap_or(t);
            if name == "conftest.py" {
                if let Some((dir, _)) = t.rsplit_once('/') {
                    out.insert(format!("{dir}/"));
                }
            } else if name != "__init__.py" && root.join(t).is_file() {
                out.insert(t.clone());
            }
        }
        // A directory covers the files inside it.
        let dirs: Vec<String> = out.iter().filter(|p| p.ends_with('/')).cloned().collect();
        out.retain(|p| p.ends_with('/') || !dirs.iter().any(|d| p.starts_with(d.as_str())));
        out.into_iter().collect()
    }

    /// The shell command that runs the selection. With a `template`, `{tests}` becomes the
    /// selected paths (nothing on a full-suite run, so the runner uses its own defaults);
    /// without one, the suggested per-ecosystem commands run in turn and the first failure's
    /// code is the result. None when no test is affected.
    pub fn test_command(&self, root: &Path, template: Option<&str>) -> Option<String> {
        let run = self.runnable_tests(root);
        if let Some(t) = template.filter(|t| !t.trim().is_empty()) {
            if !t.contains("{tests}") {
                return Some(t.to_string());
            }
            let args = if self.full_suite.is_some() {
                String::new()
            } else if run.is_empty() {
                return None;
            } else {
                run.iter().map(|p| shell_quote(p)).collect::<Vec<_>>().join(" ")
            };
            return Some(t.replace("{tests}", &args).trim().to_string());
        }
        let cmds: Vec<String> = if self.full_suite.is_some() {
            let mut c: Vec<String> = Vec::new();
            if self.tests_total > 0 && (root.join("pyproject.toml").exists() || root.join("pytest.ini").exists()) {
                c.push("pytest".into());
            }
            c.extend(self.packages.iter().filter_map(|p| p.command.clone()).filter(|x| !x.starts_with("pytest")));
            c
        } else if run.is_empty() {
            return None;
        } else {
            self.commands.clone()
        };
        if cmds.is_empty() {
            return None;
        }
        if cmds.len() == 1 && !cmds[0].starts_with("pytest") {
            return Some(cmds[0].clone());
        }
        // pytest exits 5 when a selection collects no tests: not a failure here.
        let mut s = String::from("rc=0");
        for c in &cmds {
            if c.starts_with("pytest") {
                s.push_str(&format!("; {c} || {{ r=$?; [ $r -eq 5 ] || [ $rc -ne 0 ] || rc=$r; }}"));
            } else {
                s.push_str(&format!("; {c} || {{ r=$?; [ $rc -ne 0 ] || rc=$r; }}"));
            }
        }
        s.push_str("; exit $rc");
        Some(s)
    }
}

pub struct Request<'a> {
    pub base: Option<&'a str>,
    pub configured_base: Option<&'a str>,
    pub rev: Option<&'a str>,
    pub depth: usize,
    /// Ignore changes to test files: which tests do the source changes alone select?
    pub sources_only: bool,
    /// Also select tests that mention a changed module by path or name.
    pub mentions: bool,
    /// Diff against `base` itself, not its merge-base with HEAD: everything that differs from that
    /// commit, as for a verified commit the branch was rebased away from.
    pub exact_base: bool,
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(crate::sysdetect::git()).arg("-C").arg(root).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Test files by path convention across ecosystems.
pub fn is_test_path(p: &str) -> bool {
    let lower = p.to_ascii_lowercase();
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    let in_test_dir = lower
        .split('/')
        .rev()
        .skip(1)
        .any(|d| matches!(d, "tests" | "test" | "__tests__" | "spec" | "e2e" | "testing"));
    let named = file.starts_with("test_")
        || file.ends_with("_test.py")
        || file.ends_with("_test.go")
        || file.ends_with("_test.rs")
        || file.ends_with("tests.cs")
        || file.ends_with("test.cs")
        || [".test.", ".spec.", ".e2e."].iter().any(|m| file.contains(m))
        || file == "conftest.py";
    // C# test projects: `Foo.Tests/`, `Foo.IntegrationTests/`, `UnitTests/`.
    let cs_test_dir = file.ends_with(".cs")
        && lower
            .split('/')
            .rev()
            .skip(1)
            .any(|d| d.ends_with(".tests") || d.ends_with("tests") || d.ends_with(".test"));
    let code =
        [".py", ".rs", ".go", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".cs"].iter().any(|e| file.ends_with(e));
    let named = named || cs_test_dir;
    code && (named || in_test_dir)
}

/// Parses `git diff -U0` into path → (status, new-side ranges).
fn parse_diff(out: &str) -> BTreeMap<String, (String, Vec<(usize, usize)>)> {
    let mut files: BTreeMap<String, (String, Vec<(usize, usize)>)> = BTreeMap::new();
    let mut old_path: Option<String> = None;
    let mut cur: Option<String> = None;
    for line in out.lines() {
        if line.starts_with("diff --git ") {
            old_path = None;
            cur = None;
        } else if let Some(p) = line.strip_prefix("--- ") {
            old_path = p.strip_prefix("a/").map(String::from);
        } else if let Some(p) = line.strip_prefix("+++ ") {
            match p.strip_prefix("b/") {
                Some(new) => {
                    let status = if old_path.is_none() { "added" } else { "modified" };
                    files.insert(new.to_string(), (status.into(), vec![]));
                    cur = Some(new.to_string());
                }
                None => {
                    if let Some(old) = old_path.take() {
                        files.insert(old, ("deleted".into(), vec![]));
                    }
                    cur = None;
                }
            }
        } else if line.starts_with("@@") {
            let Some(path) = &cur else { continue };
            // @@ -a,b +c,d @@
            let Some(plus) = line.split_whitespace().find(|w| w.starts_with('+')) else { continue };
            let mut it = plus.trim_start_matches('+').split(',');
            let start: usize = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
            let count: usize = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
            let range = if count == 0 { (start.max(1), start.max(1)) } else { (start, start + count - 1) };
            if let Some(f) = files.get_mut(path) {
                f.1.push(range);
            }
        }
    }
    files
}

fn overlaps(ranges: &[(usize, usize)], a: usize, b: usize) -> bool {
    ranges.iter().any(|&(x, y)| x <= b && a <= y)
}

pub fn analyze(root: &Path, idx: &CodeIndex, req: &Request) -> anyhow::Result<ImpactReport> {
    let start = std::time::Instant::now();
    let depth = req.depth.clamp(1, 6);
    let mut base = BaseInfo::default();
    let diff = match req.rev {
        Some(rev) => {
            anyhow::ensure!(!rev.starts_with('-'), "bad rev `{rev}`");
            // `A..B`: what B changed since A; else one commit against its parent.
            let (from, to) = match rev.split_once("..") {
                Some((a, b)) if !a.is_empty() && !b.is_empty() && !b.starts_with('.') => (a.to_string(), b.to_string()),
                _ => (format!("{rev}^"), rev.to_string()),
            };
            anyhow::ensure!(!to.starts_with('-'), "bad rev `{rev}`");
            git(root, &["diff", "-U0", "--no-renames", "--no-color", "--relative", &from, &to])
                .ok_or_else(|| anyhow::anyhow!("cannot diff `{to}` against `{from}`"))?
        }
        None => {
            base = resolve_base(root, req.base, req.configured_base);
            if req.exact_base
                && let Some(b) = req.base
                && let Some(sha) = git(root, &["rev-parse", "--verify", "-q", &format!("{b}^{{commit}}")])
            {
                base.base_sha = Some(sha.trim().to_string());
            }
            let sha = base
                .base_sha
                .clone()
                .ok_or_else(|| anyhow::anyhow!(base.note.clone().unwrap_or_else(|| "no base revision".into())))?;
            git(root, &["diff", "-U0", "--no-renames", "--no-color", "--relative", &sha]).unwrap_or_default()
        }
    };
    let mut diffs = parse_diff(&diff);
    if req.rev.is_none() {
        // Untracked files are new code too.
        if let Some(out) = git(root, &["ls-files", "-z", "--others", "--exclude-standard"]) {
            for p in out.split('\0').filter(|x| !x.is_empty()) {
                diffs.entry(p.to_string()).or_insert(("added".into(), vec![]));
            }
        }
    }

    if req.sources_only {
        diffs.retain(|p, _| !is_test_path(p));
    }

    // 1. Changed symbols, closed over same-file callers: a function that calls a changed helper
    //    behaves differently too, so its users are impacted.
    let mut changed: Vec<ChangedFile> = Vec::new();
    for (path, (status, ranges)) in &diffs {
        let all = idx.symbols_in(path);
        let mut hit: Vec<bool> =
            all.iter().map(|s| status == "added" || overlaps(ranges, s.line, s.end_line)).collect();
        for _ in 0..8 {
            let names: BTreeSet<&str> =
                all.iter().zip(&hit).filter(|(_, h)| **h).map(|(s, _)| s.name.as_str()).collect();
            let lines: Vec<usize> = names.iter().flat_map(|n| idx.occurrence_lines(path, n)).collect();
            let mut grew = false;
            for (i, s) in all.iter().enumerate() {
                if !hit[i] && lines.iter().any(|&l| l > s.line && l <= s.end_line) {
                    hit[i] = true;
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        let syms: Vec<ChangedSymbol> = all
            .iter()
            .zip(&hit)
            .filter(|(_, h)| **h)
            .map(|(s, _)| ChangedSymbol { id: s.id.clone(), name: s.name.clone(), kind: s.kind.clone(), line: s.line })
            .collect();
        changed.push(ChangedFile {
            path: path.clone(),
            status: status.clone(),
            ranges: ranges.clone(),
            symbols: syms,
            test: is_test_path(path),
        });
    }
    let changed_paths: BTreeSet<&str> = changed.iter().map(|c| c.path.as_str()).collect();

    // 2. Depth 1: files using a changed symbol's name.
    let mut impacted: HashMap<String, (usize, String)> = HashMap::new();
    // The names that reached each impacted file; `*` when a whole file did (module-level code,
    // a contract).
    let mut reached: HashMap<String, BTreeSet<String>> = HashMap::new();
    for c in &changed {
        let deps: BTreeSet<&str> = idx.dependents(&c.path).into_iter().collect();
        let family = idx.family_of(&c.path);
        let mut names: BTreeSet<&str> = c.symbols.iter().map(|s| s.name.as_str()).collect();
        names.retain(|n| n.len() >= 3 && !STOP_NAMES.contains(n));
        for name in names {
            let common = idx.definitions_named(name) > AMBIGUOUS_DEFS;
            for (user, _) in idx.files_using(name) {
                if changed_paths.contains(user) || (common && !deps.contains(user)) {
                    continue;
                }
                // Same name in another language is a coincidence; contracts link languages.
                if family.is_some() && idx.family_of(user) != family {
                    continue;
                }
                impacted.entry(user.to_string()).or_insert((1, name.to_string()));
                reached.entry(user.to_string()).or_default().insert(name.to_string());
            }
        }
        // A changed file the index knows but with no symbol-level match (e.g. module-level code):
        // its direct dependents are impacted.
        if c.symbols.is_empty() && idx.has_file(&c.path) {
            for user in deps {
                if !changed_paths.contains(user) {
                    impacted.entry(user.to_string()).or_insert((1, c.path.clone()));
                    reached
                        .entry(user.to_string())
                        .or_default()
                        .extend(idx.symbols_in(&c.path).into_iter().map(|s| s.name.clone()));
                }
            }
        }
    }

    // 2a. Cross-language contracts: consumers of a changed GraphQL resolver or HTTP route (a C#
    //     app calling a Python API), and code generated from a changed operation document.
    let contracts = idx.contracts();
    let mut contract_links: Vec<ContractLink> = Vec::new();
    for c in &changed {
        // Not the same-file closure: in a schema module every type reaches every resolver through
        // type references, and a type gaining a field breaks no existing caller. A resolver is
        // changed when its own lines are, or when it calls a function changed directly.
        let names: BTreeSet<&str> = match contracts.providers.get(&c.path) {
            Some(ps) if c.status != "added" => {
                let all = idx.symbols_in(&c.path);
                let direct_fns: Vec<&str> = all
                    .iter()
                    .filter(|s| {
                        matches!(s.kind.as_str(), "function" | "method") && overlaps(&c.ranges, s.line, s.end_line)
                    })
                    .map(|s| s.name.as_str())
                    .collect();
                let call_lines: Vec<usize> = direct_fns.iter().flat_map(|n| idx.occurrence_lines(&c.path, n)).collect();
                ps.iter()
                    .filter(|p| {
                        all.iter().any(|s| {
                            s.name == p.symbol
                                && s.line <= p.line
                                && p.line <= s.end_line
                                && (overlaps(&c.ranges, s.line, s.end_line)
                                    || call_lines.iter().any(|&l| l > s.line && l <= s.end_line))
                        })
                    })
                    .map(|p| p.symbol.as_str())
                    .collect()
            }
            _ => c.symbols.iter().map(|s| s.name.as_str()).collect(),
        };
        for (user, via) in contracts.impacted_by(&c.path, &names) {
            if changed_paths.contains(user.as_str()) {
                continue;
            }
            contract_links.push(ContractLink { from: c.path.clone(), to: user.clone(), via: via.clone() });
            reached.entry(user.clone()).or_default().insert("*".into());
            impacted.entry(user).or_insert((1, via));
        }
    }

    //     A resolver or route handler in another file that calls changed code changes too.
    let depth1: Vec<(String, String)> =
        impacted.iter().filter(|(_, (d, _))| *d == 1).map(|(p, (_, v))| (p.clone(), v.clone())).collect();
    for (path, via) in depth1 {
        let Some(ps) = contracts.providers.get(&path) else { continue };
        let lines = idx.occurrence_lines(&path, &via);
        if lines.is_empty() {
            continue;
        }
        let syms = idx.symbols_in(&path);
        let hit: BTreeSet<&str> = ps
            .iter()
            .filter(|p| {
                syms.iter().any(|s| {
                    s.name == p.symbol
                        && s.line <= p.line
                        && p.line <= s.end_line
                        && lines.iter().any(|&l| l >= s.line && l <= s.end_line)
                })
            })
            .map(|p| p.symbol.as_str())
            .collect();
        for (user, how) in contracts.impacted_by(&path, &hit) {
            if changed_paths.contains(user.as_str()) {
                continue;
            }
            contract_links.push(ContractLink { from: path.clone(), to: user.clone(), via: format!("{how} via {via}") });
            reached.entry(user.clone()).or_default().insert("*".into());
            impacted.entry(user).or_insert((2, path.clone()));
        }
    }

    // 2b. Tests that mention a changed module by import path, file path or distinctive file name
    //     (co-located tests, `from pkg.mod import …`, scripts run by path).
    let mentions = if req.mentions { mention_patterns(&changed) } else { vec![] };
    if !mentions.is_empty() {
        if let Ok(ac) = aho_corasick::AhoCorasick::new(mentions.iter().map(|(p, _)| p.as_str())) {
            for f in idx.files.iter().filter(|f| is_test_path(&f.path) && !changed_paths.contains(f.path.as_str())) {
                if let Some(m) = ac.find(f.content.as_bytes()) {
                    impacted.entry(f.path.clone()).or_insert((1, mentions[m.pattern().as_usize()].1.clone()));
                }
            }
        }
    }
    //     Tests that mention a distinctive string from the changed lines: an option, a flag, a
    //     setting or a key (`"max_warnings"`, `"--strict-markers"`). Strings in many tests say
    //     nothing about which ones.
    let literals = if req.mentions { changed_literals(idx, &changed) } else { vec![] };
    if !literals.is_empty() {
        if let Ok(ac) = aho_corasick::AhoCorasick::new(literals.iter()) {
            let tests: Vec<&crate::index::FileEntry> = idx
                .files
                .iter()
                .filter(|f| is_test_path(&f.path) && !changed_paths.contains(f.path.as_str()))
                .collect();
            let mut hits: Vec<Vec<usize>> = vec![Vec::new(); literals.len()];
            for (k, f) in tests.iter().enumerate() {
                let mut seen = std::collections::HashSet::new();
                for m in ac.find_overlapping_iter(f.content.as_bytes()) {
                    if seen.insert(m.pattern().as_usize()) {
                        hits[m.pattern().as_usize()].push(k);
                    }
                }
            }
            for (i, files) in hits.iter().enumerate() {
                if files.len() > MAX_LITERAL_TESTS {
                    continue;
                }
                for &k in files {
                    impacted.entry(tests[k].path.clone()).or_insert((1, format!("mentions \"{}\"", literals[i])));
                }
            }
        }
    }

    // 3. Depth 2+: in each impacted file, the functions and classes that use what reached it carry
    //    the change on, to the files using their names (tests don't propagate). Module-level code
    //    that uses it carries the whole file.
    let mut first: Vec<(String, usize)> =
        impacted.iter().filter(|(p, _)| !is_test_path(p)).map(|(p, (d, _))| (p.clone(), *d)).collect();
    first.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    let mut queue: VecDeque<(String, usize)> = first.into();
    while let Some((p, d)) = queue.pop_front() {
        if d >= depth {
            continue;
        }
        let names = reached.get(&p).cloned().unwrap_or_default();
        let carried = carried_names(idx, &p, &names);
        let deps: BTreeSet<&str> = idx.dependents(&p).into_iter().collect();
        let family = idx.family_of(&p);
        for name in carried.iter().filter(|n| n.len() >= 3 && !STOP_NAMES.contains(&n.as_str())) {
            let common = idx.definitions_named(name) > AMBIGUOUS_DEFS;
            for (user, _) in idx.files_using(name) {
                if user == p
                    || changed_paths.contains(user)
                    || (common && !deps.contains(user))
                    || (family.is_some() && idx.family_of(user) != family)
                {
                    continue;
                }
                let fresh = !impacted.contains_key(user);
                if fresh {
                    impacted.insert(user.to_string(), (d + 1, p.clone()));
                    if !is_test_path(user) {
                        queue.push_back((user.to_string(), d + 1));
                    }
                }
                if fresh || impacted.get(user).is_some_and(|x| x.0 == d + 1) {
                    reached.entry(user.to_string()).or_default().insert(name.clone());
                }
            }
        }
    }

    let mut imp: Vec<Impacted> = impacted
        .into_iter()
        .map(|(path, (depth, via))| Impacted { test: is_test_path(&path), path, depth, via })
        .collect();
    imp.sort_by(|a, b| (a.depth, &a.path).cmp(&(b.depth, &b.path)));

    // 4. Tests to run.
    let mut tests: BTreeSet<String> =
        changed.iter().filter(|c| c.test && c.status != "deleted").map(|c| c.path.clone()).collect();
    tests.extend(imp.iter().filter(|i| i.test).map(|i| i.path.clone()));
    let tests_total = idx.files.iter().filter(|f| is_test_path(&f.path)).count();

    // 4a. A conftest.py stands for its whole folder only when a hook, an autouse fixture or
    //     module-level code reaches the change. Otherwise it stands for the tests that use the
    //     fixtures that do (and the fixtures built on those).
    let changed_names: BTreeSet<&str> = changed
        .iter()
        .flat_map(|c| c.symbols.iter().map(|s| s.name.as_str()))
        .filter(|n| n.len() >= 3 && !STOP_NAMES.contains(n))
        .collect();
    let mut folder_wide: Option<String> = None;
    let conftests: Vec<String> =
        tests.iter().filter(|t| t.rsplit('/').next() == Some("conftest.py")).cloned().collect();
    for cf in conftests {
        let reach = match changed.iter().find(|c| c.path == cf) {
            Some(c) => conftest_changed(idx, c),
            None => match reached.get(&cf) {
                Some(n) if n.contains("*") => Reach::Folder("uses a changed contract".into()),
                Some(n) => conftest_uses(idx, &cf, &n.iter().map(String::as_str).collect()),
                None => conftest_uses(idx, &cf, &changed_names),
            },
        };
        let dir = cf.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
        match reach {
            Reach::Fixtures(fixtures) => {
                tests.remove(&cf);
                for name in &fixtures {
                    for (user, _) in idx.files_using(name) {
                        if user != cf && user.starts_with(&dir) && is_test_path(user) {
                            tests.insert(user.to_string());
                        }
                    }
                }
            }
            Reach::Folder(why) => {
                let all = idx.files.iter().filter(|f| is_test_path(&f.path)).all(|f| f.path.starts_with(&dir));
                if all && folder_wide.is_none() {
                    folder_wide = Some(format!("`{cf}` {why}, and every test is under it"));
                }
            }
            Reach::Nothing => {
                tests.remove(&cf);
            }
        }
    }

    // 4b. A selection that reaches every test file of the suite (the folders pytest's
    //     `testpaths` names, or else the whole repository) is the whole suite, and says so: the
    //     runner then uses its own defaults instead of a list of every file.
    if folder_wide.is_none() {
        let suite = pytest_testpaths(root);
        let in_suite = |p: &str| suite.as_ref().is_none_or(|ds| ds.iter().any(|d| p.starts_with(d.as_str())));
        let all: Vec<&str> = idx
            .files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| is_test_path(p) && in_suite(p) && !p.ends_with("conftest.py") && !p.ends_with("__init__.py"))
            .collect();
        let dirs: Vec<String> = tests
            .iter()
            .filter(|t| t.rsplit('/').next() == Some("conftest.py"))
            .map(|t| t.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default())
            .collect();
        let reached =
            all.iter().filter(|p| tests.contains(**p) || dirs.iter().any(|d| p.starts_with(d.as_str()))).count();
        if all.len() >= 2 && reached == all.len() {
            folder_wide = Some(format!("the change reaches all {} test files", all.len()));
        }
    }

    // 5. Packages and commands.
    let mut pk = Packages::new(root);
    let mut per_pkg: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for c in changed.iter().filter(|c| c.status != "deleted") {
        if let Some(d) = pk.owner(&c.path) {
            per_pkg.entry(d).or_default().0 += 1;
        }
    }
    for i in &imp {
        if let Some(d) = pk.owner(&i.path) {
            per_pkg.entry(d).or_default().1 += 1;
        }
    }
    let packages: Vec<Package> = per_pkg
        .into_iter()
        .filter_map(|(dir, (c, i))| {
            let m = pk.manifest(&dir)?;
            Some(Package {
                dir,
                kind: m.kind.into(),
                name: m.name.clone(),
                command: m.command.clone(),
                changed: c,
                impacted: i,
            })
        })
        .collect();
    let commands = commands_for(&tests, &packages, &mut pk);

    let impacted_total = imp.len();
    imp.truncate(MAX_LISTED);
    let uncovered: Vec<String> = changed
        .iter()
        .filter(|c| {
            c.path.rsplit_once('.').is_some_and(|(_, e)| UNCOVERED_EXT.contains(&e.to_ascii_lowercase().as_str()))
        })
        .map(|c| c.path.clone())
        .collect();
    let full_suite = changed
        .iter()
        .find(|c| global_change(&c.path))
        .map(|c| format!("`{}` changed: it can affect every test", c.path))
        .or(folder_wide);
    Ok(ImpactReport {
        base,
        rev: req.rev.map(String::from),
        depth,
        changed,
        impacted_total,
        impacted: imp,
        full_suite,
        uncovered,
        contract_links,
        tests: tests.into_iter().collect(),
        tests_total,
        packages,
        commands,
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

/// What a conftest.py's use of the change reaches.
#[derive(Debug, PartialEq)]
enum Reach {
    /// These fixtures (and the conftest's fixtures built on them) use it: the tests using them.
    Fixtures(BTreeSet<String>),
    /// A hook, an autouse fixture or module-level code uses it: every test in the folder.
    Folder(String),
    /// Only imports mention it.
    Nothing,
}

fn is_import(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("import ") || t.starts_with("from ") || t.starts_with(')') || (t.ends_with(',') && !t.contains('('))
}

/// What a line of a file belongs to, for deciding what a use there affects.
enum Owner {
    /// The symbol (index into the list given) whose lines hold it; a decorator belongs to the
    /// definition under it.
    Sym(usize),
    /// An import, a blank line or a comment: nothing runs.
    Nothing,
    /// Code at module level: it runs on import.
    Module,
}

fn owner_of(syms: &[&crate::index::Symbol], text: &[&str], l: usize) -> Owner {
    if let Some(i) = syms
        .iter()
        .enumerate()
        .filter(|(_, s)| s.line <= l && l <= s.end_line)
        .min_by_key(|(_, s)| s.end_line - s.line)
        .map(|(i, _)| i)
    {
        return Owner::Sym(i);
    }
    let t = text.get(l.wrapping_sub(1)).map(|t| t.trim()).unwrap_or("");
    if t.starts_with('@') {
        if let Some(i) = syms
            .iter()
            .enumerate()
            .filter(|(_, s)| s.line > l && s.line <= l + 12)
            .min_by_key(|(_, s)| (s.line, std::cmp::Reverse(s.end_line)))
            .map(|(i, _)| i)
        {
            return Owner::Sym(i);
        }
    }
    if t.is_empty() || t.starts_with('#') || t.starts_with("//") || is_import(t) {
        Owner::Nothing
    } else {
        Owner::Module
    }
}

/// The names of `path`'s symbols that use any of `names` (the innermost symbol around each use),
/// closed over the symbols in the file that use those. A use in module-level code, or `*`,
/// carries every name the file defines.
fn carried_names(idx: &CodeIndex, path: &str, names: &BTreeSet<String>) -> BTreeSet<String> {
    let syms = idx.symbols_in(path);
    let all = || syms.iter().map(|s| s.name.clone()).collect::<BTreeSet<String>>();
    if names.contains("*") {
        return all();
    }
    let content = idx.file_content(path).unwrap_or_default();
    let text: Vec<&str> = content.lines().collect();
    let mut hit: BTreeSet<usize> = BTreeSet::new();
    let mut seed: Vec<&str> = names.iter().map(String::as_str).collect();
    for round in 0..8 {
        let before = hit.len();
        for n in &seed {
            for l in idx.occurrence_lines(path, n) {
                match owner_of(&syms, &text, l) {
                    // Its own definition of a name isn't a use of it.
                    Owner::Sym(i) if syms[i].line == l && syms[i].name == *n => {}
                    Owner::Sym(i) => {
                        hit.insert(i);
                    }
                    Owner::Nothing => {}
                    Owner::Module if round == 0 => return all(),
                    Owner::Module => {}
                }
            }
        }
        if hit.len() == before {
            break;
        }
        seed = hit.iter().map(|&i| syms[i].name.as_str()).collect();
    }
    hit.into_iter().map(|i| syms[i].name.clone()).collect()
}

/// The conftest's top-level functions and classes whose lines contain `lines`, closed over the
/// ones that use them (a fixture taking another as a parameter); or why the whole folder counts.
fn conftest_reach(idx: &CodeIndex, path: &str, lines: &[usize], what: &str) -> Reach {
    let syms = idx.symbols_in(path);
    let top: Vec<&crate::index::Symbol> = syms.iter().copied().filter(|s| s.container.is_none()).collect();
    let content = idx.file_content(path).unwrap_or_default();
    let text: Vec<&str> = content.lines().collect();
    let mut hit: BTreeSet<usize> = BTreeSet::new();
    for &l in lines {
        match owner_of(&top, &text, l) {
            Owner::Sym(i) => {
                hit.insert(i);
            }
            Owner::Nothing => {}
            Owner::Module => return Reach::Folder(format!("runs {what} at module level (line {l})")),
        }
    }
    for _ in 0..8 {
        let names: Vec<&str> = hit.iter().map(|&i| top[i].name.as_str()).collect();
        let uses: Vec<usize> = names.iter().flat_map(|n| idx.occurrence_lines(path, n)).collect();
        let before = hit.len();
        for (i, s) in top.iter().enumerate() {
            if uses.iter().any(|&l| {
                s.line <= l && l <= s.end_line && !(l == s.line && names.contains(&s.name.as_str()) && hit.contains(&i))
            }) {
                hit.insert(i);
            }
        }
        if hit.len() == before {
            break;
        }
    }
    if hit.is_empty() {
        return Reach::Nothing;
    }
    for &i in &hit {
        let s = top[i];
        if s.name.starts_with("pytest_") {
            return Reach::Folder(format!("uses {what} in the hook `{}`", s.name));
        }
        // Decorators sit right above the definition.
        let above = text[..s.line.saturating_sub(1).min(text.len())]
            .iter()
            .rev()
            .take_while(|t| {
                t.trim_start().starts_with('@') || t.trim_start().starts_with(')') || t.trim().ends_with(',')
            })
            .any(|t| t.contains("autouse=True"));
        if above || text.get(s.line.wrapping_sub(1)).is_some_and(|t| t.contains("autouse=True")) {
            return Reach::Folder(format!("uses {what} in the autouse fixture `{}`", s.name));
        }
    }
    Reach::Fixtures(hit.into_iter().map(|i| top[i].name.clone()).collect())
}

/// A conftest.py that uses changed code (`names`), without changing itself.
fn conftest_uses(idx: &CodeIndex, path: &str, names: &BTreeSet<&str>) -> Reach {
    let lines: Vec<usize> = names.iter().flat_map(|n| idx.occurrence_lines(path, n)).collect();
    let what = match names.len() {
        1 => format!("`{}`", names.iter().next().unwrap()),
        _ => "the changed code".to_string(),
    };
    conftest_reach(idx, path, &lines, &what)
}

/// A changed conftest.py: its changed lines.
fn conftest_changed(idx: &CodeIndex, c: &ChangedFile) -> Reach {
    if c.status == "added" || c.ranges.is_empty() {
        return Reach::Folder("is new".into());
    }
    let lines: Vec<usize> = c.ranges.iter().flat_map(|&(a, b)| a..=b).collect();
    conftest_reach(idx, &c.path, &lines, "changed code")
}

/// A string from changed lines found in more test files than this doesn't single any out.
const MAX_LITERAL_TESTS: usize = 12;

/// Distinctive string literals on the changed lines of code files: names with `_`, `-`, `.` or
/// `:` inside, such as option names, flags and keys. Plain words and prose are left out.
fn changed_literals(idx: &CodeIndex, changed: &[ChangedFile]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in changed.iter().filter(|c| !c.test && c.status == "modified") {
        let Some(content) = idx.file_content(&c.path) else { continue };
        let lines: Vec<&str> = content.lines().collect();
        for &(a, b) in &c.ranges {
            for l in a..=b.min(lines.len()) {
                let line = lines[l - 1];
                let t = line.trim_start();
                if t.starts_with('#') || t.starts_with("//") {
                    continue;
                }
                for q in ['"', '\''] {
                    let mut parts = line.split(q);
                    parts.next();
                    while let Some(lit) = parts.next() {
                        let ok = (6..=60).contains(&lit.len())
                            && lit.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
                            && lit.bytes().any(|b| matches!(b, b'_' | b'-' | b'.' | b':'))
                            && lit.bytes().filter(|b| b.is_ascii_alphabetic()).count() >= 4
                            && !lit.starts_with('.');
                        if ok && !out.iter().any(|x| x == lit) {
                            out.push(lit.to_string());
                        }
                        // Skip the text between this literal and the next.
                        parts.next();
                    }
                }
            }
        }
    }
    out
}

/// File stems too generic to identify a module on their own.
const GENERIC_STEMS: &[&str] = &[
    "index",
    "utils",
    "util",
    "helpers",
    "helper",
    "types",
    "config",
    "constants",
    "main",
    "__init__",
    "models",
    "schema",
    "schemas",
    "common",
    "base",
    "client",
    "server",
    "service",
    "services",
    "handler",
    "handlers",
    "api",
    "routes",
    "settings",
    "lib",
    "mod",
    "app",
    "core",
    "test",
    "tests",
    "conftest",
    "setup",
    "errors",
    "exceptions",
];

/// Strings whose presence in a test file links it to a changed source file, with a label.
fn mention_patterns(changed: &[ChangedFile]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |p: String, why: &str| {
        if p.len() >= 6 && !out.iter().any(|(x, _)| *x == p) {
            out.push((p, why.to_string()));
        }
    };
    for c in changed.iter().filter(|c| !c.test && c.status != "deleted") {
        let p = c.path.as_str();
        let Some((noext, ext)) = p.rsplit_once('.') else { continue };
        if !["py", "rs", "go", "ts", "tsx", "js", "jsx", "mjs", "cjs"].contains(&ext) {
            // Config and data files (workflows, schemas, fixtures) are read by path.
            let segs: Vec<&str> = p.split('/').collect();
            if segs.len() >= 2 {
                add(segs[segs.len() - 2..].join("/"), &format!("mentions {p}"));
            } else if p.len() >= 10 {
                add(p.to_string(), &format!("mentions {p}"));
            }
            continue;
        }
        let parts: Vec<&str> = noext.split('/').collect();
        let stem = *parts.last().unwrap_or(&"");
        let generic = GENERIC_STEMS.contains(&stem);
        let module =
            if stem == "__init__" || stem == "index" || stem == "mod" { &parts[..parts.len() - 1] } else { &parts[..] };
        let label = format!("mentions {p}");
        if ext == "py" && module.len() >= 2 {
            // Last two module segments in dotted form: `permissions.lease_visibility`.
            add(module[module.len() - 2..].join("."), &label);
        }
        if module.len() >= 2 {
            // Path form, for imports and scripts run by path: `drivers/trilift_cycles`.
            add(module[module.len() - 2..].join("/"), &label);
        }
        if !generic && stem.len() >= 8 {
            add(stem.to_string(), &label);
        }
    }
    out
}

/// Test commands: pytest with the selected Python test files, and each JS/Rust/Go package's own
/// test command when one of its tests (or, for Rust and Go, its code) is affected.
fn commands_for(tests: &BTreeSet<String>, packages: &[Package], pk: &mut Packages) -> Vec<String> {
    let mut cmds = Vec::new();
    let py: Vec<&String> = tests.iter().filter(|t| t.ends_with(".py") && !t.ends_with("conftest.py")).collect();
    if !py.is_empty() {
        let mut c = String::from("pytest");
        for t in &py {
            c.push(' ');
            c.push_str(&shell_quote(t));
        }
        cmds.push(c);
    }
    // C#: `dotnet test` per test project, filtered to the selected test classes (file name = class
    // name by convention); the whole project when the selection is large.
    let mut cs: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for t in tests.iter().filter(|t| t.ends_with(".cs")) {
        if let Some(d) = pk.owner(t) {
            let stem = t.rsplit('/').next().unwrap_or(t).trim_end_matches(".cs").to_string();
            cs.entry(d).or_default().insert(stem);
        }
    }
    for (dir, classes) in cs {
        let Some(m) = pk.manifest(&dir) else { continue };
        let Some(base) = m.command.clone().filter(|_| m.kind == "dotnet-test") else { continue };
        if classes.len() > 60 {
            cmds.push(base);
        } else {
            let filter = classes.iter().map(|c| format!("FullyQualifiedName~{c}")).collect::<Vec<_>>().join("|");
            cmds.push(format!("{base} --filter {}", shell_quote(&filter)));
        }
    }
    let js_test_pkgs: BTreeSet<String> = tests
        .iter()
        .filter(|t| [".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"].iter().any(|e| t.ends_with(e)))
        .filter_map(|t| pk.owner(t))
        .collect();
    for p in packages {
        let Some(cmd) = &p.command else { continue };
        let wanted = match p.kind.as_str() {
            "cargo" | "go" => true,
            "npm" => js_test_pkgs.contains(&p.dir),
            _ => false,
        };
        if wanted && !cmds.contains(cmd) {
            cmds.push(cmd.clone());
        }
    }
    cmds
}

pub(crate) fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+=:@".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

struct Manifest {
    kind: &'static str,
    name: Option<String>,
    command: Option<String>,
}

/// Finds the package (nearest manifest directory) owning a file, with caching.
struct Packages {
    root: PathBuf,
    owners: HashMap<String, Option<String>>,
    manifests: HashMap<String, Option<Manifest>>,
    pm: &'static str,
}

impl Packages {
    fn new(root: &Path) -> Packages {
        let pm = if root.join("pnpm-lock.yaml").exists() {
            "pnpm"
        } else if root.join("yarn.lock").exists() {
            "yarn"
        } else {
            "npm"
        };
        Packages { root: root.to_path_buf(), owners: HashMap::new(), manifests: HashMap::new(), pm }
    }

    /// Directory (relative, "" for the root) of the nearest package manifest above `path`.
    fn owner(&mut self, path: &str) -> Option<String> {
        let mut dirs: Vec<String> = Vec::new();
        let mut d = Path::new(path).parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
        loop {
            if let Some(hit) = self.owners.get(&d) {
                let hit = hit.clone();
                for x in dirs {
                    self.owners.insert(x, hit.clone());
                }
                return hit;
            }
            dirs.push(d.clone());
            if self.manifest(&d).is_some() {
                for x in dirs {
                    self.owners.insert(x, Some(d.clone()));
                }
                return Some(d);
            }
            if d.is_empty() {
                break;
            }
            d = match d.rfind('/') {
                Some(i) => d[..i].to_string(),
                None => String::new(),
            };
        }
        for x in dirs {
            self.owners.insert(x, None);
        }
        None
    }

    fn manifest(&mut self, dir: &str) -> Option<&Manifest> {
        if !self.manifests.contains_key(dir) {
            let m = self.read_manifest(dir);
            self.manifests.insert(dir.to_string(), m);
        }
        self.manifests.get(dir).and_then(|m| m.as_ref())
    }

    fn read_manifest(&self, dir: &str) -> Option<Manifest> {
        let abs = self.root.join(dir);
        let at = if dir.is_empty() { ".".to_string() } else { dir.to_string() };
        if let Ok(t) = std::fs::read_to_string(abs.join("Cargo.toml")) {
            let v: toml::Value = toml::from_str(&t).ok()?;
            let name = v.get("package").and_then(|p| p.get("name")).and_then(|n| n.as_str()).map(String::from);
            // A virtual workspace manifest has no [package]: not a package of its own.
            let name = name?;
            return Some(Manifest { kind: "cargo", command: Some(format!("cargo test -p {name}")), name: Some(name) });
        }
        if let Ok(t) = std::fs::read_to_string(abs.join("package.json")) {
            let v: serde_json::Value = serde_json::from_str(&t).ok()?;
            let name = v["name"].as_str().map(String::from);
            let has_test = v["scripts"]["test"].as_str().is_some_and(|s| !s.contains("no test specified"));
            let command = has_test.then(|| match (self.pm, &name) {
                ("pnpm", Some(n)) => format!("pnpm --filter {} test", shell_quote(n)),
                ("yarn", Some(n)) => format!("yarn workspace {} test", shell_quote(n)),
                _ => format!("npm --prefix {} test", shell_quote(&at)),
            });
            return Some(Manifest { kind: "npm", name, command });
        }
        if let Ok(t) = std::fs::read_to_string(abs.join("pyproject.toml")) {
            let v: Option<toml::Value> = toml::from_str(&t).ok();
            let name = v
                .as_ref()
                .and_then(|v| v.get("project").or_else(|| v.get("tool").and_then(|t| t.get("poetry"))))
                .and_then(|p| p.get("name"))
                .and_then(|n| n.as_str())
                .map(String::from);
            return Some(Manifest { kind: "python", name, command: None });
        }
        if let Some(proj) = std::fs::read_dir(&abs)
            .ok()
            .and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "csproj")))
        {
            let name = proj.file_stem().map(|n| n.to_string_lossy().to_string());
            let text = std::fs::read_to_string(&proj).unwrap_or_default();
            let is_test = text.contains("Microsoft.NET.Test.Sdk")
                || text.contains("xunit")
                || text.contains("NUnit")
                || text.contains("MSTest")
                || name.as_deref().is_some_and(|n| n.ends_with("Tests"));
            let rel = if dir.is_empty() {
                proj.file_name().unwrap().to_string_lossy().to_string()
            } else {
                format!("{dir}/{}", proj.file_name().unwrap().to_string_lossy())
            };
            return Some(Manifest {
                kind: if is_test { "dotnet-test" } else { "dotnet" },
                name,
                command: is_test.then(|| format!("dotnet test {}", shell_quote(&rel))),
            });
        }
        if abs.join("go.mod").exists() {
            return Some(Manifest {
                kind: "go",
                name: None,
                command: Some(format!(
                    "go test ./{}...",
                    if dir.is_empty() { String::new() } else { format!("{dir}/") }
                )),
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pytest_testpaths() {
        let t = std::env::temp_dir().join(format!("gm-testpaths-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        assert_eq!(pytest_testpaths(&t), None);
        std::fs::write(
            t.join("setup.cfg"),
            "[metadata]\nname = x\n[tool:pytest]\ntestpaths =\n    tests\n    ./docs/\naddopts = -q\n",
        )
        .unwrap();
        assert_eq!(pytest_testpaths(&t), Some(vec!["tests/".to_string(), "docs/".to_string()]));
        std::fs::write(t.join("pyproject.toml"), "[tool.pytest.ini_options]\ntestpaths = [\"testing\"]\n").unwrap();
        assert_eq!(pytest_testpaths(&t), Some(vec!["testing/".to_string()]));
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn test_paths() {
        for p in [
            "tests/test_api.py",
            "pkg/foo_test.go",
            "web/src/a.test.tsx",
            "src/__tests__/x.ts",
            "tests/conftest.py",
            "e2e/login.spec.ts",
        ] {
            assert!(is_test_path(p), "{p}");
        }
        for p in ["src/api.py", "tests/fixtures/data.json", "README.md", "src/testing_utils.rs"] {
            assert!(!is_test_path(p), "{p}");
        }
    }

    #[test]
    fn diff_parsing() {
        let d = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -3,0 +4,2 @@\n+x\n+y\n@@ -10 +12 @@\n-a\n+b\n\
                 diff --git a/new.py b/new.py\nnew file mode 100644\n--- /dev/null\n+++ b/new.py\n@@ -0,0 +1,3 @@\n+1\n\
                 diff --git a/gone.go b/gone.go\ndeleted file mode 100644\n--- a/gone.go\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-x\n";
        let f = parse_diff(d);
        assert_eq!(f["src/a.rs"], ("modified".into(), vec![(4, 5), (12, 12)]));
        assert_eq!(f["new.py"].0, "added");
        assert_eq!(f["gone.go"].0, "deleted");
    }

    #[test]
    fn python_resolver_change_selects_csharp_tests() {
        let t = std::env::temp_dir().join(format!("gm-xlang-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            let p = t.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        let schema = |body: &str| {
            format!(
                "import strawberry\n\n@strawberry.type\nclass Wells:\n    @strawberry.field\n    def pressure_reading(self) -> int:\n        return 0\n\n@strawberry.type\nclass Query:\n    @strawberry.field\n    def well_pressure(self, well_id: int) -> int:\n        {body}\n\n    @strawberry.field\n    def other_thing(self) -> int:\n        return 2\n"
            )
        };
        w("api/schema.py", &schema("return 1"));
        w("mobile/Ops/WellPressure.graphql", "query wellPressure($id: Int!) {\n  wellPressure(wellId: $id)\n}\n");
        w("mobile/Ops/OtherThing.graphql", "query otherThing { otherThing }\n");
        w("mobile/App/App.csproj", "<Project Sdk=\"Microsoft.NET.Sdk\"></Project>\n");
        w(
            "mobile/App/PressureService.cs",
            "namespace App;\npublic class PressureService\n{\n    public async Task<int> ReadPressure(IClient client)\n    {\n        var r = await client.WellPressure.ExecuteAsync(1);\n        return r.Data.WellPressure;\n    }\n}\n",
        );
        w(
            "mobile/App/OtherService.cs",
            "namespace App;\npublic class OtherService\n{\n    public Task Load(IClient c) => c.OtherThing.ExecuteAsync();\n}\n",
        );
        w(
            "mobile/UnitTests/UnitTests.csproj",
            "<Project Sdk=\"Microsoft.NET.Sdk\"><ItemGroup><PackageReference Include=\"Microsoft.NET.Test.Sdk\" /></ItemGroup></Project>\n",
        );
        w(
            "mobile/UnitTests/PressureServiceTests.cs",
            "namespace UnitTests;\npublic class PressureServiceTests\n{\n    public void ReadsPressure() { var s = new PressureService(); }\n}\n",
        );
        w(
            "mobile/UnitTests/OtherServiceTests.cs",
            "namespace UnitTests;\npublic class OtherServiceTests\n{\n    public void Loads() { var s = new OtherService(); }\n}\n",
        );
        let g = |args: &[&str]| {
            assert!(
                Command::new(crate::sysdetect::git()).arg("-C").arg(&t).args(args).output().unwrap().status.success()
            )
        };
        g(&["init", "-q", "-b", "main"]);
        g(&["add", "-A"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
        w("api/schema.py", &schema("return 1 + 0"));
        let idx = CodeIndex::build(&t).unwrap();
        let r = analyze(
            &t,
            &idx,
            &Request {
                base: None,
                configured_base: None,
                rev: None,
                depth: 3,
                sources_only: false,
                mentions: false,
                exact_base: false,
            },
        )
        .unwrap();
        let to: Vec<&str> = r.contract_links.iter().map(|l| l.to.as_str()).collect();
        assert!(to.contains(&"mobile/App/PressureService.cs"), "{to:?}");
        assert!(!to.iter().any(|p| p.contains("Other")), "{to:?}");
        assert!(r.tests.contains(&"mobile/UnitTests/PressureServiceTests.cs".to_string()), "{:?}", r.tests);
        assert!(!r.tests.contains(&"mobile/UnitTests/OtherServiceTests.cs".to_string()), "{:?}", r.tests);
        assert!(r.uncovered.is_empty());
        assert_eq!(
            r.commands,
            vec!["dotnet test mobile/UnitTests/UnitTests.csproj --filter 'FullyQualifiedName~PressureServiceTests'"]
        );
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn conftest_stands_for_the_tests_using_its_fixtures() {
        let t = std::env::temp_dir().join(format!("gm-conftest-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            let p = t.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w("src/lib/pricing.py", "def compute_total(items):\n    return sum(items)\n\ndef log_setup():\n    return 1\n");
        w(
            "testing/conftest.py",
            "import pytest\nfrom lib.pricing import compute_total, log_setup\n\n@pytest.fixture\ndef total():\n    return compute_total([1])\n\n@pytest.fixture\ndef doubled(total):\n    return total * 2\n\n@pytest.fixture\ndef unrelated():\n    return 3\n\ndef pytest_configure(config):\n    log_setup()\n",
        );
        w("testing/test_total.py", "def test_total(total):\n    assert total == 1\n");
        w("testing/test_doubled.py", "def test_doubled(doubled):\n    assert doubled == 2\n");
        w("testing/test_unrelated.py", "def test_unrelated(unrelated):\n    assert unrelated == 3\n");
        let g = |args: &[&str]| {
            assert!(
                Command::new(crate::sysdetect::git()).arg("-C").arg(&t).args(args).output().unwrap().status.success()
            )
        };
        g(&["init", "-q", "-b", "main"]);
        g(&["add", "-A"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
        let req = Request {
            base: None,
            configured_base: None,
            rev: None,
            depth: 3,
            sources_only: false,
            mentions: false,
            exact_base: false,
        };

        // The conftest uses the changed function in a fixture: the tests using that fixture, and
        // the fixture built on it, not the whole folder.
        w(
            "src/lib/pricing.py",
            "def compute_total(items):\n    return sum(items) * 1\n\ndef log_setup():\n    return 1\n",
        );
        let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
        assert_eq!(r.runnable_tests(&t), vec!["testing/test_doubled.py", "testing/test_total.py"]);
        assert!(r.full_suite.is_none(), "{:?}", r.full_suite);

        // A hook uses it: every test under testing/, which is all of them, and the report says so.
        w("src/lib/pricing.py", "def compute_total(items):\n    return sum(items)\n\ndef log_setup():\n    return 2\n");
        let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
        assert_eq!(r.runnable_tests(&t), vec!["testing/"]);
        assert!(
            r.full_suite.as_deref().is_some_and(|w| w.contains("pytest_configure") && w.contains("every test")),
            "{:?}",
            r.full_suite
        );

        // A change to one fixture in the conftest itself: the tests using it.
        g(&["checkout", "-q", "--", "."]);
        let c = std::fs::read_to_string(t.join("testing/conftest.py")).unwrap().replace("return 3", "return 4");
        w("testing/conftest.py", &c);
        let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
        assert_eq!(r.runnable_tests(&t), vec!["testing/test_unrelated.py"]);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn impact_follows_users_to_tests() {
        let t = std::env::temp_dir().join(format!("gm-impact-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            let p = t.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w(
            "lib/pricing.py",
            "def compute_total(items):\n    return sum(items)\n\ndef unrelated_helper():\n    return 1\n",
        );
        w(
            "lib/cart.py",
            "from lib.pricing import compute_total\n\ndef checkout_cart(c):\n    return compute_total(c)\n",
        );
        w(
            "tests/test_cart.py",
            "from lib.cart import checkout_cart\n\ndef test_checkout():\n    assert checkout_cart([1]) == 1\n",
        );
        w(
            "tests/test_other.py",
            "from lib.pricing import unrelated_helper\n\ndef test_other():\n    assert unrelated_helper() == 1\n",
        );
        let g = |args: &[&str]| {
            assert!(
                Command::new(crate::sysdetect::git()).arg("-C").arg(&t).args(args).output().unwrap().status.success()
            )
        };
        g(&["init", "-q", "-b", "main"]);
        g(&["add", "-A"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "base"]);
        w(
            "lib/pricing.py",
            "def compute_total(items):\n    return sum(items) * 1\n\ndef unrelated_helper():\n    return 1\n",
        );
        let idx = CodeIndex::build(&t).unwrap();
        let r = analyze(
            &t,
            &idx,
            &Request {
                base: None,
                configured_base: None,
                rev: None,
                depth: 3,
                sources_only: false,
                mentions: false,
                exact_base: false,
            },
        )
        .unwrap();
        assert_eq!(r.changed.len(), 1);
        assert_eq!(r.changed[0].symbols.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["compute_total"]);
        assert!(r.tests.contains(&"tests/test_cart.py".to_string()), "{:?}", r.tests);
        assert!(!r.tests.contains(&"tests/test_other.py".to_string()), "{:?}", r.tests);
        assert_eq!(r.commands, vec!["pytest tests/test_cart.py"]);
        assert!(r.full_suite.is_none());
        assert_eq!(
            r.test_command(&t, Some("python -m pytest -q {tests}")).as_deref(),
            Some("python -m pytest -q tests/test_cart.py")
        );
        assert_eq!(
            r.test_command(&t, None).as_deref(),
            Some("rc=0; pytest tests/test_cart.py || { r=$?; [ $r -eq 5 ] || [ $rc -ne 0 ] || rc=$r; }; exit $rc")
        );

        let req = Request {
            base: None,
            configured_base: None,
            rev: None,
            depth: 3,
            sources_only: false,
            mentions: false,
            exact_base: false,
        };
        // A new conftest.py stands for its directory.
        w("tests/conftest.py", "import pytest\n");
        let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
        assert_eq!(r.runnable_tests(&t), vec!["tests/"]);
        g(&["add", "-A"]);
        g(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "conftest"]);

        // Dependencies changed: the whole suite, with the runner's own defaults.
        w("uv.lock", "version = 1\n");
        let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
        assert!(r.full_suite.as_deref().unwrap().contains("uv.lock"));
        assert_eq!(r.test_command(&t, Some("python -m pytest -q {tests}")).as_deref(), Some("python -m pytest -q"));

        // Back to the base: nothing to run.
        g(&["checkout", "-q", "--", "."]);
        g(&["clean", "-qfd"]);
        let r = analyze(&t, &CodeIndex::build(&t).unwrap(), &req).unwrap();
        assert_eq!(r.test_command(&t, Some("pytest {tests}")), None);
        assert_eq!(r.test_command(&t, None), None);
        let _ = std::fs::remove_dir_all(&t);
    }
}
