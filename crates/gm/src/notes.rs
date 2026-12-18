//! Notes anchored anywhere in the code tree ([spec §20.1](../../docs/spec/14-context-engine.md)):
//! `.gittem/notes/*.md`, each a decision, rule, gotcha, concept, question or lesson about the
//! repository, a folder, a file, a symbol, or a block inside a symbol.
//!
//! A note keeps a fingerprint of what it describes: the tokens of the code, without comments,
//! docstrings, whitespace or the symbol's own name. When the code changes, each note is
//! **current** (same fingerprint), **moved** (found elsewhere: git's renames, the same name in
//! another file with close enough code, or the same code under another name), **changed** (what it
//! describes changed: someone should check the note still holds) or **orphaned** (gone).

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Parser, Point, Tree};

use crate::index::{CodeIndex, Lang, Symbol};

pub const DIR: &str = ".gittem/notes";
pub const KINDS: &[&str] = &["decision", "rule", "gotcha", "concept", "question", "lesson"];

/// How close two versions of a symbol's code must be (share of matching minhashes) for a symbol
/// of the same name in another file to count as the same one, moved and edited.
const SIMILAR: f32 = 0.6;
/// Minhashes in a sketch.
const SKETCH: usize = 32;

// ------------------------------------------------------------------ notes on disk

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Front {
    pub anchor: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    /// `proposed` (written by an agent, not reviewed) or `accepted` (the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// `body`, `surface` or `none`; by default a function's body, and the public surface of a
    /// class, file or folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketch: Option<String>,
    /// The commit the anchor was last checked at: where git's renames are counted from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<String>,
    /// Where it was imported from (`sgx:.sgx/notes/x.md`): importing again skips it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

fn default_kind() -> String {
    "gotcha".into()
}

#[derive(Debug, Clone, Serialize)]
pub struct Note {
    pub id: String,
    #[serde(flatten)]
    pub front: Front,
    pub text: String,
}

impl Note {
    pub fn title(&self) -> String {
        let t =
            self.text.lines().map(|l| l.trim().trim_start_matches('#').trim()).find(|l| !l.is_empty()).unwrap_or("");
        t.to_string()
    }
    pub fn proposed(&self) -> bool {
        self.front.status.as_deref() == Some("proposed")
    }
    pub fn anchor(&self) -> Anchor {
        Anchor::parse(&self.front.anchor)
    }
}

pub fn parse_note(id: &str, text: &str) -> Result<Note> {
    let rest = text.trim_start().strip_prefix("---").context("a note starts with `---` and its front matter")?;
    let (front, after) = rest.split_once("\n---").context("front matter isn't closed with `---`")?;
    let front: Front = serde_yaml_ng::from_str(front).with_context(|| format!("{id}: front matter"))?;
    if front.anchor.trim().is_empty() {
        bail!("{id}: no `anchor`");
    }
    if !KINDS.contains(&front.kind.as_str()) {
        bail!("{id}: kind `{}` is not one of {}", front.kind, KINDS.join(", "));
    }
    Ok(Note { id: id.to_string(), front, text: after.trim_start_matches('-').trim().to_string() })
}

pub fn render_note(n: &Note) -> String {
    let front = serde_yaml_ng::to_string(&n.front).unwrap_or_default();
    format!("---\n{}---\n{}\n", front, n.text.trim())
}

/// The notes in `.gittem/notes/`, by id; unreadable ones are reported, not skipped silently.
pub fn load(root: &Path) -> (Vec<Note>, Vec<String>) {
    let (mut notes, mut errors) = (Vec::new(), Vec::new());
    let Ok(rd) = std::fs::read_dir(root.join(DIR)) else { return (notes, errors) };
    let mut files: Vec<PathBuf> =
        rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "md")).collect();
    files.sort();
    for f in files {
        let id = f.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        match std::fs::read_to_string(&f).map_err(anyhow::Error::from).and_then(|t| parse_note(&id, &t)) {
            Ok(n) => notes.push(n),
            Err(e) => errors.push(format!("{DIR}/{id}.md: {e:#}")),
        }
    }
    (notes, errors)
}

/// A stamp that changes when any note file changes: their count, names, sizes and times.
pub fn stamp(root: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(root.join(DIR)) else { return 0 };
    let mut h = blake3::Hasher::new();
    let mut rows: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
            Some(format!("{}:{}:{t}", e.file_name().to_string_lossy(), m.len()))
        })
        .collect();
    rows.sort();
    for r in rows {
        h.update(r.as_bytes());
    }
    u64::from_le_bytes(h.finalize().as_bytes()[..8].try_into().unwrap())
}

// ------------------------------------------------------------------ anchors

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub kind: String,
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchor {
    Repo,
    Dir(String),
    File(String),
    /// `path#Container.name`, then optionally `> for[0] > if[1]`: a block inside it.
    Symbol {
        path: String,
        qual: String,
        steps: Vec<Step>,
    },
}

fn clean(p: &str) -> String {
    p.trim().trim_start_matches("./").to_string()
}

impl Anchor {
    pub fn parse(s: &str) -> Anchor {
        let s = s.trim();
        if s.is_empty() || s == "." || s == "./" {
            return Anchor::Repo;
        }
        if let Some((p, rest)) = s.split_once('#') {
            let mut parts = rest.split('>').map(str::trim);
            let qual = parts.next().unwrap_or("").to_string();
            let steps = parts
                .filter_map(|p| {
                    let (k, i) = p.split_once('[')?;
                    Some(Step { kind: k.trim().to_string(), index: i.trim().trim_end_matches(']').parse().ok()? })
                })
                .collect();
            return Anchor::Symbol { path: clean(p), qual, steps };
        }
        if s.ends_with('/') {
            return Anchor::Dir(clean(s).trim_end_matches('/').to_string());
        }
        Anchor::File(clean(s))
    }

    pub fn render(&self) -> String {
        match self {
            Anchor::Repo => ".".into(),
            Anchor::Dir(d) => format!("{d}/"),
            Anchor::File(f) => f.clone(),
            Anchor::Symbol { path, qual, steps } => {
                let mut s = format!("{path}#{qual}");
                for st in steps {
                    s.push_str(&format!(" > {}[{}]", st.kind, st.index));
                }
                s
            }
        }
    }

    /// The file it's in, for a file or symbol.
    pub fn file(&self) -> Option<&str> {
        match self {
            Anchor::File(f) | Anchor::Symbol { path: f, .. } => Some(f),
            _ => None,
        }
    }

    /// How a note here relates to the file `path`: it holds it (repository, folders), is it, or
    /// is inside it (a symbol or block).
    pub fn relation(&self, path: &str) -> Option<Relation> {
        match self {
            Anchor::Repo => Some(Relation::Holds(0)),
            Anchor::Dir(d) => path.starts_with(&format!("{d}/")).then(|| Relation::Holds(d.matches('/').count() + 1)),
            Anchor::File(f) => (f == path).then_some(Relation::Is),
            Anchor::Symbol { path: f, .. } => (f == path).then_some(Relation::Inside),
        }
    }

