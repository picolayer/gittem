//! Code index: tree-sitter parse of a repo into symbols, name-based references
//! and a file-level dependency graph.
//!
//! References are matched by name in this demo. Precise SCIP/LSP data comes later.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tree_sitter::{Language, Node, Parser};

mod explore;
pub use explore::Options as ExploreOptions;

/// Hand-written code can be big (a 3 MB GraphQL schema module): generated files are skipped by
/// name and header instead, so the cap only guards against data blobs.
const MAX_FILE_BYTES: u64 = 8_000_000;
pub const STOP_NAMES: &[&str] = &[
    "new", "get", "set", "len", "main", "test", "self", "Self", "this", "init", "run", "default", "from", "into",
    "clone", "fmt", "map", "err", "ok", "Ok", "Err", "Some", "None", "String", "Vec", "Option", "Result", "Box", "Arc",
    "str", "int", "string", "bool", "error", "value", "data", "name", "id", "key", "item", "items", "args", "ctx",
    "props", "type", "index", "path",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    Python,
    TypeScript,
    Tsx,
    JavaScript,
    Go,
    CSharp,
}

impl Lang {
    pub fn from_path(p: &Path) -> Option<Lang> {
        let ext = p.extension()?.to_str()?;
        Some(match ext {
            "rs" => Lang::Rust,
            "py" => Lang::Python,
            "ts" | "mts" | "cts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "js" | "jsx" | "mjs" | "cjs" => Lang::JavaScript,
            "go" => Lang::Go,
            "cs" => Lang::CSharp,
            _ => return None,
        })
    }
    /// Languages that can import each other's code by name: a C# file never uses a Python
    /// function directly, so name matches across families are coincidences (cross-language
    /// links come from `contracts` instead).
    pub fn family(self) -> u8 {
        match self {
            Lang::Rust => 0,
            Lang::Python => 1,
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript => 2,
            Lang::Go => 3,
            Lang::CSharp => 4,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "rust",
            Lang::Python => "python",
            Lang::TypeScript => "typescript",
            Lang::Tsx => "tsx",
            Lang::JavaScript => "javascript",
            Lang::Go => "go",
            Lang::CSharp => "csharp",
        }
    }
    pub fn from_name(name: &str) -> Option<Lang> {
        Some(match name.to_ascii_lowercase().as_str() {
            "rust" | "rs" => Lang::Rust,
            "python" | "py" => Lang::Python,
            "typescript" | "ts" => Lang::TypeScript,
            "tsx" => Lang::Tsx,
            "javascript" | "js" | "jsx" => Lang::JavaScript,
            "go" => Lang::Go,
            "csharp" | "c#" | "cs" => Lang::CSharp,
            _ => return None,
        })
    }
    pub const ALL: [Lang; 7] =
        [Lang::Rust, Lang::Python, Lang::TypeScript, Lang::Tsx, Lang::JavaScript, Lang::Go, Lang::CSharp];

    pub fn language(self) -> Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
            Lang::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Symbol {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub kind: String,
    pub lang: String,
    pub path: String,
    pub line: usize,
    pub end_line: usize,
    pub container: Option<String>,
    /// The declaration without its body, on one line: `def run(self, start, end) -> Rollup`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
    /// First line of its doc comment or docstring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc: Option<String>,
}

impl Symbol {
    /// `Container.name`, or the name.
    pub fn qualified(&self) -> String {
        match &self.container {
            Some(c) if c != &self.name => format!("{c}.{}", self.name),
            _ => self.name.clone(),
        }
    }
}

/// The innermost symbol whose lines contain `line`.
pub fn enclosing(syms: &[Symbol], line: usize) -> Option<&Symbol> {
    syms.iter().filter(|s| s.line <= line && line <= s.end_line).min_by_key(|s| s.end_line - s.line)
}

/// One file parsed outside the index (by `gm mcp`, for files that changed in the agent's checkout).
pub struct FileParse {
    pub syms: Vec<Symbol>,
    pub names: Vec<String>,
    pub occ: Vec<(u32, u32, u32)>,
}

/// Parse one file with tree-sitter: symbols (with ids) and identifier occurrences.
pub fn parse_source(lang: Lang, rel: &str, content: &str) -> Option<FileParse> {
    let mut parser = Parser::new();
    parser.set_language(&lang.language()).ok()?;
    parse_with(&mut parser, lang, rel, content)
}

fn parse_with(parser: &mut Parser, lang: Lang, rel: &str, content: &str) -> Option<FileParse> {
    let tree = parser.parse(content, None)?;
    let mut syms = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut name_ix: HashMap<String, u32> = HashMap::new();
    let mut occ = Vec::new();
    extract(lang, tree.root_node(), content, rel, &mut syms, &mut |name, line, col| {
        let n = match name_ix.get(name) {
            Some(&n) => n,
            None => {
                let n = names.len() as u32;
                names.push(name.to_string());
                name_ix.insert(name.to_string(), n);
                n
            }
        };
        occ.push((n, line as u32, col as u32));
    });
    assign_ids(&mut syms);
    Some(FileParse { syms, names, occ })
}

pub struct FileEntry {
    pub path: String,
    pub lang: Lang,
    pub content: Arc<str>,
    pub symbols: Vec<usize>,
    pub fan_in: usize,
    pub fan_out: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub repo: String,
    pub files: usize,
    pub symbols: usize,
    pub edges: usize,
    pub languages: HashMap<String, usize>,
    pub indexed_at: u64,
    pub duration_ms: u64,
    /// The checkout's commit and branch when the index was built.
    pub commit: Option<String>,
    pub branch: Option<String>,
    /// Files of a known language left out of the index, by why.
    pub unparsed: std::collections::BTreeMap<&'static str, usize>,
    /// Files parsed by the last build; the rest were reused from the previous index.
    pub reparsed: usize,
    /// Of the re-parsed files, how many came from the parse cache.
    pub cache_hits: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileRow {
    pub path: String,
    pub lang: String,
    pub symbols: usize,
    pub lines: usize,
    pub fan_in: usize,
    pub fan_out: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Reference {
    pub path: String,
    pub line: usize,
    pub col: usize,
    pub snippet: String,
    /// The function, method or class the reference is in: `Container.name`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_id: Option<String>,
    /// Whether the file imports the definition's file (Python, TypeScript, JavaScript, C#);
    /// absent where imports aren't resolved. `false` means a same-name match that is probably
    /// something else.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub linked: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SymbolDetail {
    pub symbol: Symbol,
    /// All name matches, though `references` holds at most 200.
    pub total_references: usize,
    pub references: Vec<Reference>,
    pub impacted_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphNode {
    pub id: String,
    pub lang: String,
    pub symbols: usize,
    pub fan_in: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct GraphEdge {
    pub source: String,
    pub target: String,
    pub weight: usize,
}

/// A folder or file in the folder-level graph (`kind`: dir, file, or outside: a folder elsewhere).
#[derive(Debug, Clone, Serialize)]
pub struct ModuleNode {
    pub id: String,
    pub kind: &'static str,
    pub lang: String,
    pub files: usize,
    pub symbols: usize,
    /// File-to-file links from this node to others shown at this level, and back.
    pub uses: usize,
    pub used_by: usize,
    /// Links to and from files outside the folder being viewed.
    pub outside_uses: usize,
    pub outside_used_by: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ModuleGraph {
    /// The folder shown (after stepping into lone subfolders); empty for the repo root.
    pub dir: String,
    pub nodes: Vec<ModuleNode>,
    pub edges: Vec<GraphEdge>,
    /// Children left out because the level has too many.
    pub hidden: usize,
    /// Test files left out.
    pub hidden_tests: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
}

/// One file's parse result. Kept between reindexes and reused while the file is unchanged.
struct Parsed {
    path: String,
    lang: Lang,
    size: u64,
    mtime_ns: i128,
    content: Arc<str>,
    /// Symbols with `id` filled; `path` is this file.
    syms: Vec<Symbol>,
    /// Distinct identifier names in the file, and (name index, line, col) occurrences.
    names: Vec<String>,
    occ: Vec<(u32, u32, u32)>,
    /// Content key in the parse cache.
    key: crate::parse_cache::Key,
    /// Search terms, made on the first full-text search and kept while the file is unchanged.
    terms: explore::TermsCell,
}

pub struct CodeIndex {
    pub root: PathBuf,
    pub files: Vec<FileEntry>,
    /// Global symbol index → (file, symbol within that file's parse result).
    sym_at: Vec<(u32, u32)>,
    parsed: Vec<Arc<Parsed>>,
    by_id: HashMap<String, usize>,
    /// Lowercased symbol names, for search.
    lower: Vec<String>,
    /// Files re-parsed by the last build (all of them on a cold build).
    pub reparsed: usize,
    /// Of those, how many came from the on-disk parse cache instead of tree-sitter.
    pub cache_hits: usize,
    /// Files of a known language left out, and why: path → (size, mtime, why), so a reindex
    /// doesn't read them again while unchanged, and answers can say what they couldn't see.
    skipped: HashMap<String, (u64, i128, Skip)>,
    by_path: HashMap<String, usize>,
    /// Name → files using it, with how many times.
    occ: HashMap<String, Vec<(u32, u32)>>,
    /// (from file, to file) -> weight; "from" uses a symbol defined in "to".
    edges: HashMap<(usize, usize), usize>,
    /// file → files that use a symbol it defines.
    rdeps: HashMap<usize, Vec<usize>>,
    /// file → files defining symbols it uses.
    deps: HashMap<usize, Vec<usize>>,
    ref_counts: Vec<usize>,
    /// Search rank per symbol (lower = shown first when names match equally well): test code last,
    /// then by references per definition, so 95 test helpers named `row` don't share one huge
    /// name-based count and float to the top.
    rank: Vec<(bool, bool, usize)>,
    /// Cross-language contracts, built on first use and kept with this index.
    contracts: std::sync::OnceLock<crate::contracts::Contracts>,
    topology: std::sync::OnceLock<crate::topology::Topology>,
    imports: std::sync::OnceLock<Vec<Option<HashSet<usize>>>>,
    design: std::sync::OnceLock<std::sync::Arc<crate::design::DesignSystem>>,
    /// Full-text statistics for `explore`, made on its first use.
    text: std::sync::OnceLock<explore::TextIndex>,
    /// Other results derived from this snapshot of the tree (agent rules, MCP configs, checks),
    /// computed once and dropped with the index when files change.
    derived: std::sync::Mutex<HashMap<&'static str, std::sync::Arc<serde_json::Value>>>,
    pub indexed_at: u64,
    pub duration_ms: u64,
    /// When the walk of the checkout began (ms): edits after it may be missing.
    pub started_at: u64,
    /// The checkout's commit and branch when the walk began.
    pub commit: Option<String>,
    pub branch: Option<String>,
}

/// Generated sources by name: EF Core migrations and model snapshots, designer files, codegen output.
fn is_generated_name(rel: &str) -> bool {
    let file = rel.rsplit('/').next().unwrap_or(rel);
    file.ends_with(".Designer.cs")
        || file.ends_with("ModelSnapshot.cs")
        || file.ends_with(".g.cs")
        || file.ends_with(".g.i.cs")
        || file.ends_with(".generated.cs")
        || file.ends_with(".Generated.cs")
        || file.ends_with(".pb.go")
        || file.ends_with("_pb2.py")
        || file.ends_with("_pb2_grpc.py")
        || rel.split('/').any(|d| d == "generated" || d == "__generated__")
        || rel.split('/').any(|d| d == "Migrations")
            && file.ends_with(".cs")
            && file.as_bytes().first().is_some_and(|b| b.is_ascii_digit())
}

/// `<auto-generated>` (C#), `@generated`, `Code generated … DO NOT EDIT` (Go) in the first lines.
fn has_generated_header(content: &str) -> bool {
    content.lines().take(8).any(|l| {
        l.contains("<auto-generated")
            || l.contains("@generated")
            || (l.contains("Code generated") && l.contains("DO NOT EDIT"))
    })
}

/// Test code: test folders and the usual test file names across languages.
pub fn is_test_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    lower
        .split('/')
        .any(|seg| matches!(seg, "test" | "tests" | "__tests__" | "spec" | "specs" | "e2e" | "testing" | "fixtures"))
        || file.contains(".test.")
        || file.contains(".spec.")
        || file.starts_with("test_")
        || file.ends_with("_test.py")
        || file.ends_with("_test.go")
        || file.ends_with("tests.cs")
        || file.ends_with("test.cs")
        || file == "conftest.py"
        || lower
            .split('/')
            .any(|seg| seg.ends_with(".tests") || seg.ends_with(".test") || seg.ends_with(".integrationtests"))
}

/// Why a file of a language the index knows isn't in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Skip {
    /// Over `MAX_FILE_BYTES`.
    TooLarge,
    /// Generated, by its name or its header.
    Generated,
    /// A line over 2,000 characters.
    Minified,
    /// Not UTF-8 text, or unreadable.
    Unreadable,
    /// tree-sitter returned no tree.
    Unparsed,
}

impl Skip {
    pub fn why(self) -> &'static str {
        match self {
            Skip::TooLarge => "over 8 MB",
            Skip::Generated => "generated",
            Skip::Minified => "minified",
            Skip::Unreadable => "not UTF-8 text",
            Skip::Unparsed => "didn't parse",
        }
    }
}

/// The checkout's commit and branch, as git reports them (None outside git).
pub fn git_head(root: &Path) -> (Option<String>, Option<String>) {
    let o = std::process::Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false", "rev-parse", "HEAD", "--abbrev-ref", "HEAD"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(std::process::Stdio::null())
        .output();
    let Some(o) = o.ok().filter(|o| o.status.success()) else { return (None, None) };
    let t = String::from_utf8_lossy(&o.stdout);
    let mut l = t.lines().map(str::trim);
    let commit = l.next().filter(|c| c.len() >= 7).map(str::to_string);
    let branch = l.next().filter(|b| !b.is_empty() && *b != "HEAD").map(str::to_string);
    (commit, branch)
}

/// Paths skipped even when not gitignored.
pub fn skip_dir(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | "target"
            | "dist"
            | "build"
            | ".git"
            | "vendor"
            | "__pycache__"
            | ".venv"
            | "venv"
            | "bin"
            | "obj"
    )
}

impl CodeIndex {
    pub fn build(root: &Path) -> anyhow::Result<CodeIndex> {
        Self::build_incremental(root, None)
    }

