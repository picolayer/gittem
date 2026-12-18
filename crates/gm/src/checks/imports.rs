//! Import extraction for boundary checks (`forbid_import`): Rust, TS/JS, Python, Go.

use regex::Regex;

#[derive(Debug, PartialEq)]
pub struct Import {
    pub line: usize,
    pub spec: String,
    /// Repo-relative path the import points at, for relative / file imports.
    pub resolved: Option<String>,
}

fn ext(path: &str) -> &str {
    path.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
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
        py_import: Regex::new(r"^\s*import\s+([\w.]+(?:\s*,\s*[\w.]+)*)").unwrap(),
        py_from: Regex::new(r"^\s*from\s+(\.*[\w.]*)\s+import\b").unwrap(),
        go_single: Regex::new(r#"^\s*import\s+(?:[\w.]+\s+)?"([^"]+)""#).unwrap(),
        go_item: Regex::new(r#"^\s*(?:[\w.]+\s+)?"([^"]+)""#).unwrap(),
        rs_use: Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+(?:::)?([A-Za-z_][\w:]*)").unwrap(),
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
    let mut push = |line: usize, spec: &str, file_like: bool| {
        let resolved = if spec.starts_with("./") || spec.starts_with("../") || file_like {
            Some(join_norm(dir, spec))
        } else {
            None
        };
        out.push(Import { line, spec: spec.to_string(), resolved });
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
            for (i, l) in content.lines().enumerate() {
                if let Some(c) = r.py_from.captures(l) {
                    let m = &c[1];
                    let dots = m.chars().take_while(|&c| c == '.').count();
                    if dots > 0 {
                        let up = "../".repeat(dots - 1);
                        let rest = m[dots..].replace('.', "/");
                        out.push(Import {
                            line: i + 1,
                            spec: m.to_string(),
                            resolved: Some(join_norm(dir, &format!("./{up}{rest}"))),
                        });
                    } else {
                        out.push(Import { line: i + 1, spec: m.to_string(), resolved: None });
                    }
                } else if let Some(c) = r.py_import.captures(l) {
                    for m in c[1].split(',') {
                        out.push(Import { line: i + 1, spec: m.trim().to_string(), resolved: None });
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
            for (i, l) in content.lines().enumerate() {
                if l.trim_start().starts_with("//") {
                    continue;
                }
                if let Some(c) = r.rs_use.captures(l) {
                    push(i + 1, c[1].trim_end_matches(':'), false);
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
    out
}