    /// `Container.name` → (name, container).
    pub fn symbol_name(&self) -> Option<(&str, Option<&str>)> {
        let Anchor::Symbol { qual, .. } = self else { return None };
        Some(match qual.rsplit_once('.') {
            Some((c, n)) => (n, Some(c.rsplit('.').next().unwrap_or(c))),
            None => (qual.as_str(), None),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Relation {
    /// The repository or a folder holding the file, with the folder's depth.
    Holds(usize),
    Is,
    Inside,
}

// ------------------------------------------------------------------ fingerprints

/// Kinds of syntax node a block anchor can name, as `for`, `if`, `while`… (the grammar's kind
/// without `_statement` or `_expression`).
const BLOCKS: &[&str] = &[
    "for",
    "for_in",
    "foreach",
    "while",
    "do",
    "loop",
    "if",
    "try",
    "with",
    "match",
    "switch",
    "expression_switch",
    "type_switch",
    "select",
    "closure",
    "lambda",
    "arrow_function",
    "using",
    "lock",
];

fn short(kind: &str) -> &str {
    kind.strip_suffix("_statement").or_else(|| kind.strip_suffix("_expression")).unwrap_or(kind)
}

fn is_block(n: &Node) -> bool {
    n.is_named() && BLOCKS.contains(&short(n.kind()))
}

/// A string standing alone as the first statement of a module, class or function: a docstring.
fn is_docstring(n: &Node) -> bool {
    if n.kind() != "expression_statement" {
        return false;
    }
    let mut c = n.walk();
    let kids: Vec<Node> = n.named_children(&mut c).collect();
    if kids.len() != 1 || !matches!(kids[0].kind(), "string" | "concatenated_string") {
        return false;
    }
    let Some(p) = n.parent() else { return false };
    let mut c = p.walk();
    let first = p.named_children(&mut c).find(|k| !k.kind().contains("comment"));
    first.is_some_and(|f| f.id() == n.id()) && matches!(p.kind(), "block" | "module")
}

/// The node's tokens, without comments and docstrings; `name` (a byte range) reads as `_`.
fn tokens<'a>(n: Node, src: &'a str, name: Option<std::ops::Range<usize>>, out: &mut Vec<&'a str>) {
    let mut stack = vec![n];
    while let Some(n) = stack.pop() {
        if n.kind().contains("comment") || is_docstring(&n) {
            continue;
        }
        if name.as_ref().is_some_and(|r| *r == n.byte_range()) {
            out.push("_");
            continue;
        }
        if n.child_count() == 0 {
            let t = src.get(n.byte_range()).unwrap_or("").trim();
            if !t.is_empty() {
                out.push(t);
            }
            continue;
        }
        let mut c = n.walk();
        let kids: Vec<Node> = n.children(&mut c).collect();
        stack.extend(kids.into_iter().rev());
    }
}

fn hash64(s: &[u8]) -> u64 {
    // FNV-1a, then a finalizer.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    mix(h)
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Print {
    pub fingerprint: String,
    pub sketch: String,
}

fn print_of(toks: &[&str]) -> Print {
    let joined = toks.join("\u{1f}");
    let fingerprint = blake3::hash(joined.as_bytes()).to_hex()[..16].to_string();
    let shingles: Vec<u64> = if toks.len() < 3 {
        toks.iter().map(|t| hash64(t.as_bytes())).collect()
    } else {
        toks.windows(3).map(|w| hash64(w.join("\u{1f}").as_bytes())).collect()
    };
    let mut sketch = String::with_capacity(SKETCH * 4);
    for i in 0..SKETCH as u64 {
        let seed = mix(i.wrapping_add(0x9e3779b97f4a7c15));
        let m = shingles.iter().map(|h| mix(h ^ seed)).min().unwrap_or(0);
        sketch.push_str(&format!("{:04x}", m & 0xffff));
    }
    Print { fingerprint, sketch }
}

/// Share of matching minhashes, 0 to 1.
pub fn similarity(a: &str, b: &str) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let n = a.len() / 4;
    let same = (0..n).filter(|i| a[i * 4..i * 4 + 4] == b[i * 4..i * 4 + 4]).count();
    same as f32 / n as f32
}

fn print_text(text: &str) -> Print {
    let toks: Vec<&str> = text.split_whitespace().collect();
    print_of(&toks)
}

/// A file parsed with tree-sitter, for fingerprints.
struct Tsx {
    src: String,
    tree: Tree,
    syms: Vec<Symbol>,
}

fn parse(lang: Lang, path: &str, src: String) -> Option<Tsx> {
    let mut p = Parser::new();
    p.set_language(&lang.language()).ok()?;
    let tree = p.parse(&src, None)?;
    let syms = crate::index::parse_source(lang, path, &src).map(|f| f.syms).unwrap_or_default();
    Some(Tsx { src, tree, syms })
}

impl Tsx {
    /// The syntax node of a symbol: the smallest one spanning its lines.
    fn node(&self, s: &Symbol) -> Option<Node<'_>> {
        let lines: Vec<&str> = self.src.split('\n').collect();
        let (a, b) = (s.line.checked_sub(1)?, s.end_line.checked_sub(1)?);
        let first = lines.get(a)?;
        let last = lines.get(b)?;
        let col = first.len() - first.trim_start().len();
        let end = last.trim_end().len();
        let n = self
            .tree
            .root_node()
            .named_descendant_for_point_range(Point { row: a, column: col }, Point { row: b, column: end })?;
        // Decorators are part of what a function is and does.
        Some(match n.parent() {
            Some(p) if p.kind() == "decorated_definition" => p,
            _ => n,
        })
    }

    fn name_range(&self, n: Node) -> Option<std::ops::Range<usize>> {
        // `export function f`, `@decorator def f`: the name is on the declaration inside.
        n.child_by_field_name("name")
            .or_else(|| {
                ["declaration", "definition"]
                    .iter()
                    .find_map(|f| n.child_by_field_name(f).and_then(|d| d.child_by_field_name("name")))
            })
            .map(|x| x.byte_range())
    }

    fn print(&self, n: Node, skip_name: bool) -> Print {
        let mut t = Vec::new();
        tokens(n, &self.src, if skip_name { self.name_range(n) } else { None }, &mut t);
        print_of(&t)
    }

    fn sym(&self, qual: &str) -> Option<&Symbol> {
        let (name, container) = match qual.rsplit_once('.') {
            Some((c, n)) => (n, Some(c.rsplit('.').next().unwrap_or(c))),
            None => (qual, None),
        };
        self.syms
            .iter()
            .find(|s| s.name == name && s.container.as_deref() == container)
            .or_else(|| if container.is_none() { self.syms.iter().find(|s| s.name == name) } else { None })
    }

    /// The public surface of the file, or of one class in it.
    fn surface(&self, class: Option<&str>) -> Print {
        let mut rows: BTreeSet<String> = BTreeSet::new();
        for s in self.syms.iter().filter(|s| crate::changelog::is_public(s, &self.syms)) {
            if let Some(c) = class
                && s.name != c
                && s.container.as_deref() != Some(c)
            {
                continue;
            }
            let row = format!(
                "{} {} {}",
                s.kind,
                s.qualified(),
                s.sig.as_deref().unwrap_or(&s.name).split_whitespace().collect::<Vec<_>>().join(" ")
            );
            // A class's own name isn't part of what a note on it watches: renaming it moves the note.
            rows.insert(match class {
                Some(c) => mask(&row, c),
                None => row,
            });
        }
        let joined: Vec<&str> = rows.iter().map(String::as_str).collect();
        print_of(&joined)
    }
}

/// `text` with the identifier `name` replaced by `_` wherever it stands as a whole word.
fn mask(text: &str, name: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let word = |c: char| c.is_alphanumeric() || c == '_';
    while let Some(i) = rest.find(name) {
        let before = rest[..i].chars().next_back();
        let after = rest[i + name.len()..].chars().next();
        out.push_str(&rest[..i]);
        if before.is_some_and(word) || after.is_some_and(word) {
            out.push_str(name);
        } else {
            out.push('_');
        }
        rest = &rest[i + name.len()..];
    }
    out.push_str(rest);
    out
}

/// Descendants of `n` of this block kind (any block kind for `None`), in order, not counting ones
/// inside another of the same kind below `n`.
fn blocks_in<'t>(n: Node<'t>, kind: Option<&str>) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    let mut stack: Vec<Node> = {
        let mut c = n.walk();
        n.children(&mut c).collect::<Vec<_>>().into_iter().rev().collect()
    };
    while let Some(x) = stack.pop() {
        let hit = match kind {
            Some(k) => x.is_named() && short(x.kind()) == k,
            None => is_block(&x),
        };
        if hit {
            out.push(x);
            if kind.is_some() {
                continue;
            }
        }
        let mut c = x.walk();
        let kids: Vec<Node> = x.children(&mut c).collect();
        stack.extend(kids.into_iter().rev());
    }
    out
}

fn select<'t>(n: Node<'t>, steps: &[Step]) -> Option<Node<'t>> {
    let mut cur = n;
    for st in steps {
        cur = *blocks_in(cur, Some(&st.kind)).get(st.index)?;
    }
    Some(cur)
}

/// The steps from `top` down to `target`, through every block between them.
fn steps_to(top: Node, target: Node) -> Vec<Step> {
    let mut chain = Vec::new();
    let mut cur = Some(target);
    while let Some(x) = cur {
        if x.id() == top.id() {
            break;
        }
        if is_block(&x) {
            chain.push(x);
        }
        cur = x.parent();
    }
    chain.reverse();
    let mut steps = Vec::new();
    let mut ctx = top;
    for b in chain {
        let k = short(b.kind()).to_string();
        let index = blocks_in(ctx, Some(&k)).iter().position(|x| x.id() == b.id()).unwrap_or(0);
        steps.push(Step { kind: k, index });
        ctx = b;
    }
    steps
}

// ------------------------------------------------------------------ resolving

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Current,
    Moved,
    Changed,
    Orphaned,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Current => "current",
            State::Moved => "moved",
            State::Changed => "needs a look",
            State::Orphaned => "orphaned",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Resolved {
    pub id: String,
    pub anchor: String,
    pub state: State,
    /// Where the anchor is now, when it moved.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_to: Option<String>,
    /// The code it now points at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<usize>,
    pub why: String,
    #[serde(skip)]
    pub print: Option<Print>,
}

