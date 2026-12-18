//! Find the code for a question or an issue: ranked full-text search over the code index.
//!
//! The question is prose mixed with names, paths, modules and tracebacks. Each file gets:
//! - a BM25F score over four fields: its path, the names it defines, its declarations and doc
//!   lines, and its whole text;
//! - the score of its best-matching symbol, so one function that matches several words counts
//!   for more than the same words spread over a long file;
//! - boosts for what the question names exactly: a file path, a dotted module, `Class.method`,
//!   an identifier the file defines;
//! - a short random walk over the dependency graph from the best files, which lifts the code
//!   they use and are used by.
//!
//! Test files come after code unless the question is about tests, and so do demos, examples and
//! benchmarks unless it's about them. Each result says why it is
//! there. No model is involved: the same tree and question give the same answer.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;

use super::{CodeIndex, Parsed, Symbol, is_test_path};

/// Fields of a file: its path, the names it defines, declarations and doc lines, its text.
const FIELDS: usize = 4;
const WEIGHT: [f32; FIELDS] = [2.0, 3.0, 1.0, 1.0];
const B: [f32; FIELDS] = [0.3, 0.5, 0.5, 0.75];
const K1: f32 = 1.2;

/// One file's search terms: (term, count per field), sorted by term, and each field's length.
pub(crate) struct FileTerms {
    terms: Vec<(u32, [u8; FIELDS])>,
    len: [u32; FIELDS],
}

impl FileTerms {
    fn get(&self, t: u32) -> Option<&[u8; FIELDS]> {
        self.terms.binary_search_by_key(&t, |x| x.0).ok().map(|i| &self.terms[i].1)
    }
}

/// Document frequencies and average field lengths over the files of one index snapshot.
pub(crate) struct TextIndex {
    df: HashMap<u32, u32>,
    avg: [f32; FIELDS],
    n: usize,
    /// file → (neighbour file, weight), both directions of the dependency edges.
    adj: Vec<Vec<(u32, f32)>>,
}

const STOP: &[&str] = &[
    "a",
    "an",
    "and",
    "are",
    "as",
    "at",
    "be",
    "been",
    "but",
    "by",
    "can",
    "could",
    "did",
    "do",
    "does",
    "for",
    "from",
    "had",
    "has",
    "have",
    "he",
    "her",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "just",
    "me",
    "my",
    "no",
    "not",
    "of",
    "on",
    "or",
    "our",
    "she",
    "so",
    "than",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "to",
    "too",
    "us",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
    "also",
    "should",
    "may",
    "might",
    "some",
    "any",
    "all",
    "more",
    "most",
    "other",
    "such",
    "only",
    "same",
    "very",
    "here",
    "about",
    "after",
    "before",
    "because",
    "each",
    "both",
    "like",
    "get",
    "got",
    "seem",
    "seems",
    "think",
    "want",
    "way",
    "well",
    "one",
    "two",
    "e",
    "g",
    "eg",
    "ie",
    "etc",
    "http",
    "https",
    "www",
    "com",
    "org",
    "github",
    "issue",
    "ticket",
    "thank",
    "thanks",
    "please",
    "hi",
    "hello",
    "let",
    "lets",
    "know",
    "make",
    "made",
    "see",
    "said",
    "say",
    "use",
    "used",
    "using",
    "currently",
    "now",
    "still",
];

fn is_stop(w: &str) -> bool {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| STOP.iter().copied().collect()).contains(w)
}

/// A light stemmer so plurals and -ing/-ed forms meet: `queries` → `query`, `parsing`,
/// `parsed` and `parse` → `pars`. The same on both sides, so its mistakes cancel out.
fn stem(w: &str) -> String {
    let mut s = w.to_string();
    let n = s.len();
    if s.ends_with("sses") {
        s.truncate(n - 2);
    } else if s.ends_with("ies") && n > 4 {
        s.truncate(n - 3);
        s.push('y');
    } else if s.ends_with('s') && !s.ends_with("ss") && !s.ends_with("us") && !s.ends_with("is") && n > 3 {
        s.truncate(n - 1);
    }
    let n = s.len();
    let cut = if s.ends_with("ing") && n > 5 {
        3
    } else if s.ends_with("ed") && n > 4 && !s.ends_with("eed") {
        2
    } else {
        0
    };
    if cut > 0 && s[..n - cut].bytes().any(|b| b"aeiouy".contains(&b)) {
        s.truncate(n - cut);
        let b = s.as_bytes();
        let m = b.len();
        if m > 2 && b[m - 1] == b[m - 2] && !b"aeiouylsz".contains(&b[m - 1]) {
            s.truncate(m - 1);
        }
    }
    if s.ends_with('e') && s.len() > 3 {
        s.pop();
    }
    s
}

