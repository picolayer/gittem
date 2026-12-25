//! Code index: tree-sitter parse of a repo into symbols, name-based references
//! and a file-level dependency graph.
//!
//! References are matched by name in this demo. Precise SCIP/LSP data comes later.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use serde::Serialize;
use tree_sitter::{Language, Parser};

#[cfg(test)]
mod budget;
mod build;
pub(crate) mod explore;
mod generated;
mod graph;
mod link;
mod names;
mod parse;
mod parsed;
mod search;
mod text;
pub(crate) use build::read_blobs;
pub use build::{header_in_a_string, is_generated};
pub use explore::Options as ExploreOptions;
pub(crate) use parse::is_ident;
use parse::parse_with;
use parsed::SymId;
pub use parsed::{Parsed, Sym};
pub(crate) use parsed::{Raw, RawSym, put_varint, unzigzag, zigzag};
pub use text::{Keep, Sizes};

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
    Java,
    Kotlin,
    Ruby,
    Php,
    C,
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
            "java" => Lang::Java,
            "kt" | "kts" => Lang::Kotlin,
            "rb" | "rake" => Lang::Ruby,
            "php" => Lang::Php,
            "c" | "h" => Lang::C,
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
            Lang::Java | Lang::Kotlin => 5,
            Lang::Ruby => 6,
            Lang::Php => 7,
            Lang::C => 8,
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
            Lang::Java => "java",
            Lang::Kotlin => "kotlin",
            Lang::Ruby => "ruby",
            Lang::Php => "php",
            Lang::C => "c",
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
            "java" => Lang::Java,
            "kotlin" | "kt" => Lang::Kotlin,
            "ruby" | "rb" => Lang::Ruby,
            "php" => Lang::Php,
            "c" => Lang::C,
            _ => return None,
        })
    }
    pub const ALL: [Lang; 12] = [
        Lang::Rust,
        Lang::Python,
        Lang::TypeScript,
        Lang::Tsx,
        Lang::JavaScript,
        Lang::Go,
        Lang::CSharp,
        Lang::Java,
        Lang::Kotlin,
        Lang::Ruby,
        Lang::Php,
        Lang::C,
    ];

    pub fn language(self) -> Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
            Lang::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            Lang::Java => tree_sitter_java::LANGUAGE.into(),
            Lang::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
            Lang::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            Lang::Php => tree_sitter_php::LANGUAGE_PHP.into(),
            Lang::C => tree_sitter_c::LANGUAGE.into(),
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
        qualified(self.container.as_deref(), &self.name)
    }
}

fn qualified(container: Option<&str>, name: &str) -> String {
    match container {
        Some(c) if c != name => format!("{c}.{name}"),
        _ => name.to_string(),
    }
}

/// What says which symbol a line is in, for a symbol of the index or of a parse.
pub trait Placed {
    /// First and last line.
    fn lines(&self) -> (usize, usize);
    fn name(&self) -> &str;
    fn container(&self) -> Option<&str>;

    fn holds(&self, line: usize) -> bool {
        let (first, last) = self.lines();
        first <= line && line <= last
    }
}

impl Placed for Symbol {
    fn lines(&self) -> (usize, usize) {
        (self.line, self.end_line)
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn container(&self) -> Option<&str> {
        self.container.as_deref()
    }
}

impl Placed for Sym<'_> {
    fn lines(&self) -> (usize, usize) {
        (self.line, self.end_line)
    }
    fn name(&self) -> &str {
        self.name
    }
    fn container(&self) -> Option<&str> {
        self.container
    }
}

/// The innermost symbol whose lines contain `line`.
pub fn enclosing<S: Placed>(syms: &[S], line: usize) -> Option<&S> {
    syms.iter().filter(|s| s.holds(line)).min_by_key(|s| s.lines().1 - s.lines().0)
}