    /// Builds the index, reusing `prev`'s parse of every file whose size and mtime are unchanged.
    pub fn build_incremental(root: &Path, prev: Option<&CodeIndex>) -> anyhow::Result<CodeIndex> {
        let start = Instant::now();
        let root = root.canonicalize()?;
        let racy_after = SystemTime::now()
            .checked_sub(std::time::Duration::from_secs(2))
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i128)
            .unwrap_or(0);
        let old: HashMap<&str, &Arc<Parsed>> = prev
            .filter(|p| p.root == root)
            .map(|p| p.parsed.iter().map(|x| (x.path.as_str(), x)).collect())
            .unwrap_or_default();

        // 1. Walk: candidate files, reusing unchanged ones.
        let started_at = crate::sysdetect::now_ms();
        let (commit, branch) = git_head(&root);
        let old_skipped: Option<&HashMap<String, (u64, i128, Skip)>> =
            prev.filter(|p| p.root == root).map(|p| &p.skipped);
        let mut skipped: HashMap<String, (u64, i128, Skip)> = HashMap::new();
        enum Slot<'a> {
            Reuse(&'a Arc<Parsed>),
            Parse(ToParse),
        }
        let mut slots: Vec<Slot> = Vec::new();
        let walker = ignore::WalkBuilder::new(&root)
            .hidden(true)
            .filter_entry(|e| !e.file_name().to_str().map(skip_dir).unwrap_or(false))
            .build();
        for entry in walker.flatten() {
            let path = entry.path();
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let Some(lang) = Lang::from_path(path) else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as i128)
                .unwrap_or(0);
            let rel = path.strip_prefix(&root).unwrap_or(path).to_string_lossy().replace('\\', "/");
            if meta.len() > MAX_FILE_BYTES {
                skipped.insert(rel, (meta.len(), mtime, Skip::TooLarge));
                continue;
            }
            if mtime < racy_after
                && let Some(&(size, m, why)) = old_skipped.and_then(|m| m.get(&rel))
                && (size, m) == (meta.len(), mtime)
            {
                skipped.insert(rel, (size, m, why));
                continue;
            }
            match old.get(rel.as_str()) {
                Some(p) if p.size == meta.len() && p.mtime_ns == mtime && mtime < racy_after => {
                    slots.push(Slot::Reuse(p))
                }
                _ => slots.push(Slot::Parse(ToParse {
                    path: path.to_path_buf(),
                    rel,
                    lang,
                    size: meta.len(),
                    mtime_ns: mtime,
                })),
            }
        }