fn fnv(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

/// The parts of an identifier: `parseHTTPDate2` → parse, HTTP, Date2; `bulk_create` → bulk, create.
fn parts(word: &str) -> Vec<&str> {
    let b = word.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..b.len() {
        if b[i] == b'_' {
            if i > start {
                out.push(&word[start..i]);
            }
            start = i + 1;
            continue;
        }
        if i > start {
            let (p, c) = (b[i - 1], b[i]);
            let lower_to_upper = (p.is_ascii_lowercase() || p.is_ascii_digit()) && c.is_ascii_uppercase();
            let acronym_end = p.is_ascii_uppercase()
                && c.is_ascii_uppercase()
                && b.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if lower_to_upper || acronym_end {
                out.push(&word[start..i]);
                start = i;
            }
        }
    }
    if start < b.len() {
        out.push(&word[start..]);
    }
    out
}

/// Every search term in `text`: each word's parts, lowercased and stemmed, and the whole
/// identifier when it has more than one part (`ModelChoiceField` also gives `modelchoicefield`).
/// `f(term, whole)`.
fn each_term(text: &str, mut f: impl FnMut(&str, bool)) {
    each_word(text, |w| {
        let ps = parts(w);
        if ps.len() > 1 {
            let whole: String = w.chars().filter(|c| *c != '_').collect::<String>().to_ascii_lowercase();
            if whole.len() >= 3 {
                f(&stem(&whole), true);
            }
        }
        for p in ps {
            if p.len() < 2 || p.bytes().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let l = p.to_ascii_lowercase();
            if is_stop(&l) {
                continue;
            }
            f(&stem(&l), false);
        }
    });
}

/// Runs of `[A-Za-z0-9_]` with at least one letter.
fn each_word(text: &str, mut f: impl FnMut(&str)) {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphanumeric() || b[i] == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let w = &text[s..i];
            if w.len() >= 2 && w.bytes().any(|c| c.is_ascii_alphabetic()) {
                f(w);
            }
        } else {
            i += 1;
        }
    }
}

fn file_terms(p: &Parsed) -> FileTerms {
    let mut m: HashMap<u32, [u8; FIELDS]> = HashMap::new();
    let mut len = [0u32; FIELDS];
    let mut add = |field: usize, t: &str| {
        let e = m.entry(fnv(t)).or_default();
        e[field] = e[field].saturating_add(1);
        len[field] += 1;
    };
    let stem_path = p.path.rsplit_once('.').map(|(a, _)| a).unwrap_or(&p.path);
    each_term(stem_path, |t, _| add(0, t));
    // Module data (constants, variables) is found by name, but ranks as the file's content: in
    // scripts and config files its names match a question's words by chance.
    for s in p.syms.iter().filter(|s| !matches!(s.kind.as_str(), "const" | "variable")) {
        each_term(&s.name, |t, _| add(1, t));
        if let Some(sig) = &s.sig {
            each_term(sig, |t, _| add(2, t));
        }
        if let Some(doc) = &s.doc {
            each_term(doc, |t, _| add(2, t));
        }
    }
    each_term(&p.content, |t, _| add(3, t));
    let mut terms: Vec<(u32, [u8; FIELDS])> = m.into_iter().collect();
    terms.sort_unstable_by_key(|x| x.0);
    terms.shrink_to_fit();
    FileTerms { terms, len }
}