/// The name of the code a line sits in, with every symbol around it: `Outer.Class.method._parse`,
/// so two nested functions that share a name (`_parse` in many parser factories) stay apart.
pub fn enclosing_name<S: Placed>(syms: &[S], line: usize) -> Option<String> {
    let mut chain: Vec<&S> = syms.iter().filter(|s| s.holds(line)).collect();
    // Outermost first; a symbol that only names a line range (a module constant) can't hold code.
    chain.sort_by_key(|s| (s.lines().0, std::cmp::Reverse(s.lines().1)));
    let mut parts: Vec<String> = Vec::new();
    for (i, s) in chain.iter().enumerate() {
        // A function nested in a method inherits the method's class as its container: the class
        // is already in the chain.
        let named = s.container().is_some_and(|c| chain[..i].iter().any(|o| o.name() == c));
        parts.push(if named { s.name().to_string() } else { qualified(s.container(), s.name()) });
    }
    (!parts.is_empty()).then(|| parts.join("."))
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
    let mut p = parse_with(&mut parser, lang, rel, content)?;
    parse::assign_ids(rel, &mut p.syms);
    Some(p)
}

/// A file of the index: its parse, and its place among the others.
pub struct FileEntry {
    parsed: Arc<Parsed>,
    /// Its symbols' positions in the index.
    pub symbols: std::ops::Range<usize>,
    pub fan_in: usize,
    pub fan_out: usize,
}

impl std::ops::Deref for FileEntry {
    type Target = Parsed;
    fn deref(&self) -> &Parsed {
        &self.parsed
    }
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

pub struct CodeIndex {
    pub root: PathBuf,
    pub files: Vec<FileEntry>,
    /// Global symbol index → (file, symbol within that file's parse result).
    sym_at: Vec<(u32, u32)>,
    names: Arc<names::Names>,
    /// Symbols (global indexes) sorted by id.
    by_id: Vec<u32>,
    lower: LowerNames,
    /// Files re-parsed by the last build (all of them on a cold build).
    pub reparsed: usize,
    /// Of those, how many came from the on-disk parse cache instead of tree-sitter.
    pub cache_hits: usize,
    /// Files of a known language left out, and why: path → (size, mtime, why), so a reindex
    /// doesn't read them again while unchanged, and answers can say what they couldn't see.
    skipped: HashMap<String, (u64, i128, Skip)>,
    by_path: HashMap<String, usize>,
    links: link::Links,
    /// Search rank per symbol (lower = shown first when names match equally well): test code last,
    /// then by references per definition, so 95 test helpers named `row` don't share one huge
    /// name-based count and float to the top.
    rank: Vec<(bool, bool, u32)>,
    /// Cross-language contracts, built on first use and kept with this index.
    contracts: std::sync::OnceLock<crate::contracts::Contracts>,
    topology: std::sync::OnceLock<crate::topology::Topology>,
    imports: std::sync::OnceLock<Vec<Option<HashSet<usize>>>>,
    design: std::sync::OnceLock<std::sync::Arc<crate::design::DesignSystem>>,
    /// Full-text statistics for `explore`, made on its first use.
    text: std::sync::OnceLock<explore::TextIndex>,
    /// Other results derived from this snapshot of the tree (agent rules, MCP configs, checks),
    /// computed once and dropped with the index when files change.
    derived: Mutex<HashMap<&'static str, Derived>>,
    pub indexed_at: u64,
    pub duration_ms: u64,
    /// When the walk of the checkout began (ms): edits after it may be missing.
    pub started_at: u64,
    /// The checkout's commit and branch when the walk began.
    pub commit: Option<String>,
    pub branch: Option<String>,
    /// Built from this commit's tree, read from git, not from a checkout (`CodeIndex::build_at`).
    pub tree: Option<String>,
    /// That tree's GraphQL documents, for contracts (a checkout's are read from disk).
    pub docs: Option<Vec<(String, Arc<str>)>>,
}

/// A result computed once; None until it is.
type Derived = Arc<Mutex<Option<Arc<serde_json::Value>>>>;

/// Every symbol's name in lowercase, end to end, for search.
#[derive(Default)]
struct LowerNames {
    text: String,
    ends: Vec<u32>,
}

impl LowerNames {
    fn push(&mut self, name: &str) {
        if name.is_ascii() {
            self.text.extend(name.bytes().map(|b| b.to_ascii_lowercase() as char));
        } else {
            self.text.push_str(&name.to_lowercase());
        }
        self.ends.push(self.text.len() as u32);
    }