        // 2. Parse changed files on all cores. A cold build (no previous index) first looks
        // each file's content up in the repo's parse cache.
        let repo_id = crate::parse_cache::repo_id(&root);
        let pack = crate::parse_cache::get(&repo_id);
        let hits = AtomicUsize::new(0);
        let jobs: Vec<(usize, &ToParse)> = slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                Slot::Parse(job) => Some((i, job)),
                Slot::Reuse(_) => None,
            })
            .collect();
        let reparsed = jobs.len();
        let next = AtomicUsize::new(0);
        let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(jobs.len().max(1));
        let mut fresh: Vec<(usize, Result<Parsed, Skip>)> = std::thread::scope(|sc| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    sc.spawn(|| {
                        let mut parsers: HashMap<Lang, Parser> = HashMap::new();
                        let mut out = Vec::new();
                        loop {
                            let k = next.fetch_add(1, Ordering::Relaxed);
                            let Some(&(i, job)) = jobs.get(k) else { break };
                            out.push((i, parse_file(&mut parsers, job, &pack, &hits)));
                        }
                        out
                    })
                })
                .collect();
            handles.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
        fresh.sort_by_key(|(i, _)| *i);
        let mut fresh = fresh.into_iter().peekable();
        let mut parsed: Vec<Arc<Parsed>> = Vec::with_capacity(slots.len());
        for (i, slot) in slots.iter().enumerate() {
            match slot {
                Slot::Reuse(p) => parsed.push((*p).clone()),
                Slot::Parse(ToParse { rel, size, mtime_ns: mtime, .. }) => {
                    if let Some((j, p)) = fresh.peek_mut()
                        && *j == i
                    {
                        match std::mem::replace(p, Err(Skip::Unparsed)) {
                            Ok(p) => parsed.push(Arc::new(p)),
                            Err(why) => {
                                skipped.insert(rel.clone(), (*size, *mtime, why));
                            }
                        }
                        fresh.next();
                    }
                }
            }
        }
        drop(old);
        let cache_hits = hits.into_inner();
        if reparsed > cache_hits {
            let entries: crate::parse_cache::Pack = parsed.iter().map(|p| (p.key, Arc::new(p.to_entry()))).collect();
            crate::parse_cache::put(&repo_id, entries, prev.is_none());
        }

        // 3. Link: global symbol table and name → (file, count) occurrences. Symbols and
        // positions stay in the per-file parse results; these tables only point into them.
        let mut files: Vec<FileEntry> = Vec::with_capacity(parsed.len());
        let mut sym_at: Vec<(u32, u32)> = Vec::new();
        let mut occ: HashMap<String, Vec<(u32, u32)>> = HashMap::new();
        for (fi, p) in parsed.iter().enumerate() {
            let first = sym_at.len();
            sym_at.extend((0..p.syms.len()).map(|li| (fi as u32, li as u32)));
            let mut counts = vec![0u32; p.names.len()];
            for &(n, _, _) in &p.occ {
                counts[n as usize] += 1;
            }
            for (n, &c) in counts.iter().enumerate() {
                if c == 0 {
                    continue;
                }
                let name = &p.names[n];
                match occ.get_mut(name.as_str()) {
                    Some(v) => v.push((fi as u32, c)),
                    None => {
                        occ.insert(name.clone(), vec![(fi as u32, c)]);
                    }
                }
            }
            files.push(FileEntry {
                path: p.path.clone(),
                lang: p.lang,
                content: p.content.clone(),
                symbols: (first..sym_at.len()).collect(),
                fan_in: 0,
                fan_out: 0,
            });
        }
        let sym = |i: usize| -> &Symbol {
            let (f, l) = sym_at[i];
            &parsed[f as usize].syms[l as usize]
        };
        // Definitions by name -> files defining it.
        let mut defs: HashMap<&str, BTreeSet<usize>> = HashMap::new();
        for (fi, f) in files.iter().enumerate() {
            for &si in &f.symbols {
                defs.entry(sym(si).name.as_str()).or_default().insert(fi);
            }
        }
        let mut edges: HashMap<(usize, usize), usize> = HashMap::new();
        for (name, occs) in &occ {
            let Some(def_files) = defs.get(name.as_str()) else { continue };
            if name.len() < 3 || STOP_NAMES.contains(&name.as_str()) || def_files.len() > 3 {
                continue;
            }
            for &(f, c) in occs {
                for &df in def_files {
                    if df != f as usize && files[df].lang.family() == files[f as usize].lang.family() {
                        *edges.entry((f as usize, df)).or_default() += c as usize;
                    }
                }
            }
        }
        let mut fan_in: HashMap<usize, HashSet<usize>> = HashMap::new();
        let mut fan_out: HashMap<usize, HashSet<usize>> = HashMap::new();
        for &(from, to) in edges.keys() {
            fan_in.entry(to).or_default().insert(from);
            fan_out.entry(from).or_default().insert(to);
        }
        let rdeps: HashMap<usize, Vec<usize>> = fan_in
            .iter()
            .map(|(&to, from)| {
                let mut v: Vec<usize> = from.iter().copied().collect();
                v.sort_unstable();
                (to, v)
            })
            .collect();
        let deps: HashMap<usize, Vec<usize>> = fan_out
            .iter()
            .map(|(&from, to)| {
                let mut v: Vec<usize> = to.iter().copied().collect();
                v.sort_unstable();
                (from, v)
            })
            .collect();
        for (i, f) in files.iter_mut().enumerate() {
            f.fan_in = fan_in.get(&i).map(|s| s.len()).unwrap_or(0);
            f.fan_out = fan_out.get(&i).map(|s| s.len()).unwrap_or(0);
        }
        let ref_counts_v: Vec<usize> = (0..sym_at.len())
            .map(|i| {
                occ.get(&sym(i).name)
                    .map(|v| v.iter().map(|&(_, c)| c as usize).sum::<usize>().saturating_sub(1))
                    .unwrap_or(0)
            })
            .collect();
        let mut defs_per_name: HashMap<&str, usize> = HashMap::new();
        for i in 0..sym_at.len() {
            *defs_per_name.entry(sym(i).name.as_str()).or_insert(0) += 1;
        }
        let rank = (0..sym_at.len())
            .map(|i| {
                let s = sym(i);
                let defs = defs_per_name.get(s.name.as_str()).copied().unwrap_or(1).max(1);
                // A name defined once is a specific thing; one defined in many places is a generic word.
                (is_test_path(&s.path), defs > 2, usize::MAX - ref_counts_v[i] / defs)
            })
            .collect();
        drop(defs_per_name);
        let ref_counts = ref_counts_v;
        let by_id = (0..sym_at.len()).map(|i| (sym(i).id.clone(), i)).collect();
        let lower = (0..sym_at.len()).map(|i| sym(i).name.to_lowercase()).collect();
        drop(defs);
        let by_path = files.iter().enumerate().map(|(i, f)| (f.path.clone(), i)).collect();
        Ok(CodeIndex {
            root,
            files,
            sym_at,
            parsed,
            by_id,
            lower,
            reparsed,
            cache_hits,
            skipped,
            by_path,
            occ,
            edges,
            rdeps,
            deps,
            ref_counts,
            rank,
            contracts: Default::default(),
            topology: Default::default(),
            imports: Default::default(),
            design: Default::default(),
            text: Default::default(),
            derived: Default::default(),
            indexed_at: crate::sysdetect::now_ms(),
            duration_ms: start.elapsed().as_millis() as u64,
            started_at,
            commit,
            branch,
        })
    }

    /// Cross-language contracts (GraphQL resolvers, HTTP routes and their consumers).
    pub fn contracts(&self) -> &crate::contracts::Contracts {
        self.contracts.get_or_init(|| crate::contracts::build(&self.root, self))
    }

    /// Language family of an indexed file.
    pub fn family_of(&self, path: &str) -> Option<u8> {
        self.by_path.get(path).map(|&i| self.files[i].lang.family())
    }

    /// Per file, the files its imports resolve to (`None`: no import resolution for its language).
    pub fn imports(&self) -> &[Option<HashSet<usize>>] {
        self.imports.get_or_init(|| crate::imports::resolve(self))
    }

    /// Every file's path and language, in index order.
    /// How many indexed files are in the folder `dir`, written as its repository path or as its
    /// end (`services/x` for `src/app/services/x`); counts stop past `max`.
    pub fn files_in(&self, dir: &str, max: usize) -> usize {
        let dir = dir.trim_end_matches('/');
        let (inside, under) = (format!("{dir}/"), format!("/{dir}/"));
        self.files.iter().filter(|f| f.path.starts_with(&inside) || f.path.contains(&under)).take(max + 1).count()
    }

    pub fn file_paths(&self) -> Vec<(String, String)> {
        self.files.iter().map(|f| (f.path.clone(), f.lang.name().to_string())).collect()
    }

    pub fn file_content(&self, path: &str) -> Option<Arc<str>> {
        self.by_path.get(path).map(|&i| self.files[i].content.clone())
    }

    /// Deployable units (services, apps, lambdas, jobs, infrastructure) and how they connect.
    pub fn topology(&self) -> &crate::topology::Topology {
        self.topology.get_or_init(|| crate::topology::build(&self.root, self))
    }

    /// The design system (apps, tokens, components, issues), read once per index build: a large
    /// app takes ~0.5 s to scan, and the index is rebuilt when files change.
    pub fn design(&self) -> std::sync::Arc<crate::design::DesignSystem> {
        self.design.get_or_init(|| std::sync::Arc::new(crate::design::detect(&self.root))).clone()
    }

    /// A result derived from this snapshot, computed on first use (`f` returns None on failure,
    /// which is not cached).
    pub fn derived(
        &self,
        key: &'static str,
        f: impl FnOnce() -> Option<serde_json::Value>,
    ) -> Option<std::sync::Arc<serde_json::Value>> {
        if let Some(v) = self.derived.lock().unwrap().get(key) {
            return Some(v.clone());
        }
        let v = std::sync::Arc::new(f()?);
        Some(self.derived.lock().unwrap().entry(key).or_insert(v).clone())
    }

    /// Whether any indexed file defines or uses identifier `name`.
    pub fn knows_identifier(&self, name: &str) -> bool {
        self.occ.contains_key(name)
    }

    /// For each name, up to 3 files whose text holds it as a whole word (in code, strings or
    /// comments): one pass over all contents, however many names.
    pub fn files_containing(&self, names: &[String]) -> HashMap<String, Vec<u32>> {
        let mut out: HashMap<String, Vec<u32>> = HashMap::new();
        if names.is_empty() {
            return out;
        }
        let Ok(ac) = aho_corasick::AhoCorasick::new(names) else { return out };
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        let n = self.files.len();
        let threads = std::thread::available_parallelism().map(|x| x.get()).unwrap_or(4).min(8);
        let chunk = n.div_ceil(threads).max(1);
        let found: Vec<(usize, u32)> = std::thread::scope(|s| {
            let hs: Vec<_> = (0..n)
                .step_by(chunk)
                .map(|a| {
                    let ac = &ac;
                    s.spawn(move || {
                        let mut v = Vec::new();
                        for (i, f) in self.files[a..(a + chunk).min(n)].iter().enumerate() {
                            let (fi, text) = (a + i, f.content.as_bytes());
                            let mut seen = HashSet::new();
                            for m in ac.find_overlapping_iter(text) {
                                let ok = (m.start() == 0 || !word(text[m.start() - 1]))
                                    && (m.end() == text.len() || !word(text[m.end()]));
                                if ok && seen.insert(m.pattern().as_usize()) {
                                    v.push((m.pattern().as_usize(), fi as u32));
                                }
                            }
                        }
                        v
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        });
        for (p, fi) in found {
            let e = out.entry(names[p].clone()).or_default();
            if e.len() < 3 {
                e.push(fi);
            }
        }
        out
    }

    /// Files using identifier `name`, with how many times.
    /// Files with an identifier of this name (`None`: no file has it as an identifier).
    pub fn files_with_name(&self, name: &str) -> Option<HashSet<u32>> {
        self.occ.get(name).map(|v| v.iter().map(|&(f, _)| f).collect())
    }

    pub fn files_using(&self, name: &str) -> Vec<(&str, usize)> {
        self.occ
            .get(name)
            .map(|v| v.iter().map(|&(f, c)| (self.files[f as usize].path.as_str(), c as usize)).collect())
            .unwrap_or_default()
    }

    /// Number of definitions named `name`.
    pub fn definitions_named(&self, name: &str) -> usize {
        self.occ
            .get(name)
            .map(|v| {
                v.iter()
                    .map(|&(f, _)| self.files[f as usize].symbols.iter().filter(|&&s| self.sym(s).name == name).count())
                    .sum()
            })
            .unwrap_or(0)
    }

    /// The symbols defined with this name, anywhere.
    pub fn defined_named(&self, name: &str) -> Vec<usize> {
        self.occ
            .get(name)
            .map(|v| {
                v.iter()
                    .flat_map(|&(f, _)| {
                        self.files[f as usize].symbols.iter().copied().filter(|&s| self.sym(s).name == name)
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Files that use a symbol defined in `path` (reverse dependency edges).
    /// Position of `path` in `files`.
    pub fn file_index(&self, path: &str) -> Option<usize> {
        self.by_path.get(path).copied()
    }

    /// Files (by position) that file `i` uses symbols from.
    pub fn deps_of(&self, i: usize) -> &[usize] {
        self.deps.get(&i).map(|v| v.as_slice()).unwrap_or(&[])
    }

    pub fn dependents(&self, path: &str) -> Vec<&str> {
        let Some(&to) = self.by_path.get(path) else { return vec![] };
        self.rdeps.get(&to).map(|v| v.iter().map(|&f| self.files[f].path.as_str()).collect()).unwrap_or_default()
    }

    /// Lines in `path` where identifier `name` occurs.
    pub fn occurrence_lines(&self, path: &str, name: &str) -> Vec<usize> {
        let Some(&i) = self.by_path.get(path) else { return vec![] };
        let p = &self.parsed[i];
        let Some(n) = p.names.iter().position(|x| x == name) else { return vec![] };
        p.occ.iter().filter(|o| o.0 as usize == n).map(|o| o.1 as usize).collect()
    }

    /// Symbols defined in `path`.
    pub fn symbols_in(&self, path: &str) -> Vec<&Symbol> {
        self.by_path
            .get(path)
            .map(|&i| self.files[i].symbols.iter().map(|&s| self.sym(s)).collect())
            .unwrap_or_default()
    }

    /// The symbol defined in `path` with this name (and container, when given): its position.
    pub fn symbol_at(&self, path: &str, name: &str, container: Option<&str>) -> Option<usize> {
        let &f = self.by_path.get(path)?;
        self.files[f].symbols.iter().copied().find(|&s| {
            let x = self.sym(s);
            x.name == name && (container.is_none() || x.container.as_deref() == container)
        })
    }

    /// Warm the full-text index `explore` uses, so the first question doesn't pay for it.
    pub fn warm_text(&self) {
        let _ = self.text_index();
    }

    pub fn has_file(&self, path: &str) -> bool {
        self.by_path.contains_key(path)
    }

    pub fn sym(&self, i: usize) -> &Symbol {
        let (f, l) = self.sym_at[i];
        &self.parsed[f as usize].syms[l as usize]
    }

    pub fn summary(&self) -> Summary {
        let mut languages: HashMap<String, usize> = HashMap::new();
        for f in &self.files {
            *languages.entry(f.lang.name().to_string()).or_default() += 1;
        }
        Summary {
            repo: self.root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
            files: self.files.len(),
            symbols: self.sym_at.len(),
            edges: self.edges.len(),
            languages,
            indexed_at: self.indexed_at,
            duration_ms: self.duration_ms,
            commit: self.commit.clone(),
            branch: self.branch.clone(),
            unparsed: self.unparsed_counts(),
            reparsed: self.reparsed,
            cache_hits: self.cache_hits,
        }
    }

    /// Files of a known language the index left out, with why, sorted by path.
    pub fn unparsed(&self) -> Vec<(&str, Skip)> {
        let mut v: Vec<(&str, Skip)> = self.skipped.iter().map(|(p, &(_, _, why))| (p.as_str(), why)).collect();
        v.sort_unstable_by_key(|&(p, _)| p);
        v
    }

    pub fn unparsed_counts(&self) -> std::collections::BTreeMap<&'static str, usize> {
        let mut m = std::collections::BTreeMap::new();
        for &(_, _, why) in self.skipped.values() {
            *m.entry(why.why()).or_insert(0) += 1;
        }
        m
    }

    /// Whether a file on disk is no longer what the index read: changed, deleted, or new and not
    /// yet indexed. None for a path the index never knew and that doesn't exist.
    pub fn disk_differs(&self, rel: &str) -> Option<bool> {
        let meta = std::fs::metadata(self.root.join(rel)).ok();
        let known = self
            .by_path
            .get(rel)
            .map(|&i| (self.parsed[i].size, self.parsed[i].mtime_ns))
            .or_else(|| self.skipped.get(rel).map(|&(s, m, _)| (s, m)));
        match (known, meta) {
            (None, None) => None,
            (None, Some(_)) => Some(Lang::from_path(Path::new(rel)).is_some()),
            (Some(_), None) => Some(true),
            (Some((size, mtime)), Some(m)) => {
                let now = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as i128)
                    .unwrap_or(0);
                Some(size != m.len() || mtime != now)
            }
        }
    }

    pub fn file_rows(&self, tests: bool) -> Vec<FileRow> {
        let mut rows: Vec<FileRow> = self
            .files
            .iter()
            .filter(|f| tests || !is_test_path(&f.path))
            .map(|f| FileRow {
                path: f.path.clone(),
                lang: f.lang.name().into(),
                symbols: f.symbols.len(),
                lines: f.content.lines().count(),
                fan_in: f.fan_in,
                fan_out: f.fan_out,
            })
            .collect();
        rows.sort_by(|a, b| a.path.cmp(&b.path));
        rows
    }

    pub fn file(&self, path: &str) -> Option<(&FileEntry, Vec<Symbol>)> {
        let &i = self.by_path.get(path)?;
        let f = &self.files[i];
        Some((f, f.symbols.iter().map(|&s| self.sym(s).clone()).collect()))
    }

    pub fn search(&self, q: &str, limit: usize) -> Vec<Symbol> {
        self.search_in(q, limit, true)
    }

    /// Symbol search; `tests: false` leaves out symbols defined in test files.
    pub fn search_in(&self, q: &str, limit: usize, tests: bool) -> Vec<Symbol> {
        let q = q.trim().to_lowercase();
        if q.is_empty() {
            return self.overview(limit);
        }
        let mut scored: Vec<(usize, (bool, bool, usize), usize)> = Vec::new(); // (match score, rank, idx)
        for (i, n) in self.lower.iter().enumerate() {
            let n = n.as_str();
            let score = if q.is_empty() || n == q.as_str() {
                0
            } else if n.starts_with(&q) {
                1
            } else if n.contains(&q) {
                2
            } else if is_subsequence(&q, n) {
                3
            } else {
                continue;
            };
            if !tests && is_test_path(&self.sym(i).path) {
                continue;
            }
            // Without a query, a short generic name (`id`, `str`, `row`) is not what anyone browses for.
            let score = if q.is_empty() && n.len() < 4 { 1 } else { score };
            scored.push((score, self.rank[i], i));
        }
        scored.sort();
        scored.into_iter().take(limit).map(|(_, _, i)| self.sym(i).clone()).collect()
    }

    /// What to show before anything is typed: the top-level types and functions of the files the
    /// most other files depend on (the codebase's core API), not test code, not one-word helpers.
    fn overview(&self, limit: usize) -> Vec<Symbol> {
        const KINDS: &[&str] = &["class", "interface", "struct", "enum", "trait", "type", "record", "function"];
        let mut picked: Vec<usize> = (0..self.sym_at.len())
            .filter(|&i| {
                let s = self.sym(i);
                s.container.is_none()
                    && KINDS.contains(&s.kind.as_str())
                    && s.name.len() >= 4
                    && !self.rank[i].0
                    && !s.name.starts_with('_')
            })
            .collect();
        // Most depended-on files first, then the usual ranking.
        let fan_in = |i: usize| self.by_path.get(&self.sym(i).path).map(|&f| self.files[f].fan_in).unwrap_or(0);
        picked.sort_by_cached_key(|&i| (std::cmp::Reverse(fan_in(i)), self.rank[i], i));
        // A few per file, so the overview spans the core instead of listing one big module.
        let mut per_file: HashMap<&str, usize> = HashMap::new();
        picked
            .into_iter()
            .filter(|&i| {
                let n = per_file.entry(self.sym(i).path.as_str()).or_insert(0);
                *n += 1;
                *n <= 3
            })
            .take(limit)
            .map(|i| self.sym(i).clone())
            .collect()
    }

    pub fn symbol_by_id(&self, id: &str) -> Option<usize> {
        self.by_id.get(id).copied()
    }

    pub fn symbol_detail(&self, idx: usize) -> SymbolDetail {
        let sym = self.sym(idx).clone();
        let mut impacted = BTreeSet::new();
        if let Some(occs) = self.occ.get(&sym.name) {
            for &(fi, _) in occs {
                impacted.insert(self.parsed[fi as usize].path.clone());
            }
        }
        impacted.remove(&sym.path);
        let references = self.references(idx, 200, true).0;
        SymbolDetail {
            symbol: sym,
            total_references: self.ref_counts[idx],
            references,
            impacted_files: impacted.into_iter().collect(),
        }
    }

    /// Uses of a symbol's name, each with the symbol it sits in, files that import the
    /// definition's file first. Other definitions of the same name are left out.
    /// Returns (references, how many there are in all, how many of those are unlinked).
    pub fn references(&self, idx: usize, limit: usize, unlinked: bool) -> (Vec<Reference>, usize, usize) {
        let sym = self.sym(idx);
        let def_file = self.by_path.get(&sym.path).copied();
        let imports = self.imports();
        let mut all: Vec<Reference> = Vec::new();
        let (mut total, mut unlinked_n) = (0, 0);
        let Some(occs) = self.occ.get(&sym.name) else { return (all, 0, 0) };
        let family = def_file.map(|d| self.files[d].lang.family());
        // A Rust item without `pub` is seen only in its module and the modules under it:
        // `hub/procs.rs` → files in `hub/procs/`; `hub/mod.rs` or a crate root → its folder.
        let private_rust = def_file.is_some_and(|d| self.files[d].lang == Lang::Rust)
            && sym.container.is_none()
            && !sym.sig.as_deref().unwrap_or("pub").trim_start().starts_with("pub");
        let module_dir = {
            let p = &sym.path;
            let file = p.rsplit('/').next().unwrap_or(p);
            let dir = p.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            if matches!(file, "mod.rs" | "lib.rs" | "main.rs") {
                format!("{dir}/")
            } else {
                format!("{}/", p.trim_end_matches(".rs"))
            }
        };
        // From another module, a top-level Rust item is reached by its module's path: `procs::key`,
        // `procs::{key, …}` or `procs::*` (in a `use` or not); a module under it may say
        // `super::key` (not `super::*`: in a file's own `mod tests`, that is the file itself), and
        // any module `crate::` for a crate root's items. A bare `key` in a file that names the
        // module only for other items is another thing with the same name.
        let rust_path =
            (def_file.is_some_and(|d| self.files[d].lang == Lang::Rust) && sym.container.is_none()).then(|| {
                let p = &sym.path;
                let mut parts: Vec<&str> = p.split('/').collect();
                let file = parts.pop().unwrap_or("");
                let module = match file.trim_end_matches(".rs") {
                    "lib" | "main" => "crate".to_string(),
                    "mod" => parts.last().copied().unwrap_or("crate").to_string(),
                    s => s.to_string(),
                };
                let name = regex::escape(&sym.name);
                let m = regex::escape(&module);
                let path = regex::Regex::new(&format!(
                    r"\b{m}\s*::\s*(?:{name}\b|\*|\{{[^{{}}]*(?:\b{name}\b|\*)[^{{}}]*\}})"
                ))
                .ok();
                let up =
                    regex::Regex::new(&format!(r"\bsuper\s*::\s*(?:{name}\b|\{{[^{{}}]*\b{name}\b[^{{}}]*\}})")).ok();
                (path, up)
            });
        for &(fi, _) in occs {
            // A Rust file never uses a TypeScript constant: the same name in another language
            // family is a coincidence.
            if family.is_some_and(|f| self.files[fi as usize].lang.family() != f) {
                continue;
            }
            let p = &self.parsed[fi as usize];
            let Some(n) = p.names.iter().position(|x| *x == sym.name) else { continue };
            let mut linked = match (imports.get(fi as usize), def_file) {
                (Some(Some(set)), Some(d)) => Some(fi as usize == d || set.contains(&d)),
                _ => None,
            };
            if private_rust && Some(fi as usize) != def_file && !self.files[fi as usize].path.starts_with(&module_dir) {
                linked = Some(false);
            }
            if let Some((Some(path), Some(up))) = &rust_path
                && Some(fi as usize) != def_file
                && linked != Some(false)
            {
                let child = self.files[fi as usize].path.starts_with(&module_dir);
                linked = Some(path.is_match(&p.content) || child && up.is_match(&p.content));
            }
            // A file with its own top-level definition of the name uses that one.
            if sym.container.is_none()
                && Some(fi as usize) != def_file
                && p.syms.iter().any(|s| s.name == sym.name && s.container.is_none())
            {
                linked = Some(false);
            }
            let mut lines: Option<Vec<&str>> = None;
            for &(_, line, col) in p.occ.iter().filter(|o| o.0 as usize == n) {
                let (line, col) = (line as usize, col as usize);
                // Definitions of this name (this one, or another with the same name) aren't uses.
                if p.syms.iter().any(|s| s.line == line && s.name == sym.name) {
                    continue;
                }
                total += 1;
                if linked == Some(false) {
                    unlinked_n += 1;
                    if !unlinked {
                        continue;
                    }
                }
                if all.len() >= 4 * limit.max(50) {
                    continue;
                }
                let ls = lines.get_or_insert_with(|| p.content.lines().collect());
                let snippet = ls.get(line - 1).copied().unwrap_or("").trim().to_string();
                let within = enclosing(&p.syms, line);
                all.push(Reference {
                    path: p.path.clone(),
                    line,
                    col,
                    snippet,
                    in_symbol: within.map(|s| s.qualified()),
                    in_id: within.map(|s| s.id.clone()),
                    linked,
                });
            }
        }
        // Linked first, then unknown, then unlinked; same file as the definition first.
        all.sort_by_key(|r| {
            (
                match r.linked {
                    Some(true) => 0,
                    None => 1,
                    Some(false) => 2,
                },
                r.path != sym.path,
                r.path.clone(),
                r.line,
            )
        });
        all.truncate(limit);
        (all, total, unlinked_n)
    }

    /// A map of the code for an agent new to it: the most-used files under `dir`, each with its
    /// most-used symbols' signatures, until `budget` bytes. Like a table of contents, ranked by
    /// how much the rest of the code depends on each file and symbol.
    pub fn repo_map(&self, dir: &str, budget: usize, tests: bool) -> String {
        let dir = dir.trim_matches('/');
        let mut files: Vec<usize> = (0..self.files.len())
            .filter(|&i| {
                let p = &self.files[i].path;
                (dir.is_empty() || p.starts_with(dir) && p[dir.len()..].starts_with('/')) && (tests || !is_test_path(p))
            })
            .collect();
        let total_files = files.len();
        // Where imports resolve, how many files import each file; elsewhere the name-based count.
        let imports = self.imports();
        let mut imported_by = vec![0usize; self.files.len()];
        for set in imports.iter().flatten() {
            for &t in set {
                imported_by[t] += 1;
            }
        }
        let used_by =
            |i: usize| if imports.get(i).is_some_and(|x| x.is_some()) { imported_by[i] } else { self.files[i].fan_in };
        files.sort_by_key(|&i| (std::cmp::Reverse(used_by(i)), self.files[i].path.clone()));
        let mut out = String::new();
        let mut shown = 0;
        for &fi in &files {
            let f = &self.files[fi];
            let mut syms: Vec<usize> = f
                .symbols
                .iter()
                .copied()
                .filter(|&s| !matches!(self.sym(s).kind.as_str(), "const" | "property" | "event" | "module"))
                .collect();
            if syms.is_empty() {
                continue;
            }
            // Top-level declarations and the most-referenced members, in file order.
            syms.sort_by_key(|&s| std::cmp::Reverse(self.ref_counts[s]));
            syms.truncate(12);
            // A member is shown under its type.
            let containers: Vec<usize> = syms
                .iter()
                .filter_map(|&s| self.sym(s).container.clone())
                .filter_map(|c| {
                    f.symbols.iter().copied().find(|&t| self.sym(t).name == c && self.sym(t).container.is_none())
                })
                .collect();
            for c in containers {
                if !syms.contains(&c) {
                    syms.push(c);
                }
            }
            syms.sort_by_key(|&s| self.sym(s).line);
            let mut block =
                format!("{} ({} lines, used by {} files)\n", f.path, f.content.lines().count(), used_by(fi));
            let hidden = f.symbols.len().saturating_sub(syms.len());
            for s in syms {
                let s = self.sym(s);
                let indent = if s.container.is_some() { "    " } else { "  " };
                let head = s.sig.clone().unwrap_or_else(|| format!("{} {}", s.kind, s.name));
                block.push_str(&format!("{indent}{}: {head}\n", s.line));
            }
            if hidden > 0 {
                block.push_str(&format!("  … {hidden} more symbols\n"));
            }
            if out.len() + block.len() > budget {
                if shown == 0 {
                    out.push_str(
                        &block[..block.char_indices().map(|(i, _)| i).take_while(|&i| i <= budget).last().unwrap_or(0)],
                    );
                }
                break;
            }
            out.push_str(&block);
            shown += 1;
        }
        if shown < total_files {
            out.push_str(&format!(
                "… {} more files under {}; pass a folder to see one part\n",
                total_files - shown,
                if dir.is_empty() { "the repo" } else { dir }
            ));
        }
        out
    }

    /// The dependency graph one folder level at a time: the folders and files directly inside
    /// `dir` (a lone subfolder is stepped into), the dependencies between them counted in
    /// file-to-file links, and the few outside folders `dir` talks to most.
    pub fn module_graph(&self, dir: &str, tests: bool) -> ModuleGraph {
        const MAX_NODES: usize = 120;
        const MAX_OUTSIDE: usize = 8;
        let keep: Vec<bool> = self.files.iter().map(|f| tests || !is_test_path(&f.path)).collect();
        let mut dir = dir.trim_matches('/').to_string();
        let prefix_of = |d: &str| if d.is_empty() { String::new() } else { format!("{d}/") };
        // Step through folders that only hold one folder.
        loop {
            let prefix = prefix_of(&dir);
            let mut children: BTreeSet<&str> = BTreeSet::new();
            let mut direct = false;
            for (i, f) in self.files.iter().enumerate() {
                if !keep[i] || !f.path.starts_with(&prefix) {
                    continue;
                }
                match f.path[prefix.len()..].split_once('/') {
                    Some((c, _)) => {
                        children.insert(c);
                    }
                    None => direct = true,
                }
                if direct || children.len() > 1 {
                    break;
                }
            }
            if direct || children.len() != 1 {
                break;
            }
            dir = format!("{}{}", prefix, children.into_iter().next().unwrap());
        }
        let prefix = prefix_of(&dir);
        let depth = if dir.is_empty() { 0 } else { dir.split('/').count() };

        // Each kept file's node: a child of `dir` (folder or file) or an outside folder.
        let mut ids: Vec<String> = Vec::new();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        let mut node_of: Vec<Option<usize>> = vec![None; self.files.len()];
        let mut inside: Vec<bool> = Vec::new();
        for (i, f) in self.files.iter().enumerate() {
            if !keep[i] {
                continue;
            }
            let (id, is_in) = if let Some(rest) = f.path.strip_prefix(&prefix) {
                match rest.split_once('/') {
                    Some((c, _)) => (format!("{prefix}{c}"), true),
                    None => (f.path.clone(), true),
                }
            } else {
                let segs: Vec<&str> = f.path.split('/').collect();
                let n = depth.max(1).min(segs.len().saturating_sub(1)).max(1);
                (segs[..n].join("/"), false)
            };
            let n = *by_id.entry(id.clone()).or_insert_with(|| {
                ids.push(id);
                inside.push(is_in);
                ids.len() - 1
            });
            node_of[i] = Some(n);
        }
        let mut nodes: Vec<ModuleNode> = ids
            .iter()
            .enumerate()
            .map(|(n, id)| ModuleNode {
                id: id.clone(),
                kind: if !inside[n] {
                    "outside"
                } else if self.by_path.contains_key(id) {
                    "file"
                } else {
                    "dir"
                },
                lang: String::new(),
                files: 0,
                symbols: 0,
                uses: 0,
                used_by: 0,
                outside_uses: 0,
                outside_used_by: 0,
            })
            .collect();
        let mut langs: Vec<HashMap<&'static str, usize>> = vec![HashMap::new(); nodes.len()];
        for (i, f) in self.files.iter().enumerate() {
            if let Some(n) = node_of[i] {
                nodes[n].files += 1;
                nodes[n].symbols += f.symbols.len();
                *langs[n].entry(f.lang.name()).or_insert(0) += 1;
            }
        }
        for (n, l) in langs.into_iter().enumerate() {
            nodes[n].lang = l
                .into_iter()
                .max_by_key(|(k, c)| (*c, std::cmp::Reverse(*k)))
                .map(|(k, _)| k.to_string())
                .unwrap_or_default();
        }
        // File-to-file links between nodes; `a` uses `b`. Where imports resolve, only links an
        // import backs count: two apps both defining `Button` don't depend on each other.
        let imports = self.imports();
        let mut links: HashMap<(usize, usize), usize> = HashMap::new();
        for &(a, b) in self.edges.keys() {
            if imports[a].as_ref().is_some_and(|set| !set.contains(&b)) {
                continue;
            }
            let (Some(na), Some(nb)) = (node_of[a], node_of[b]) else { continue };
            if na == nb || (!inside[na] && !inside[nb]) {
                continue;
            }
            *links.entry((na, nb)).or_insert(0) += 1;
        }
        for (&(a, b), &c) in &links {
            if inside[a] && inside[b] {
                nodes[a].uses += c;
                nodes[b].used_by += c;
            } else if inside[a] {
                nodes[a].outside_uses += c;
                nodes[b].used_by += c;
            } else {
                nodes[b].outside_used_by += c;
                nodes[a].uses += c;
            }
        }
        // Keep the busiest children and outside folders.
        let mut inner: Vec<usize> = (0..nodes.len()).filter(|&n| inside[n]).collect();
        inner.sort_by_key(|&n| {
            let x = &nodes[n];
            (
                std::cmp::Reverse(x.uses + x.used_by + x.outside_uses + x.outside_used_by),
                std::cmp::Reverse(x.symbols),
                x.id.clone(),
            )
        });
        let hidden = inner.len().saturating_sub(MAX_NODES);
        inner.truncate(MAX_NODES);
        let mut outer: Vec<usize> =
            (0..nodes.len()).filter(|&n| !inside[n] && nodes[n].uses + nodes[n].used_by > 0).collect();
        outer.sort_by_key(|&n| std::cmp::Reverse(nodes[n].uses + nodes[n].used_by));
        outer.truncate(MAX_OUTSIDE);
        let shown: HashSet<usize> = inner.iter().chain(&outer).copied().collect();
        let mut edges: Vec<GraphEdge> = links
            .iter()
            .filter(|(k, _)| shown.contains(&k.0) && shown.contains(&k.1))
            .map(|(&(a, b), &c)| GraphEdge { source: ids[a].clone(), target: ids[b].clone(), weight: c })
            .collect();
        edges.sort_by(|x, y| y.weight.cmp(&x.weight).then_with(|| x.source.cmp(&y.source)));
        let mut out: Vec<ModuleNode> = Vec::new();
        for n in inner.into_iter().chain(outer) {
            out.push(nodes[n].clone());
        }
        let hidden_tests = if tests {
            0
        } else {
            self.files.iter().enumerate().filter(|(i, f)| !keep[*i] && f.path.starts_with(&prefix)).count()
        };
        ModuleGraph { dir, nodes: out, edges, hidden, hidden_tests }
    }

    pub fn graph(&self, max_nodes: usize) -> Graph {
        let mut ranked: Vec<usize> =
            (0..self.files.len()).filter(|&i| self.files[i].fan_in + self.files[i].fan_out > 0).collect();
        ranked.sort_by_key(|&i| std::cmp::Reverse(self.files[i].fan_in * 2 + self.files[i].fan_out));
        ranked.truncate(max_nodes);
        let keep: HashSet<usize> = ranked.iter().copied().collect();
        let nodes = ranked
            .iter()
            .map(|&i| {
                let f = &self.files[i];
                GraphNode { id: f.path.clone(), lang: f.lang.name().into(), symbols: f.symbols.len(), fan_in: f.fan_in }
            })
            .collect();
        let edges = self
            .edges
            .iter()
            .filter(|((a, b), _)| keep.contains(a) && keep.contains(b))
            .map(|(&(a, b), &w)| GraphEdge {
                source: self.files[a].path.clone(),
                target: self.files[b].path.clone(),
                weight: w,
            })
            .collect();
        Graph { nodes, edges }
    }
}

fn is_subsequence(q: &str, s: &str) -> bool {
    let mut it = s.chars();
    q.chars().all(|c| it.any(|x| x == c))
}

fn text<'a>(n: Node, src: &'a str) -> &'a str {
    n.utf8_text(src.as_bytes()).unwrap_or("")
}

/// Map a node kind to a symbol kind for the given language.
fn def_kind(lang: Lang, kind: &str) -> Option<&'static str> {
    Some(match (lang, kind) {
        (Lang::Rust, "function_item") | (Lang::Rust, "function_signature_item") => "function",
        (Lang::Rust, "struct_item") => "struct",
        (Lang::Rust, "enum_item") => "enum",
        (Lang::Rust, "trait_item") => "trait",
        (Lang::Rust, "type_item") => "type",
        (Lang::Rust, "const_item") | (Lang::Rust, "static_item") => "const",
        (Lang::Rust, "mod_item") => "module",
        (Lang::Rust, "macro_definition") => "macro",
        (Lang::Python, "function_definition") => "function",
        (Lang::Python, "class_definition") => "class",
        (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, "function_declaration")
        | (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, "generator_function_declaration") => "function",
        (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, "class_declaration") => "class",
        (Lang::TypeScript | Lang::Tsx, "abstract_class_declaration") => "class",
        (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, "method_definition") => "method",
        (Lang::TypeScript | Lang::Tsx, "interface_declaration") => "interface",
        (Lang::TypeScript | Lang::Tsx, "type_alias_declaration") => "type",
        (Lang::TypeScript | Lang::Tsx, "enum_declaration") => "enum",
        (Lang::Go, "function_declaration") => "function",
        (Lang::Go, "method_declaration") => "method",
        (Lang::Go, "type_spec") => "type",
        (Lang::CSharp, "class_declaration") => "class",
        (Lang::CSharp, "struct_declaration") => "struct",
        (Lang::CSharp, "interface_declaration") => "interface",
        (Lang::CSharp, "enum_declaration") => "enum",
        (Lang::CSharp, "record_declaration") | (Lang::CSharp, "record_struct_declaration") => "record",
        (Lang::CSharp, "method_declaration") | (Lang::CSharp, "local_function_statement") => "method",
        (Lang::CSharp, "constructor_declaration") => "constructor",
        (Lang::CSharp, "property_declaration") => "property",
        (Lang::CSharp, "delegate_declaration") => "type",
        (Lang::CSharp, "event_declaration") => "event",
        _ => return None,
    })
}

pub(crate) fn is_ident(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "type_identifier"
            | "field_identifier"
            | "property_identifier"
            | "shorthand_property_identifier"
            | "constant"
    )
}

impl Parsed {
    fn to_entry(&self) -> crate::parse_cache::Entry {
        crate::parse_cache::Entry {
            lang: self.lang,
            syms: self
                .syms
                .iter()
                .map(|s| crate::parse_cache::SymRec {
                    name: s.name.clone(),
                    kind: s.kind.clone(),
                    line: s.line as u32,
                    end_line: s.end_line as u32,
                    container: s.container.clone(),
                    sig: s.sig.clone().unwrap_or_default(),
                    doc: s.doc.clone().unwrap_or_default(),
                })
                .collect(),
            names: self.names.clone(),
            occ: self.occ.clone(),
        }
    }
}

/// Stable ids: same path, container, name and kind (plus ordinal for duplicates) → same id.
fn assign_ids(syms: &mut [Symbol]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for s in syms {
        let key = format!("{}\0{}\0{}\0{}", s.path, s.container.as_deref().unwrap_or(""), s.name, s.kind);
        let n = seen.entry(key.clone()).or_default();
        let h = blake3::hash(format!("{key}\0{n}").as_bytes());
        *n += 1;
        s.id = format!("s{}", &h.to_hex()[..12]);
    }
}

/// A file to parse, and what it looked like when it was listed.
struct ToParse {
    path: PathBuf,
    /// Its path from the repository root.
    rel: String,
    lang: Lang,
    size: u64,
    mtime_ns: i128,
}

/// Parse a file, or take its symbols from `pack` (counted in `hits`) when it hasn't changed.
fn parse_file(
    parsers: &mut HashMap<Lang, Parser>,
    job: &ToParse,
    pack: &crate::parse_cache::Pack,
    hits: &AtomicUsize,
) -> Result<Parsed, Skip> {
    let ToParse { path, rel, lang, size, mtime_ns } = job;
    let (rel, lang, size, mtime_ns) = (rel.as_str(), *lang, *size, *mtime_ns);
    if is_generated_name(rel) {
        return Err(Skip::Generated);
    }
    let content = std::fs::read_to_string(path).map_err(|_| Skip::Unreadable)?;
    // Skip minified/generated files.
    if has_generated_header(&content) {
        return Err(Skip::Generated);
    }
    if content.lines().any(|l| l.len() > 2000) {
        return Err(Skip::Minified);
    }
    let key = crate::parse_cache::key(lang, content.as_bytes());
    if let Some(e) = pack.get(&key) {
        hits.fetch_add(1, Ordering::Relaxed);
        let mut syms: Vec<Symbol> = e
            .syms
            .iter()
            .map(|s| Symbol {
                id: String::new(),
                name: s.name.clone(),
                kind: s.kind.clone(),
                lang: lang.name().to_string(),
                path: rel.to_string(),
                line: s.line as usize,
                end_line: s.end_line as usize,
                container: s.container.clone(),
                sig: Some(s.sig.clone()).filter(|x| !x.is_empty()),
                doc: Some(s.doc.clone()).filter(|x| !x.is_empty()),
            })
            .collect();
        assign_ids(&mut syms);
        return Ok(Parsed {
            path: rel.to_string(),
            lang,
            size,
            mtime_ns,
            content: content.into(),
            syms,
            names: e.names.clone(),
            occ: e.occ.clone(),
            key,
            terms: Default::default(),
        });
    }
    let parser = parsers.entry(lang).or_insert_with(|| {
        let mut p = Parser::new();
        p.set_language(&lang.language()).expect("grammar version mismatch");
        p
    });
    let FileParse { syms, names, occ } = parse_with(parser, lang, rel, &content).ok_or(Skip::Unparsed)?;
    Ok(Parsed {
        path: rel.to_string(),
        lang,
        size,
        mtime_ns,
        content: content.into(),
        syms,
        names,
        occ,
        key,
        terms: Default::default(),
    })
}

/// A declaration's header without its body, collapsed onto one line, and the first line of its
/// doc comment (or Python docstring).
fn describe(lang: Lang, node: Node, src: &str) -> (Option<String>, Option<String>) {
    // `const f = () => {}`: the body is the function's; `export`/declaration keywords come from parents.
    let mut outer = node;
    let mut body = node.child_by_field_name("body").or_else(|| node.child_by_field_name("accessors"));
    if node.kind() == "variable_declarator" || node.kind() == "assignment" || node.kind().ends_with("field_definition")
    {
        if let Some(v) = node.child_by_field_name("value").or_else(|| node.child_by_field_name("right")) {
            let f = js_unwrap(v);
            body = f.child_by_field_name("body");
            if body.is_none() && (v.end_byte() - v.start_byte() > 80 || text(v, src).contains('\n')) {
                body = Some(v);
            }
        }
        if let Some(p) = node.parent().filter(|p| matches!(p.kind(), "lexical_declaration" | "variable_declaration")) {
            outer = p;
        }
    }
    if let Some(p) = outer.parent().filter(|p| p.kind() == "export_statement") {
        outer = p;
    }
    let start = if outer.id() != node.id() { outer.start_byte() } else { node.start_byte() };
    let mut end = body.map(|b| b.start_byte()).unwrap_or(node.end_byte()).max(start);
    // A comment between the header and the body isn't part of the signature.
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        if ch.kind().contains("comment") && ch.start_byte() > start && ch.start_byte() < end {
            end = ch.start_byte();
        }
    }
    let mut sig = String::with_capacity(end - start);
    for w in src[start..end].split_whitespace() {
        if !sig.is_empty() {
            sig.push(' ');
        }
        sig.push_str(w);
        if sig.len() > 300 {
            break;
        }
    }
    let mut sig = sig.as_str();
    for end in ["{", "=>", ":", "="] {
        sig = sig.trim_end().strip_suffix(end).unwrap_or(sig);
    }
    let sig = sig.trim_end();
    let sig = cap(sig, 240);

    let mut doc = None;
    if lang == Lang::Python {
        // Docstring: the body's first statement, when it is a string.
        if let Some(first) = body.and_then(|b| b.named_child(0)).filter(|n| n.kind() == "expression_statement")
            && let Some(s) = first.named_child(0).filter(|n| n.kind() == "string")
        {
            doc = first_doc_line(
                text(s, src).trim_matches(|c| c == '"' || c == '\'' || c == 'r' || c == 'b' || c == 'f'),
            );
        }
    }
    if doc.is_none() {
        // Comments right above the declaration (past attributes and decorators).
        let mut at = if outer.parent().is_some_and(|p| p.kind() == "decorated_definition") {
            outer.parent().unwrap()
        } else {
            outer
        };
        let mut lines: Vec<&str> = Vec::new();
        let mut expect_row = at.start_position().row;
        while let Some(prev) = at.prev_sibling() {
            let k = prev.kind();
            if prev.end_position().row + 1 < expect_row {
                break;
            }
            if k.contains("comment") {
                lines.insert(0, text(prev, src));
            } else if !matches!(k, "attribute_item" | "attribute_list" | "decorator") {
                break;
            }
            expect_row = prev.start_position().row;
            at = prev;
        }
        doc = first_doc_line(&lines.join("\n"));
    }
    (Some(sig).filter(|s| !s.is_empty()), doc)
}

/// The doc comment's first sentence (or first line, when it doesn't end within 160 bytes).
fn first_doc_line(raw: &str) -> Option<String> {
    let mut acc = String::new();
    for line in raw.lines() {
        let Some(l) = doc_text(line) else {
            if acc.is_empty() {
                continue;
            }
            break;
        };
        if !acc.is_empty() {
            acc.push(' ');
        }
        acc.push_str(&l);
        if acc.ends_with('.') || acc.ends_with(':') || acc.len() >= 160 {
            break;
        }
    }
    Some(cap(acc.trim(), 160)).filter(|s| !s.is_empty())
}

fn doc_text(line: &str) -> Option<String> {
    {
        let mut l = line.trim();
        for m in ["///", "//!", "/**", "/*", "*/", "//", "#", "*"] {
            l = l.trim_start_matches(m).trim();
        }
        l = l.trim_end_matches("*/").trim();
        // C# XML doc tags.
        let mut plain = String::new();
        let mut in_tag = false;
        for c in l.chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => plain.push(c),
                _ => {}
            }
        }
        let plain = plain.trim();
        if plain.chars().any(|c| c.is_alphanumeric()) {
            return Some(plain.to_string());
        }
    }
    None
}

