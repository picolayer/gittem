//! Spring routes (Java and Kotlin: `@GetMapping("/new")` under the class's
//! `@RequestMapping("/owners")`) and ktor's (`get("/x")` inside `route("/api") { … }`).

use std::sync::OnceLock;

use regex::Regex;

use super::{line_at, push};
use crate::contracts::{Provider, re};

pub(in crate::contracts) fn jvm(path: &str, text: &str, out: &mut Vec<Provider>) {
    if text.contains("Mapping") {
        spring(path, text, out);
    }
    // Server code only: the client's `client.get("/x") { … }` reads the same.
    if text.contains("io.ktor.server") && (text.contains("get(") || text.contains("post(") || text.contains("route(")) {
        ktor(path, text, out);
    }
}

/// The text of a call's arguments, from the `(` at `open` to its `)`, over lines if need be.
fn args(text: &str, open: usize) -> &str {
    let mut depth = 0;
    let mut quote: Option<char> = None;
    for (i, c) in text[open..].char_indices() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => {
                depth -= 1;
                if depth == 0 {
                    return &text[open + 1..open + i];
                }
            }
            _ => {}
        }
    }
    ""
}

/// The paths an annotation's arguments give: string literals that are positional or `value`
/// / `path`, not `produces`, `params` and the like.
fn mapped_paths(args: &str) -> Vec<String> {
    static LIT: OnceLock<Regex> = OnceLock::new();
    let lit = re(&LIT, r#""([^"]*)""#);
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    let mut parts = Vec::new();
    for (i, c) in args.char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&args[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&args[start..]);
    for p in parts {
        if let Some((key, _)) = p.split_once('=')
            && !key.contains('"')
            && !matches!(key.trim(), "value" | "path")
        {
            continue;
        }
        out.extend(lit.captures_iter(p).map(|c| c[1].to_string()));
    }
    out
}

fn join(base: &str, sub: &str) -> String {
    let base = base.trim_end_matches('/');
    if sub.is_empty() {
        if base.is_empty() { "/".into() } else { base.into() }
    } else {
        format!("{base}/{}", sub.trim_start_matches('/'))
    }
}

fn spring(path: &str, text: &str, out: &mut Vec<Provider>) {
    static ANNOT: OnceLock<Regex> = OnceLock::new();
    static METHOD: OnceLock<Regex> = OnceLock::new();
    static VERB: OnceLock<Regex> = OnceLock::new();
    let annot = re(&ANNOT, r"(?m)^\s*@(Get|Post|Put|Patch|Delete|Request)Mapping\b");
    let method = re(&METHOD, r"\b(?:fun\s+)?([A-Za-z_]\w*)\s*\(");
    let verb = re(&VERB, r"RequestMethod\.(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)");
    let mut base = String::new();
    for c in annot.captures_iter(text) {
        let m = c.get(0).expect("match");
        let after = &text[m.end()..];
        let (a, rest_at) = if after.starts_with('(') {
            let a = args(text, m.end());
            (a, m.end() + a.len() + 2)
        } else {
            ("", m.end())
        };
        // The declaration under the annotations: a class sets the prefix, a method is a route.
        let decl = text[rest_at..]
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('@') && !l.starts_with("//") && !l.starts_with('*'))
            .unwrap_or("");
        let paths = mapped_paths(a);
        if decl.contains("class ") || decl.contains("interface ") {
            base = paths.into_iter().next().unwrap_or_default();
            continue;
        }
        let verbs: Vec<String> = if &c[1] == "Request" {
            let v: Vec<String> = verb.captures_iter(a).map(|v| v[1].to_string()).collect();
            if v.is_empty() { vec!["ANY".into()] } else { v }
        } else {
            vec![c[1].to_ascii_uppercase()]
        };
        let name =
            decl.split('(').next().and_then(|head| method.captures(&format!("{head}(")).map(|x| x[1].to_string()));
        let line = line_at(text, m.start());
        let paths = if paths.is_empty() { vec![String::new()] } else { paths };
        for p in &paths {
            for v in &verbs {
                push(out, path, v, &join(&base, p), name.clone(), line);
            }
        }
    }
}

fn ktor(path: &str, text: &str, out: &mut Vec<Provider>) {
    static ROUTE: OnceLock<Regex> = OnceLock::new();
    static VERB: OnceLock<Regex> = OnceLock::new();
    let route = re(&ROUTE, r#"\broute\(\s*"([^"]*)"\s*\)\s*\{"#);
    let verb =
        re(&VERB, r#"(?:^|[\s.{(])(get|post|put|patch|delete|head|options)\s*(?:\(\s*"([^"]*)"\s*\)|\(\s*\))?\s*\{"#);
    // Open `route` blocks: the brace depth inside each, and its path.
    let mut stack: Vec<(i32, String)> = Vec::new();
    let mut depth = 0i32;
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        let code = l.split("//").next().unwrap_or(l);
        let code = if code.trim_start().starts_with('*') { "" } else { code };
        let prefix: String =
            stack.iter().map(|(_, p)| p.trim_matches('/')).filter(|p| !p.is_empty()).map(|p| format!("/{p}")).collect();
        if let Some(c) = verb.captures(code) {
            let sub = c.get(2).map_or("", |m| m.as_str());
            push(out, path, &c[1].to_ascii_uppercase(), &join(&prefix, sub), None, line_at(text, at));
        }
        let opened = route.captures(code).map(|c| c[1].to_string());
        for ch in code.chars() {
            match ch {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    while stack.last().is_some_and(|(d, _)| *d > depth) {
                        stack.pop();
                    }
                }
                _ => {}
            }
        }
        if let Some(p) = opened {
            stack.push((depth, p));
        }
        at += l.len();
    }
}