/// Resolves notes against the code: an index for names and files, file text from the index or
/// from given overrides (an agent's unsaved view), and git for renames.
pub struct Resolver<'a> {
    pub root: &'a Path,
    pub idx: &'a CodeIndex,
    pub overrides: HashMap<String, String>,
    /// Read files from the checkout before the index (a worktree the index isn't of).
    pub disk: bool,
    parsed: HashMap<String, Option<Tsx>>,
    renames: HashMap<String, HashMap<String, String>>,
}

impl<'a> Resolver<'a> {
    pub fn new(root: &'a Path, idx: &'a CodeIndex) -> Self {
        Resolver { root, idx, overrides: HashMap::new(), disk: false, parsed: HashMap::new(), renames: HashMap::new() }
    }

    fn text(&self, path: &str) -> Option<String> {
        if let Some(t) = self.overrides.get(path) {
            return Some(t.clone());
        }
        if self.disk {
            return std::fs::read_to_string(self.root.join(path)).ok();
        }
        self.idx
            .file_content(path)
            .map(|c| c.to_string())
            .or_else(|| std::fs::read_to_string(self.root.join(path)).ok())
    }

    fn exists(&self, path: &str) -> bool {
        if self.disk {
            return self.overrides.contains_key(path) || self.root.join(path).is_file();
        }
        self.overrides.contains_key(path) || self.idx.has_file(path) || self.root.join(path).is_file()
    }

    fn tsx(&mut self, path: &str) -> Option<&Tsx> {
        if !self.parsed.contains_key(path) {
            let t = Lang::from_path(Path::new(path)).and_then(|l| self.text(path).and_then(|s| parse(l, path, s)));
            self.parsed.insert(path.to_string(), t);
        }
        self.parsed.get(path).and_then(|t| t.as_ref())
    }

    /// Files git saw renamed since `at`, and since the last commit (for a note written before
    /// its code was committed): old → new.
    fn renamed(&mut self, at: Option<&str>) -> HashMap<String, String> {
        let mut m = self.renamed_since("HEAD");
        if let Some(at) = at {
            m.extend(self.renamed_since(at));
        }
        m
    }

    fn renamed_since(&mut self, at: &str) -> HashMap<String, String> {
        if let Some(r) = self.renames.get(at) {
            return r.clone();
        }
        let mut m = HashMap::new();
        let out = std::process::Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(self.root)
            .args(["-c", "core.fsmonitor=false", "diff", "-M", "--name-status", "-z", at])
            .env("GIT_OPTIONAL_LOCKS", "0")
            .output();
        if let Some(o) = out.ok().filter(|o| o.status.success()) {
            let s = String::from_utf8_lossy(&o.stdout).into_owned();
            let mut it = s.split('\0').filter(|x| !x.is_empty());
            while let Some(st) = it.next() {
                if st.starts_with('R') || st.starts_with('C') {
                    let (Some(a), Some(b)) = (it.next(), it.next()) else { break };
                    if st.starts_with('R') {
                        m.insert(a.to_string(), b.to_string());
                    }
                } else {
                    it.next();
                }
            }
        }
        self.renames.insert(at.to_string(), m.clone());
        m
    }

    /// The print a note would get for `anchor` as the code is now, and the lines it covers.
    pub fn print_now(&mut self, anchor: &Anchor, watch: Option<&str>) -> Option<(Print, Option<Lines>)> {
        match anchor {
            Anchor::Repo => None,
            Anchor::Dir(d) => {
                if watch == Some("none") {
                    return None;
                }
                let mut files: Vec<String> =
                    self.idx.files.iter().map(|f| f.path.clone()).filter(|p| p.starts_with(&format!("{d}/"))).collect();
                files.sort();
                let mut rows = Vec::new();
                for f in files {
                    if let Some(t) = self.tsx(&f) {
                        rows.push(format!("{f}:{}", t.surface(None).fingerprint));
                    }
                }
                let joined: Vec<&str> = rows.iter().map(String::as_str).collect();
                Some((print_of(&joined), None))
            }
            Anchor::File(f) => {
                if watch == Some("none") {
                    return None;
                }
                let body = watch == Some("body");
                match self.tsx(f) {
                    Some(t) if !body => Some((t.surface(None), None)),
                    _ => self.text(f).map(|s| (print_text(&s), None)),
                }
            }
            Anchor::Symbol { path, qual, steps } => {
                let t = self.tsx(path)?;
                let s = t.sym(qual)?.clone();
                let n = t.node(&s)?;
                if !steps.is_empty() {
                    let b = select(n, steps)?;
                    let lines =
                        Lines { path: path.clone(), first: b.start_position().row + 1, last: b.end_position().row + 1 };
                    return Some((t.print(b, false), Some(lines)));
                }
                let surface = match watch {
                    Some("surface") => true,
                    Some(_) => false,
                    None => !matches!(
                        s.kind.as_str(),
                        "function" | "method" | "constructor" | "property" | "field" | "constant" | "variable"
                    ),
                };
                if watch == Some("none") {
                    return None;
                }
                let p = if surface { t.surface(Some(&s.name)) } else { t.print(n, true) };
                Some((p, Some(Lines { path: path.clone(), first: s.line, last: s.end_line })))
            }
        }
    }

    /// Where a function, class or block is in the file as it is now, by whole lines (decorators
    /// included), for an edit. None for the repository, a folder or a file.
    pub fn span(&mut self, anchor: &Anchor) -> Option<Span> {
        let Anchor::Symbol { path, qual, steps } = anchor else { return None };
        let t = self.tsx(path)?;
        let s = t.sym(qual)?.clone();
        let mut n = t.node(&s)?;
        if !steps.is_empty() {
            n = select(n, steps)?;
        }
        // An `export` wraps the declaration it exports.
        if let Some(p) = n.parent().filter(|p| p.kind() == "export_statement") {
            n = p;
        }
        let src = &t.src;
        let start = src[..n.start_byte()].rfind('\n').map_or(0, |i| i + 1);
        let end = src[n.end_byte()..].find('\n').map_or(src.len(), |i| n.end_byte() + i + 1);
        let indent: String = src[start..].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
        Some(Span {
            path: path.clone(),
            start,
            end,
            line: n.start_position().row + 1,
            end_line: n.end_position().row + 1,
            indent,
            block: !steps.is_empty(),
            name: s.name.clone(),
            qual: s.qualified(),
            def_line: s.line,
            text: src.clone(),
        })
    }

    /// What identifies a symbol's code wherever it goes: its syntax without its own name,
    /// comments and docstrings; for a block, the block's.
    fn body_print(&mut self, path: &str, qual: &str) -> Option<(Print, usize, usize)> {
        let t = self.tsx(path)?;
        let s = t.sym(qual)?.clone();
        let n = t.node(&s)?;
        Some((t.print(n, true), s.line, s.end_line))
    }

    pub fn identity(&mut self, anchor: &Anchor, watch: Option<&str>) -> Option<Print> {
        match anchor {
            Anchor::Symbol { path, qual, steps } if steps.is_empty() => self.body_print(path, qual).map(|x| x.0),
            _ => self.print_now(anchor, watch).map(|x| x.0),
        }
    }

    pub fn resolve(&mut self, note: &Note) -> Resolved {
        let anchor = note.anchor();
        let watch = note.front.watch.as_deref();
        let mut r = Resolved {
            id: note.id.clone(),
            anchor: note.front.anchor.clone(),
            state: State::Current,
            moved_to: None,
            path: None,
            line: None,
            end_line: None,
            why: String::new(),
            print: None,
        };
        let unchanged = |p: &Print| note.front.fingerprint.as_deref().is_none_or(|f| f == p.fingerprint);
        match &anchor {
            Anchor::Repo => {
                r.why = "the repository".into();
            }
            Anchor::Dir(d) => {
                let here =
                    self.idx.files.iter().any(|f| f.path.starts_with(&format!("{d}/"))) || self.root.join(d).is_dir();
                let mut target = anchor.clone();
                if !here {
                    // Where most of its files went.
                    let mut votes: HashMap<String, usize> = HashMap::new();
                    for (a, b) in self.renamed(note.front.at.as_deref()) {
                        if let Some(rest) = a.strip_prefix(&format!("{d}/"))
                            && let Some(nd) = b.strip_suffix(&format!("/{rest}"))
                        {
                            *votes.entry(nd.to_string()).or_default() += 1;
                        }
                    }
                    match votes.into_iter().max_by_key(|(_, v)| *v) {
                        Some((nd, _)) => {
                            target = Anchor::Dir(nd);
                            r.moved_to = Some(target.render());
                        }
                        None => {
                            r.state = State::Orphaned;
                            r.why = "the folder is gone".into();
                            return r;
                        }
                    }
                }
                r.path = Some(target.render());
                let p = self.print_now(&target, watch);
                self.judge(&mut r, note, p.map(|x| x.0), &unchanged, "the public surface of the files in it changed");
            }
            Anchor::File(f) => {
                let mut target = f.clone();
                if !self.exists(f) {
                    match self.renamed(note.front.at.as_deref()).get(f) {
                        Some(n) => {
                            target = n.clone();
                            r.moved_to = Some(n.clone());
                        }
                        None => {
                            r.state = State::Orphaned;
                            r.why = "the file is gone".into();
                            return r;
                        }
                    }
                }
                r.path = Some(target.clone());
                let p = self.print_now(&Anchor::File(target), watch);
                self.judge(
                    &mut r,
                    note,
                    p.map(|x| x.0),
                    &unchanged,
                    if watch == Some("body") { "the file changed" } else { "its public surface changed" },
                );
            }
            Anchor::Symbol { path, qual, steps } => self.resolve_symbol(note, &mut r, path, qual, steps, watch),
        }
        r
    }

