//! Change impact: which symbols a change touches, who uses them, and which tests and packages
//! to run. Works on the working tree vs a base (default) or on a single commit (`rev`).
//!
//! A change is traced by symbol: each changed line belongs to the innermost function, method or
//! class around it, and only the users of those symbols are impacted, not every importer of the
//! file. Only module-level code (it runs on import) makes the whole file count. Matching is
//! name-based like the rest of the index: a file is impacted when it uses the name of a changed
//! symbol. Names with many definitions only count in files that already depend on the changed
//! file, so common names don't pull in the whole repo; a file that defines the name itself uses
//! its own.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::Path;

use serde::Serialize;

use crate::checks::{BaseInfo, resolve_base};
use crate::git;
use crate::index::CodeIndex;

mod commands;
pub mod deploys;
mod diff;
mod files;
mod go;
mod hunks;
mod mentions;
mod names;
mod reach;
mod rebound;
pub mod rules;
mod statements;
mod users;
mod why;

use commands::{Packages, commands_for, pytest_testpaths};
pub use commands::{Planned, Selection};
pub(crate) use commands::{found_none, shell_quote};
use diff::{DiffFile, parse_diff};

use reach::{Reach, carried_names, conftest_changed, conftest_uses};
use statements::is_js;
use users::{Follow, followable};
pub use why::{Estimate, Shortlist};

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
    /// The file whose code reached it (a changed file at depth 1).
    pub from: String,
    /// What it uses of that file: a symbol name, a contract (`graphql:orderStatus`), or how it
    /// mentions it.
    pub uses: String,
    pub test: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ContractLink {
    /// The changed file that provides the contract.
    pub from: String,
    /// A consumer (operation document or code) in another language.
    pub to: String,
    /// `graphql:orderTotals (operation orderTotals)`, `http:POST /api/login/verify (calls the route)`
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
    /// The same commands, each with the tests it runs and why it runs.
    pub plan: Vec<Planned>,
    /// Why each selected test file runs: its reason chain, from the changed symbol to the test
    /// (`api/schema.py:order_status → tests/ops.py:STATUS_QUERY → tests/test_status.py`).
    pub reasons: BTreeMap<String, String>,
    /// The most relevant tests, at most 5 (`test.shortlist`), with a command that runs just them:
    /// run these now and leave the rest to CI.
    pub shortlist: Shortlist,
    /// What the selection costs to run, beside the whole suite.
    pub estimate: Estimate,
    /// Test code the change reaches that isn't a test itself (helpers, builders, fixtures): it
    /// carries the change to the tests that use it and is never handed to a runner.
    pub infrastructure: Vec<String>,
    /// Changed files that aren't the project's own code (vendored, built, generated).
    pub vendored: Vec<String>,
    /// Which tree the code graph came from: the checkout, or (for `rev`) the commit's own tree.
    pub graph: String,
    /// Set when the graph is a commit's tree rather than the checkout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tree: Option<String>,
    /// Set when the change can affect every test (dependencies, root test setup or test
    /// config): a run should then be the full suite, whatever `tests` says.
    pub full_suite: Option<String>,
    /// Changed code files in languages without test selection (e.g. Java, Kotlin, Swift): their
    /// tests are not selected here and need their own suite. Vendored and built files are left out.
    pub uncovered: Vec<String>,
    /// Changes gm looked for the users of and couldn't tell, each with why: a data file no code
    /// names, a method called `run` whose class nothing names. Not having tests for these isn't
    /// having none.
    pub unfollowed: Vec<String>,
    /// The Go packages to test, by folder: those `commands` runs `go test` on.
    #[serde(skip)]
    pub go_packages: Vec<String>,
    /// Cross-language links the change crosses (API provider → consumer in another language).
    pub contract_links: Vec<ContractLink>,
    /// The deployables the change ships in, when asked for (`deploys::of`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deploys: Option<Vec<deploys::Deploy>>,
    pub duration_ms: u64,
}