    fn iter(&self) -> impl Iterator<Item = &str> {
        let mut start = 0;
        self.ends.iter().map(move |&end| &self.text[std::mem::replace(&mut start, end as usize)..end as usize])
    }
}

/// Test code: test folders and the usual test file names across languages.
/// Languages gittem doesn't parse, by extension: said, so their files aren't missed in silence.
fn unparsed_language(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "swift" => "swift",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "m" | "mm" => "objective-c",
        "scala" | "sc" => "scala",
        "dart" => "dart",
        "ex" | "exs" => "elixir",
        "erl" => "erlang",
        "hs" => "haskell",
        "lua" => "lua",
        "zig" => "zig",
        "clj" | "cljs" => "clojure",
        "vb" => "visual basic",
        "fs" | "fsx" => "f#",
        "jl" => "julia",
        "pl" | "pm" => "perl",
        "groovy" => "groovy",
        "vue" => "vue",
        "svelte" => "svelte",
        _ => return None,
    })
}

/// Files in languages gittem doesn't parse, per language.
pub fn unparsed_languages(root: &Path) -> std::collections::BTreeMap<&'static str, usize> {
    let mut out = std::collections::BTreeMap::new();
    let walker = ignore::WalkBuilder::new(root).filter_entry(|e| !e.file_name().to_str().is_some_and(skip_dir)).build();
    for e in walker.flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file())) {
        if let Some(l) = e.path().extension().and_then(|x| x.to_str()).and_then(unparsed_language) {
            *out.entry(l).or_default() += 1;
        }
    }
    out
}

/// `12 files in languages gittem doesn't parse: swift 8, cpp 4`; None when there are none.
pub fn unparsed_note(langs: &std::collections::BTreeMap<&'static str, usize>) -> Option<String> {
    let mut by: Vec<_> = langs.iter().collect();
    by.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let n: usize = langs.values().sum();
    let list = by.iter().map(|(l, n)| format!("{l} {n}")).collect::<Vec<_>>().join(", ");
    let (files, languages) =
        (if n == 1 { "file" } else { "files" }, if by.len() == 1 { "a language" } else { "languages" });
    (n > 0).then(|| format!("{n} {files} in {languages} gittem doesn't parse: {list}"))
}

/// Why `path` has no entry in the index.
pub fn why_not_indexed(root: &Path, path: &str) -> String {
    let lang = Path::new(path).extension().and_then(|x| x.to_str()).and_then(unparsed_language);
    match lang {
        Some(l) if root.join(path).is_file() => {
            format!("`{path}` isn't in the index: gittem doesn't parse {l}. Read the file itself.")
        }
        _ => format!("`{path}` isn't in the index"),
    }
}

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
        || file.ends_with("_spec.rb")
        || file.ends_with("_test.rb")
        || jvm_test_class(path)
        || matches!(file, "conftest.py" | "tests.py" | "test.py")
        || lower
            .split('/')
            .any(|seg| seg.ends_with(".tests") || seg.ends_with(".test") || seg.ends_with(".integrationtests"))
}