impl TextIndex {
    fn build(idx: &CodeIndex) -> TextIndex {
        let next = AtomicUsize::new(0);
        let parsed = &idx.parsed;
        let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(parsed.len().max(1));
        std::thread::scope(|sc| {
            for _ in 0..workers {
                sc.spawn(|| {
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        let Some(p) = parsed.get(k) else { break };
                        p.terms.get_or_init(|| file_terms(p));
                    }
                });
            }
        });
        let mut df: HashMap<u32, u32> = HashMap::new();
        let mut total = [0f64; FIELDS];
        for p in parsed {
            let ft = p.terms.get_or_init(|| file_terms(p));
            for &(t, _) in &ft.terms {
                *df.entry(t).or_default() += 1;
            }
            for (f, l) in ft.len.iter().enumerate() {
                total[f] += *l as f64;
            }
        }
        let n = parsed.len().max(1);
        let avg = std::array::from_fn(|f| ((total[f] / n as f64) as f32).max(1.0));
        let mut adj: Vec<Vec<(u32, f32)>> = vec![Vec::new(); parsed.len()];
        for (&(from, to), &w) in &idx.edges {
            let w = (1.0 + w as f32).ln();
            adj[from].push((to as u32, w));
            adj[to].push((from as u32, w));
        }
        TextIndex { df, avg, n, adj }
    }

    fn idf(&self, t: u32) -> f32 {
        let df = self.df.get(&t).copied().unwrap_or(0) as f32;
        let n = self.n as f32;
        (1.0 + (n - df + 0.5) / (df + 0.5)).ln()
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SymbolHit {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub line: usize,
    pub end_line: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileHit {
    pub path: String,
    pub score: f32,
    /// Why the file is here: the words it matched and what the question named.
    pub why: Vec<String>,
    /// Its symbols that match best, best first.
    pub symbols: Vec<SymbolHit>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Explored {
    /// The search terms that weighed most, best first.
    pub terms: Vec<String>,
    pub files: Vec<FileHit>,
    /// The code of the best symbols, verbatim, within the budget.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code: String,
    /// Files the question named that aren't in the index.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_found: Vec<String>,
}

pub struct Options {
    pub limit: usize,
    /// Characters of code to return; 0 for none.
    pub budget: usize,
    /// Rank test files like code (default: after it).
    pub tests: bool,
}

struct QTerm {
    id: u32,
    text: String,
    weight: f32,
}

/// What the question says, read for search.
struct Question {
    terms: Vec<QTerm>,
    /// File paths it mentions (`django/db/models/query.py`, `query.py`).
    paths: Vec<String>,
    /// Dotted names (`django.db.models.query.QuerySet`, `Model.save`), as parts.
    dotted: Vec<Vec<String>>,
    /// Identifiers written as code: backticked, CamelCase, snake_case, or in a code block.
    idents: Vec<String>,
}

const CODE_EXT: &[&str] = &[
    "py", "pyi", "rs", "go", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "cs", "java", "kt", "rb", "php",
    "c", "h", "cc", "cpp", "hpp", "swift",
];

fn looks_like_code(w: &str) -> bool {
    let b = w.as_bytes();
    w.contains('_') && w.len() > 2
        || b.windows(2).any(|p| p[0].is_ascii_lowercase() && p[1].is_ascii_uppercase())
        || (b[0].is_ascii_uppercase()
            && b[1..].iter().any(|c| c.is_ascii_uppercase())
            && b.iter().any(|c| c.is_ascii_lowercase()))
}

/// The question without the parts of an issue template that are the same for every issue and
/// name the wrong code: checklists ("- [x] I have tried `npm run clear`") and the sections for
/// versions, environment, prerequisites, debug output and screenshots.
fn strip_template(text: &str) -> String {
    let heading = |line: &str| -> Option<String> {
        let t = line.trim();
        let h = if t.starts_with('#') {
            t.trim_start_matches('#')
        } else if t.len() > 4 && t.starts_with("**") && t.ends_with("**") {
            &t[2..t.len() - 2]
        } else {
            return None;
        };
        Some(h.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect::<String>().trim().to_lowercase())
    };
    let boilerplate = |h: &str| {
        h.contains("version")
            || h.contains("environment")
            || h.contains("system info")
            || h == "configuration"
            || h == "platform"
            || h.contains("prerequisite")
            || h.contains("contributing guideline")
            || h.contains("code of conduct")
            || h.contains("checklist")
            || h == "validations"
            || h.contains("debug output")
            || h.contains("screenshot")
            || h.contains("would you like to work on")
            || h.starts_with("how are you using")
    };
    let mut out = String::with_capacity(text.len());
    let (mut skip, mut in_block) = (false, false);
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_block = !in_block;
        }
        if !in_block {
            if let Some(h) = heading(line) {
                skip = boilerplate(&h);
            }
        }
        let t = line.trim_start();
        let checkbox = ["- [ ]", "- [x]", "- [X]", "* [ ]", "* [x]", "* [X]"].iter().any(|c| t.starts_with(c));
        if skip || (checkbox && !in_block) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// A stack frame or a compiler location: worth reading as code even inside program output.
fn frame_line(t: &str) -> bool {
    t.starts_with("File \"")
        || t.starts_with("at ")
        || [".py:", ".go:", ".rs:", ".ts:", ".tsx:", ".js:", ".cs:"].iter().any(|e| t.contains(e))
}

fn read_question(text: &str) -> Question {
    let stripped = strip_template(text);
    let text = stripped.as_str();
    // Spans written as code: `backticks`, ``` blocks ```, and indented or traceback lines.
    // A block that is a terminal session or program output reads as prose, but its stack frames
    // are code.
    let mut code = String::new();
    // Text outside fenced blocks, for `inline code`.
    let mut outside = String::new();
    let (mut in_block, mut transcript, mut first) = (false, false, false);
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("```") {
            in_block = !in_block;
            let info = t.trim_start_matches('`').trim().to_ascii_lowercase();
            transcript = in_block
                && matches!(
                    info.as_str(),
                    "console"
                        | "shell-session"
                        | "sh-session"
                        | "text"
                        | "txt"
                        | "log"
                        | "output"
                        | "plaintext"
                        | "terminal"
                );
            first = in_block;
            continue;
        }
        if in_block && first && !t.is_empty() {
            first = false;
            if t.starts_with("$ ") || t.starts_with("% ") || t.starts_with("> ") || t.starts_with("PS ") {
                transcript = true;
            }
        }
        if !in_block {
            outside.push_str(line);
            outside.push('\n');
        }
        if in_block && transcript {
            if frame_line(t) {
                code.push_str(line);
                code.push('\n');
            }
            continue;
        }
        if in_block
            || line.starts_with("    ")
            || line.starts_with('\t')
            || t.starts_with("File \"")
            || t.starts_with(">>>")
        {
            code.push_str(line);
            code.push('\n');
        }
    }
    // Outside fenced blocks only: paired up, a fence's backticks would take in the whole block.
    let mut rest = outside.as_str();
    while let Some(a) = rest.find('`') {
        let after = &rest[a + 1..];
        let Some(b) = after.find('`') else { break };
        code.push_str(&after[..b]);
        code.push('\n');
        rest = &after[b + 1..];
    }

    // term → (weight, mentions, the word as written)
    let mut weights: HashMap<u32, (f32, u32, String)> = HashMap::new();
    let mut add = |t: &str, w: f32, shown: &str| {
        let e = weights.entry(fnv(t)).or_insert((0.0, 0, shown.to_string()));
        e.0 = e.0.max(w);
        e.1 += 1;
    };
    let mut words = |text: &str, code: bool| {
        each_word(text, |w| {
            let codey = code || looks_like_code(w);
            let ps = parts(w);
            if ps.len() > 1 {
                let whole: String = w.chars().filter(|c| *c != '_').collect::<String>().to_ascii_lowercase();
                if whole.len() >= 3 {
                    add(&stem(&whole), if codey { 3.0 } else { 2.0 }, w);
                }
            }
            for p in ps {
                if p.len() < 2 || p.bytes().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let l = p.to_ascii_lowercase();
                if is_stop(&l) {
                    continue;
                }
                add(&stem(&l), if codey { 1.5 } else { 1.0 }, &l);
            }
        })
    };
    words(text, false);
    words(&code, true);
    let terms = weights
        .into_iter()
        .map(|(id, (w, n, text))| QTerm { id, text, weight: w * (1.0 + (n as f32).ln() * 0.5) })
        .collect();

    // Paths, dotted names and identifiers, in order of first mention.
    let mut paths: Vec<String> = Vec::new();
    let mut dotted: Vec<Vec<String>> = Vec::new();
    let mut idents: Vec<String> = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphanumeric() || c == b'_' || c == b'/' || c == b'.' || c == b'-' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'_' | b'/' | b'.' | b'-')) {
                i += 1;
            }
            let tok = text[s..i].trim_matches(|c: char| c == '.' || c == '-' || c == '/');
            if tok.is_empty() {
                continue;
            }
            let ext = tok.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
            if tok.contains('.') && CODE_EXT.contains(&ext) && !tok.contains("..") {
                let p = tok.trim_start_matches("./").to_string();
                if !paths.contains(&p) {
                    paths.push(p);
                }
            } else if !tok.contains('/') && tok.contains('.') {
                let ps: Vec<String> = tok.split('.').filter(|p| !p.is_empty()).map(str::to_string).collect();
                if ps.len() >= 2
                    && ps.iter().all(|p| p.as_bytes()[0].is_ascii_alphabetic() || p.starts_with('_'))
                    && !dotted.contains(&ps)
                {
                    dotted.push(ps);
                }
            }
        } else {
            i += 1;
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    each_word(&code, |w| {
        if w.len() >= 3 && !is_stop(&w.to_ascii_lowercase()) && seen.insert(w.to_string()) {
            idents.push(w.to_string());
        }
    });
    each_word(text, |w| {
        if looks_like_code(w) && seen.insert(w.to_string()) {
            idents.push(w.to_string());
        }
    });
    for d in &dotted {
        for p in d {
            if p.len() >= 3 && seen.insert(p.clone()) {
                idents.push(p.clone());
            }
        }
    }
    Question { terms, paths, dotted, idents }
}