/// Source extensions the index doesn't parse: a change there can't be traced to tests.
/// Languages without test selection: indexed or not, a change in them needs its own suite.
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
        || file.ends_with("_spec.rb")
        || file.ends_with("_test.rb")
        || crate::index::jvm_test_class(p)
        || [".test.", ".spec.", ".e2e."].iter().any(|m| file.contains(m))
        // Django's `<app>/tests.py`.
        || matches!(file, "conftest.py" | "tests.py" | "test.py");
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

/// Why a file is impacted: the file whose code reached it, and what of it the file uses.
#[derive(Debug, Clone)]
struct Link {
    depth: usize,
    from: String,
    uses: String,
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
    let (from, diff, graph) = match req.rev {
        Some(rev) => {
            let (from, to, diff) = rev_diff(root, rev)?;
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
            (Some(from), diff, graph)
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
            (Some(sha), diff, format!("the checkout (at {at}, with its uncommitted changes)"))
        }
    };
    let idx: &CodeIndex = tree_idx.as_ref().unwrap_or(idx);
    let settings = rules::settings(root);
    let test_rules =
        rules::Rules::new(root, &settings).with_playwright(idx.files.iter().map(|f| (f.path.as_str(), || f.text())));
    let runnable = |p: &str| {
        // Only C# needs the content to tell.
        let content = p.ends_with(".cs").then(|| idx.file_content(p)).flatten();
        test_rules.runnable(p, content.as_deref())
    };

    let mut diffs = parse_diff(&diff);
    if req.rev.is_none() {
        // Untracked files are new code too.
        if let Some(out) = git::read(root, &["ls-files", "-z", "--others", "--exclude-standard"]) {
            for p in out.split('\0').filter(|x| !x.is_empty()) {
                diffs.entry(p.to_string()).or_insert(DiffFile { status: "added".into(), ..Default::default() });
            }
        }
    }

    if req.sources_only {
        diffs.retain(|p, _| !is_test_path(p));
    }

    let contracts = idx.contracts();

    // 1. Changed symbols: the innermost symbol around each changed line, closed over the file's
    //    own symbols that use them.
    let mut changed: Vec<ChangedFile> = Vec::new();
    let mut module_level: BTreeMap<String, usize> = BTreeMap::new();
    let mut removed: BTreeMap<String, Vec<hunks::Gone>> = BTreeMap::new();
    let mut handed: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut rebound: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let olds = diff::old_texts(root, from.as_deref(), &diffs);
    let mut direct: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (path, d) in &diffs {
        let all = idx.symbols_in(path);
        let hit: BTreeSet<usize> = if d.status == "added" {
            (0..all.len()).collect()
        } else if d.status == "modified" && idx.has_file(path) {
            let old = olds.get(path).map(|o| (&**o, d.old.as_slice()));
            let t = hunks::touched(idx, path, &d.ranges, &d.deleted_at, old);
            if let Some(l) = t.module_line {
                module_level.insert(path.clone(), l);
            }
            if !t.removed.is_empty() {
                removed.insert(path.clone(), t.removed);
            }
            handed.insert(path.clone(), t.handed);
            rebound.insert(path.clone(), t.rebound);
            direct.insert(path.clone(), t.direct.iter().map(|&i| all[i].name.to_string()).collect());
            // An overriding method nothing calls by name is a framework's hook
            // (`ConfigureWebHost`, `setUp`, `do_GET`): it changes how its class behaves for every
            // user of the class. Not so a resolver or a route handler: their contracts reach
            // their callers.
            let provided: BTreeSet<&str> = contracts
                .providers
                .get(path.as_str())
                .map(|ps| ps.iter().map(|p| p.symbol.as_str()).collect())
                .unwrap_or_default();
            let mut hit = t.hit;
            let hooks: Vec<usize> = hit
                .iter()
                .filter(|&&i| all[i].container.is_some() && !provided.contains(all[i].name))
                .filter(|&&i| names::is_hook(idx, path, &all, i))
                .filter_map(|&i| {
                    let c = all[i].container?;
                    all.iter().position(|s| s.name == c && s.line <= all[i].line && all[i].line <= s.end_line)
                })
                .collect();
            hit.extend(hooks);
            hit
        } else {
            BTreeSet::new()
        };
        let syms: Vec<ChangedSymbol> = hit
            .iter()
            .map(|&i| all[i])
            .map(|s| ChangedSymbol {
                id: s.id.to_string(),
                name: s.name.to_string(),
                kind: s.kind.to_string(),
                line: s.line,
            })
            .collect();
        changed.push(ChangedFile {
            path: path.clone(),
            status: d.status.clone(),
            ranges: d.ranges.clone(),
            symbols: syms,
            test: is_test_path(path),
        });
    }
    let changed_paths: BTreeSet<&str> = changed.iter().map(|c| c.path.as_str()).collect();