/// A Java, Kotlin or PHP test class by its name: `OrderTest.java`, `OrderTests.kt`, `OrderIT.java`
/// (not `Latest.java`).
pub fn jvm_test_class(path: &str) -> bool {
    let file = path.rsplit('/').next().unwrap_or(path);
    let Some((stem, ext)) = file.rsplit_once('.') else { return false };
    matches!(ext, "java" | "kt" | "php")
        && ["Test", "Tests", "IT"].iter().any(|s| stem.len() > s.len() && stem.ends_with(s))
        && !stem.ends_with("Latest")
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
    let o = crate::git::read_command(root)
        .args(["rev-parse", "HEAD", "--abbrev-ref", "HEAD"])
        .stderr(std::process::Stdio::null())
        .output();
    let Some(o) = o.ok().filter(|o| o.status.success()) else { return (None, None) };
    let t = String::from_utf8_lossy(&o.stdout);
    let mut l = t.lines().map(str::trim);
    let commit = l.next().filter(|c| c.len() >= 7).map(str::to_string);
    let branch = l.next().filter(|b| !b.is_empty() && *b != "HEAD").map(str::to_string);
    (commit, branch)
}

/// Paths skipped even when not gitignored. Not `bin` or `obj`: `src/bin/`, `celery/bin/` and npm's
/// `bin/` hold source, and what a .NET build writes there is ignored by git or marked generated.
pub fn skip_dir(name: &str) -> bool {
    matches!(name, "node_modules" | "target" | "dist" | "build" | ".git" | "vendor" | "__pycache__" | ".venv" | "venv")
}

impl CodeIndex {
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

    pub fn file_content(&self, path: &str) -> Option<text::Source> {
        self.by_path.get(path).map(|&i| self.files[i].text())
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
    /// which is not cached). Asked by several threads at once, one computes it and the others wait.
    pub fn derived(
        &self,
        key: &'static str,
        f: impl FnOnce() -> Option<serde_json::Value>,
    ) -> Option<std::sync::Arc<serde_json::Value>> {
        let slot = self.derived.lock().unwrap().entry(key).or_default().clone();
        let mut slot = slot.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = f().map(Arc::new);
        }
        slot.clone()
    }

    /// Whether any indexed file defines or uses identifier `name`.
    pub fn knows_identifier(&self, name: &str) -> bool {
        self.names.find(name).is_some_and(|n| self.links.uses.has(n))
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
                            let (fi, text) = (a + i, f.text());
                            let text = text.as_bytes();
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

    /// Files with an identifier of this name (`None`: no file has it as an identifier).
    pub fn files_with_name(&self, name: &str) -> Option<HashSet<u32>> {
        Some(self.uses_of(name).map(|(f, _)| f).collect::<HashSet<u32>>()).filter(|s| !s.is_empty())
    }

    /// Files (by position) using identifier `name`, with how many times.
    fn uses_of(&self, name: &str) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.names.find(name).into_iter().flat_map(|n| self.links.uses.of(n))
    }

    /// Files using identifier `name`, with how many times.
    pub fn files_using(&self, name: &str) -> Vec<(&str, usize)> {
        self.uses_of(name).map(|(f, c)| (self.files[f as usize].path.as_str(), c as usize)).collect()
    }

    /// Number of definitions named `name`.
    pub fn definitions_named(&self, name: &str) -> usize {
        self.defined_named(name).len()
    }

    /// The symbols defined with this name, anywhere.
    pub fn defined_named(&self, name: &str) -> Vec<usize> {
        let Some(n) = self.names.find(name) else { return vec![] };
        let defined = |f: &FileEntry| {
            let first = f.symbols.start;
            f.syms.names().enumerate().filter(move |x| x.1 == n).map(move |(i, _)| first + i).collect::<Vec<_>>()
        };
        self.links.uses.of(n).flat_map(|(f, _)| defined(&self.files[f as usize])).collect()
    }

    /// Position of `path` in `files`.
    pub fn file_index(&self, path: &str) -> Option<usize> {
        self.by_path.get(path).copied()
    }

    /// Files (by position) that file `i` uses symbols from.
    pub fn deps_of(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.links.edges.of(i).iter().map(|&(f, _)| f as usize)
    }