    fn judge(&self, r: &mut Resolved, note: &Note, p: Option<Print>, unchanged: &dyn Fn(&Print) -> bool, what: &str) {
        match p {
            Some(p) if !unchanged(&p) => {
                r.state = State::Changed;
                r.why = what.to_string();
                r.print = Some(p);
            }
            p => {
                r.print = p;
                if r.moved_to.is_some() {
                    r.state = State::Moved;
                    r.why = "followed git's rename".into();
                } else {
                    r.why = if note.front.fingerprint.is_some() {
                        "unchanged".into()
                    } else {
                        "no fingerprint to compare".into()
                    };
                }
            }
        }
    }

    fn resolve_symbol(
        &mut self,
        note: &Note,
        r: &mut Resolved,
        path: &str,
        qual: &str,
        steps: &[Step],
        watch: Option<&str>,
    ) {
        let fp = note.front.fingerprint.clone();
        let sk = note.front.sketch.clone();
        // 1. The file, or where git says it went.
        let mut file = path.to_string();
        if !self.exists(path)
            && let Some(n) = self.renamed(note.front.at.as_deref()).get(path)
        {
            file = n.clone();
        }
        let anchor_at = |f: &str, q: &str, st: &[Step]| Anchor::Symbol {
            path: f.to_string(),
            qual: q.to_string(),
            steps: st.to_vec(),
        };
        let set_moved = |r: &mut Resolved, a: Anchor| {
            let a = a.render();
            if a != note.front.anchor {
                r.moved_to = Some(a);
            }
        };
        let name = qual.rsplit('.').next().unwrap_or(qual).to_string();
        // 2. The symbol by name there.
        if self.tsx(&file).is_some_and(|t| t.sym(qual).is_some()) {
            let a = anchor_at(&file, qual, steps);
            if let Some((p, at)) = self.print_now(&a, watch) {
                if let Some(Lines { path, first, last }) = at {
                    (r.path, r.line, r.end_line) = (Some(path), Some(first), Some(last));
                }
                if fp.as_deref().is_none_or(|f| f == p.fingerprint) {
                    set_moved(r, a);
                    r.state = if r.moved_to.is_some() { State::Moved } else { State::Current };
                    r.why = if r.moved_to.is_some() { "followed git's rename".into() } else { "unchanged".into() };
                    r.print = Some(p);
                    return;
                }
                if !steps.is_empty() {
                    // A block: look for it elsewhere in the symbol before calling it changed.
                    if let Some((st, p2, l, e, exact)) =
                        self.find_block(&file, qual, steps, fp.as_deref(), sk.as_deref())
                    {
                        set_moved(r, anchor_at(&file, qual, &st));
                        (r.line, r.end_line) = (Some(l), Some(e));
                        r.state = if exact {
                            if r.moved_to.is_some() { State::Moved } else { State::Current }
                        } else {
                            State::Changed
                        };
                        r.why = if exact {
                            "the block moved inside the function".into()
                        } else {
                            "the block's code changed".into()
                        };
                        r.print = Some(p2);
                        return;
                    }
                }
                set_moved(r, a);
                r.state = State::Changed;
                r.why = if steps.is_empty() { "its code changed".into() } else { "the block's code changed".into() };
                r.print = Some(p);
                return;
            }
            if watch == Some("none") {
                set_moved(r, a);
                r.state = if r.moved_to.is_some() { State::Moved } else { State::Current };
                r.why = "not watched".into();
                return;
            }
            if !steps.is_empty() {
                if let Some((st, p2, l, e, exact)) = self.find_block(&file, qual, steps, fp.as_deref(), sk.as_deref()) {
                    set_moved(r, anchor_at(&file, qual, &st));
                    (r.path, r.line, r.end_line) = (Some(file.clone()), Some(l), Some(e));
                    r.state = if exact { State::Moved } else { State::Changed };
                    r.why = if exact {
                        "the block moved inside the function".into()
                    } else {
                        "the block's code changed".into()
                    };
                    r.print = Some(p2);
                    return;
                }
                r.state = State::Orphaned;
                r.why = "the block is gone from the function".into();
                return;
            }
        }
        if !steps.is_empty() {
            // The function went elsewhere: one of that name still holding the block.
            let mut best: Option<(f32, Anchor, Print, usize, usize)> = None;
            let test = crate::impact::is_test_path(path);
            let container = qual.rsplit_once('.').map(|(c, _)| c.rsplit('.').next().unwrap_or(c).to_string());
            for i in self.idx.defined_named(&name) {
                let s = self.idx.sym(i).clone();
                if (s.path == file && s.qualified() == qual)
                    || crate::impact::is_test_path(&s.path) != test
                    || s.container != container
                {
                    continue;
                }
                let q = s.qualified();
                if let Some((st, p, l, e, exact)) = self.find_block(&s.path, &q, steps, fp.as_deref(), sk.as_deref()) {
                    let sim = if exact { 1.0 } else { sk.as_deref().map(|k| similarity(k, &p.sketch)).unwrap_or(0.0) };
                    if best.as_ref().is_none_or(|b| sim > b.0) {
                        best = Some((sim, anchor_at(&s.path, &q, &st), p, l, e));
                    }
                }
            }
            if let Some((sim, a, p, l, e)) = best {
                r.path = a.file().map(String::from);
                (r.line, r.end_line) = (Some(l), Some(e));
                set_moved(r, a);
                r.state = if sim >= 1.0 { State::Moved } else { State::Changed };
                r.why = if sim >= 1.0 {
                    "moved with its function, same code".into()
                } else {
                    "moved with its function, and edited".into()
                };
                r.print = Some(p);
                return;
            }
        }
        if !steps.is_empty() || fp.is_none() {
            r.state = State::Orphaned;
            r.why = "the symbol is gone".into();
            return;
        }
        let fp = fp.unwrap_or_default();
        let Some(sk) = sk else {
            r.state = State::Orphaned;
            r.why = "the symbol is gone".into();
            return;
        };
        // Moved and unchanged keeps its watched print; moved and edited needs a look.
        let land = |this: &mut Self, r: &mut Resolved, a: Anchor, l: usize, e: usize, why: String| {
            let p = this.print_now(&a, watch).map(|x| x.0);
            let same = p.as_ref().is_some_and(|p| p.fingerprint == fp);
            r.path = a.file().map(String::from);
            (r.line, r.end_line) = (Some(l), Some(e));
            set_moved(r, a);
            r.state = if same { State::Moved } else { State::Changed };
            r.why = if same { format!("{why}, unchanged") } else { format!("{why}, and its code changed") };
            r.print = p;
        };
        // 3. The same code under another name, in the same file: only when exactly one has it.
        let same_file: Vec<Symbol> = self.tsx(&file).map(|t| t.syms.clone()).unwrap_or_default();
        let mut exact = Vec::new();
        for s in &same_file {
            let q = s.qualified();
            if let Some((p, l, e)) = self.body_print(&file, &q)
                && p.sketch == sk
            {
                exact.push((q, l, e));
            }
        }
        if exact.len() == 1 {
            let (q, l, e) = exact.remove(0);
            let why = format!("renamed to `{q}`");
            land(self, r, anchor_at(&file, &q, &[]), l, e, why);
            return;
        }
        // 4. The same name elsewhere (a method: in a class of the same name), close enough to be
        // the same code moved, and maybe edited. Not into tests from code. A tie is no answer.
        let test = crate::impact::is_test_path(path);
        let (_, container) = Anchor::parse(&note.front.anchor)
            .symbol_name()
            .map(|(n, c)| (n.to_string(), c.map(String::from)))
            .unwrap_or_default();
        let mut scored: Vec<(f32, String, String, usize, usize)> = Vec::new();
        for i in self.idx.defined_named(&name) {
            let s = self.idx.sym(i).clone();
            if (s.path == file && s.qualified() == qual)
                || crate::impact::is_test_path(&s.path) != test
                || s.container != container
            {
                continue;
            }
            let q = s.qualified();
            let Some((p, l, e)) = self.body_print(&s.path, &q) else { continue };
            scored.push((similarity(&sk, &p.sketch), s.path.clone(), q, l, e));
        }
        scored.sort_by(|a, b| b.0.total_cmp(&a.0));
        if let Some((sim, f, q, l, e)) = scored.first().cloned() {
            let tie = scored.get(1).is_some_and(|x| x.0 == sim);
            if sim >= SIMILAR && !tie {
                let why = if sim >= 1.0 { "moved".to_string() } else { format!("moved ({:.0}% alike)", sim * 100.0) };
                land(self, r, anchor_at(&f, &q, &[]), l, e, why);
                return;
            }
        }
        r.state = State::Orphaned;
        r.why = "the symbol is gone".into();
    }