    // 2. Depth 1: files using a changed (or removed) symbol's name.
    let mut links: HashMap<String, Link> = HashMap::new();
    // The names that reached each impacted file; `*` when a whole file did.
    let mut reached: HashMap<String, BTreeSet<String>> = HashMap::new();
    let follow = Follow::new(idx, root);
    // Names too common to follow alone, that nothing was found to use.
    let mut lost: Vec<(String, String)> = Vec::new();
    for c in &changed {
        let deps: BTreeSet<&str> = idx.dependents(&c.path).into_iter().collect();
        let gone = removed.get(&c.path).map(Vec::as_slice).unwrap_or_default();
        let names: BTreeSet<&str> =
            c.symbols.iter().map(|s| s.name.as_str()).chain(gone.iter().map(|g| g.0.as_str())).collect();
        let mut users: BTreeSet<(String, String, String)> = BTreeSet::new();
        // Nothing uses what a test file defines but by importing it from there.
        let own = runnable(&c.path) && (c.path.ends_with(".py") || is_js(&c.path));
        for name in names {
            let found = if own { follow.importing(&c.path, name) } else { follow.of(&c.path, name, &deps, gone) };
            if found.is_empty() && !followable(name) && name != "main" && !c.test && follow.others_have(&c.path, name) {
                lost.push((c.path.clone(), name.to_string()));
            }
            users.extend(found.into_iter().map(|(user, local)| (user, name.to_string(), local)));
        }
        // What it hands on from another module: the files that import it from here.
        for name in handed.get(&c.path).into_iter().flatten() {
            users.extend(follow.importing(&c.path, name).into_iter().map(|(user, l)| (user, name.clone(), l)));
        }
        if c.status == "deleted" && !(c.test && runnable(&c.path)) {
            let had = files::deleted_names(&c.path, olds.get(&c.path).map(|o| &**o));
            for (user, local) in files::importers_of_deleted(idx, &follow, &c.path, &had) {
                users.insert((user, "imports it, and it's gone".to_string(), local));
            }
            // Fixtures are used by name, without an import.
            if c.path.ends_with("conftest.py") {
                let old = olds.get(&c.path).map_or("", |o| &**o);
                let under = c.path.trim_end_matches("conftest.py");
                let every = old.contains("autouse=True") || old.contains("def pytest_");
                for f in idx.files.iter().filter(|f| f.path.starts_with(under) && runnable(&f.path)) {
                    if let Some(n) = had.iter().find(|n| every || !idx.occurrences(&f.path, n).is_empty()) {
                        users.insert((f.path.clone(), n.clone(), n.clone()));
                    }
                }
            }
            // C# names no files: the types that are defined nowhere now.
            if c.path.ends_with(".cs") {
                for name in had.iter().filter(|n| followable(n) && idx.definitions_named(n) == 0) {
                    let using = idx.files_using(name).into_iter().filter(|(f, _)| f.ends_with(".cs"));
                    users.extend(using.map(|(f, _)| (f.to_string(), name.clone(), name.clone())));
                }
            }
        }
        for (user, uses, local) in users {
            if !changed_paths.contains(user.as_str()) {
                links.entry(user.clone()).or_insert(Link { depth: 1, from: c.path.clone(), uses });
                reached.entry(user).or_default().insert(local);
            }
        }
        // Module-level code changed (it runs on import): every file using the file's names.
        if module_level.contains_key(&c.path) {
            let line = module_level[&c.path];
            let importers = if own { follow.importing(&c.path, "*") } else { BTreeSet::new() };
            let users: BTreeSet<&str> = if own { importers.iter().map(|u| u.0.as_str()).collect() } else { deps };
            for user in users {
                if !changed_paths.contains(user) {
                    links.entry(user.to_string()).or_insert(Link {
                        depth: 1,
                        from: c.path.clone(),
                        uses: format!("module-level code (line {line})"),
                    });
                    reached
                        .entry(user.to_string())
                        .or_default()
                        .extend(idx.symbols_in(&c.path).into_iter().map(|s| s.name.to_string()));
                }
            }
        }
    }