    /// Files that use a symbol defined in `path` (reverse dependency edges).
    pub fn dependents(&self, path: &str) -> Vec<&str> {
        let Some(&to) = self.by_path.get(path) else { return vec![] };
        self.links.rdeps.of(to).iter().map(|&f| self.files[f as usize].path.as_str()).collect()
    }

    /// Lines in `path` where identifier `name` occurs.
    pub fn occurrence_lines(&self, path: &str, name: &str) -> Vec<usize> {
        self.occurrences(path, name).into_iter().map(|(line, _)| line).collect()
    }

    /// Where identifier `name` occurs in `path`: (line, column), both 1-based.
    pub fn occurrences(&self, path: &str, name: &str) -> Vec<(usize, usize)> {
        let (Some(&i), Some(n)) = (self.by_path.get(path), self.names.find(name)) else { return vec![] };
        self.files[i].uses.of(n).map(|(line, col)| (line as usize, col as usize)).collect()
    }

    /// Symbols defined in `path`.
    pub fn symbols_in(&self, path: &str) -> Vec<Sym<'_>> {
        self.by_path.get(path).map(|&i| self.symbols_of(i).collect()).unwrap_or_default()
    }

    /// Symbols defined in file `i`.
    fn symbols_of(&self, i: usize) -> impl Iterator<Item = Sym<'_>> {
        let f = &self.files[i];
        (0..f.syms.len()).map(|l| f.sym(l, &self.names))
    }

    /// The symbol defined in `path` with this name (and container, when given): its position.
    pub fn symbol_at(&self, path: &str, name: &str, container: Option<&str>) -> Option<usize> {
        let &f = self.by_path.get(path)?;
        self.files[f].symbols.clone().find(|&s| {
            let x = self.sym(s);
            x.name == name && (container.is_none() || x.container == container)
        })
    }

    /// Warm the full-text index `explore` uses, so the first question doesn't pay for it.
    pub fn warm_text(&self) {
        let _ = self.text_index();
    }

    /// What the files' text takes in memory.
    pub fn text_sizes(&self) -> Sizes {
        self.files
            .iter()
            .map(|f| f.text.sizes())
            .fold(Sizes::default(), |a, b| Sizes { now: a.now + b.now, all: a.all + b.all })
    }

    /// Moves the files' text to disk or back. Later indexes share the texts of unchanged files.
    pub fn keep_text(&self, how: Keep) -> std::io::Result<()> {
        text::keep_all(self.files.iter().map(|f| &f.text), how)
    }

    pub fn has_file(&self, path: &str) -> bool {
        self.by_path.contains_key(path)
    }

    pub fn sym(&self, i: usize) -> Sym<'_> {
        let (f, l) = self.sym_at[i];
        self.files[f as usize].sym(l as usize, &self.names)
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
            edges: self.links.edges.total(),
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
            .map(|&i| (self.files[i].size, self.files[i].mtime_ns))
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
                lines: f.lines as usize,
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
        Some((f, self.symbols_of(i).map(|s| s.to_symbol()).collect()))
    }
}

#[cfg(test)]
mod test_names {
    #[test]
    fn source_in_bin_folders_is_read() {
        assert!(!super::skip_dir("bin") && !super::skip_dir("obj") && super::skip_dir("node_modules"));
    }

    #[test]
    fn test_classes_by_name() {
        for t in ["src/test/x/OrderTest.java", "OrderTests.kt", "OrderIT.java", "tests/Unit/CartTest.php"] {
            assert!(super::jvm_test_class(t), "{t}");
        }
        for t in ["src/Latest.java", "Contest.kt", "IT.java", "Test.java", "order_test.py"] {
            assert!(!super::jvm_test_class(t), "{t}");
        }
        assert!(super::is_test_path("spec/models/cart_spec.rb") && super::is_test_path("lib/cart_test.rb"));
    }
}
