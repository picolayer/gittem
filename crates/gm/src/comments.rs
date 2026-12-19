//! Comments analysis over the code index.
//!
//! Comments are context too: agents read them as truth. This finds the ones that need a human:
//! work markers (TODO/FIXME/HACK), placeholders an agent left instead of code ("... rest of the
//! code unchanged"), commented-out code, lint and type-check suppressions, comments that name
//! functions or types no longer in the code, and public code with no doc comment.
//!
//! A small lexer per language family finds comments without being fooled by strings; it reads the
//! contents the index already holds, so no file is read twice.

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;
use std::time::Instant;

use regex::Regex;
use serde::Serialize;

use crate::index::{CodeIndex, Lang, is_test_path};

const MAX_ITEMS: usize = 400;

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub path: String,
    pub line: usize,
    pub text: String,
    pub test: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Marker {
    /// TODO | FIXME | HACK | XXX | BUG | DEPRECATED | OPTIMIZE
    pub kind: String,
    pub path: String,
    pub line: usize,
    pub text: String,
    /// `TODO(alice)` / `TODO @alice`.
    pub owner: Option<String>,
    /// `#123`, `GH-123`, `ABC-123`.
    pub issue: Option<String>,
    pub test: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Block {
    pub path: String,
    pub line: usize,
    pub end_line: usize,
    pub lines: usize,
    pub preview: Vec<String>,
    pub test: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Suppression {
    /// eslint-disable, @ts-ignore, noqa, type: ignore, nolint, #[allow], pragma warning disable, ...
    pub kind: String,
    pub path: String,
    pub line: usize,
    /// The rules it switches off, when it names them.
    pub rules: Vec<String>,
    pub text: String,
    pub test: bool,
    /// Why it switches nothing off: the project's own checker for this file doesn't read it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inert: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct KindCount {
    pub kind: String,
    pub count: usize,
    /// How many of them the project's checker doesn't read.
    pub inert: usize,
    /// Most-suppressed rules of this kind.
    pub rules: Vec<(String, usize)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Undocumented {
    pub name: String,
    pub kind: String,
    pub path: String,
    pub line: usize,
    /// Files that use the name: the most used undocumented code comes first.
    pub used_by: usize,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DirStats {
    pub dir: String,
    pub files: usize,
    pub code_lines: usize,
    pub comment_lines: usize,
    pub markers: usize,
    pub commented_out: usize,
    pub suppressions: usize,
    pub placeholders: usize,
    pub public: usize,
    pub documented: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CommentsReport {
    /// The folder or file the report covers ("" for the whole project).
    pub path: String,
    pub files: usize,
    pub code_lines: usize,
    pub comment_lines: usize,
    pub doc_lines: usize,
    pub markers: Vec<Marker>,
    pub marker_counts: BTreeMap<String, usize>,
    pub placeholders: Vec<Item>,
    pub commented_out: Vec<Block>,
    pub commented_out_lines: usize,
    pub commented_out_total: usize,
    pub suppressions: Vec<Suppression>,
    pub suppression_counts: Vec<KindCount>,
    pub suppressions_total: usize,
    /// Suppressions the project's own checkers don't read.
    pub suppressions_inert: usize,
    /// The checkers suppressions were judged against, e.g. "python typecheck: ty".
    pub checkers: Vec<String>,
    pub stale_refs: Vec<Item>,
    pub stale_refs_total: usize,
    pub public: usize,
    pub documented: usize,
    pub undocumented: Vec<Undocumented>,
    pub dirs: Vec<DirStats>,
    /// Same totals, test files left out.
    pub without_tests: Totals,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Totals {
    pub files: usize,
    pub code_lines: usize,
    pub comment_lines: usize,
    pub markers: usize,
    pub placeholders: usize,
    pub commented_out: usize,
    pub suppressions: usize,
    pub suppressions_inert: usize,
    pub stale_refs: usize,
    pub public: usize,
    pub documented: usize,
}

// ---------------------------------------------------------------------------------------------
// Lexing

#[derive(Debug, Clone)]
struct Comment {
    line: usize,
    end_line: usize,
    text: String,
    doc: bool,
    /// Line comment (`//`, `#`), as opposed to a block.
    line_style: bool,
    /// Code precedes it on its first line.
    trailing: bool,
}

struct Lexed {
    comments: Vec<Comment>,
    code_lines: usize,
    comment_lines: usize,
    doc_lines: usize,
}

fn lex(src: &str, lang: Lang) -> Lexed {
    let b = src.as_bytes();
    let n = b.len();
    let py = lang == Lang::Python;
    let mut comments = Vec::new();
    let mut code_line = vec![false; src.lines().count() + 2];
    let mut comment_line = vec![false; code_line.len()];
    let mut doc_line = vec![false; code_line.len()];
    let last = code_line.len() - 1;
    let mut i = 0;
    let mut line = 1;
    let mut line_has_code = false;
    // Python: last significant char before a string, to tell docstrings from expressions.
    let mut prev_sig = b':';
    let mark = |v: &mut Vec<bool>, a: usize, z: usize| {
        for l in a..=z.min(v.len() - 1) {
            v[l] = true;
        }
    };
    while i < n {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            line_has_code = false;
            i += 1;
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\r' {
            i += 1;
            continue;
        }
        // Line comments.
        let line_start = (!py && c == b'/' && i + 1 < n && b[i + 1] == b'/') || (py && c == b'#');
        if line_start {
            let start = i;
            while i < n && b[i] != b'\n' {
                i += 1;
            }
            let raw = &src[start..i];
            let doc = !py && (raw.starts_with("///") && !raw.starts_with("////") || raw.starts_with("//!"));
            let text = raw.trim_start_matches(['/', '!', '#']).trim().to_string();
            comments.push(Comment { line, end_line: line, text, doc, line_style: true, trailing: line_has_code });
            comment_line[line.min(last)] = true;
            if doc {
                doc_line[line.min(last)] = true;
            }
            continue;
        }
        // Block comments.
        if !py && c == b'/' && i + 1 < n && b[i + 1] == b'*' {
            let start = i;
            let l0 = line;
            i += 2;
            while i + 1 < n && !(b[i] == b'*' && b[i + 1] == b'/') {
                if b[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            i = (i + 2).min(n);
            let raw = &src[start..i];
            let doc = raw.starts_with("/**") && !raw.starts_with("/**/") || raw.starts_with("/*!");
            let text = raw
                .trim_start_matches("/**")
                .trim_start_matches("/*!")
                .trim_start_matches("/*")
                .trim_end_matches("*/")
                .lines()
                .map(|l| l.trim().trim_start_matches('*').trim())
                .collect::<Vec<_>>()
                .join("\n");
            comments.push(Comment {
                line: l0,
                end_line: line,
                text: text.trim().to_string(),
                doc,
                line_style: false,
                trailing: line_has_code,
            });
            mark(&mut comment_line, l0, line);
            if doc {
                mark(&mut doc_line, l0, line);
            }
            continue;
        }
        // Strings.
        if py && (c == b'"' || c == b'\'') && i + 2 < n && b[i + 1] == c && b[i + 2] == c {
            let q = c;
            let l0 = line;
            let start = i + 3;
            i += 3;
            while i + 2 < n && !(b[i] == q && b[i + 1] == q && b[i + 2] == q) {
                if b[i] == b'\\' {
                    i += 1;
                } else if b[i] == b'\n' {
                    line += 1;
                }
                i += 1;
            }
            let body = &src[start.min(n)..i.min(n)];
            i = (i + 3).min(n);
            // A docstring: a string statement right after a `def`/`class` line or at module start.
            if !line_has_code && (prev_sig == b':' || l0 == 1) {
                comments.push(Comment {
                    line: l0,
                    end_line: line,
                    text: body.trim().to_string(),
                    doc: true,
                    line_style: false,
                    trailing: false,
                });
                mark(&mut comment_line, l0, line);
                mark(&mut doc_line, l0, line);
            } else {
                mark(&mut code_line, l0, line);
                line_has_code = true;
            }
            prev_sig = b'"';
            continue;
        }
        let raw_go = c == b'`' && matches!(lang, Lang::Go | Lang::TypeScript | Lang::Tsx | Lang::JavaScript);
        let rust_raw = lang == Lang::Rust
            && c == b'r'
            && i + 1 < n
            && (b[i + 1] == b'"' || b[i + 1] == b'#')
            && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'));
        if rust_raw {
            let mut j = i + 1;
            let mut hashes = 0;
            while j < n && b[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < n && b[j] == b'"' {
                let l0 = line;
                j += 1;
                loop {
                    if j >= n {
                        break;
                    }
                    if b[j] == b'\n' {
                        line += 1;
                    }
                    if b[j] == b'"' && (0..hashes).all(|k| j + 1 + k < n && b[j + 1 + k] == b'#') {
                        j += 1 + hashes;
                        break;
                    }
                    j += 1;
                }
                mark(&mut code_line, l0, line);
                line_has_code = true;
                i = j;
                continue;
            }
        }
        if c == b'"'
            || raw_go
            || (c == b'\'' && lang != Lang::Rust)
            || (c == b'\'' && lang == Lang::Rust && i + 2 < n && (b[i + 2] == b'\'' || b[i + 1] == b'\\'))
        {
            let q = c;
            let l0 = line;
            let verbatim = lang == Lang::CSharp && i > 0 && b[i - 1] == b'@';
            i += 1;
            while i < n && b[i] != q {
                if b[i] == b'\\' && !raw_go && !verbatim {
                    i += 1;
                } else if b[i] == b'\n' {
                    if !(raw_go || verbatim || py) {
                        break;
                    }
                    line += 1;
                }
                i += 1;
            }
            i = (i + 1).min(n);
            mark(&mut code_line, l0, line);
            line_has_code = true;
            prev_sig = b'"';
            continue;
        }
        code_line[line.min(last)] = true;
        line_has_code = true;
        prev_sig = c;
        i += 1;
    }
    let code_lines = code_line.iter().filter(|x| **x).count();
    let comment_lines = comment_line.iter().zip(&code_line).filter(|(c, k)| **c && !**k).count();
    let doc_lines = doc_line.iter().filter(|x| **x).count();
    Lexed { comments, code_lines, comment_lines, doc_lines }
}

// ---------------------------------------------------------------------------------------------
// Classifying comments

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

fn marker(text: &str) -> Option<(String, String, Option<String>, Option<String>)> {
    static M: OnceLock<Regex> = OnceLock::new();
    static ISSUE: OnceLock<Regex> = OnceLock::new();
    let c = re(
        &M,
        r"^(?:@)?(TODO|FIXME|HACK|XXX|BUG|DEPRECATED|OPTIMIZE)\b(?:\(([^)]{1,40})\))?(?:\s*@([\w.-]+))?[\s:,-]*(.*)",
    )
    .captures(text)?;
    let rest = c.get(4).map(|m| m.as_str().trim()).unwrap_or("");
    let owner = c
        .get(2)
        .or(c.get(3))
        .map(|m| m.as_str().trim().trim_start_matches('@').to_string())
        .filter(|o| !o.is_empty() && !o.chars().all(|ch| ch.is_ascii_digit() || ch == '#'));
    let issue = re(&ISSUE, r"(#\d{1,7}\b|\b[A-Z][A-Z0-9]{1,9}-\d{1,7}\b|https?://\S+/(?:issues|pull)/\d+)")
        .find(text)
        .map(|m| m.as_str().to_string());
    Some((c[1].to_string(), rest.chars().take(200).collect(), owner, issue))
}

/// Text an agent writes in place of code it didn't produce. The whole comment has to be the
/// placeholder: prose that mentions "the rest of the file" isn't one.
fn is_placeholder(text: &str) -> bool {
    static P: OnceLock<Regex> = OnceLock::new();
    let t = text.trim().trim_end_matches(['.', '…', ' ']).trim();
    re(
        &P,
        r"(?ix)^(?:todo:?\s*)?(?:
            (?:the\s+)?(?:rest|remainder)\s+of\s+(?:the\s+)?(?:code|file|implementation|function|method|class|logic|component|props|fields|methods|cases)(?:\s+(?:is\s+)?(?:unchanged|remains?(?:\s+(?:the\s+same|unchanged))?|stays?(?:\s+the\s+same)?|here|goes\s+here|as\s+before|omitted))?
          | (?:\.\.\.|…)?\s*(?:existing|previous|unchanged|same|other)\s+(?:code|implementation|logic|methods|imports|fields|props|cases)(?:\s+(?:here|remains?(?:\s+unchanged)?|unchanged|stays|as\s+before))?
          | (?:\.\.\.|…)\s*(?:existing|rest|unchanged|same|previous)\b.{0,40}
          | (?:your|add|insert|put)\s+(?:\w+\s+)?(?:code|logic|implementation)\s+here
          | implementation\s+goes\s+here
          | implement(?:\s+(?:me|this))?(?:\s+later)?
          | (?:currently\s+)?not\s+(?:yet\s+)?implemented(?:\s+yet)?
          | (?:placeholder|stub(?:bed)?)\s+(?:implementation|logic|code|for\s+now)
        )$",
    )
    .is_match(t)
}

/// Whether a comment line reads like code rather than prose.
fn looks_like_code(t: &str, lang: Lang) -> bool {
    static KW: OnceLock<Regex> = OnceLock::new();
    static ASSIGN: OnceLock<Regex> = OnceLock::new();
    static CALL: OnceLock<Regex> = OnceLock::new();
    let t = t.trim();
    if t.is_empty() || t.len() < 3 {
        return false;
    }
    if t.starts_with("http") || t.ends_with('.') && !t.ends_with("..") && t.contains(' ') && !t.contains('(') {
        return false;
    }
    let ends = t.ends_with(';')
        || t.ends_with('{')
        || t.ends_with('}')
        || t.ends_with("};")
        || t.ends_with("})")
        || t.ends_with(");")
        || (lang == Lang::Python && t.ends_with(':') && !t.contains(". "));
    if ends && !t.starts_with("e.g") {
        return true;
    }
    if re(&KW, r"^(?:if\s*\(|for\s*\(|for \w+ in |while\s*[\(\w]|return\b|import |from [\w.]+ import |def \w+\(|class \w+[\(:{ ]|const \w+\s*=|let (?:mut )?\w+\s*=|var \w+\s*=|fn \w+\(|pub (?:fn|struct|enum)|func \w+\(|print\(|console\.\w+\(|await \w|self\.\w+|this\.\w+|elif |else:|try:|except\b|raise \w|assert[\s(]|\}\s*else|@\w+\(|#\[)").is_match(t) {
        return true;
    }
    if re(&ASSIGN, r"^[A-Za-z_][\w.\[\]'\x22]*\s*(?:[+\-*/]?=|:=)\s*\S").is_match(t)
        && !t.contains(" is ")
        && t.split_whitespace().count() <= 12
    {
        return true;
    }
    re(&CALL, r"^[A-Za-z_][\w.]*\([^)]*\)[;,]?$").is_match(t)
}

fn suppression(raw_line: &str, comment: Option<&str>) -> Option<(String, Vec<String>)> {
    static ESLINT: OnceLock<Regex> = OnceLock::new();
    static NOQA: OnceLock<Regex> = OnceLock::new();
    static TYPEIGN: OnceLock<Regex> = OnceLock::new();
    static PYLINT: OnceLock<Regex> = OnceLock::new();
    static ALLOW: OnceLock<Regex> = OnceLock::new();
    static PRAGMA: OnceLock<Regex> = OnceLock::new();
    static NOLINT: OnceLock<Regex> = OnceLock::new();
    let split = |s: &str| {
        s.split([',', ' '])
            .map(|x| x.trim())
            .filter(|x| !x.is_empty() && !x.starts_with("--"))
            .map(String::from)
            .take(8)
            .collect::<Vec<_>>()
    };
    // Attributes and pragmas live outside comments.
    let t = raw_line.trim_start();
    if let Some(c) = re(&ALLOW, r"^#!?\[allow\(([^)]*)\)\]").captures(t) {
        return Some(("#[allow]".into(), split(&c[1])));
    }
    if let Some(c) = re(&PRAGMA, r"^#pragma warning disable\s*(.*)").captures(t) {
        return Some(("#pragma warning disable".into(), split(c[1].split("//").next().unwrap_or(""))));
    }
    let c = comment?;
    if let Some(m) = re(&ESLINT, r"^eslint-disable(?:-next-line|-line)?\b\s*([^*]*)").captures(c) {
        return Some(("eslint-disable".into(), split(m[1].split("--").next().unwrap_or(""))));
    }
    for (pat, kind) in [
        ("@ts-ignore", "@ts-ignore"),
        ("@ts-expect-error", "@ts-expect-error"),
        ("@ts-nocheck", "@ts-nocheck"),
        ("biome-ignore", "biome-ignore"),
        ("istanbul ignore", "istanbul ignore"),
        ("c8 ignore", "c8 ignore"),
        ("prettier-ignore", "prettier-ignore"),
        ("ReSharper disable", "ReSharper disable"),
    ] {
        if let Some(rest) = c.strip_prefix(pat) {
            let rest = rest.trim();
            let rules = if kind == "biome-ignore" || kind == "ReSharper disable" {
                split(rest.split(':').next().unwrap_or(""))
            } else {
                vec![]
            };
            return Some((kind.into(), rules));
        }
    }
    if let Some(m) = re(&TYPEIGN, r"\btype:\s*ignore(?:\[([^\]]*)\])?").captures(c) {
        return Some(("type: ignore".into(), m.get(1).map(|x| split(x.as_str())).unwrap_or_default()));
    }
    if let Some(m) = re(&NOQA, r"(?i)\bnoqa\b(?::\s*([\w, ]+))?").captures(c) {
        return Some(("noqa".into(), m.get(1).map(|x| split(x.as_str())).unwrap_or_default()));
    }
    if let Some(m) = re(&PYLINT, r"\b(pylint|pyright|mypy|ty):\s*(?:disable=|ignore\[?)([\w,\- ]*)").captures(c) {
        return Some((format!("{}: ignore", &m[1]), split(&m[2])));
    }
    if c.starts_with("nosec") || c.starts_with("#nosec") {
        return Some(("nosec".into(), vec![]));
    }
    if c.starts_with("pragma: no cover") {
        return Some(("pragma: no cover".into(), vec![]));
    }
    if let Some(m) = re(&NOLINT, r"^nolint(?::([\w,]+))?").captures(c) {
        return Some(("nolint".into(), m.get(1).map(|x| split(x.as_str())).unwrap_or_default()));
    }
    None
}

/// Names a comment refers to as code: `name()`, `Type.method()`, `{@link Name}`,
/// `<see cref="Name"/>`. Backticked type names alone are left out: comments name library and
/// hypothetical types as often as the project's own.
fn referenced_names(text: &str) -> Vec<String> {
    static TICK: OnceLock<Regex> = OnceLock::new();
    static CALL: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    for c in re(&TICK, r"`([^`\n]{3,80})`").captures_iter(text) {
        let s = c[1].trim();
        if let Some(m) = re(&CALL, r"^(?:[A-Za-z_][A-Za-z0-9_]*(?:\.|::))*([A-Za-z_][A-Za-z0-9_]{3,})\(\)$").captures(s)
        {
            out.push(m[1].to_string());
        }
    }
    for c in re(&LINK, r#"(?:\{@link\s+|<see cref=")([A-Za-z_][\w.#]*)"#).captures_iter(text) {
        if let Some(last) = c[1].rsplit(['.', '#']).next().filter(|s| s.len() > 3) {
            out.push(last.to_string());
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------

fn is_public(lang: Lang, sym_line: &str, name: &str, container: bool) -> bool {
    let t = sym_line.trim_start();
    match lang {
        Lang::Rust => t.starts_with("pub "),
        Lang::Go => name.chars().next().is_some_and(|c| c.is_ascii_uppercase()),
        Lang::Python => !name.starts_with('_'),
        Lang::TypeScript | Lang::Tsx | Lang::JavaScript => {
            t.starts_with("export ") || container && !t.starts_with("private ") && !t.starts_with('#')
        }
        Lang::CSharp => t.contains("public ") || t.contains("protected "),
    }
}

fn dir_of(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.len() {
        0 | 1 => ".".into(),
        2 => parts[0].into(),
        _ => format!("{}/{}", parts[0], parts[1]),
    }
}

struct FileResult {
    path: String,
    test: bool,
    lexed_code: usize,
    lexed_comment: usize,
    lexed_doc: usize,
    markers: Vec<Marker>,
    placeholders: Vec<Item>,
    blocks: Vec<Block>,
    suppressions: Vec<Suppression>,
    stale: Vec<Item>,
    public: usize,
    documented: usize,
    undocumented: Vec<Undocumented>,
}

fn analyze_file(idx: &CodeIndex, fi: usize) -> FileResult {
    let f = &idx.files[fi];
    let test = is_test_path(&f.path);
    let src: &str = &f.content;
    let lx = lex(src, f.lang);
    let lines: Vec<&str> = src.lines().collect();
    let mut r = FileResult {
        path: f.path.clone(),
        test,
        lexed_code: lx.code_lines,
        lexed_comment: lx.comment_lines,
        lexed_doc: lx.doc_lines,
        markers: vec![],
        placeholders: vec![],
        blocks: vec![],
        suppressions: vec![],
        stale: vec![],
        public: 0,
        documented: 0,
        undocumented: vec![],
    };
    let item =
        |line: usize, text: &str| Item { path: f.path.clone(), line, text: text.chars().take(220).collect(), test };

    // Per comment: markers, placeholders, suppressions, stale names.
    let mut comment_on: HashMap<usize, &str> = HashMap::new();
    for c in &lx.comments {
        let first = c.text.lines().next().unwrap_or("");
        comment_on.insert(c.line, first);
        for (k, l) in c.text.lines().enumerate() {
            let l = l.trim();
            if let Some((kind, text, owner, issue)) = marker(l) {
                r.markers.push(Marker {
                    kind,
                    path: f.path.clone(),
                    line: c.line + if c.line_style { 0 } else { k },
                    text,
                    owner,
                    issue,
                    test,
                });
            }
        }
        // Only a comment that is the placeholder, not prose that mentions "the rest of the file".
        if !c.doc && c.text.lines().count() <= 2 && c.text.len() <= 90 && is_placeholder(&c.text) {
            r.placeholders.push(item(c.line, &c.text));
        }
        for name in referenced_names(&c.text) {
            // In the file's own naming style: SQL, PromQL or another language's API named in a
            // comment isn't this code.
            let style_ok = match f.lang {
                Lang::Python | Lang::Rust => {
                    !name.chars().any(|c| c.is_ascii_uppercase())
                        || name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) && !name.contains('_')
                }
                _ => !name.contains('_') || name.starts_with('_'),
            } && !name.chars().all(|c| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit());
            if style_ok && !idx.knows_identifier(&name) {
                r.stale.push(item(c.line, &format!("`{name}` · {}", c.text.lines().next().unwrap_or(""))));
            }
        }
    }
    // Suppressions: attribute/pragma lines, and comment text.
    for (i, raw) in lines.iter().enumerate() {
        let ln = i + 1;
        if let Some((kind, rules)) = suppression(raw, comment_on.get(&ln).copied()) {
            r.suppressions.push(Suppression {
                kind,
                path: f.path.clone(),
                line: ln,
                rules,
                text: raw.trim().chars().take(160).collect(),
                test,
                inert: None,
            });
        }
    }
    // Commented-out code: runs of consecutive line comments that read as code.
    let line_comments: Vec<&Comment> = lx.comments.iter().filter(|c| c.line_style && !c.doc && !c.trailing).collect();
    let mut i = 0;
    while i < line_comments.len() {
        let mut j = i;
        while j + 1 < line_comments.len() && line_comments[j + 1].line == line_comments[j].line + 1 {
            j += 1;
        }
        let run = &line_comments[i..=j];
        let nonblank: Vec<&&Comment> = run.iter().filter(|c| !c.text.trim().is_empty()).collect();
        let codey = nonblank.iter().filter(|c| looks_like_code(&c.text, f.lang)).count();
        let has_marker = nonblank.iter().any(|c| marker(&c.text).is_some() || suppression("", Some(&c.text)).is_some());
        if !has_marker && nonblank.len() >= 2 && codey * 10 >= nonblank.len() * 6 && codey >= 2 {
            r.blocks.push(Block {
                path: f.path.clone(),
                line: run[0].line,
                end_line: run[run.len() - 1].line,
                lines: run.len(),
                preview: nonblank.iter().take(6).map(|c| c.text.chars().take(120).collect()).collect(),
                test,
            });
        }
        i = j + 1;
    }
    // Doc coverage of public code (not in tests).
    if !test {
        let doc_end: HashMap<usize, bool> =
            lx.comments.iter().filter(|c| !c.trailing).map(|c| (c.end_line, c.doc)).collect();
        let doc_start: HashMap<usize, bool> = lx.comments.iter().map(|c| (c.line, c.doc)).collect();
        for s in idx.symbols_in(&f.path) {
            if !matches!(
                s.kind.as_str(),
                "function" | "method" | "class" | "struct" | "interface" | "trait" | "enum" | "type" | "record"
            ) {
                continue;
            }
            let line = lines.get(s.line.saturating_sub(1)).copied().unwrap_or("");
            if !is_public(f.lang, line, &s.name, s.container.is_some())
                || s.name.len() < 3
                || s.name.starts_with("test")
            {
                continue;
            }
            r.public += 1;
            // A comment ending right above (skipping attributes / decorators), or a docstring
            // within the first lines of the body.
            let mut l = s.line.saturating_sub(1);
            while l > 0
                && lines.get(l - 1).is_some_and(|t| {
                    let t = t.trim_start();
                    t.starts_with('@') || t.starts_with("#[") || t.starts_with('[') && f.lang == Lang::CSharp
                })
            {
                l -= 1;
            }
            let above = doc_end.contains_key(&l);
            let below = f.lang == Lang::Python && (s.line + 1..=s.line + 4).any(|k| doc_start.get(&k) == Some(&true));
            if above || below {
                r.documented += 1;
            } else {
                r.undocumented.push(Undocumented {
                    name: s.name.clone(),
                    kind: s.kind.clone(),
                    path: f.path.clone(),
                    line: s.line,
                    used_by: 0,
                });
            }
        }
    }
    r
}

/// The project's own checkers, which decide whether a suppression comment does anything: under
/// ty a mypy-coded `# type: ignore[arg-type]` is an ordinary comment.
pub struct Checkers {
    /// (language, job, tool, repo-relative folders it runs in).
    tools: Vec<(String, String, &'static str, Vec<String>)>,
    /// Folders whose ty settings turn off reading `type: ignore` (respect-type-ignore-comments).
    ty_skips_type_ignore: Vec<String>,
}

impl Checkers {
    /// The checkers `gm tools` resolves for the project at `root`.
    pub fn of(root: &std::path::Path, languages: &BTreeMap<String, usize>) -> Checkers {
        let tc = crate::toolchain::resolve(root, languages);
        let tools: Vec<(String, String, &'static str, Vec<String>)> = tc
            .tools
            .into_iter()
            .filter(|t| matches!(t.job.as_str(), "typecheck" | "lint" | "format"))
            .map(|t| (t.lang, t.job, t.tool, t.units))
            .collect();
        let ty_skips_type_ignore = tools
            .iter()
            .filter(|t| t.2 == "ty")
            .flat_map(|t| t.3.iter())
            .filter(|u| {
                ["pyproject.toml", "ty.toml"].iter().any(|f| {
                    std::fs::read_to_string(root.join(u.as_str()).join(f)).is_ok_and(|t| {
                        t.lines().any(|l| {
                            let l: String =
                                l.split('#').next().unwrap_or("").chars().filter(|c| !c.is_whitespace()).collect();
                            l == "respect-type-ignore-comments=false"
                        })
                    })
                })
            })
            .cloned()
            .collect();
        Checkers { tools, ty_skips_type_ignore }
    }

    /// The tool doing `job` for a file in `lang`: the one whose folder holds it most closely.
    fn tool(&self, lang: &str, job: &str, path: &str) -> Option<&'static str> {
        self.tools
            .iter()
            .filter(|(l, j, ..)| l == lang && j == job)
            .filter_map(|(_, _, tool, units)| {
                units.iter().filter(|u| under(path, u)).map(|u| u.len()).max().map(|depth| (depth, *tool))
            })
            .max_by_key(|(depth, _)| *depth)
            .map(|(_, t)| t)
    }

    /// "python typecheck: ty", for the report.
    fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.tools.iter().map(|(l, j, t, _)| format!("{l} {j}: {t}")).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Why a suppression does nothing for its file's checker, when it doesn't.
    fn inert(&self, kind: &str, rules: &[String], path: &str) -> Option<String> {
        let lang = Lang::from_path(std::path::Path::new(path)).map(|l| crate::toolchain::lang_of_index(l.name()))?;
        match (lang, kind) {
            ("python", "type: ignore" | "ty: ignore" | "pyright: ignore") => {
                let checker = self.tool("python", "typecheck", path)?;
                match (checker, kind) {
                    ("ty", "type: ignore") if !rules.is_empty() => Some(
                        "ty, the project's type checker here, doesn't read a `type: ignore` with codes (they are mypy's rule names): write `# ty: ignore[<rule>]`".into(),
                    ),
                    ("ty", "type: ignore") if self.ty_skips_type_ignore.iter().any(|u| under(path, u)) => Some(
                        "ty is set not to read `type: ignore` here (respect-type-ignore-comments = false): write `# ty: ignore[<rule>]`".into(),
                    ),
                    ("mypy" | "pyright", "ty: ignore") | ("ty" | "mypy", "pyright: ignore") => Some(format!(
                        "{checker}, the project's type checker here, doesn't read `{kind}`: write {}",
                        match checker {
                            "ty" => "`# ty: ignore[<rule>]`",
                            "pyright" => "`# pyright: ignore[<rule>]`",
                            _ => "`# type: ignore[<code>]`",
                        }
                    )),
                    _ => None,
                }
            }
            ("typescript", "eslint-disable") => match self.tool("typescript", "lint", path)? {
                "biome" => Some(
                    "biome, the project's linter here, doesn't read `eslint-disable`: write `// biome-ignore lint/<group>/<rule>: <why>`".into(),
                ),
                _ => None,
            },
            ("typescript", "biome-ignore") => {
                let lint = self.tool("typescript", "lint", path);
                let format = self.tool("typescript", "format", path);
                (lint.is_some_and(|l| l != "biome") && format.is_none_or(|f| f != "biome-format")).then(|| {
                    format!(
                        "{}, the project's linter here, doesn't read `biome-ignore`: write `// eslint-disable-next-line <rule>`",
                        lint.unwrap_or("")
                    )
                })
            }
            _ => None,
        }
    }
}

/// Whether a repo-relative path is in a folder ("" holds everything).
fn under(path: &str, dir: &str) -> bool {
    let dir = dir.trim_matches('/');
    dir.is_empty() || path == dir || path.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))
}

pub fn analyze(idx: &CodeIndex) -> CommentsReport {
    analyze_under(idx, "")
}

/// The report for the files under `path` (a folder or a file; "" for the whole project): totals
/// and lists count only those.
pub fn analyze_under(idx: &CodeIndex, path: &str) -> CommentsReport {
    let start = Instant::now();
    let path = path.trim_matches('/').trim_start_matches("./");
    let picked: Vec<usize> = (0..idx.files.len()).filter(|&i| under(&idx.files[i].path, path)).collect();
    let n = picked.len();
    let threads = std::thread::available_parallelism().map(|x| x.get()).unwrap_or(4).min(8);
    let chunk = n.div_ceil(threads).max(1);
    let results: Vec<FileResult> = std::thread::scope(|s| {
        let hs: Vec<_> = picked
            .chunks(chunk)
            .map(|part| s.spawn(move || part.iter().map(|&i| analyze_file(idx, i)).collect::<Vec<_>>()))
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let checkers = if results.iter().any(|r| !r.suppressions.is_empty()) {
        let langs: BTreeMap<String, usize> = idx.summary().languages.into_iter().collect();
        Some(Checkers::of(&idx.root, &langs))
    } else {
        None
    };

    let mut dirs: BTreeMap<String, DirStats> = BTreeMap::new();
    let mut wt = Totals::default();
    let (mut code, mut comm, mut doc, mut public, mut documented) = (0, 0, 0, 0, 0);
    let mut markers = Vec::new();
    let mut placeholders = Vec::new();
    let mut blocks = Vec::new();
    let mut sups = Vec::new();
    let mut stale = Vec::new();
    let mut undocumented = Vec::new();
    for mut r in results {
        if let Some(c) = &checkers {
            for sup in &mut r.suppressions {
                sup.inert = c.inert(&sup.kind, &sup.rules, &sup.path);
            }
        }
        let inert = r.suppressions.iter().filter(|x| x.inert.is_some()).count();
        code += r.lexed_code;
        comm += r.lexed_comment;
        doc += r.lexed_doc;
        public += r.public;
        documented += r.documented;
        let d = dirs.entry(dir_of(&r.path)).or_default();
        d.files += 1;
        d.code_lines += r.lexed_code;
        d.comment_lines += r.lexed_comment;
        d.markers += r.markers.len();
        d.commented_out += r.blocks.len();
        d.suppressions += r.suppressions.len();
        d.placeholders += r.placeholders.len();
        d.public += r.public;
        d.documented += r.documented;
        if !r.test {
            wt.files += 1;
            wt.code_lines += r.lexed_code;
            wt.comment_lines += r.lexed_comment;
            wt.markers += r.markers.len();
            wt.placeholders += r.placeholders.len();
            wt.commented_out += r.blocks.len();
            wt.suppressions += r.suppressions.len();
            wt.suppressions_inert += inert;
            wt.stale_refs += r.stale.len();
            wt.public += r.public;
            wt.documented += r.documented;
        }
        markers.extend(r.markers);
        placeholders.extend(r.placeholders);
        blocks.extend(r.blocks);
        sups.extend(r.suppressions);
        stale.extend(r.stale);
        undocumented.extend(r.undocumented);
    }

    let mut marker_counts: BTreeMap<String, usize> = BTreeMap::new();
    for m in &markers {
        *marker_counts.entry(m.kind.clone()).or_default() += 1;
    }
    let rank = |k: &str| match k {
        "FIXME" | "BUG" => 0,
        "HACK" | "XXX" => 1,
        "TODO" => 2,
        _ => 3,
    };
    markers.sort_by(|a, b| (a.test, rank(&a.kind), &a.path, a.line).cmp(&(b.test, rank(&b.kind), &b.path, b.line)));
    markers.truncate(MAX_ITEMS * 2);

    let commented_out_lines = blocks.iter().map(|b| b.lines).sum();
    let commented_out_total = blocks.len();
    blocks.sort_by_key(|a| (a.test, std::cmp::Reverse(a.lines)));
    blocks.truncate(MAX_ITEMS);

    let mut by_kind: BTreeMap<String, (usize, usize, HashMap<String, usize>)> = BTreeMap::new();
    for s in &sups {
        let e = by_kind.entry(s.kind.clone()).or_default();
        e.0 += 1;
        e.1 += usize::from(s.inert.is_some());
        for r in &s.rules {
            *e.2.entry(r.clone()).or_default() += 1;
        }
    }
    let mut suppression_counts: Vec<KindCount> = by_kind
        .into_iter()
        .map(|(kind, (count, inert, rules))| {
            let mut rules: Vec<(String, usize)> = rules.into_iter().collect();
            rules.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            rules.truncate(12);
            KindCount { kind, count, inert, rules }
        })
        .collect();
    suppression_counts.sort_by_key(|a| std::cmp::Reverse(a.count));
    let suppressions_total = sups.len();
    let suppressions_inert = sups.iter().filter(|s| s.inert.is_some()).count();
    // Comments that suppress nothing first (they only mislead), then blanket suppressions (no
    // rule named), which hide everything.
    let key = |s: &Suppression| (s.test, s.inert.is_none(), !s.rules.is_empty());
    sups.sort_by(|a, b| (key(a), &a.path, a.line).cmp(&(key(b), &b.path, b.line)));
    sups.truncate(MAX_ITEMS);

    // A name no identifier carries may still be text elsewhere (a string, a config key): stale
    // only when no other file mentions it.
    let names: Vec<String> = stale
        .iter()
        .filter_map(|i| i.text.split('`').nth(1).map(String::from))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let found = idx.files_containing(&names);
    stale.retain(|i| {
        let Some(n) = i.text.split('`').nth(1) else { return true };
        let elsewhere = found.get(n).is_some_and(|fs| fs.iter().any(|&f| idx.files[f as usize].path != i.path));
        // Defined in the same file (a property named in a <see cref>): the comment plus the code.
        let own = idx.file_index(&i.path).map(|fi| idx.files[fi].content.matches(n).count()).unwrap_or(0);
        !elsewhere && own < 2
    });
    wt.stale_refs = stale.iter().filter(|i| !i.test).count();
    let stale_refs_total = stale.len();
    stale.sort_by(|a, b| (a.test, &a.path, a.line).cmp(&(b.test, &b.path, b.line)));
    stale.truncate(MAX_ITEMS);
    placeholders.sort_by(|a, b| (a.test, &a.path, a.line).cmp(&(b.test, &b.path, b.line)));
    placeholders.truncate(MAX_ITEMS);

    // Rank by use, but only names defined once: usage of `name` or `value` says nothing.
    let mut defs: HashMap<&str, usize> = HashMap::new();
    for f in &idx.files {
        for s in idx.symbols_in(&f.path) {
            *defs.entry(s.name.as_str()).or_default() += 1;
        }
    }
    // Files that depend on the defining file and use the name: `length` used everywhere
    // counts only where it can be this definition.
    for u in &mut undocumented {
        if defs.get(u.name.as_str()) == Some(&1)
            && u.name.len() >= 5
            && !crate::index::STOP_NAMES.contains(&u.name.as_str())
        {
            let users: std::collections::HashSet<&str> = idx.files_using(&u.name).into_iter().map(|(p, _)| p).collect();
            // A name hundreds of files use (`length`, `created_at`) is mostly not this definition.
            if users.len() > 150 {
                continue;
            }
            u.used_by = idx.dependents(&u.path).into_iter().filter(|p| users.contains(p)).count();
        }
    }
    undocumented.sort_by(|a, b| b.used_by.cmp(&a.used_by).then(a.path.cmp(&b.path)));
    undocumented.truncate(MAX_ITEMS / 2);

    let mut dirs: Vec<DirStats> = dirs
        .into_iter()
        .map(|(dir, mut d)| {
            d.dir = dir;
            d
        })
        .collect();
    dirs.sort_by_key(|a| std::cmp::Reverse(a.code_lines));
    dirs.truncate(80);

    CommentsReport {
        path: path.to_string(),
        files: n,
        code_lines: code,
        comment_lines: comm,
        doc_lines: doc,
        markers,
        marker_counts,
        placeholders,
        commented_out: blocks,
        commented_out_lines,
        commented_out_total,
        suppressions: sups,
        suppression_counts,
        suppressions_total,
        suppressions_inert,
        checkers: checkers.map(|c| c.names()).unwrap_or_default(),
        stale_refs: stale,
        stale_refs_total,
        public,
        documented,
        undocumented,
        dirs,
        without_tests: wt,
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_strings_and_comments() {
        let src = "let s = \"// not a comment\"; // real\n/* block\n TODO: x */\nfn a() {}\n";
        let l = lex(src, Lang::Rust);
        assert_eq!(l.comments.len(), 2);
        assert_eq!(l.comments[0].text, "real");
        assert!(l.comments[0].trailing);
        assert_eq!(l.comments[1].line, 2);
        let py = "def f():\n    \"\"\"Doc.\"\"\"\n    x = '#no'  # yes\n";
        let l = lex(py, Lang::Python);
        assert_eq!(l.comments.len(), 2);
        assert!(l.comments[0].doc);
        assert_eq!(l.comments[1].text, "yes");
    }

    #[test]
    fn markers_and_placeholders() {
        let m = marker("TODO(alice): drop after GH-123 ships").unwrap();
        assert_eq!((m.0.as_str(), m.2.as_deref(), m.3.as_deref()), ("TODO", Some("alice"), Some("GH-123")));
        assert!(marker("todo list").is_none());
        assert!(is_placeholder("... rest of the code unchanged"));
        assert!(!is_placeholder("... other specific requirements"));
        assert!(is_placeholder("existing code here"));
        assert!(!is_placeholder("Keeps the rest of the cache warm"));
        assert!(!is_placeholder("console.error for the rest of the file."));
        assert!(is_placeholder("// ... existing code ..."[3..].trim()));
        assert!(is_placeholder("Rest of the implementation unchanged"));
        assert!(is_placeholder("TODO: implement"));
        assert!(is_placeholder("add your logic here"));
        assert!(!is_placeholder("Placeholder"));
        assert!(!is_placeholder("the rest."));
    }

    #[test]
    fn code_vs_prose() {
        assert!(looks_like_code("const x = await load(id);", Lang::TypeScript));
        assert!(looks_like_code("return None", Lang::Python));
        assert!(looks_like_code("foo.bar(baz)", Lang::Python));
        assert!(!looks_like_code("This keeps the index warm between runs.", Lang::Rust));
        assert!(!looks_like_code("See the module docs for details", Lang::Rust));
    }

    #[test]
    fn suppressions() {
        assert_eq!(
            suppression(
                "// eslint-disable-next-line no-console, react/no-danger",
                Some("eslint-disable-next-line no-console, react/no-danger")
            )
            .unwrap()
            .1,
            vec!["no-console", "react/no-danger"]
        );
        assert_eq!(
            suppression("x = 1  # type: ignore[attr-defined]", Some("type: ignore[attr-defined]")).unwrap().0,
            "type: ignore"
        );
        assert_eq!(
            suppression("#[allow(dead_code)]", None).unwrap(),
            ("#[allow]".into(), vec!["dead_code".to_string()])
        );
        assert_eq!(suppression("y()  # noqa: E501", Some("noqa: E501")).unwrap().1, vec!["E501"]);
        assert_eq!(
            suppression("f(x)  # ty: ignore[invalid-argument-type]", Some("ty: ignore[invalid-argument-type]"))
                .unwrap(),
            ("ty: ignore".into(), vec!["invalid-argument-type".to_string()])
        );
    }

    fn repo(files: &[(&str, &str)]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("gm-comments-{}", uuid::Uuid::new_v4().simple()));
        for (p, body) in files {
            let f = d.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        }
        d
    }

    /// Totals count only the folder asked about, and a suppression the project's checker doesn't
    /// read is reported as doing nothing: under ty, mypy's coded `type: ignore[...]`.
    #[test]
    fn scoped_to_a_folder_and_judged_by_the_project_checker() {
        let d = repo(&[
            ("pyproject.toml", "[project]\nname = \"x\"\n\n[tool.ty.rules]\n"),
            (
                "pkg/a.py",
                "def f(x: int) -> int:\n    return x\n\nf('a')  # type: ignore[arg-type]\nf('b')  # type: ignore\nf('c')  # ty: ignore[invalid-argument-type]\n# TODO: one\n",
            ),
            ("other/b.py", "import os  # noqa: F401\n# TODO: two\n# FIXME: three\n"),
        ]);
        let idx = CodeIndex::build(&d).unwrap();
        let all = analyze(&idx);
        assert_eq!(all.suppressions_total, 4);
        assert_eq!(all.marker_counts.values().sum::<usize>(), 3);
        let pkg = analyze_under(&idx, "pkg/");
        assert_eq!(pkg.path, "pkg");
        assert_eq!(pkg.files, 1);
        assert_eq!(pkg.suppressions_total, 3);
        assert_eq!(pkg.marker_counts.values().sum::<usize>(), 1);
        assert_eq!(pkg.suppressions_inert, 1);
        assert!(pkg.checkers.iter().any(|c| c == "python typecheck: ty"), "{:?}", pkg.checkers);
        let inert: Vec<&Suppression> = pkg.suppressions.iter().filter(|s| s.inert.is_some()).collect();
        assert_eq!(inert.len(), 1);
        assert_eq!(inert[0].line, 4);
        assert!(inert[0].inert.as_deref().unwrap().contains("ty: ignore"));
        assert_eq!(pkg.suppressions[0].line, 4, "what does nothing comes first");
        // A file is a scope too.
        assert_eq!(analyze_under(&idx, "other/b.py").suppressions_total, 1);
        std::fs::remove_dir_all(&d).ok();
    }

    /// Under mypy the same comments read the other way round: `ty: ignore` does nothing.
    #[test]
    fn mypy_projects_ignore_ty_comments() {
        let d = repo(&[
            ("pyproject.toml", "[project]\nname = \"x\"\n\n[tool.mypy]\nstrict = true\n"),
            ("a.py", "x: int = 'a'  # type: ignore[assignment]\ny: int = 'b'  # ty: ignore[invalid-assignment]\n"),
        ]);
        let idx = CodeIndex::build(&d).unwrap();
        let r = analyze(&idx);
        assert_eq!(r.suppressions_inert, 1);
        assert_eq!(r.suppressions[0].kind, "ty: ignore");
        assert!(r.suppressions[0].inert.as_deref().unwrap().starts_with("mypy"));
        std::fs::remove_dir_all(&d).ok();
    }
}