fn bm25(tf: f32, k1: f32) -> f32 {
    tf / (k1 + tf)
}

impl CodeIndex {
    pub(super) fn text_index(&self) -> &TextIndex {
        self.text.get_or_init(|| TextIndex::build(self))
    }

    /// The code that answers a question or an issue, best first. See the module docs.
    pub fn explore(&self, question: &str, opt: &Options) -> Explored {
        let ti = self.text_index();
        let q = read_question(question);
        let qterms: Vec<(u32, f32)> =
            q.terms.iter().map(|t| (t.id, t.weight * ti.idf(t.id))).filter(|x| x.1 > 0.0).collect();
        let mut top_terms: Vec<(f32, &str)> = q
            .terms
            .iter()
            .filter(|t| ti.df.contains_key(&t.id))
            .map(|t| (t.weight * ti.idf(t.id), t.text.as_str()))
            .collect();
        top_terms.sort_by(|a, b| b.0.total_cmp(&a.0));

        // 1. BM25F over every file.
        let nf = self.parsed.len();
        let mut text = vec![0f32; nf];
        for (fi, p) in self.parsed.iter().enumerate() {
            let Some(ft) = p.terms.get() else { continue };
            let norm: [f32; FIELDS] = std::array::from_fn(|f| 1.0 - B[f] + B[f] * ft.len[f] as f32 / ti.avg[f]);
            let mut s = 0.0;
            for &(t, w) in &qterms {
                if let Some(tf) = ft.get(t) {
                    let x: f32 = (0..FIELDS).map(|f| WEIGHT[f] * tf[f] as f32 / norm[f]).sum();
                    s += w * bm25(x, K1);
                }
            }
            text[fi] = s;
        }
        let max_text = text.iter().cloned().fold(0.0, f32::max).max(1e-6);

        // 2. What the question names exactly.
        let mut boost = vec![0f32; nf];
        let mut why: HashMap<usize, Vec<String>> = HashMap::new();
        let mut not_found = Vec::new();
        for p in &q.paths {
            let hits: Vec<usize> = self.files_ending_with(p);
            if hits.is_empty() {
                not_found.push(p.clone());
            }
            let strong = p.contains('/');
            if hits.len() <= 3 || strong {
                for &f in hits.iter().take(5) {
                    boost[f] += if strong { 0.8 } else { 0.5 };
                    why.entry(f).or_default().push(format!("named: {p}"));
                }
            }
        }
        for d in &q.dotted {
            // The longest prefix that is a module file; what follows may be a symbol in it.
            for k in (1..=d.len()).rev() {
                let module = d[..k].join("/");
                let hits: Vec<usize> = [
                    format!("{module}.py"),
                    format!("{module}/__init__.py"),
                    format!("{module}.rs"),
                    format!("{module}/mod.rs"),
                    format!("{module}.go"),
                    format!("{module}.ts"),
                    format!("{module}/index.ts"),
                    format!("{module}.js"),
                ]
                .iter()
                .flat_map(|c| self.files_ending_with(c))
                .collect();
                if hits.is_empty() || (k == 1 && hits.len() > 1) {
                    continue;
                }
                for &f in hits.iter().take(3) {
                    let rest = d.get(k);
                    let defines = rest.is_some_and(|r| self.parsed[f].syms.iter().any(|s| &s.name == r));
                    boost[f] += if defines {
                        0.6
                    } else if k >= 2 {
                        0.4
                    } else {
                        0.2
                    };
                    why.entry(f).or_default().push(format!("module {}", d.join(".")));
                }
                break;
            }
            // `Class.method`: the files defining that method in that class.
            if d.len() >= 2 {
                let (c, m) = (&d[d.len() - 2], &d[d.len() - 1]);
                let defs: Vec<usize> =
                    self.files_with_name(m).map(|s| s.into_iter().map(|x| x as usize).collect()).unwrap_or_default();
                let mut found: Vec<usize> = defs
                    .into_iter()
                    .filter(|&f| {
                        self.parsed.get(f).is_some_and(|p| {
                            p.syms.iter().any(|s| {
                                &s.name == m
                                    && s.container.as_deref().is_some_and(|x| x == c || x.ends_with(&format!(".{c}")))
                            })
                        })
                    })
                    .collect();
                found.sort_unstable();
                found.dedup();
                if !found.is_empty() && found.len() <= 4 {
                    for f in found {
                        boost[f] += 0.5;
                        why.entry(f).or_default().push(format!("defines {c}.{m}"));
                    }
                }
            }
        }
        for (k, name) in q.idents.iter().enumerate().take(40) {
            let defs: HashSet<usize> = self.defining_files(name);
            if defs.is_empty() || defs.len() > 6 {
                continue;
            }
            // Earlier mentions are usually the subject; later ones context.
            let w = 0.35 / (defs.len() as f32).sqrt() * if k < 10 { 1.0 } else { 0.6 };
            for f in defs {
                boost[f] += w;
                let e = why.entry(f).or_default();
                if e.len() < 6 {
                    e.push(format!("defines {name}"));
                }
            }
        }

        // 3. The best symbol in each candidate file.
        let mut score: Vec<f32> = (0..nf).map(|f| text[f] / max_text + boost[f]).collect();
        let mut cand: Vec<usize> = (0..nf).filter(|&f| score[f] > 0.0).collect();
        cand.sort_by(|&a, &b| score[b].total_cmp(&score[a]));
        cand.truncate(300);
        let qmap: HashMap<u32, f32> = qterms.iter().copied().collect();
        let mut best_syms: HashMap<usize, Vec<(f32, usize)>> = HashMap::new();
        let mut max_sym = 1e-6f32;
        for &f in &cand {
            let p = &self.parsed[f];
            let mut syms: Vec<(f32, usize)> = p
                .syms
                .iter()
                .enumerate()
                .filter(|(_, s)| !matches!(s.kind.as_str(), "const" | "variable"))
                .map(|(i, s)| (symbol_score(s, &qmap), i))
                .filter(|x| x.0 > 0.0)
                .collect();
            syms.sort_by(|a, b| b.0.total_cmp(&a.0));
            syms.truncate(5);
            if let Some(b) = syms.first() {
                max_sym = max_sym.max(b.0);
            }
            best_syms.insert(f, syms);
        }
        for &f in &cand {
            if let Some(b) = best_syms.get(&f).and_then(|v| v.first()) {
                score[f] += 0.5 * b.0 / max_sym;
            }
        }

        // 4. A random walk with restart from the best files over the dependency graph.
        cand.sort_by(|&a, &b| score[b].total_cmp(&score[a]));
        let seeds: Vec<usize> = cand.iter().copied().take(20).collect();
        let seed_total: f32 = seeds.iter().map(|&f| score[f]).sum::<f32>().max(1e-6);
        let mut seed = vec![0f32; nf];
        for &f in &seeds {
            seed[f] = score[f] / seed_total;
        }
        let mut r = seed.clone();
        const ALPHA: f32 = 0.3;
        for _ in 0..8 {
            let mut next: Vec<f32> = seed.iter().map(|s| (1.0 - ALPHA) * s).collect();
            for (f, &rf) in r.iter().enumerate() {
                if rf == 0.0 || ti.adj[f].is_empty() {
                    continue;
                }
                let total: f32 = ti.adj[f].iter().map(|x| x.1).sum();
                for &(g, w) in &ti.adj[f] {
                    next[g as usize] += ALPHA * rf * w / total;
                }
            }
            r = next;
        }
        let max_r = r.iter().cloned().fold(0.0, f32::max).max(1e-9);
        for (f, rf) in r.iter().enumerate() {
            if *rf > 0.0 && seed[f] == 0.0 {
                let add = 0.3 * rf / max_r;
                if add > 0.02 {
                    score[f] += add;
                    why.entry(f).or_default().push("uses or is used by a match".into());
                }
            } else {
                score[f] += 0.3 * rf / max_r;
            }
        }

        // 5. Tests after code, unless asked for; demos, examples and benchmarks too, unless the
        // question is about them.
        let tests_asked = opt.tests;
        let asides_asked = q.terms.iter().any(|t| {
            ["demo", "example", "sample", "playground", "bench", "stories", "storybook"]
                .iter()
                .any(|w| t.text.starts_with(w))
        });
        let mut order: Vec<usize> = (0..nf).filter(|&f| score[f] > 0.0).collect();
        for &f in &order {
            if (!tests_asked && is_test_path(&self.parsed[f].path))
                || (!asides_asked && is_aside_path(&self.parsed[f].path))
            {
                score[f] *= 0.35;
            }
        }
        order.sort_by(|&a, &b| score[b].total_cmp(&score[a]).then(a.cmp(&b)));
        order.truncate(opt.limit);

        let mut files = Vec::with_capacity(order.len());
        for &f in &order {
            let p = &self.parsed[f];
            let ft = p.terms.get();
            let mut matched: Vec<(f32, &str)> = q
                .terms
                .iter()
                .filter(|t| ft.is_some_and(|ft| ft.get(t.id).is_some()))
                .map(|t| (t.weight * ti.idf(t.id), t.text.as_str()))
                .collect();
            matched.sort_by(|a, b| b.0.total_cmp(&a.0));
            let mut reasons: Vec<String> = why.remove(&f).unwrap_or_default();
            reasons.dedup();
            if !matched.is_empty() {
                reasons.push(format!("words: {}", matched.iter().take(6).map(|x| x.1).collect::<Vec<_>>().join(", ")));
            }
            let syms = match best_syms.get(&f) {
                Some(v) if !v.is_empty() => v.iter().map(|&(_, i)| hit(&p.syms[i])).collect(),
                _ => Vec::new(),
            };
            files.push(FileHit {
                path: p.path.clone(),
                score: (score[f] * 1000.0).round() / 1000.0,
                why: reasons,
                symbols: syms,
            });
        }
        let code = if opt.budget > 0 { self.code_for(&files, opt.budget) } else { String::new() };
        Explored { terms: top_terms.iter().take(12).map(|x| x.1.to_string()).collect(), files, code, not_found }
    }