    // 2a. Cross-language contracts: consumers of a changed GraphQL resolver or HTTP route (a C#
    //     app calling a Python API), and code generated from a changed operation document. Only
    //     the resolvers and routes the change touched; in each consumer, only the code that
    //     names the operation or route.
    let mut contract_links: Vec<ContractLink> = Vec::new();
    let mut add_contract = |links: &mut HashMap<String, Link>,
                            reached: &mut HashMap<String, BTreeSet<String>>,
                            from: &str,
                            user: String,
                            how: String,
                            d: usize| {
        // The consumer's own code that names the contract is what changed there.
        let names =
            why::consumer_names(idx, &user, &how).into_iter().map(|n| if n == "*" { n } else { format!("={n}") });
        contract_links.push(ContractLink { from: from.to_string(), to: user.clone(), via: how.clone() });
        reached.entry(user.clone()).or_default().extend(names);
        links.entry(user).or_insert(Link { depth: d, from: from.to_string(), uses: how });
    };
    for c in &changed {
        // Not the same-file closure: in a schema module every type reaches every resolver through
        // type references, and a type gaining a field breaks no existing caller. A resolver is
        // changed when a changed line is in it, or it calls a function changed directly.
        let names: BTreeSet<&str> = match contracts.providers.get(&c.path) {
            Some(ps) if c.status != "added" => {
                let all = idx.symbols_in(&c.path);
                let content = idx.file_content(&c.path).unwrap_or_default();
                let text: Vec<&str> = content.lines().collect();
                let direct_names = direct.get(&c.path).cloned().unwrap_or_default();
                let direct_fns: Vec<&str> = all
                    .iter()
                    .filter(|s| matches!(s.kind, "function" | "method") && direct_names.contains(s.name))
                    .map(|s| s.name)
                    .collect();
                let calls: BTreeSet<usize> = direct_fns
                    .iter()
                    .flat_map(|n| idx.occurrence_lines(&c.path, n))
                    .filter_map(|l| match reach::owner_of(&c.path, &all, &text, l) {
                        reach::Owner::Sym(i) => Some(i),
                        _ => None,
                    })
                    .collect();
                ps.iter()
                    .filter(|p| {
                        all.iter().enumerate().any(|(i, s)| {
                            s.name == p.symbol
                                && s.line <= p.line
                                && p.line <= s.end_line
                                && (direct_names.contains(s.name) || calls.contains(&i))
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
            add_contract(&mut links, &mut reached, &c.path, user, via, 1);
        }
    }

    //     A resolver or route handler in another file that calls changed code changes too.
    let depth1: Vec<(String, String)> =
        links.iter().filter(|(_, l)| l.depth == 1).map(|(p, l)| (p.clone(), l.uses.clone())).collect();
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
            if changed_paths.contains(user.as_str()) || links.contains_key(&user) {
                continue;
            }
            add_contract(&mut links, &mut reached, &path, user, format!("{how} via {via}"), 2);
        }
    }

    //     Code that loads a linked operation document by its file name (a test helper reading
    //     `orderStatus.graphql`) consumes it too: the code around each mention.
    let docs: Vec<(String, String, usize, String)> = links
        .iter()
        .filter(|(p, _)| p.ends_with(".graphql") || p.ends_with(".gql"))
        .filter_map(|(p, l)| Some((p.rsplit('/').next()?.to_string(), p.clone(), l.depth, l.from.clone())))
        .filter(|d| d.0.len() >= 10)
        .collect();
    if !docs.is_empty() {
        let skip = |p: &str| changed_paths.contains(p) || links.contains_key(p);
        let names: Vec<&str> = docs.iter().map(|d| d.0.as_str()).collect();
        let found = names::loaders(idx, &names, skip, |_, _, _, _| true);
        for (user, doc, around) in found {
            let (file, path, d, from) = &docs[doc];
            contract_links.push(ContractLink { from: from.clone(), to: user.clone(), via: format!("loads {file}") });
            reached.entry(user.clone()).or_default().extend(around);
            links.entry(user).or_insert(Link { depth: *d, from: path.clone(), uses: "loads it".into() });
        }
    }

    // 2a'. Code that reads a changed data file by its name, in a test or on the way to one.
    let mut unread_data: Vec<String> = Vec::new();
    let unread: Vec<&str> = changed.iter().map(|c| c.path.as_str()).filter(|p| files::is_data(idx, p)).collect();
    if req.mentions {
        let found = files::readers(idx, root, &unread, |p| changed_paths.contains(p));
        for (data, users) in &found {
            for (user, names) in users.iter().filter(|u| !changed_paths.contains(u.0.as_str())) {
                links.entry(user.clone()).or_insert(Link {
                    depth: 1,
                    from: data.clone(),
                    uses: format!("mentions {data}"),
                });
                reached.entry(user.clone()).or_default().extend(names.iter().cloned());
            }
        }
        unread_data.extend(
            unread
                .iter()
                .filter(|p| files::is_read(p) && !found.contains_key(**p) && !contracts.providers.contains_key(**p))
                .map(|p| p.to_string()),
        );
    }

    // 2b. Tests that mention a changed module (co-located tests, scripts run by path): for a
    //     module-level change, by import path, file path or distinctive file name; for a change
    //     inside symbols (whose users the names already found), only tests named after the
    //     module or that name its file. Mentions in comments don't count.
    let scripts: BTreeSet<&str> =
        changed.iter().map(|c| c.path.as_str()).filter(|p| names::is_script(idx, p)).collect();
    // An indexed file whose change touched no code (comments, docstrings, blank lines) is
    // mentioned by nothing.
    let code_changed: Vec<ChangedFile> = changed
        .iter()
        .filter(|c| {
            !(c.status == "modified"
                && c.symbols.is_empty()
                && idx.has_file(&c.path)
                && !module_level.contains_key(&c.path)
                && !removed.contains_key(&c.path))
        })
        .cloned()
        .collect();
    if req.mentions {
        for (test, link) in mentions::tests(idx, &changed, &code_changed, &module_level, &scripts) {
            links.entry(test.clone()).or_insert(link);
            reached.entry(test).or_default().insert("*".into());
        }
    }

    // 3. Depth 2+: in each impacted file, the functions and classes that use what reached it carry
    //    the change on, to the files using their names. Tests don't carry it further; test
    //    infrastructure (helpers, builders) does, to the tests that use it, one hop past `depth`.
    let carries = |p: &str| !runnable(p) && p.rsplit('/').next() != Some("conftest.py");
    let mut first: Vec<(String, usize)> =
        links.iter().filter(|(p, _)| carries(p)).map(|(p, l)| (p.clone(), l.depth)).collect();
    first.sort_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)));
    let mut queue: VecDeque<(String, usize)> = first.into();
    while let Some((p, d)) = queue.pop_front() {
        if d > depth || (d == depth && !is_test_path(&p)) {
            continue;
        }
        let names = reached.get(&p).cloned().unwrap_or_default();
        let carried = carried_names(idx, &p, &names);
        let deps: BTreeSet<&str> = idx.dependents(&p).into_iter().collect();
        let mut users: BTreeSet<(String, String, String)> = BTreeSet::new();
        for name in &carried {
            users.extend(follow.of(&p, name, &deps, &[]).into_iter().map(|(user, l)| (user, name.clone(), l)));
        }
        // `export default memo(Button)` of a `Button` from elsewhere.
        if !names.contains("*") && !follow.default_export(&p).is_disjoint(&names) {
            users.extend(follow.importing(&p, "default").into_iter().map(|(user, l)| (user, "default".into(), l)));
        }
        for (user, uses, local) in users {
            if user == p || changed_paths.contains(user.as_str()) {
                continue;
            }
            let fresh = !links.contains_key(&user);
            if fresh {
                links.insert(user.clone(), Link { depth: d + 1, from: p.clone(), uses });
                if carries(&user) {
                    queue.push_back((user.clone(), d + 1));
                }
            }
            if fresh || links.get(&user).is_some_and(|x| x.depth == d + 1 && x.from == p) {
                reached.entry(user).or_default().insert(local);
            }
        }
    }