    /// A block of the anchor's kind in the symbol with the same code (or the closest, when close
    /// enough): (steps, print, lines, exact).
    fn find_block(
        &mut self,
        file: &str,
        qual: &str,
        steps: &[Step],
        fp: Option<&str>,
        sk: Option<&str>,
    ) -> Option<(Vec<Step>, Print, usize, usize, bool)> {
        let kind = steps.last()?.kind.clone();
        let t = self.tsx(file)?;
        let s = t.sym(qual)?.clone();
        let top = t.node(&s)?;
        let mut best: Option<(f32, Vec<Step>, Print, usize, usize)> = None;
        for b in blocks_in(top, None).into_iter().filter(|b| short(b.kind()) == kind) {
            let p = t.print(b, false);
            let sim = if fp == Some(p.fingerprint.as_str()) {
                1.0
            } else {
                sk.map(|k| similarity(k, &p.sketch)).unwrap_or(0.0)
            };
            if best.as_ref().is_none_or(|x| sim > x.0) {
                best = Some((sim, steps_to(top, b), p, b.start_position().row + 1, b.end_position().row + 1));
            }
        }
        best.filter(|b| b.0 >= SIMILAR).map(|(sim, st, p, l, e)| (st, p, l, e, sim >= 1.0))
    }

    /// The anchor for a line of a file: the innermost block at that line inside the innermost
    /// symbol, or the symbol itself, or the file.
    pub fn anchor_at_line(&mut self, path: &str, line: usize) -> Anchor {
        let Some(t) = self.tsx(path) else { return Anchor::File(path.to_string()) };
        let Some(s) = crate::index::enclosing(&t.syms, line).cloned() else { return Anchor::File(path.to_string()) };
        let Some(top) = t.node(&s) else { return Anchor::File(path.to_string()) };
        let lines: Vec<&str> = t.src.split('\n').collect();
        let txt = lines.get(line.saturating_sub(1)).copied().unwrap_or("");
        let col = txt.len() - txt.trim_start().len();
        let at = t
            .tree
            .root_node()
            .descendant_for_point_range(Point { row: line - 1, column: col }, Point { row: line - 1, column: col });
        let steps = match at {
            // A block counts only if it starts on that line or holds it.
            Some(n) => {
                let mut b = Some(n);
                while let Some(x) = b {
                    if x.id() == top.id() || is_block(&x) {
                        break;
                    }
                    b = x.parent();
                }
                match b {
                    Some(x) if x.id() != top.id() => steps_to(top, x),
                    _ => vec![],
                }
            }
            None => vec![],
        };
        Anchor::Symbol { path: path.to_string(), qual: s.qualified(), steps }
    }
}

// ------------------------------------------------------------------ writing notes

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 48 {
            break;
        }
    }
    out.trim_end_matches('-').to_string()
}