/// The expression inside `(x)`, `x as T`, `x satisfies T`, `x!` and `<T>x`.
fn js_unwrap(mut v: Node) -> Node {
    while matches!(
        v.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "type_assertion"
    ) {
        let Some(inner) = v.named_child(0) else { break };
        v = inner;
    }
    v
}

fn js_is_fn(kind: &str) -> bool {
    matches!(kind, "arrow_function" | "function_expression" | "function" | "generator_function")
}

/// The declaration `node` belongs to, when that declaration sits at the top of the file
/// (directly, or inside an `export`). `decls` are the declaration kinds; `roots` the file's.
fn module_level<'a>(node: Node<'a>, decls: &[&str], roots: &[&str]) -> Option<Node<'a>> {
    let mut decl = node.parent()?;
    if decl.kind().ends_with("_spec_list") {
        decl = decl.parent()?; // Go: `var ( … )`
    }
    let decl = Some(decl).filter(|p| decls.contains(&p.kind()))?;
    let mut up = decl.parent()?;
    if up.kind() == "export_statement" {
        up = up.parent()?;
    }
    roots.contains(&up.kind()).then_some(decl)
}

fn cap(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut cut = n - 1;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &s[..cut])
}

fn extract(
    lang: Lang,
    root: Node,
    src: &str,
    rel: &str,
    symbols: &mut Vec<Symbol>,
    occ: &mut dyn FnMut(&str, usize, usize),
) {
    // Iterative DFS carrying the enclosing container name.
    let mut stack: Vec<(Node, Option<String>)> = vec![(root, None)];
    while let Some((node, container)) = stack.pop() {
        let kind = node.kind();
        let mut child_container = container.clone();

        if is_ident(kind) {
            let name = text(node, src);
            if name.len() >= 2 {
                let p = node.start_position();
                occ(name, p.row + 1, p.column + 1);
            }
        }

        // Rust impl blocks: container for methods.
        if lang == Lang::Rust
            && kind == "impl_item"
            && let Some(t) = node.child_by_field_name("type")
        {
            child_container = Some(text(t, src).to_string());
        }

        let mut sym_kind = def_kind(lang, kind);
        let mut name_node = node.child_by_field_name("name");

        if matches!(lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript) {
            match kind {
                // `const foo = () => {}`, also behind `as`, `satisfies` or parentheses; other
                // declarations only at module scope, as constants.
                "variable_declarator" if name_node.is_some_and(|n| n.kind() == "identifier") => {
                    if node.child_by_field_name("value").map(js_unwrap).is_some_and(|v| js_is_fn(v.kind())) {
                        sym_kind = Some("function");
                    } else if let Some(decl) =
                        module_level(node, &["lexical_declaration", "variable_declaration"], &["program"])
                    {
                        sym_kind = Some(if text(decl, src).starts_with("const") { "const" } else { "variable" });
                    }
                }
                // `return function createApp() {}`: a named function expression (a declarator's
                // value is the declarator's symbol).
                "function_expression" if node.parent().is_none_or(|p| p.kind() != "variable_declarator") => {
                    sym_kind = Some("function")
                }
                // Class fields holding a function: `handle = () => {}`.
                "public_field_definition" | "field_definition"
                    if node.child_by_field_name("value").map(js_unwrap).is_some_and(|v| js_is_fn(v.kind())) =>
                {
                    sym_kind = Some("method");
                    name_node = name_node
                        .or_else(|| node.child_by_field_name("property"))
                        .filter(|n| n.kind() == "property_identifier" || n.kind() == "private_property_identifier");
                }
                _ => {}
            }
        }
        // Module constants: `TIMEOUT = 30` in Python, `const`/`var` at package level in Go.
        if lang == Lang::Python && kind == "assignment" {
            let left = node.child_by_field_name("left").filter(|l| l.kind() == "identifier");
            if let (Some(l), Some(_)) = (left, module_level(node, &["expression_statement"], &["module"])) {
                let n = text(l, src);
                if !n.starts_with("__") {
                    sym_kind = Some(
                        if n.len() > 1 && n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
                            "const"
                        } else {
                            "variable"
                        },
                    );
                    name_node = Some(l);
                }
            }
        }
        if lang == Lang::Go
            && matches!(kind, "const_spec" | "var_spec")
            && module_level(node, &["const_declaration", "var_declaration"], &["source_file"]).is_some()
        {
            sym_kind = Some(if kind == "const_spec" { "const" } else { "variable" });
        }
        if lang == Lang::Go
            && kind == "method_declaration"
            && let Some(recv) = node.child_by_field_name("receiver")
        {
            let r = text(recv, src);
            let ty = r.trim_matches(|c| c == '(' || c == ')').split_whitespace().last().unwrap_or("");
            child_container = Some(ty.trim_start_matches('*').to_string());
        }
        if lang == Lang::Python && kind == "decorated_definition" {
            sym_kind = None;
            name_node = None;
        }

        if let (Some(k), Some(nn)) = (sym_kind, name_node) {
            let name = text(nn, src).to_string();
            if !name.is_empty() {
                let k = if k == "function" && (container.is_some() || lang == Lang::Go && kind == "method_declaration")
                {
                    "method"
                } else {
                    k
                };
                let (sig, doc) = describe(lang, node, src);
                symbols.push(Symbol {
                    sig,
                    doc,
                    id: String::new(),
                    name: name.clone(),
                    kind: k.to_string(),
                    lang: lang.name().to_string(),
                    path: rel.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    container: if lang == Lang::Go && kind == "method_declaration" {
                        child_container.clone()
                    } else {
                        container.clone()
                    },
                });
                if matches!(k, "class" | "struct" | "trait" | "interface" | "enum" | "record") {
                    child_container = Some(name);
                }
            }
        }

        let mut cursor = node.walk();
        let children: Vec<Node> = node.children(&mut cursor).collect();
        for c in children.into_iter().rev() {
            stack.push((c, child_container.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_and_docs() {
        let get = |lang, src: &str, name: &str| {
            let p = parse_source(lang, "f", src).unwrap();
            let s = p.syms.into_iter().find(|s| s.name == name).unwrap();
            (s.sig.unwrap_or_default(), s.doc.unwrap_or_default())
        };
        assert_eq!(
            get(
                Lang::Rust,
                "/// Adds two.\n#[inline]\npub fn add(a: u32, b: u32) -> Result<u32> {\n    Ok(a + b)\n}\n",
                "add"
            ),
            ("pub fn add(a: u32, b: u32) -> Result<u32>".into(), "Adds two.".into())
        );
        assert_eq!(
            get(
                Lang::Python,
                "@cache\ndef run(self,\n        start, end) -> Rollup:\n    \"\"\"Roll up readings.\n\n    More.\"\"\"\n    pass\n",
                "run"
            ),
            ("def run(self, start, end) -> Rollup".into(), "Roll up readings.".into())
        );
        assert_eq!(
            get(
                Lang::TypeScript,
                "/** Groups rows. */\nexport const groupRow = (g: Group): Row => {\n  return g\n}\n",
                "groupRow"
            ),
            ("export const groupRow = (g: Group): Row".into(), "Groups rows.".into())
        );
        assert_eq!(
            get(
                Lang::CSharp,
                "class A {\n  /// <summary>\n  /// Gets the history.\n  /// </summary>\n  [HttpGet]\n  public async Task<List<X>> GetHistory(int id)\n  {\n  }\n}\n",
                "GetHistory"
            ),
            ("[HttpGet] public async Task<List<X>> GetHistory(int id)".into(), "Gets the history.".into())
        );
    }

    #[test]
    fn functions_behind_casts_and_module_constants() {
        let kinds = |lang, src: &str| {
            let p = parse_source(lang, "f", src).unwrap();
            p.syms.into_iter().map(|s| (s.name, s.kind, s.container, s.sig.unwrap_or_default())).collect::<Vec<_>>()
        };
        let ts = kinds(
            Lang::TypeScript,
            "export const createApp = ((...args) => {\n  return 1\n}) as CreateAppFunction<Element>\n\
             export function createAppAPI(render) {\n  return function createApp(root) {\n    return root\n  }\n}\n\
             export const MAX_DEPTH = 5\nconst { a, b } = obj\nlet counter = 0\n\
             export const routes = [\n  { path: '/', name: 'home' },\n]\n\
             class Store {\n  handle = () => {}\n  size = 3\n}\n\
             function f() {\n  const local = 1\n  return local\n}\n",
        );
        let has = |name: &str, kind: &str| ts.iter().any(|s| s.0 == name && s.1 == kind);
        assert_eq!(ts.iter().filter(|s| s.0 == "createApp").count(), 2, "{ts:?}");
        assert!(has("createApp", "function") && has("createAppAPI", "function"), "{ts:?}");
        assert!(has("MAX_DEPTH", "const") && has("counter", "variable") && has("routes", "const"), "{ts:?}");
        assert!(has("handle", "method"), "{ts:?}");
        for not in ["local", "size", "a", "{ a, b }"] {
            assert!(!ts.iter().any(|s| s.0 == not), "{not} in {ts:?}");
        }
        // A long value isn't part of the signature.
        let routes = ts.iter().find(|s| s.0 == "routes").unwrap();
        assert_eq!(routes.3, "export const routes");
        assert_eq!(ts.iter().find(|s| s.0 == "MAX_DEPTH").unwrap().3, "export const MAX_DEPTH = 5");

        let py = kinds(
            Lang::Python,
            "DEFAULT_TIMEOUT = 30\nlogger = get_logger()\n__all__ = ['x']\na, b = 1, 2\nclass A:\n    size = 3\ndef f():\n    x = 1\n",
        );
        assert!(py.iter().any(|s| s.0 == "DEFAULT_TIMEOUT" && s.1 == "const"), "{py:?}");
        assert!(py.iter().any(|s| s.0 == "logger" && s.1 == "variable"), "{py:?}");
        for not in ["__all__", "size", "x", "a"] {
            assert!(!py.iter().any(|s| s.0 == not), "{not} in {py:?}");
        }
        let go = kinds(
            Lang::Go,
            "package p\nconst MaxRetries = 3\nvar (\n  ErrGone = errors.New(\"gone\")\n)\nfunc f() {\n  const local = 1\n}\n",
        );
        assert!(
            go.iter().any(|s| s.0 == "MaxRetries" && s.1 == "const")
                && go.iter().any(|s| s.0 == "ErrGone" && s.1 == "variable"),
            "{go:?}"
        );
        assert!(!go.iter().any(|s| s.0 == "local"), "{go:?}");
    }

    #[test]
    fn incremental_reindex_reuses_files_and_keeps_ids() {
        let t = std::env::temp_dir().join(format!("gm-index-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("src")).unwrap();
        std::fs::write(t.join("src/a.rs"), "pub fn alpha() {}\npub struct Beta;\n").unwrap();
        std::fs::write(t.join("src/b.rs"), "fn gamma() { alpha(); }\n").unwrap();
        // Make the files older than the racy window so they can be reused.
        let old = SystemTime::now() - std::time::Duration::from_secs(10);
        for f in ["src/a.rs", "src/b.rs"] {
            std::fs::File::options().write(true).open(t.join(f)).unwrap().set_modified(old).unwrap();
        }
        let a = CodeIndex::build(&t).unwrap();
        assert_eq!(a.reparsed, 2);
        let alpha = a.search("alpha", 1)[0].clone();
        std::fs::write(t.join("src/b.rs"), "fn gamma() { alpha(); }\nfn delta() { alpha(); }\n").unwrap();
        let b = CodeIndex::build_incremental(&t, Some(&a)).unwrap();
        assert_eq!(b.reparsed, 1, "only the edited file is parsed again");
        assert_eq!(b.search("delta", 1)[0].name, "delta");
        let i = b.symbol_by_id(&alpha.id).expect("id survives reindex");
        assert_eq!(b.sym(i).name, "alpha");
        assert_eq!(b.symbol_detail(i).references.len(), 2);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn says_what_it_left_out_and_what_changed_since() {
        let t = std::env::temp_dir().join(format!("gm-index-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("src")).unwrap();
        std::fs::write(t.join("src/a.py"), "def alpha():\n    return 1\n").unwrap();
        std::fs::write(t.join("src/app.min.js"), format!("{}\n", "function a(){return 1};".repeat(200))).unwrap();
        std::fs::write(t.join("src/api_pb2.py"), "X = 1\n").unwrap();
        std::fs::write(t.join("src/gen.py"), "# Code generated by protoc. DO NOT EDIT.\nX = 1\n").unwrap();
        std::fs::write(t.join("src/big.py"), "x = 1\n".repeat(1_400_000)).unwrap();
        let old = SystemTime::now() - std::time::Duration::from_secs(10);
        for f in ["src/a.py", "src/app.min.js", "src/api_pb2.py", "src/gen.py", "src/big.py"] {
            std::fs::File::options().write(true).open(t.join(f)).unwrap().set_modified(old).unwrap();
        }
        let a = CodeIndex::build(&t).unwrap();
        let left: Vec<(&str, Skip)> = a.unparsed();
        assert_eq!(
            left,
            vec![
                ("src/api_pb2.py", Skip::Generated),
                ("src/app.min.js", Skip::Minified),
                ("src/big.py", Skip::TooLarge),
                ("src/gen.py", Skip::Generated)
            ]
        );
        assert_eq!(a.summary().unparsed.get("generated"), Some(&2));
        assert!(a.commit.is_none(), "not a git checkout");

        // The reasons survive an incremental build that reuses the skipped files.
        let b = CodeIndex::build_incremental(&t, Some(&a)).unwrap();
        assert_eq!(b.unparsed(), left);

        assert_eq!(b.disk_differs("src/a.py"), Some(false));
        assert_eq!(b.disk_differs("src/big.py"), Some(false));
        std::fs::write(t.join("src/a.py"), "def alpha():\n    return 2\n").unwrap();
        assert_eq!(b.disk_differs("src/a.py"), Some(true), "edited");
        std::fs::write(t.join("src/b.py"), "x = 1\n").unwrap();
        assert_eq!(b.disk_differs("src/b.py"), Some(true), "new code file");
        std::fs::write(t.join("src/notes.txt"), "x").unwrap();
        assert_eq!(b.disk_differs("src/notes.txt"), Some(false), "not code");
        std::fs::remove_file(t.join("src/gen.py")).unwrap();
        assert_eq!(b.disk_differs("src/gen.py"), Some(true), "deleted");
        assert_eq!(b.disk_differs("src/never.py"), None);
        let _ = std::fs::remove_dir_all(&t);
    }
}