    // 3a. Tests named after a changed or impacted module (`test_pricing.py`, `PricingTests.cs`,
    //     `pricing.test.ts`) test it, whichever of its names they use.
    let stems = why::stems(&changed, &links);
    if !stems.is_empty() {
        let candidates: Vec<&str> = idx
            .files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| !changed_paths.contains(p) && !links.contains_key(*p) && runnable(p))
            .collect();
        for path in candidates {
            let Some(k) = why::test_stem_key(path) else { continue };
            if let Some(src) = stems.get(&k)
                && idx.family_of(src) == idx.family_of(path)
            {
                let d = links.get(src).map(|l| l.depth + 1).unwrap_or(1);
                links.insert(path.to_string(), Link { depth: d, from: src.clone(), uses: "is named after it".into() });
            }
        }
    }

    let mut imp: Vec<Impacted> = links
        .iter()
        .map(|(path, l)| Impacted {
            test: is_test_path(path),
            path: path.clone(),
            depth: l.depth,
            via: if l.depth == 1 { l.uses.clone() } else { l.from.clone() },
            from: l.from.clone(),
            uses: l.uses.clone(),
        })
        .collect();
    imp.sort_by(|a, b| (a.depth, &a.path).cmp(&(b.depth, &b.path)));

    // 4. Tests to run: the runnable ones (a runner collects them), and conftest.py files, which
    //    stand for the tests using their fixtures.
    let conftest = |p: &str| p.rsplit('/').next() == Some("conftest.py");
    let mut tests: BTreeSet<String> = changed
        .iter()
        .filter(|c| c.status != "deleted" && (runnable(&c.path) || conftest(&c.path)))
        .map(|c| c.path.clone())
        .collect();
    tests.extend(imp.iter().filter(|i| runnable(&i.path) || conftest(&i.path)).map(|i| i.path.clone()));
    let infrastructure: Vec<String> = imp
        .iter()
        .filter(|i| i.test && !tests.contains(&i.path))
        .map(|i| i.path.clone())
        .chain(changed.iter().filter(|c| c.test && !tests.contains(&c.path)).map(|c| c.path.clone()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let tests_total = idx.files.iter().filter(|f| runnable(&f.path)).count();

    // 4a. A conftest.py stands for its whole folder only when a hook, an autouse fixture or
    //     module-level code reaches the change. Otherwise it stands for the tests that use the
    //     fixtures that do (and the fixtures built on those).
    let changed_names: BTreeSet<&str> =
        changed.iter().flat_map(|c| c.symbols.iter().map(|s| s.name.as_str())).filter(|n| followable(n)).collect();
    let mut folder_wide: Option<String> = None;
    let conftests: Vec<String> =
        tests.iter().filter(|t| t.rsplit('/').next() == Some("conftest.py")).cloned().collect();
    for cf in conftests {
        let reach = match changed.iter().find(|c| c.path == cf) {
            Some(c) => conftest_changed(idx, c, rebound.get(&cf).into_iter().flatten()),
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
                let d = links.get(&cf).map(|l| l.depth + 1).unwrap_or(1);
                for name in &fixtures {
                    for (user, _) in idx.files_using(name) {
                        if user != cf && user.starts_with(&dir) && runnable(user) {
                            tests.insert(user.to_string());
                            links.entry(user.to_string()).or_insert(Link {
                                depth: d,
                                from: cf.clone(),
                                uses: name.clone(),
                            });
                        }
                    }
                }
            }
            Reach::Folder(why) => {
                let all = idx.files.iter().filter(|f| runnable(&f.path)).all(|f| f.path.starts_with(&dir));
                if all && folder_wide.is_none() {
                    let chain = if links.contains_key(&cf) {
                        format!(" (the change reaches it: {})", why::chain(&links, &changed_paths, &cf))
                    } else {
                        String::new()
                    };
                    folder_wide = Some(format!("`{cf}` {why}, and every test is under it{chain}"));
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
        let all: Vec<&str> = idx.files.iter().map(|f| f.path.as_str()).filter(|p| runnable(p) && in_suite(p)).collect();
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
    for c in &changed {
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
    pk.go = go::packages(idx, root, &changed, &imp, &mut pk);
    let reasons: BTreeMap<String, String> = tests
        .iter()
        .map(|t| {
            let r = if changed_paths.contains(t.as_str()) {
                "changed".to_string()
            } else {
                why::chain(&links, &changed_paths, t)
            };
            (t.clone(), r)
        })
        .collect();
    let run: BTreeSet<String> = tests.iter().filter(|t| runnable(t)).cloned().collect();
    let ranked = why::rank(&run, &links, &changed, &changed_paths);
    let why_of = |t: &str| reasons.get(t).cloned().unwrap_or_default();
    let mut plan = commands_for(&run, &packages, &mut pk, &settings.commands, &why_of);
    for p in plan.iter_mut().filter(|p| p.tests.len() > 1) {
        if let Some(best) = ranked.iter().find(|r| p.tests.contains(r)) {
            p.why = format!("{} test files; the most relevant: {best}: {}", p.tests.len(), why_of(best));
        }
    }
    let commands: Vec<String> = plan.iter().map(|p| p.command.clone()).collect();
    let shortlist = why::shortlist(
        idx,
        &ranked,
        &links,
        &reasons,
        &plan,
        &packages,
        &mut pk,
        &settings,
        settings.shortlist.unwrap_or(5),
    );

    let impacted_total = imp.len();
    imp.truncate(MAX_LISTED);
    let code_ext: Vec<String> = changed
        .iter()
        .filter(|c| {
            c.path.rsplit_once('.').is_some_and(|(_, e)| UNCOVERED_EXT.contains(&e.to_ascii_lowercase().as_str()))
        })
        .map(|c| c.path.clone())
        .collect();
    let mut vendored: Vec<String> = rules::vendored(root, &code_ext, &settings.vendored).into_iter().collect();
    vendored.sort();
    let uncovered: Vec<String> = code_ext.into_iter().filter(|p| !vendored.contains(p)).collect();
    // What a package's whole test command covers was tested, followed or not.
    let whole = |path: &str| {
        plan.iter()
            .filter(|p| p.tests.is_empty())
            .filter_map(|p| p.package.as_deref())
            .any(|d| matches!(d, "" | ".") || path.strip_prefix(d).is_some_and(|r| r.starts_with('/')))
    };
    let unfollowed = files::unfollowed(idx, unread_data.into_iter().filter(|p| !whole(p)).collect(), lost, &links);
    let go_packages = pk.go.values().flatten().map(|p| p.dir.clone()).collect();
    let full_suite = changed
        .iter()
        .find(|c| global_change(&c.path))
        .map(|c| format!("`{}` changed: it can affect every test", c.path))
        .or(folder_wide);
    let mut estimate = why::estimate(idx, &run, full_suite.is_some(), &runnable);
    if let Some((rate, n)) = crate::testruns::per_test_secs(root)
        && estimate.tests > 0
    {
        estimate.seconds = Some((rate * estimate.tests as f64 * 10.0).round() / 10.0);
        estimate.seconds_from =
            Some(format!("from {n} recorded run{}, {:.0} ms per test", if n == 1 { "" } else { "s" }, rate * 1000.0));
    }
    Ok(ImpactReport {
        base,
        rev: req.rev.map(String::from),
        depth,
        changed,
        impacted_total,
        impacted: imp,
        full_suite,
        uncovered,
        unfollowed,
        go_packages,
        contract_links,
        deploys: None,
        tests: tests.into_iter().collect(),
        tests_total,
        packages,
        commands,
        plan,
        reasons,
        shortlist,
        estimate,
        infrastructure,
        tree: idx.tree.clone(),
        vendored,
        graph,
        duration_ms: start.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests;
