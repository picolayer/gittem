//! Import extraction for boundary checks (`forbid_import`): Rust, TS/JS, Python, Go.

use crate::paths::dir_of;
use regex::Regex;

#[derive(Debug, PartialEq)]
pub struct Import {
    pub line: usize,
    pub spec: String,
    /// Repo-relative path the import points at, for relative / file imports.
    pub resolved: Option<String>,
    /// What it takes from there, each by its full path: `a::b::c` and `a::d` for
    /// `use a::{b::c, d}`, `pkg.db` for `from pkg import db`.
    pub names: Vec<Import>,
}

impl Import {
    fn new(line: usize, spec: impl Into<String>, resolved: Option<String>) -> Import {
        Import { line, spec: spec.into(), resolved, names: Vec::new() }
    }
}

fn ext(path: &str) -> &str {
    path.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
}

/// Join and normalize `a/b` + `../c` -> `a/c`. Leading `..` that escape the root are kept.
pub fn join_norm(dir: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

struct ImportRes {
    js_from: Regex,
    js_bare: Regex,
    js_call: Regex,
    py_import: Regex,
    py_from: Regex,
    go_single: Regex,
    go_item: Regex,
    rs_use: Regex,
    rs_extern: Regex,
    rs_include: Regex,
    rs_path: Regex,
}

fn import_res() -> &'static ImportRes {
    static R: std::sync::OnceLock<ImportRes> = std::sync::OnceLock::new();
    R.get_or_init(|| ImportRes {
        js_from: Regex::new(r#"\bfrom\s*["']([^"']+)["']"#).unwrap(),
        js_bare: Regex::new(r#"^\s*import\s*["']([^"']+)["']"#).unwrap(),
        js_call: Regex::new(r#"\b(?:require|import)\s*\(\s*["']([^"']+)["']\s*\)"#).unwrap(),
        py_import: Regex::new(r"^\s*import\s+([^#;]+)").unwrap(),
        py_from: Regex::new(r"^\s*from\s+(\.*[\w.]*)\s+import\b").unwrap(),
        go_single: Regex::new(r#"^\s*import\s+(?:[\w.]+\s+)?"([^"]+)""#).unwrap(),
        go_item: Regex::new(r#"^\s*(?:[\w.]+\s+)?"([^"]+)""#).unwrap(),
        rs_use: Regex::new(r"^\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?use\s+").unwrap(),
        rs_extern: Regex::new(r"^\s*extern\s+crate\s+(\w+)").unwrap(),
        rs_include: Regex::new(r#"\binclude(?:_str|_bytes)?!\s*\(\s*"([^"]+)""#).unwrap(),
        rs_path: Regex::new(r#"#\[path\s*=\s*"([^"]+)"\]"#).unwrap(),
    })
}

/// Imports of a source file, by language (Rust, TS/JS, Python, Go). Line-based, comment-aware
/// enough for import statements; good enough for boundary rules.
pub fn imports(path: &str, content: &str) -> Vec<Import> {
    let r = import_res();
    let dir = dir_of(path);
    let mut out = Vec::new();
    let mut uses = Vec::new();
    let mut push = |line: usize, spec: &str, file_like: bool| {
        let resolved = if spec.starts_with("./") || spec.starts_with("../") || file_like {
            Some(join_norm(dir, spec))
        } else {
            None
        };
        out.push(Import::new(line, spec, resolved));
    };
    match ext(path) {
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" | "vue" | "svelte" => {
            for (i, l) in content.lines().enumerate() {
                let t = l.trim_start();
                if t.starts_with("//") || t.starts_with('*') || t.starts_with("/*") {
                    continue;
                }
                for re in [&r.js_from, &r.js_bare, &r.js_call] {
                    for c in re.captures_iter(l) {
                        push(i + 1, &c[1], false);
                    }
                }
            }
        }
        "py" => {
            let lines: Vec<&str> = content.lines().collect();
            for (i, l) in lines.iter().enumerate() {
                if let Some(c) = r.py_from.captures(l) {
                    let m = &c[1];
                    let dots = m.chars().take_while(|&c| c == '.').count();
                    let path = (dots > 0).then(|| {
                        let up = "../".repeat(dots - 1);
                        join_norm(dir, &format!("./{up}{}", m[dots..].replace('.', "/")))
                    });
                    let mut import = Import::new(i + 1, m, path.clone());
                    let from = if m.ends_with('.') { m.to_string() } else { format!("{m}.") };
                    import.names = python_names(&lines, i, c.get(0).unwrap().end())
                        .into_iter()
                        .map(|(line, n)| {
                            Import::new(line, format!("{from}{n}"), path.as_deref().map(|p| join_norm(p, &n)))
                        })
                        .collect();
                    out.push(import);
                } else if let Some(c) = r.py_import.captures(l) {
                    for m in c[1].split(',').filter_map(|m| m.split_whitespace().next()) {
                        out.push(Import::new(i + 1, m, None));
                    }
                }
            }
        }
        "go" => {
            let mut block = false;
            for (i, l) in content.lines().enumerate() {
                let t = l.trim();
                if block {
                    if t.starts_with(')') {
                        block = false;
                    } else if let Some(c) = r.go_item.captures(l) {
                        push(i + 1, &c[1], false);
                    }
                } else if t.starts_with("import (") || t == "import(" {
                    block = true;
                } else if let Some(c) = r.go_single.captures(l) {
                    push(i + 1, &c[1], false);
                }
            }
        }
        "rs" => {
            let lines: Vec<&str> = content.lines().collect();
            for (i, l) in lines.iter().enumerate() {
                if l.trim_start().starts_with("//") {
                    continue;
                }
                if let Some(m) = r.rs_use.find(l) {
                    let (prefix, mut names) = rust_use(&lines, i, m.end());
                    if names.len() == 1 && prefix.is_empty() {
                        uses.append(&mut names);
                    } else if !names.is_empty() {
                        uses.push(Import { names, ..Import::new(i + 1, prefix, None) });
                    }
                }
                if let Some(c) = r.rs_extern.captures(l) {
                    push(i + 1, &c[1], false);
                }
                for c in r.rs_include.captures_iter(l).chain(r.rs_path.captures_iter(l)) {
                    push(i + 1, &c[1], true);
                }
            }
        }
        _ => {}
    }
    if !uses.is_empty() {
        out.append(&mut uses);
        out.sort_by_key(|i| i.line);
    }
    out
}

/// Most lines one import statement is followed over.
const MAX_STATEMENT: usize = 400;

/// The names after `import` in the `from … import` on line `i`, from column `at`, each with its
/// line: over the lines of its parentheses, or of `\\` at line ends.
fn python_names(lines: &[&str], i: usize, at: usize) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut parens = false;
    for (k, l) in lines.iter().enumerate().skip(i).take(MAX_STATEMENT) {
        let text = if k == i { &l[at..] } else { l };
        let text = text.split(['#', ';']).next().unwrap_or("");
        parens |= text.contains('(');
        let on = if parens { !text.contains(')') } else { text.trim_end().ends_with('\\') };
        for part in text.split([',', '(', ')', '\\']) {
            // `db as database` is `db`; `*` names nothing.
            if let Some(n) = part.split_whitespace().next().filter(|n| *n != "*") {
                out.push((k + 1, n.to_string()));
            }
        }
        if !on {
            break;
        }
    }
    out
}

/// The `use` statement on line `i`, from column `at`: what its outermost group starts with
/// (`crate` for `use crate::{a, b}`), and every path it takes, each with its line.
fn rust_use(lines: &[&str], i: usize, at: usize) -> (String, Vec<Import>) {
    let (mut groups, mut outer): (Vec<String>, Option<String>) = (Vec::new(), None);
    let (mut path, mut line) = (String::new(), i + 1);
    let mut out: Vec<Import> = Vec::new();
    let mut take = |groups: &[String], path: &mut String, line: usize| {
        let p = std::mem::take(path);
        let p = p.split_whitespace().next().unwrap_or("");
        if !p.is_empty() {
            let full = format!("{}{p}", groups.concat()).replace("r#", "");
            let full = full.trim_end_matches('*').trim_end_matches("::self").trim_matches(':');
            out.push(Import::new(line, full, None));
        }
    };
    'statement: for (k, l) in lines.iter().enumerate().skip(i).take(MAX_STATEMENT) {
        let text = if k == i { &l[at..] } else { l };
        for c in text.split("//").next().unwrap_or("").chars().chain([' ']) {
            match c {
                '{' => {
                    let p: String = path.split_whitespace().collect();
                    outer.get_or_insert_with(|| p.trim_matches(':').to_string());
                    groups.push(p);
                    path.clear();
                }
                ',' => take(&groups, &mut path, line),
                '}' => {
                    take(&groups, &mut path, line);
                    groups.pop();
                }
                ';' => {
                    take(&groups, &mut path, line);
                    break 'statement;
                }
                c => {
                    if path.trim().is_empty() {
                        path.clear();
                        line = k + 1;
                    }
                    path.push(c);
                }
            }
        }
    }
    (outer.unwrap_or_default(), out)
}