pub fn head(root: &Path) -> Option<String> {
    let o = std::process::Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "HEAD"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// Turn what someone typed into an anchor: `path:LINE` (a block or symbol at that line),
/// `path#Symbol`, a file, a folder, or `.`.
pub fn anchor_from(rs: &mut Resolver, written: &str) -> Result<Anchor> {
    let w = written.trim();
    if let Some((p, l)) = w.rsplit_once(':')
        && let Ok(line) = l.parse::<usize>()
    {
        let p = clean(p);
        if !rs.exists(&p) {
            bail!("no file `{p}`");
        }
        return Ok(rs.anchor_at_line(&p, line));
    }
    let a = Anchor::parse(w);
    match &a {
        Anchor::File(f) if rs.root.join(f).is_dir() => Ok(Anchor::Dir(f.trim_end_matches('/').to_string())),
        Anchor::File(f) if !rs.exists(f) => bail!("no file `{f}`"),
        Anchor::Dir(d) if !rs.root.join(d).is_dir() => bail!("no folder `{d}`"),
        Anchor::Symbol { path, qual, .. } => {
            if !rs.exists(path) {
                bail!("no file `{path}`");
            }
            let t = rs.tsx(path).with_context(|| format!("can't parse `{path}`"))?;
            if t.sym(qual).is_none() {
                bail!("no `{qual}` in `{path}`");
            }
            Ok(a)
        }
        _ => Ok(a),
    }
}

/// Write a new note; returns its id.
pub fn add(
    rs: &mut Resolver,
    anchor: &Anchor,
    kind: &str,
    watch: Option<&str>,
    text: &str,
    proposed: bool,
    author: Option<String>,
) -> Result<Note> {
    if !KINDS.contains(&kind) {
        bail!("kind `{kind}` is not one of {}", KINDS.join(", "));
    }
    if text.trim().is_empty() {
        bail!("a note needs text");
    }
    let print = rs.print_now(anchor, watch).map(|p| p.0);
    let ident = rs.identity(anchor, watch);
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("note");
    let place = match anchor {
        Anchor::Repo => "repo",
        Anchor::Dir(d) => d.rsplit('/').next().unwrap_or(d),
        _ => {
            anchor.symbol_name().map(|(n, _)| n).or(anchor.file().and_then(|f| f.rsplit('/').next())).unwrap_or("note")
        }
    };
    let base = slug(&format!("{place} {first}"));
    let dir = rs.root.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let mut id = base.clone();
    let mut i = 2;
    while dir.join(format!("{id}.md")).exists() {
        id = format!("{base}-{i}");
        i += 1;
    }
    let note = Note {
        id: id.clone(),
        front: Front {
            anchor: anchor.render(),
            kind: kind.to_string(),
            status: proposed.then(|| "proposed".to_string()),
            watch: watch.map(String::from),
            fingerprint: print.as_ref().map(|p| p.fingerprint.clone()),
            sketch: ident.as_ref().map(|p| p.sketch.clone()),
            at: head(rs.root),
            author,
            created: Some(crate::changelog::today()),
            from: None,
        },
        text: text.trim().to_string(),
    };
    std::fs::write(dir.join(format!("{id}.md")), render_note(&note))?;
    Ok(note)
}

/// Record that a note still holds for the code as it is now, at its new place if it moved.
pub fn verify(rs: &mut Resolver, note: &Note, accept: bool) -> Result<Note> {
    let r = rs.resolve(note);
    if r.state == State::Orphaned {
        bail!("{}: the code it describes is gone ({}); move the note's anchor or delete the note", note.id, r.why);
    }
    let mut n = note.clone();
    if let Some(m) = &r.moved_to {
        n.front.anchor = m.clone();
    }
    let p = rs.print_now(&n.anchor(), n.front.watch.as_deref()).map(|p| p.0);
    let ident = rs.identity(&n.anchor(), n.front.watch.as_deref());
    n.front.fingerprint = p.as_ref().map(|p| p.fingerprint.clone());
    n.front.sketch = ident.as_ref().map(|p| p.sketch.clone());
    n.front.at = head(rs.root);
    if accept {
        n.front.status = None;
    }
    std::fs::write(rs.root.join(DIR).join(format!("{}.md", n.id)), render_note(&n))?;
    Ok(n)
}

/// Follow notes whose code moved: rewrite their anchors. Notes whose code changed keep their
/// fingerprint until someone verifies them.
pub fn follow(rs: &mut Resolver, notes: &[Note]) -> Result<Vec<(String, String, String)>> {
    let mut out = Vec::new();
    for n in notes {
        let r = rs.resolve(n);
        if let (Some(to), State::Moved) = (&r.moved_to, r.state) {
            let mut m = n.clone();
            m.front.anchor = to.clone();
            m.front.at = head(rs.root);
            std::fs::write(rs.root.join(DIR).join(format!("{}.md", m.id)), render_note(&m))?;
            out.push((n.id.clone(), n.front.anchor.clone(), to.clone()));
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ CLI

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Write a note. ANCHOR is `.` (the repository), a folder, a file, `path#Class.method`, or
    /// `path:LINE` for the block or function at that line.
    Add {
        anchor: String,
        /// The note: the first line is its title.
        #[arg(short, long)]
        message: String,
        /// decision, rule, gotcha, concept, question or lesson.
        #[arg(long, default_value = "gotcha")]
        kind: String,
        /// What makes it need a look: body, surface or none.
        #[arg(long)]
        watch: Option<String>,
    },
    /// The notes for a path (a file or folder, with what holds it and what's inside), or all.
    List {
        path: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Check every note against the code: current, moved, needs a look, or orphaned. Exits 1 when
    /// a note needs a look or is orphaned. --fix follows moved notes.
    Check {
        #[arg(long)]
        fix: bool,
        #[arg(long)]
        json: bool,
    },
    /// Record that a note still holds for the code as it is now (and accept a proposed one).
    Verify { id: String },
    /// Bring in notes written for other tools: sgx's `.sgx/notes/`, Serena's `.serena/memories/`
    /// and architecture decision records (`docs/adr/`, `docs/decisions/`, …); with `--from
    /// reverts`, propose lessons from the last year's reverts. Each keeps where it came from, so
    /// importing again skips it; the originals are left as they are.
    Import {
        /// sgx, serena, adr or reverts; sgx, serena and adr by default.
        #[arg(long)]
        from: Option<String>,
        /// Show what would be written, and write nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

/// Where an anchor's code is, by whole lines: bytes `start..end` of `text`, the file's content.
#[derive(Debug, Clone)]
pub struct Span {
    pub path: String,
    pub start: usize,
    pub end: usize,
    pub line: usize,
    pub end_line: usize,
    pub indent: String,
    /// A block inside a function, not the function itself.
    pub block: bool,
    pub name: String,
    pub qual: String,
    /// The line the symbol's name is on (its definition, for references).
    pub def_line: usize,
    pub text: String,
}

/// Whether `src` parses without errors as `lang`, else the first error's line and text.
pub fn syntax_error(lang: Lang, src: &str) -> Option<(usize, String)> {
    let mut p = Parser::new();
    p.set_language(&lang.language()).ok()?;
    let tree = p.parse(src, None)?;
    let root = tree.root_node();
    if !root.has_error() {
        return None;
    }
    let mut cur = root.walk();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.is_error() || n.is_missing() {
            let line = n.start_position().row + 1;
            let text = src.lines().nth(line - 1).unwrap_or("").trim().to_string();
            return Some((line, if n.is_missing() { format!("missing `{}` near: {text}", n.kind()) } else { text }));
        }
        let kids: Vec<Node> = n.children(&mut cur).filter(|c| c.has_error() || c.is_missing()).collect();
        stack.extend(kids.into_iter().rev());
    }
    Some((root.start_position().row + 1, String::new()))
}

/// A note found in another tool's files, before it's anchored here.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// `sgx:.sgx/notes/x.md`
    pub from: String,
    pub kind: String,
    /// As the other tool wrote them; the first that resolves is the anchor.
    pub anchors: Vec<String>,
    pub text: String,
    pub accepted: bool,
    pub author: Option<String>,
    pub created: Option<String>,
}

/// sgx's notes: front matter with `kind`, `title`, `status` (retired ones are skipped) and
/// `anchors` (`path#Name@hash`, a file or a folder), then the body.
pub fn found_sgx(root: &Path) -> Vec<Found> {
    #[derive(Deserialize)]
    struct F {
        #[serde(default)]
        kind: Option<String>,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        status: Option<String>,
        #[serde(default)]
        anchors: Vec<String>,
        #[serde(default)]
        by: Option<String>,
        #[serde(default)]
        created: Option<String>,
    }
    let mut out = Vec::new();
    for (rel, text) in md_files(root, ".sgx/notes") {
        let Some(rest) = text.trim_start().strip_prefix("---") else { continue };
        let Some((front, body)) = rest.split_once("\n---") else { continue };
        let Ok(f) = serde_yaml_ng::from_str::<F>(front) else { continue };
        if f.status.as_deref() == Some("retired") {
            continue;
        }
        let body = body.trim_start_matches('-').trim();
        let title = f.title.unwrap_or_default();
        let kind = f.kind.filter(|k| KINDS.contains(&k.as_str())).unwrap_or_else(|| "concept".into());
        // `path#Name@hash`: the hash is sgx's fingerprint.
        let anchors = f
            .anchors
            .iter()
            .map(|a| {
                a.rsplit_once('@')
                    .filter(|(p, h)| p.contains('#') && !h.contains('/'))
                    .map(|(p, _)| p)
                    .unwrap_or(a)
                    .trim_end_matches('/')
                    .to_string()
            })
            .collect();
        out.push(Found {
            from: format!("sgx:{rel}"),
            kind,
            anchors,
            text: if title.is_empty() { body.to_string() } else { format!("{title}\n\n{body}") },
            accepted: f.status.as_deref() == Some("accepted"),
            author: f.by.map(|b| b.split_whitespace().next().unwrap_or("").to_string()).filter(|b| !b.is_empty()),
            created: f.created,
        });
    }
    out
}

/// Reverts in the last year of history, as lessons on the functions they changed (X13): the change
/// that was undone, when and by whom, and the reason in the revert's message.
pub fn found_reverts(root: &Path) -> Vec<Found> {
    let Some(h) = crate::history::History::read(root) else { return Vec::new() };
    h.reverts
        .iter()
        // A revert of tests alone teaches little.
        .filter(|r| r.funcs.iter().any(|(f, _)| !crate::index::is_test_path(f)))
        .map(|r| {
            let title = format!("Reverted: {}", r.reverted.as_deref().unwrap_or(&r.subject));
            let short = &r.commit[..r.commit.len().min(10)];
            let mut text =
                format!("{title}\n\n{short} undid this change on {} (\"{}\", by {}).", r.date, r.subject, r.author);
            if let Some(why) = &r.reason {
                text.push_str(&format!(" Why: \"{why}\""));
            }
            text.push_str(" Check a new change here doesn't make it again.");
            // Code first, then tests.
            let mut anchors: Vec<String> =
                r.funcs.iter().flat_map(|(f, qs)| qs.iter().map(move |q| format!("{f}#{q}"))).collect();
            anchors.sort_by_key(|a| crate::index::is_test_path(a.split('#').next().unwrap_or(a)));
            Found {
                from: format!("revert:{}", r.commit),
                kind: "lesson".into(),
                anchors,
                text,
                accepted: false,
                author: None,
                created: Some(r.date.clone()),
            }
        })
        .collect()
}

/// Serena's memories: Markdown about the project, for the whole repository.
pub fn found_serena(root: &Path) -> Vec<Found> {
    md_files(root, ".serena/memories")
        .into_iter()
        .filter(|(_, t)| !t.trim().is_empty())
        .map(|(rel, text)| {
            let name =
                Path::new(&rel).file_stem().map(|s| s.to_string_lossy().replace(['_', '-'], " ")).unwrap_or_default();
            let text = text.trim();
            let text = if text.starts_with('#') {
                text.trim_start_matches('#').trim().to_string()
            } else {
                format!("{name}\n\n{text}")
            };
            Found {
                from: format!("serena:{rel}"),
                kind: "concept".into(),
                anchors: vec![".".into()],
                text,
                accepted: true,
                author: None,
                created: None,
            }
        })
        .collect()
}

/// Architecture decision records in the usual folders: the title, status and decision, pointing
/// to the record. Superseded, deprecated and rejected ones are skipped.
pub fn found_adr(root: &Path) -> Vec<Found> {
    const DIRS: &[&str] = &[
        "docs/adr",
        "doc/adr",
        "adr",
        "docs/adrs",
        "docs/decisions",
        "docs/architecture/decisions",
        "architecture/decisions",
        "docs/design/decisions",
    ];
    let mut out = Vec::new();
    for d in DIRS {
        for (rel, text) in md_files(root, d) {
            let name = Path::new(&rel).file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
            if name == "readme.md" || name == "index.md" || name.starts_with("template") || name.contains("0000-") {
                continue;
            }
            let mut title = String::new();
            let mut status = String::new();
            let mut sections: Vec<(String, String)> = Vec::new();
            for line in text.lines() {
                let t = line.trim();
                if let Some(h) = t.strip_prefix("# ").filter(|_| title.is_empty()) {
                    title = h.trim().to_string();
                } else if let Some(h) = t.strip_prefix("## ") {
                    sections.push((h.trim().to_lowercase(), String::new()));
                } else if let Some(s) = t
                    .strip_prefix("Status:")
                    .or(t.strip_prefix("status:"))
                    .or(t.strip_prefix("* Status:"))
                    .or(t.strip_prefix("- Status:"))
                {
                    status = s.trim().trim_matches('*').trim().to_lowercase();
                } else if let Some((_, body)) = sections.last_mut() {
                    body.push_str(line);
                    body.push('\n');
                }
            }
            if status.is_empty() {
                status = sections
                    .iter()
                    .find(|(h, _)| h == "status")
                    .map(|(_, b)| b.trim().lines().next().unwrap_or("").trim_matches('*').trim().to_lowercase())
                    .unwrap_or_default();
            }
            if ["superseded", "deprecated", "rejected"].iter().any(|s| status.starts_with(s)) {
                continue;
            }
            let decision = sections
                .iter()
                .find(|(h, _)| h.starts_with("decision"))
                .or(sections.iter().find(|(h, _)| h.starts_with("context")))
                .map(|(_, b)| b.trim().to_string())
                .unwrap_or_default();
            let decision: String =
                decision.split("\n\n").next().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
            let decision = if decision.chars().count() > 600 {
                format!("{}…", decision.chars().take(599).collect::<String>())
            } else {
                decision
            };
            if title.is_empty() {
                title = Path::new(&rel).file_stem().map(|s| s.to_string_lossy().replace('-', " ")).unwrap_or_default();
            }
            let text = format!(
                "{title}\n\n{}{}The whole record: `{rel}`.",
                decision,
                if decision.is_empty() { "" } else { "\n\n" }
            );
            out.push(Found {
                from: format!("adr:{rel}"),
                kind: "decision".into(),
                anchors: vec![".".into()],
                text,
                accepted: true,
                author: None,
                created: None,
            });
        }
    }
    out
}

fn md_files(root: &Path, dir: &str) -> Vec<(String, String)> {
    let Ok(rd) = std::fs::read_dir(root.join(dir)) else { return Vec::new() };
    let mut out: Vec<(String, String)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md") && e.path().is_file())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            std::fs::read_to_string(e.path()).ok().map(|t| (format!("{dir}/{name}"), t))
        })
        .collect();
    out.sort();
    out
}

/// Lines `first` to `last` (from 1) of the file at `path`.
#[derive(Debug, Clone, PartialEq)]
pub struct Lines {
    pub path: String,
    pub first: usize,
    pub last: usize,
}

/// What `import` wrote, or would write on a dry run.
#[derive(Debug, Default)]
pub struct Imported {
    /// (note id, empty on a dry run; the anchor it is on; where it was found)
    pub wrote: Vec<(String, String, String)>,
    /// Already imported before.
    pub skipped: usize,
    /// Found notes whose code wasn't found, so they went on its file, folder or the repository.
    pub widened: Vec<String>,
}

/// Write the found notes that aren't here yet.
pub fn import(
    rs: &mut Resolver,
    existing: &[Note],
    found: Vec<Found>,
    by_agent: Option<String>,
    dry_run: bool,
) -> Result<Imported> {
    let mut wrote = Vec::new();
    let mut skipped = 0;
    let mut widened = Vec::new();
    for f in found {
        if existing.iter().any(|n| n.front.from.as_deref() == Some(f.from.as_str())) {
            skipped += 1;
            continue;
        }
        // The first anchor that resolves; else its file, its folder, the repository.
        let mut anchor = None;
        for a in &f.anchors {
            if let Ok(x) = anchor_from(rs, a) {
                anchor = Some(x);
                break;
            }
        }
        if anchor.is_none() {
            let wider = f.anchors.iter().find_map(|a| {
                let file = a.split('#').next().unwrap_or(a);
                anchor_from(rs, file)
                    .ok()
                    .or_else(|| Path::new(file).parent().and_then(|p| anchor_from(rs, &p.to_string_lossy()).ok()))
            });
            widened.push(format!(
                "{} ({} → {})",
                f.from,
                f.anchors.join(", "),
                wider.as_ref().map(|w| w.render()).unwrap_or_else(|| ".".into())
            ));
            anchor = Some(wider.unwrap_or(Anchor::Repo));
        }
        let anchor = anchor.unwrap();
        let mut text = f.text.clone();
        if f.anchors.len() > 1 {
            text.push_str(&format!(
                "\n\nAlso about: {}.",
                f.anchors[1..].iter().map(|a| format!("`{a}`")).collect::<Vec<_>>().join(", ")
            ));
        }
        if dry_run {
            wrote.push((String::new(), anchor.render(), f.from));
            continue;
        }
        let proposed = by_agent.is_some() || !f.accepted;
        let mut n = add(rs, &anchor, &f.kind, None, &text, proposed, f.author.clone().or(by_agent.clone()))?;
        n.front.from = Some(f.from.clone());
        if f.created.is_some() {
            n.front.created = f.created.clone();
        }
        std::fs::write(rs.root.join(DIR).join(format!("{}.md", n.id)), render_note(&n))?;
        wrote.push((n.id, anchor.render(), f.from));
    }
    Ok(Imported { wrote, skipped, widened })
}

pub fn run(repo: &Path, cmd: Cmd) -> Result<i32> {
    let root = crate::up::git_root(repo).unwrap_or_else(|| repo.to_path_buf());
    let idx = CodeIndex::build(&root)?;
    let mut rs = Resolver::new(&root, &idx);
    let (notes, errors) = load(&root);
    for e in &errors {
        eprintln!("gm notes: {e}");
    }
    match cmd {
        Cmd::Import { from, dry_run } => {
            let which = from.as_deref().unwrap_or("all");
            let mut found = Vec::new();
            if matches!(which, "all" | "sgx") {
                found.extend(found_sgx(&root));
            }
            if matches!(which, "all" | "serena") {
                found.extend(found_serena(&root));
            }
            if matches!(which, "all" | "adr") {
                found.extend(found_adr(&root));
            }
            if which == "reverts" {
                found.extend(found_reverts(&root));
            }
            if !matches!(which, "all" | "sgx" | "serena" | "adr" | "reverts") {
                bail!("--from is sgx, serena, adr or reverts");
            }
            if found.is_empty() {
                println!(
                    "{}",
                    if which == "reverts" {
                        "No reverts of code in the last year of history."
                    } else {
                        "No notes to import: no .sgx/notes/, .serena/memories/ or decision records here."
                    }
                );
                return Ok(0);
            }
            let agent = crate::secrets::detect_agent();
            let Imported { wrote, skipped, widened } = import(&mut rs, &notes, found, agent.clone(), dry_run)?;
            for (id, anchor, from) in &wrote {
                if dry_run {
                    println!("would import {from} → a note on `{anchor}`");
                } else {
                    println!("{DIR}/{id}.md: on `{anchor}`, from {from}");
                }
            }
            for w in &widened {
                println!("  anchored wider, its code wasn't found: {w}");
            }
            println!(
                "{} {}{}{}",
                if dry_run { "Would import" } else { "Imported" },
                wrote.len(),
                if skipped > 0 { format!(", {skipped} already imported") } else { String::new() },
                if agent.is_some() && !dry_run && !wrote.is_empty() {
                    ". They're proposed: a person accepts each with `gm notes verify`"
                } else {
                    ""
                }
            );
            Ok(0)
        }
        Cmd::Add { anchor, message, kind, watch } => {
            let a = anchor_from(&mut rs, &anchor)?;
            let agent = crate::secrets::detect_agent();
            let n = add(&mut rs, &a, &kind, watch.as_deref(), &message, agent.is_some(), agent)?;
            println!(
                "{DIR}/{}.md: {} note on `{}`{}",
                n.id,
                n.front.kind,
                n.front.anchor,
                if n.proposed() { " (proposed: a person accepts it with `gm notes verify`)" } else { "" }
            );
            Ok(0)
        }
        Cmd::List { path, json } => {
            let path = path.map(|p| clean(&p).trim_end_matches('/').to_string());
            let mut rows = Vec::new();
            for n in &notes {
                let a = n.anchor();
                let keep = match &path {
                    None => true,
                    Some(p) => {
                        a.relation(p).is_some()
                            || a.render().trim_end_matches('/').starts_with(&format!("{p}/"))
                            || a.file() == Some(p.as_str())
                            || matches!(&a, Anchor::Dir(d) if d == p)
                    }
                };
                if keep {
                    rows.push((n, rs.resolve(n)));
                }
            }
            if json {
                let v: Vec<_> = rows.iter().map(|(n, r)| serde_json::json!({ "note": n, "state": r })).collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else if rows.is_empty() {
                println!("No notes{}.", path.map(|p| format!(" for {p}")).unwrap_or_default());
            }
            for (n, r) in rows.iter().filter(|_| !json) {
                println!(
                    "{:<9} {:<12} {}  {}{}",
                    n.front.kind,
                    r.state.label(),
                    n.front.anchor,
                    n.title(),
                    if n.proposed() { "  (proposed)" } else { "" }
                );
            }
            Ok(0)
        }
        Cmd::Check { fix, json } => {
            let rows: Vec<Resolved> = notes.iter().map(|n| rs.resolve(n)).collect();
            let followed = if fix { follow(&mut rs, &notes)? } else { vec![] };
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "notes": rows, "followed": followed, "errors": errors })
                    )?
                );
            } else {
                for r in &rows {
                    if r.state != State::Current {
                        println!(
                            "{:<12} {}{}  ({})",
                            r.state.label(),
                            r.anchor,
                            r.moved_to.as_ref().map(|m| format!(" → {m}")).unwrap_or_default(),
                            r.why
                        );
                    }
                }
                let count = |s: State| rows.iter().filter(|r| r.state == s).count();
                println!(
                    "{} notes: {} current, {} moved{}, {} need a look, {} orphaned",
                    rows.len(),
                    count(State::Current),
                    count(State::Moved),
                    if fix { format!(" ({} followed)", followed.len()) } else { String::new() },
                    count(State::Changed),
                    count(State::Orphaned)
                );
            }
            Ok(if rows.iter().any(|r| matches!(r.state, State::Changed | State::Orphaned)) || !errors.is_empty() {
                1
            } else {
                0
            })
        }
        Cmd::Verify { id } => {
            let n =
                notes.iter().find(|n| n.id == id || n.front.anchor == id).with_context(|| format!("no note `{id}`"))?;
            let v = verify(&mut rs, n, crate::secrets::detect_agent().is_none())?;
            println!(
                "{DIR}/{}.md: verified on `{}`{}",
                v.id,
                v.front.anchor,
                if v.proposed() { " (still proposed: a person accepts it)" } else { "" }
            );
            Ok(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo(files: &[(&str, &str)]) -> PathBuf {
        let t = std::env::temp_dir().join(format!("gm-notes-{}", uuid::Uuid::new_v4()));
        for (p, c) in files {
            let f = t.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, c).unwrap();
        }
        t
    }

    const SRC: &str = "class Batcher:\n    def flush(self, items):\n        \"\"\"Send what's queued.\"\"\"\n        for i in range(3):\n            if self.send(items):\n                return True\n        return False\n\n\ndef helper(x):\n    return x + 1\n";

    #[test]
    fn reads_other_tools_notes() {
        let t = std::env::temp_dir().join(format!("gm-import-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), s).unwrap();
        };
        w(
            ".sgx/notes/a.md",
            "---\nkind: rule\ntitle: parseFile never throws\nstatus: accepted\nanchors:\n  - src/parse.ts#parseFile@3tx0d5jx\n  - src/v2/\nby: claude df3fe11b 2026-10-19\ncreated: 2026-10-19\n---\n\nA file comes back ok or skipped.\n",
        );
        w(".sgx/notes/b.md", "---\nkind: gotcha\ntitle: Old\nstatus: retired\nanchors:\n  - src/x.ts\n---\nGone.\n");
        w(".serena/memories/project_structure.md", "# Project structure\n\nsrc/ holds the agent.\n");
        w(
            "docs/adr/0001-use-postgres.md",
            "# 1. Use Postgres\n\nStatus: Accepted\n\n## Context\n\nWe need a database.\n\n## Decision\n\nWe use Postgres 16 for everything.\n\nMore detail.\n",
        );
        w("docs/adr/0002-use-mongo.md", "# 2. Use Mongo\n\n## Status\n\nSuperseded by 0001\n\n## Decision\n\nMongo.\n");
        w("docs/adr/template.md", "# Title\n");
        let s = found_sgx(&t);
        assert_eq!(s.len(), 1, "the retired note is skipped");
        assert_eq!(s[0].anchors, vec!["src/parse.ts#parseFile".to_string(), "src/v2".to_string()]);
        assert_eq!((s[0].kind.as_str(), s[0].accepted, s[0].author.as_deref()), ("rule", true, Some("claude")));
        assert!(s[0].text.starts_with("parseFile never throws\n\nA file comes back"), "{}", s[0].text);
        let m = found_serena(&t);
        assert_eq!((m.len(), m[0].anchors[0].as_str(), m[0].text.lines().next()), (1, ".", Some("Project structure")));
        let a = found_adr(&t);
        assert_eq!(a.len(), 1, "superseded records and templates are skipped: {a:?}");
        assert_eq!(
            a[0].text,
            "1. Use Postgres\n\nWe use Postgres 16 for everything.\n\nThe whole record: `docs/adr/0001-use-postgres.md`."
        );
        assert_eq!(a[0].from, "adr:docs/adr/0001-use-postgres.md");
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn anchors_round_trip() {
        for s in [".", "src/app/", "src/app/x.py", "src/x.py#Batcher.flush", "src/x.py#Batcher.flush > for[0] > if[1]"]
        {
            assert_eq!(Anchor::parse(s).render(), s);
        }
        assert_eq!(Anchor::parse("src/x.py#A.b").symbol_name(), Some(("b", Some("A"))));
    }

    #[test]
    fn notes_follow_the_code() {
        let t = repo(&[("src/batch.py", SRC)]);
        let idx = CodeIndex::build(&t).unwrap();
        let mut rs = Resolver::new(&t, &idx);
        // A block anchor from a line, and a note on the method.
        let a = anchor_from(&mut rs, "src/batch.py:5").unwrap();
        assert_eq!(a.render(), "src/batch.py#Batcher.flush > for[0] > if[0]");
        let block = add(&mut rs, &a, "decision", None, "3 retries match the firmware's backoff.", false, None).unwrap();
        let m = add(
            &mut rs,
            &Anchor::parse("src/batch.py#Batcher.flush"),
            "gotcha",
            None,
            "Must stay idempotent: SQS retries it.",
            false,
            None,
        )
        .unwrap();
        let h = add(&mut rs, &Anchor::parse("src/batch.py#helper"), "concept", None, "Adds one.", false, None).unwrap();
        let (notes, errors) = load(&t);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(notes.len(), 3);
        drop(rs);

        let state = |src: &str, n: &Note| {
            let idx = CodeIndex::build(&t).unwrap();
            let mut rs = Resolver::new(&t, &idx);
            rs.overrides.insert("src/batch.py".into(), src.to_string());
            rs.resolve(n)
        };
        // Comments, docstrings and whitespace don't count.
        let cosmetic = SRC
            .replace("\"\"\"Send what's queued.\"\"\"", "\"\"\"Send everything queued, in order.\"\"\"  # docs")
            .replace("return x + 1", "return  x+1  # plus one");
        assert_eq!(state(&cosmetic, &m).state, State::Current);
        assert_eq!(state(&cosmetic, &h).state, State::Current);
        assert_eq!(state(&cosmetic, &block).state, State::Current);
        // A change to the body needs a look.
        let edited = SRC.replace("return True", "return self.ack(items)");
        assert_eq!(state(&edited, &m).state, State::Changed);
        assert_eq!(state(&edited, &block).state, State::Changed);
        assert_eq!(state(&edited, &h).state, State::Current);
        // Renamed in place, same code: followed.
        let renamed = SRC.replace("def helper(x)", "def plus_one(x)");
        let r = state(&renamed, &h);
        assert_eq!((r.state, r.moved_to.as_deref()), (State::Moved, Some("src/batch.py#plus_one")));
        // A loop added before the block's loop: the block is found where it went.
        let shifted = SRC.replace(
            "        for i in range(3):",
            "        for x in items:\n            x.prepare()\n        for i in range(3):",
        );
        let r = state(&shifted, &block);
        assert_eq!(
            (r.state, r.moved_to.as_deref()),
            (State::Moved, Some("src/batch.py#Batcher.flush > for[1] > if[0]"))
        );
        // Deleted: orphaned.
        let gone = SRC.replace("def helper(x):\n    return x + 1\n", "");
        assert_eq!(state(&gone, &h).state, State::Orphaned);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn a_namesake_is_not_the_same_symbol() {
        let t = repo(&[
            ("a.py", "def load(path):\n    with open(path) as f:\n        return json.load(f)\n"),
            ("b.py", "def unrelated():\n    pass\n"),
        ]);
        let idx = CodeIndex::build(&t).unwrap();
        let mut rs = Resolver::new(&t, &idx);
        let n =
            add(&mut rs, &Anchor::parse("a.py#load"), "gotcha", None, "Paths are relative to the repo.", false, None)
                .unwrap();
        drop(rs);
        // load moves to b.py unchanged: followed. A different `load` in b.py: not followed.
        std::fs::write(t.join("a.py"), "").unwrap();
        std::fs::write(t.join("b.py"), "def load(path):\n    with open(path) as f:\n        return json.load(f)\n")
            .unwrap();
        let idx = CodeIndex::build(&t).unwrap();
        let r = Resolver::new(&t, &idx).resolve(&n);
        assert_eq!((r.state, r.moved_to.as_deref()), (State::Moved, Some("b.py#load")));
        std::fs::write(t.join("b.py"), "def load(name, registry, fallback=None):\n    for k, v in registry.items():\n        if k == name:\n            return v\n    return fallback\n").unwrap();
        let idx = CodeIndex::build(&t).unwrap();
        assert_eq!(Resolver::new(&t, &idx).resolve(&n).state, State::Orphaned);
        let _ = std::fs::remove_dir_all(&t);
    }
}
