//! Change impact: which symbols a change touches, who uses them, and which tests and packages
//! to run. Works on the working tree vs a base (default) or on a single commit (`rev`).
//!
//! Matching is name-based like the rest of the index: a file is impacted when it uses the name of
//! a changed symbol. Names with many definitions only count in files that already depend on the
//! changed file, so common names don't pull in the whole repo.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::Path;

use serde::Serialize;

use crate::checks::{BaseInfo, resolve_base};
use crate::git;
use crate::index::{CodeIndex, STOP_NAMES};

mod commands;
mod mentions;
mod reach;

pub use commands::Selection;
pub(crate) use commands::shell_quote;
use commands::{Packages, commands_for, pytest_testpaths};
use mentions::{MAX_LITERAL_TESTS, changed_literals, mention_patterns};
use reach::{Reach, carried_names, conftest_changed, conftest_uses};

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
    /// Which tree the code graph came from: the checkout, or (for `rev`) the commit's own tree.
    pub graph: String,
    /// Set when the graph is a commit's tree rather than the checkout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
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

fn global_change(path: &str) -> bool {
    GLOBAL_FILES.contains(&path) || (path.starts_with("requirements") && path.ends_with(".txt") && !path.contains('/'))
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
    /// With `rev`: trace the commit through an index of its own tree when the checkout isn't that
    /// commit (exact, and slower), instead of through the checkout's index.
    pub tree_index: bool,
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

/// The commit `rev` names (`A..B`: B), and the diff `rev` stands for.
fn rev_diff(root: &Path, rev: &str) -> anyhow::Result<(String, String, String)> {
    anyhow::ensure!(!rev.starts_with('-'), "bad rev `{rev}`");
    // `A..B`: what B changed since A; else one commit against its parent.
    let (from, to) = match rev.split_once("..") {
        Some((a, b)) if !a.is_empty() && !b.is_empty() && !b.starts_with('.') => (a.to_string(), b.to_string()),
        _ => (format!("{rev}^"), rev.to_string()),
    };
    anyhow::ensure!(!to.starts_with('-'), "bad rev `{rev}`");
    let diff = git::read(root, &["diff", "-U0", "--no-renames", "--no-color", "--relative", &from, &to])
        .ok_or_else(|| anyhow::anyhow!("cannot diff `{to}` against `{from}`"))?;
    Ok((from, to, diff))
}

/// For `rev`: the commit whose tree to index when the checkout isn't exactly that commit (None:
/// the checkout's index will do).
pub fn rev_tree(root: &Path, rev: &str) -> Option<String> {
    let (_, to, _) = rev_diff(root, rev).ok()?;
    let sha = git::read_trimmed(root, &["rev-parse", "--verify", "-q", &format!("{to}^{{commit}}")])?;
    let head = git::read_trimmed(root, &["rev-parse", "HEAD"]).unwrap_or_default();
    let clean =
        git::read(root, &["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| s.trim().is_empty());
    (!(head == sha && clean) && !sha.is_empty()).then_some(sha)
}

pub fn analyze(root: &Path, idx: &CodeIndex, req: &Request) -> anyhow::Result<ImpactReport> {
    let start = std::time::Instant::now();
    let depth = req.depth.clamp(1, 6);
    let mut base = BaseInfo::default();
    let short = |s: &str| s.get(..10).unwrap_or(s).to_string();
    let mut tree_idx: Option<CodeIndex> = None;
    let (diff, graph) = match req.rev {
        Some(rev) => {
            let (_, to, diff) = rev_diff(root, rev)?;
            let sha = git::read_trimmed(root, &["rev-parse", "--verify", "-q", &format!("{to}^{{commit}}")])
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!("no commit `{to}`"))?;
            let head = git::read_trimmed(root, &["rev-parse", "HEAD"]).unwrap_or_default();
            let clean = git::read(root, &["status", "--porcelain", "--untracked-files=no"])
                .is_some_and(|s| s.trim().is_empty());
            let graph = if idx.tree.as_deref() == Some(sha.as_str()) {
                format!("{}'s own tree, read from git", short(&sha))
            } else if head == sha && clean {
                format!("the checkout, which is {} with no uncommitted changes", short(&sha))
            } else if req.tree_index {
                tree_idx = Some(CodeIndex::build_at(root, &sha)?);
                format!("{}'s own tree, read from git (the checkout is another commit or has changes)", short(&sha))
            } else {
                format!(
                    "the checkout at {}{}, not {}'s own tree: symbols may be off where they differ",
                    short(&head),
                    if clean { "" } else { " with uncommitted changes" },
                    short(&sha)
                )
            };
            (diff, graph)
        }
        None => {
            base = resolve_base(root, req.base, req.configured_base);
            if req.exact_base
                && let Some(b) = req.base
                && let Some(sha) = git::read(root, &["rev-parse", "--verify", "-q", &format!("{b}^{{commit}}")])
            {
                base.base_sha = Some(sha.trim().to_string());
            }
            let sha = base
                .base_sha
                .clone()
                .ok_or_else(|| anyhow::anyhow!(base.note.clone().unwrap_or_else(|| "no base revision".into())))?;
            let diff =
                git::read(root, &["diff", "-U0", "--no-renames", "--no-color", "--relative", &sha]).unwrap_or_default();
            let at = idx.commit.as_deref().map(short).unwrap_or_else(|| "HEAD".into());
            (diff, format!("the checkout (at {at}, with its uncommitted changes)"))
        }
    };
    // A commit that isn't checked out is traced through its own tree.
    let idx: &CodeIndex = tree_idx.as_ref().unwrap_or(idx);
    let mut diffs = parse_diff(&diff);
    if req.rev.is_none() {
        // Untracked files are new code too.
        if let Some(out) = git::read(root, &["ls-files", "-z", "--others", "--exclude-standard"]) {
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
    if !mentions.is_empty()
        && let Ok(ac) = aho_corasick::AhoCorasick::new(mentions.iter().map(|(p, _)| p.as_str()))
    {
        for f in idx.files.iter().filter(|f| is_test_path(&f.path) && !changed_paths.contains(f.path.as_str())) {
            if let Some(m) = ac.find(f.content.as_bytes()) {
                impacted.entry(f.path.clone()).or_insert((1, mentions[m.pattern().as_usize()].1.clone()));
            }
        }
    }
    //     Tests that mention a distinctive string from the changed lines: an option, a flag, a
    //     setting or a key (`"max_warnings"`, `"--strict-markers"`). Strings in many tests say
    //     nothing about which ones.
    let literals = if req.mentions { changed_literals(idx, &changed) } else { vec![] };
    if !literals.is_empty()
        && let Ok(ac) = aho_corasick::AhoCorasick::new(literals.iter())
    {
        let tests: Vec<&crate::index::FileEntry> =
            idx.files.iter().filter(|f| is_test_path(&f.path) && !changed_paths.contains(f.path.as_str())).collect();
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
        tree: idx.tree.clone(),
        graph,
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests;