    /// Files whose path is `p` or ends with `/p`.
    fn files_ending_with(&self, p: &str) -> Vec<usize> {
        let p = p.trim_start_matches('/');
        if let Some(&f) = self.by_path.get(p) {
            return vec![f];
        }
        let suffix = format!("/{p}");
        // A path from another machine (a traceback): match its tail.
        let mut out: Vec<usize> =
            self.parsed.iter().enumerate().filter(|(_, x)| x.path.ends_with(&suffix)).map(|(i, _)| i).collect();
        if out.is_empty() && p.contains('/') {
            let segs: Vec<&str> = p.split('/').collect();
            for k in 1..segs.len().saturating_sub(1) {
                let tail = segs[k..].join("/");
                out = self
                    .parsed
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.path == tail || x.path.ends_with(&format!("/{tail}")))
                    .map(|(i, _)| i)
                    .collect();
                if !out.is_empty() {
                    break;
                }
            }
        }
        out
    }

    /// Files defining `name`, not counting plain module variables: in scripts and config files
    /// (`release = …` in a docs `conf.py`) they match a question's words by chance.
    fn defining_files(&self, name: &str) -> HashSet<usize> {
        let mut out = HashSet::new();
        if let Some(files) = self.files_with_name(name) {
            for f in files {
                if self
                    .parsed
                    .get(f as usize)
                    .is_some_and(|p| p.syms.iter().any(|s| s.name == name && s.kind != "variable"))
                {
                    out.insert(f as usize);
                }
            }
        }
        out
    }

    /// The best symbols' code, verbatim, in result order, until `budget` characters.
    fn code_for(&self, files: &[FileHit], budget: usize) -> String {
        let mut out = String::new();
        for f in files {
            let Some(&fi) = self.by_path.get(&f.path) else { continue };
            let p = &self.parsed[fi];
            let lines: Vec<&str> = p.content.lines().collect();
            for s in f.symbols.iter().take(2) {
                let end = s.end_line.min(s.line + 59).min(lines.len());
                if s.line == 0 || s.line > end {
                    continue;
                }
                let body = lines[s.line - 1..end].join("\n");
                let more =
                    if end < s.end_line { format!("\n… {} more lines", s.end_line - end) } else { String::new() };
                let piece = format!("── {}:{}-{} {}\n{body}{more}\n\n", f.path, s.line, s.end_line, s.name);
                if out.len() + piece.len() > budget {
                    return out;
                }
                out.push_str(&piece);
            }
        }
        out
    }
}

fn hit(s: &Symbol) -> SymbolHit {
    SymbolHit {
        id: s.id.clone(),
        name: s.name.clone(),
        kind: s.kind.clone(),
        line: s.line,
        end_line: s.end_line,
        container: s.container.clone(),
        sig: s.sig.clone(),
    }
}

/// How well a symbol's name, container, declaration and doc line match the question.
fn symbol_score(s: &Symbol, q: &HashMap<u32, f32>) -> f32 {
    let mut tf: HashMap<u32, f32> = HashMap::new();
    let mut len = 0.0;
    let mut add = |text: &str, w: f32| {
        each_term(text, |t, _| {
            let id = fnv(t);
            if q.contains_key(&id) {
                *tf.entry(id).or_default() += w;
            }
            len += w;
        });
    };
    add(&s.name, 3.0);
    if let Some(c) = &s.container {
        add(c, 1.0);
    }
    if let Some(sig) = &s.sig {
        add(sig, 1.0);
    }
    if let Some(d) = &s.doc {
        add(d, 1.0);
    }
    let norm = 0.5 + 0.5 * len / 12.0;
    tf.iter().map(|(t, &x)| q[t] * bm25(x / norm, K1)).sum()
}

pub(super) type TermsCell = OnceLock<FileTerms>;

/// Code beside the product: demos, examples, samples, playgrounds, benchmarks, stories.
fn is_aside_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    lower.split('/').rev().skip(1).any(|seg| {
        matches!(
            seg,
            "demo"
                | "demos"
                | "example"
                | "examples"
                | "sample"
                | "samples"
                | "playground"
                | "playgrounds"
                | "benchmark"
                | "benchmarks"
                | "bench"
                | "benches"
                | "stories"
                | "storybook"
        )
    }) || file.contains(".stories.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_output_is_prose_but_its_frames_are_code() {
        let q = read_question(
            "Apply fails\n```\n% terraform apply\nnull_resource.main: Destroying...\n  at internal/terraform/eval.go:42\n```\n```go\nfunc removedBlock() {}\n```\n",
        );
        let w = |t: &str| q.terms.iter().find(|x| x.text.eq_ignore_ascii_case(t)).map(|x| x.weight).unwrap_or(0.0);
        assert!(w("destroying") > 0.0 && w("destroying") < 1.5, "output words count as prose: {}", w("destroying"));
        assert!(w("removedblock") >= 3.0, "a go block is code");
        assert!(q.paths.iter().any(|p| p.ends_with("eval.go")), "{:?}", q.paths);
    }

    #[test]
    fn strips_issue_template_boilerplate() {
        let issue = "### Prerequisites\n- [X] I have tried the `npm run clear` command.\n### Description\nImages next to `file.md` break.\n```\n### not a heading in code\n```\n### Configuration\n| version | 0.93.1 |\n### Terraform Configuration Files\nremoved { from = x }\n";
        let s = strip_template(issue);
        assert!(!s.contains("npm run clear") && !s.contains("0.93.1"), "{s}");
        assert!(
            s.contains("Images next to") && s.contains("not a heading in code") && s.contains("removed { from"),
            "{s}"
        );
    }

    #[test]
    fn asides_are_demos_examples_and_benchmarks() {
        assert!(
            is_aside_path("demo/people/profile.tsx")
                && is_aside_path("examples/misc/plot.py")
                && is_aside_path("benches/sync.rs")
                && is_aside_path("src/Button.stories.tsx")
        );
        assert!(
            !is_aside_path("src/diff/index.js")
                && !is_aside_path("examples.py")
                && !is_aside_path("src/sample_weight.py")
        );
    }

    #[test]
    fn splits_identifiers() {
        assert_eq!(parts("parseHTTPDate2"), vec!["parse", "HTTP", "Date2"]);
        assert_eq!(parts("bulk_create"), vec!["bulk", "create"]);
        assert_eq!(parts("__init__"), vec!["init"]);
        assert_eq!(parts("QuerySet"), vec!["Query", "Set"]);
    }

    #[test]
    fn stems_forms_together() {
        assert_eq!(stem("queries"), "query");
        assert_eq!(stem("parsing"), stem("parse"));
        assert_eq!(stem("parsed"), stem("parse"));
        assert_eq!(stem("migrations"), stem("migration"));
        assert_eq!(stem("running"), "run");
        assert_eq!(stem("class"), "class");
        assert_eq!(stem("status"), "status");
    }

    #[test]
    fn reads_a_question() {
        let q = read_question(
            "`QuerySet.bulk_create()` ignores batch_size.\n\nTraceback:\n  File \"/usr/lib/python3/site-packages/django/db/models/query.py\", line 12, in bulk_create\n",
        );
        assert!(q.paths.iter().any(|p| p.ends_with("django/db/models/query.py")), "{:?}", q.paths);
        assert!(q.dotted.iter().any(|d| d == &["QuerySet", "bulk_create"]), "{:?}", q.dotted);
        assert!(q.idents.iter().any(|i| i == "bulk_create"));
        assert!(
            q.terms.iter().any(|t| t.text == "QuerySet"),
            "{:?}",
            q.terms.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
    }

    #[test]
    fn finds_the_file_for_an_issue() {
        let t = std::env::temp_dir().join(format!("gm-explore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("app/db")).unwrap();
        std::fs::create_dir_all(t.join("app/web")).unwrap();
        std::fs::create_dir_all(t.join("tests")).unwrap();
        std::fs::write(
            t.join("app/db/query.py"),
            "class QuerySet:\n    def bulk_create(self, objs, batch_size=None):\n        \"\"\"Insert many rows at once.\"\"\"\n        return self._batched_insert(objs, batch_size)\n",
        )
        .unwrap();
        std::fs::write(
            t.join("app/web/views.py"),
            "from app.db.query import QuerySet\n\ndef index(request):\n    return render(request, 'index.html')\n",
        )
        .unwrap();
        std::fs::write(
            t.join("app/web/forms.py"),
            "class Form:\n    def clean(self):\n        return self.cleaned_data\n",
        )
        .unwrap();
        std::fs::write(t.join("tests/test_query.py"), "from app.db.query import QuerySet\n\ndef test_bulk_create_batch_size():\n    QuerySet().bulk_create([], batch_size=2)\n").unwrap();
        let idx = CodeIndex::build(&t).unwrap();
        let r = idx.explore(
            "bulk_create ignores the batch size when inserting rows",
            &Options { limit: 5, budget: 2000, tests: false },
        );
        assert_eq!(r.files[0].path, "app/db/query.py", "{:#?}", r.files);
        assert_eq!(r.files[0].symbols[0].name, "bulk_create");
        assert!(r.code.contains("def bulk_create"), "{}", r.code);
        let test_rank = r.files.iter().position(|f| f.path == "tests/test_query.py");
        assert!(test_rank.is_none_or(|k| k > 0));
        // A path from a traceback on another machine still finds the file.
        let r = idx.explore(
            "Crash in /home/x/venv/lib/site-packages/app/db/query.py line 4",
            &Options { limit: 3, budget: 0, tests: false },
        );
        assert_eq!(r.files[0].path, "app/db/query.py");
        assert!(r.files[0].why.iter().any(|w| w.starts_with("named:")), "{:?}", r.files[0].why);
        let _ = std::fs::remove_dir_all(&t);
    }
}
