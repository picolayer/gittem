//! Cross-language contracts: links between code in different languages that the name-based index
//! can't see, because they meet at an API rather than an import.
//!
//! - **GraphQL**: a resolver (Python Strawberry `@strawberry.field` / `mutation` / `subscription`)
//!   provides a root field; `.graphql` operation documents and queries embedded in code consume it;
//!   code generated from a document (StrawberryShake in C#, GraphQL Code Generator in TS) is used
//!   by the identifiers derived from the operation name (`OrderTotals`, `useOrderTotalsQuery`,
//!   `OrderTotalsDocument`).
//! - **HTTP**: routes (FastAPI `@router.get("/x")`, ASP.NET `[HttpGet("x")]` under `[Route]`,
//!   minimal APIs `MapGet("/x")`, and in [`routes`] axum, actix-web, Express, NestJS, Next.js,
//!   net/http, gin, chi and others) are consumed by code in another language that has the route's
//!   path as a string literal.
//!
//! A change to a provider makes its consumers impacted, so the tests of a C# app that calls a
//! Python API are selected when the API changes.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;

use crate::index::CodeIndex;

mod routes;

#[derive(Debug, Clone, Serialize)]
pub struct Provider {
    /// `graphql:orderTotals`, `http:GET /api/login/{id}`
    pub key: String,
    pub path: String,
    /// The function or method that implements it.
    pub symbol: String,
    pub line: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct Contracts {
    /// Provider file → its providers.
    pub providers: BTreeMap<String, Vec<Provider>>,
    /// Contract key → consumer files (operation documents and code), with how each consumes it.
    pub consumers: BTreeMap<String, BTreeMap<String, String>>,
    /// Operation document → code that uses what is generated from it.
    pub document_users: BTreeMap<String, BTreeSet<String>>,
    pub stats: Stats,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Stats {
    pub graphql_resolvers: usize,
    pub http_routes: usize,
    pub documents: usize,
    pub operations: usize,
    pub linked_keys: usize,
    pub consumer_files: usize,
    pub build_ms: u64,
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("contract regex"))
}

pub(crate) fn camel(snake: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for (i, c) in snake.trim_start_matches('_').chars().enumerate() {
        if c == '_' {
            up = true;
        } else if up && i > 0 {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

fn pascal(name: &str) -> String {
    let c = camel(name);
    let mut it = c.chars();
    it.next().map(|f| f.to_uppercase().chain(it).collect()).unwrap_or_default()
}

fn top_dir(path: &str) -> &str {
    path.split('/').next().unwrap_or("")
}

/// Normalized HTTP path: lowercase, no trailing slash, parameters as `{}`.
pub(crate) fn norm_path(p: &str) -> String {
    let p = p.trim().trim_end_matches('/');
    let segs: Vec<String> = p
        .split('/')
        .map(|s| {
            if s.starts_with('{') || s.starts_with(':') || s.starts_with('<') {
                "{}".to_string()
            } else {
                s.to_ascii_lowercase()
            }
        })
        .collect();
    let j = segs.join("/");
    if j.starts_with('/') { j } else { format!("/{j}") }
}

/// The static prefix of a route (up to the first parameter), as consumers write it in literals.
pub(crate) fn static_prefix(p: &str) -> &str {
    let end = p.find(['{', ':', '<']).unwrap_or(p.len());
    p[..end].trim_end_matches('/')
}

/// Where the bracket at `open` of Python code closes: past strings, also triple-quoted ones, and
/// comments.
fn python_closing(text: &str, open: usize) -> Option<usize> {
    let b = text.as_bytes();
    let (mut depth, mut i) = (0usize, open);
    while i < b.len() {
        match b[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'#' => i += b[i..].iter().position(|c| *c == b'\n')?,
            q @ (b'"' | b'\'') => {
                let long = b.get(i + 1) == Some(&q) && b.get(i + 2) == Some(&q);
                i += if long { 3 } else { 1 };
                while !(b.get(i) == Some(&q) && (!long || b.get(i + 1) == Some(&q) && b.get(i + 2) == Some(&q))) {
                    // A quote that never closes on its line isn't a string of this kind.
                    if i >= b.len() || !long && b[i] == b'\n' {
                        return None;
                    }
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i += if long { 2 } else { 0 };
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Python Strawberry resolvers and FastAPI routes.
fn python_providers(path: &str, text: &str, out: &mut Vec<Provider>) {
    static DEF: OnceLock<Regex> = OnceLock::new();
    static ROUTE: OnceLock<Regex> = OnceLock::new();
    static PREFIX: OnceLock<Regex> = OnceLock::new();
    static NAME: OnceLock<Regex> = OnceLock::new();
    static RESOLVER: OnceLock<Regex> = OnceLock::new();
    let def = re(&DEF, r"^\s*(?:async\s+)?def\s+(\w+)");
    let route =
        re(&ROUTE, r#"^\s*@\w+\.(get|post|put|patch|delete|api_route)\((?:\s|#.*\n)*(?:path\s*=\s*)?["']([^"']*)["']"#);
    let prefix = re(&PREFIX, r#"APIRouter\([^)]*prefix\s*=\s*["']([^"']+)["']"#);
    let name_arg = re(&NAME, r#"name\s*=\s*["'](\w+)["']"#);
    let resolver = re(
        &RESOLVER,
        r"^\s*(\w+)\s*(?::[^=]+)?=\s*strawberry\.(?:field|mutation|subscription)\([^)]*resolver\s*=\s*(\w+)",
    );
    let has_gql = text.contains("strawberry");
    // The app may be made in another file (`from main import app`).
    static SERVED: OnceLock<Regex> = OnceLock::new();
    let served = re(&SERVED, r#"(?m)^\s*@\w+\.(?:get|post|put|patch|delete|api_route)\(\s*["']/"#);
    let has_http = text.contains("APIRouter") || text.contains("FastAPI") || served.is_match(text);
    if !has_gql && !has_http {
        return;
    }
    static ROOTS: OnceLock<Regex> = OnceLock::new();
    let roots_re = re(&ROOTS, r"\b(?:query|mutation|subscription)\s*=\s*(\w+)");
    let router_prefix = prefix.captures(text).map(|c| c[1].to_string()).unwrap_or_default();
    // Only fields of root types are operations: `@strawberry.field` on an object type (a
    // `leases` field of `Company`) is reached through a root field, not called by name.
    let schema_roots: Vec<String> = text
        .find("strawberry.Schema(")
        .map(|at| roots_re.captures_iter(&text[at..text.len().min(at + 400)]).map(|c| c[1].to_string()).collect())
        .unwrap_or_default();
    let is_root = |class: &str| {
        schema_roots.iter().any(|r| r == class)
            || ["Query", "Queries", "Mutation", "Mutations", "Subscription", "Subscriptions"]
                .iter()
                .any(|s| class.ends_with(s))
    };
    let mut class = String::new();
    let lines: Vec<&str> = text.lines().collect();
    // Where each line starts, to go between lines and the text.
    let starts: Vec<usize> = std::iter::once(0).chain(text.match_indices('\n').map(|(i, _)| i + 1)).collect();
    // The statement that starts at a line, to the end of its brackets, and the line that is on.
    let whole = |i: usize| -> (&str, usize) {
        let (at, l) = (starts[i], lines[i]);
        let end = l.find('(').and_then(|o| python_closing(text, at + o)).filter(|e| *e >= at + l.len());
        end.map_or((l, i), |e| (&text[at..=e], starts.partition_point(|s| *s <= e) - 1))
    };
    // The function a decorator that ends on line `i` is on.
    let decorated = |i: usize| {
        lines.iter().enumerate().skip(i + 1).find_map(|(j, x)| def.captures(x).map(|c| (j, c[1].to_string())))
    };
    for (i, l) in lines.iter().enumerate() {
        if let Some(rest) = l.strip_prefix("class ") {
            class = rest.split(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or("").to_string();
            continue;
        }
        let t = l.trim_start();
        if has_gql && !is_root(&class) && t.starts_with("@strawberry.") {
            continue;
        }
        if has_gql
            && (t.starts_with("@strawberry.field")
                || t.starts_with("@strawberry.mutation")
                || t.starts_with("@strawberry.subscription"))
        {
            let (all, last) = whole(i);
            let renamed = name_arg.captures(all).map(|c| c[1].to_string());
            if let Some((j, fname)) = decorated(last) {
                let field = renamed.unwrap_or_else(|| camel(&fname));
                out.push(Provider { key: format!("graphql:{field}"), path: path.into(), symbol: fname, line: j + 1 });
            }
        } else if has_gql && is_root(&class) && t.contains("strawberry.") && t.contains("resolver") {
            if let Some(c) = resolver.captures(l) {
                let field = name_arg.captures(t).map(|c| c[1].to_string()).unwrap_or_else(|| camel(&c[1]));
                out.push(Provider {
                    key: format!("graphql:{field}"),
                    path: path.into(),
                    symbol: c[2].to_string(),
                    line: i + 1,
                });
            }
        } else if has_http
            && t.starts_with('@')
            && let (all, last) = whole(i)
            && let Some(c) = route.captures(all)
            && let Some((j, fname)) = decorated(last)
        {
            let method = if &c[1] == "api_route" { "ANY".to_string() } else { c[1].to_ascii_uppercase() };
            let full = format!("{}/{}", router_prefix.trim_end_matches('/'), c[2].trim_start_matches('/'));
            out.push(Provider {
                key: format!("http:{method} {}", norm_path(&full)),
                path: path.into(),
                symbol: fname,
                line: j + 1,
            });
        }
    }
}

/// ASP.NET controllers (`[Route]` + `[HttpGet]`) and minimal APIs (`MapGet`).
fn csharp_providers(path: &str, text: &str, out: &mut Vec<Provider>) {
    static CLASS_ROUTE: OnceLock<Regex> = OnceLock::new();
    static VERB: OnceLock<Regex> = OnceLock::new();
    static METHOD: OnceLock<Regex> = OnceLock::new();
    static CLASS: OnceLock<Regex> = OnceLock::new();
    static MAP: OnceLock<Regex> = OnceLock::new();
    if !(text.contains("[Http") || text.contains(".Map")) {
        return;
    }
    let class_route = re(&CLASS_ROUTE, r#"^\s*\[Route\(\s*"([^"]*)"\s*\)\]"#);
    let verb = re(&VERB, r#"\[Http(Get|Post|Put|Patch|Delete)(?:\(\s*"([^"]*)"[^)]*\))?\]"#);
    let method = re(&METHOD, r"^\s*(?:public|private|protected|internal)[\w<>\[\],\s?]*?\s(\w+)\s*\(");
    let class = re(&CLASS, r"\bclass\s+(\w+)");
    let map = re(&MAP, r#"\.Map(Get|Post|Put|Patch|Delete)\(\s*"([^"]+)"\s*,\s*(\w+)?"#);
    let lines: Vec<&str> = text.lines().collect();
    let mut base = String::new();
    let mut pending_base: Option<String> = None;
    for (i, l) in lines.iter().enumerate() {
        if l.trim_start().starts_with("//") {
            continue;
        }
        if let Some(c) = class_route.captures(l) {
            pending_base = Some(c[1].to_string());
            continue;
        }
        if let Some(c) = class.captures(l) {
            let ctrl = c[1].trim_end_matches("Controller").to_string();
            base = pending_base.take().unwrap_or_default().replace("[controller]", &ctrl.to_ascii_lowercase());
            continue;
        }
        if let Some(c) = verb.captures(l) {
            let sub = c.get(2).map(|m| m.as_str()).unwrap_or("");
            let full = if sub.starts_with('/') || sub.starts_with('~') {
                sub.trim_start_matches('~').to_string()
            } else {
                format!("{}/{}", base.trim_end_matches('/'), sub)
            };
            // The method after its attributes, however many lines those take; or on the same line.
            let rest = &l[c.get(0).map_or(0, |m| m.end())..];
            if let Some((j, m)) = std::iter::once((i, rest))
                .chain(lines.iter().copied().enumerate().skip(i + 1))
                .find_map(|(j, x)| method.captures(x).map(|c| (j, c[1].to_string())))
            {
                out.push(Provider {
                    key: format!("http:{} {}", c[1].to_ascii_uppercase(), norm_path(&full)),
                    path: path.into(),
                    symbol: m,
                    line: j + 1,
                });
            }
        }
    }
    // A minimal API's path can be on the line after `MapGet(`.
    for c in map.captures_iter(text) {
        let at = c.get(0).map_or(0, |m| m.start());
        if text[..at].rsplit('\n').next().is_some_and(|l| l.trim_start().starts_with("//")) {
            continue;
        }
        let sym = c.get(3).map(|m| m.as_str().to_string()).unwrap_or_else(|| format!("Map{}", &c[1]));
        out.push(Provider {
            key: format!("http:{} {}", c[1].to_ascii_uppercase(), norm_path(&c[2])),
            path: path.into(),
            symbol: sym,
            line: text[..at].matches('\n').count() + 1,
        });
    }
}

/// Operations in a GraphQL document: (operation name, root fields).
fn graphql_operations(doc: &str) -> Vec<(Option<String>, Vec<String>)> {
    let b = doc.as_bytes();
    let mut ops = Vec::new();
    let mut i = 0;
    let word_at = |k: usize| -> (String, usize) {
        let mut e = k;
        while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'_') {
            e += 1;
        }
        (doc[k..e].to_string(), e)
    };
    while i < b.len() {
        let c = b[i];
        if c == b'#' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c.is_ascii_alphabetic() {
            let (w, e) = word_at(i);
            if matches!(w.as_str(), "query" | "mutation" | "subscription") || (w.is_empty() && c == b'{') {
                // Optional name, optional variables, then the selection set.
                let mut k = e;
                while k < b.len() && b[k].is_ascii_whitespace() {
                    k += 1;
                }
                let name = if k < b.len() && (b[k].is_ascii_alphabetic() || b[k] == b'_') {
                    let (n, e2) = word_at(k);
                    k = e2;
                    Some(n)
                } else {
                    None
                };
                let Some(open) = doc[k..].find('{').map(|o| o + k) else { break };
                let (fields, end) = root_fields(doc, open);
                ops.push((name, fields));
                i = end;
                continue;
            }
            if w == "fragment" {
                // Skip the fragment body.
                if let Some(open) = doc[e..].find('{').map(|o| o + e) {
                    i = root_fields(doc, open).1;
                    continue;
                }
            }
            i = e;
            continue;
        }
        i += 1;
    }
    ops
}

/// Field names at depth 1 of the selection set starting at `open`, and the index after it.
fn root_fields(doc: &str, open: usize) -> (Vec<String>, usize) {
    let b = doc.as_bytes();
    let mut depth = 0i32;
    let mut paren = 0i32;
    let mut fields = Vec::new();
    let mut k = open;
    let mut expect_field = false;
    while k < b.len() {
        let c = b[k];
        match c {
            b'#' => {
                while k < b.len() && b[k] != b'\n' {
                    k += 1;
                }
                continue;
            }
            b'"' => {
                k += 1;
                while k < b.len() && b[k] != b'"' {
                    k += 1;
                }
            }
            b'(' => paren += 1,
            b')' => paren -= 1,
            b'{' => {
                depth += 1;
                expect_field = depth == 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return (fields, k + 1);
                }
                expect_field = depth == 1;
            }
            _ if depth == 1 && paren == 0 && (c.is_ascii_alphabetic() || c == b'_') => {
                let mut e = k;
                while e < b.len() && (b[e].is_ascii_alphanumeric() || b[e] == b'_') {
                    e += 1;
                }
                let w = &doc[k..e];
                // `alias: field` → the field; `...Fragment` and `on` are not fields.
                let mut n = e;
                while n < b.len() && b[n] == b' ' {
                    n += 1;
                }
                if n < b.len() && b[n] == b':' {
                    k = n + 1;
                    continue;
                }
                if (expect_field || !fields.is_empty()) && w != "on" && w != "__typename" && k > 0 && b[k - 1] != b'.' {
                    fields.push(w.to_string());
                }
                k = e;
                continue;
            }
            _ => {}
        }
        k += 1;
    }
    (fields, b.len())
}

/// Byte ranges of prose in source: comments, and Python docstrings (a triple-quoted string that
/// is a statement of its own).
pub(crate) fn prose_ranges(text: &str, py: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let indent = line.len() - t.len();
        let comment =
            if py { t.starts_with('#') } else { t.starts_with("//") || t.starts_with('*') || t.starts_with("/*") };
        if comment {
            out.push((at + indent, at + line.len()));
        } else if let Some(i) = line.find(if py { " #" } else { " //" }) {
            out.push((at + i, at + line.len()));
        }
        at += line.len();
    }
    if py {
        let mut i = 0;
        while let Some(o) = text[i..].find("\"\"\"") {
            let open = i + o;
            let Some(c) = text[open + 3..].find("\"\"\"") else { break };
            let close = open + 3 + c + 3;
            // A docstring stands alone on its line(s): nothing but whitespace before it.
            let line_start = text[..open].rfind('\n').map(|x| x + 1).unwrap_or(0);
            if text[line_start..open].trim().is_empty() {
                out.push((open, close));
            }
            i = close;
        }
    }
    out
}

/// Identifiers that code generated from operation `name` exposes (StrawberryShake, GraphQL
/// Code Generator, Apollo).
fn generated_names(op: &str) -> Vec<String> {
    let p = pascal(op);
    vec![
        format!("{p}Query"),
        format!("{p}Mutation"),
        format!("{p}Subscription"),
        format!("{p}Document"),
        format!("I{p}Result"),
        format!("use{p}Query"),
        format!("use{p}LazyQuery"),
        format!("use{p}SuspenseQuery"),
        format!("use{p}Mutation"),
        format!("use{p}Subscription"),
    ]
}

/// Whether routes declared in `path` are what the code serves: not a test file's mock server, a
/// fixture, an example's or a benchmark's.
fn serves(path: &str) -> bool {
    // A JVM package path names no folders of the project: `org/acme/samples/shop` is an app.
    let dirs = path.split("src/main/").next().unwrap_or(path);
    !crate::index::is_test_path(path)
        && !dirs.split('/').any(|s| {
            matches!(
                s,
                "example"
                    | "examples"
                    | "sample"
                    | "samples"
                    | "benches"
                    | "benchmarks"
                    | "testData"
                    | "testdata"
                    | "test-data"
            )
        })
}

/// The HTTP routes and GraphQL root fields one file provides, from its text (for comparing two
/// revisions of it without an index). None from a test, fixture or example (see [`serves`]).
pub fn providers_in(path: &str, text: &str) -> Vec<Provider> {
    let mut out = Vec::new();
    if !serves(path) {
        return out;
    }
    match path.rsplit('.').next() {
        Some("py") => python_providers(path, text, &mut out),
        Some("cs") => csharp_providers(path, text, &mut out),
        Some("rs") => routes::rust(path, text, &mut out),
        Some("go") => routes::go(path, text, &mut out),
        Some("js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts") => routes::javascript(path, text, &mut out),
        Some("java" | "kt" | "kts") => routes::jvm(path, text, &mut out),
        Some("rb") => routes::ruby(path, text, &mut out),
        Some("php") => routes::php(path, text, &mut out),
        _ => {}
    }
    out
}

/// The routes and fields these files provide together: each route with the prefixes the other files
/// mount its router under. For comparing two revisions without an index.
pub fn mounted(files: &[(&str, &str)]) -> Vec<Provider> {
    let served: Vec<(&str, &str)> = files.iter().filter(|(p, _)| serves(p)).copied().collect();
    let mut out: Vec<Provider> = served.iter().flat_map(|(p, t)| providers_in(p, t)).collect();
    routes::mount(&mut out, &served);
    out
}

/// Whether a route's path at `start..end` is in a literal: `"/path`, `'path`, `${base}/path`,
/// `https://host/path`, ending where a string or a path segment ends.
pub(crate) fn in_literal(text: &str, start: usize, end: usize, py: bool) -> bool {
    let b = text.as_bytes();
    let before = if start > 0 { b[start - 1] } else { b' ' };
    let quote = |c: u8| c == b'"' || c == b'\'' || (c == b'`' && !py);
    let starts = quote(before)
        || (before == b'/' && start >= 2 && {
            let c = b[start - 2];
            quote(c) || c.is_ascii_alphanumeric() || matches!(c, b'}' | b'.' | b':' | b'-' | b'+')
        });
    let after = b.get(end).copied().unwrap_or(b'"');
    starts && (quote(after) || matches!(after, b'/' | b'?' | b'{' | b'$' | b'#'))
}

pub fn build(root: &Path, idx: &CodeIndex) -> Contracts {
    let start = std::time::Instant::now();
    let mut c = Contracts::default();

    // 1. Providers, from indexed code.
    let mut providers = Vec::new();
    // The files that serve routes or mount those that do, with their text.
    let mut served = Vec::new();
    for f in idx.files.iter().filter(|f| serves(&f.path)) {
        let text = f.text();
        let before = providers.len();
        match f.lang.name() {
            "python" => python_providers(&f.path, &text, &mut providers),
            "csharp" => csharp_providers(&f.path, &text, &mut providers),
            "rust" => routes::rust(&f.path, &text, &mut providers),
            "go" => routes::go(&f.path, &text, &mut providers),
            "javascript" | "typescript" | "tsx" => routes::javascript(&f.path, &text, &mut providers),
            "java" | "kotlin" => routes::jvm(&f.path, &text, &mut providers),
            "ruby" => routes::ruby(&f.path, &text, &mut providers),
            "php" => routes::php(&f.path, &text, &mut providers),
            _ => {}
        }
        if providers.len() > before || routes::mounts(&text) {
            served.push((f.path.as_str(), text));
        }
    }
    let served: Vec<(&str, &str)> = served.iter().map(|(p, t)| (*p, &**t)).collect();
    routes::mount(&mut providers, &served);
    c.stats.graphql_resolvers = providers.iter().filter(|p| p.key.starts_with("graphql:")).count();
    c.stats.http_routes = providers.iter().filter(|p| p.key.starts_with("http:")).count();
    let provider_lang: HashMap<String, String> =
        providers.iter().map(|p| (p.key.clone(), p.path.rsplit('.').next().unwrap_or("").to_string())).collect();
    for p in providers {
        c.providers.entry(p.path.clone()).or_default().push(p);
    }
    let gql_fields: BTreeSet<String> =
        provider_lang.keys().filter_map(|k| k.strip_prefix("graphql:").map(String::from)).collect();

    // 2. GraphQL documents (not schema files) and the code generated from them: the checkout's,
    //    or those of the commit an index of a commit's tree was built from.
    let docs: Vec<(String, std::sync::Arc<str>)> = match &idx.docs {
        Some(d) => d.clone(),
        None => {
            let mut walker = ignore::WalkBuilder::new(root);
            walker.hidden(false).filter_entry(|e| {
                !e.file_name().to_str().is_some_and(crate::index::skip_dir) && e.file_name() != ".git"
            });
            walker
                .build()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "graphql" || x == "gql"))
                .filter_map(|e| {
                    let p = e.path();
                    let rel = p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/");
                    Some((rel, std::fs::read_to_string(p).ok()?.into()))
                })
                .collect()
        }
    };
    for (rel, doc) in docs {
        let fname = rel.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
        if fname.contains("schema") || rel.contains("/generated/") {
            continue;
        }
        let ops = graphql_operations(&doc);
        if ops.is_empty() {
            continue;
        }
        c.stats.documents += 1;
        c.stats.operations += ops.len();
        let scope = top_dir(&rel).to_string();
        for (name, fields) in &ops {
            let wanted: Vec<&String> = fields.iter().filter(|f| gql_fields.contains(*f)).collect();
            for f in &wanted {
                c.consumers
                    .entry(format!("graphql:{f}"))
                    .or_default()
                    .insert(rel.clone(), format!("operation {}", name.as_deref().unwrap_or(f)));
            }
            let Some(n) = name else { continue };
            // Code using what is generated from this operation consumes the operation's fields.
            let mut users: BTreeSet<String> = BTreeSet::new();
            for g in generated_names(n) {
                for (user, _) in idx.files_using(&g) {
                    if top_dir(user) == scope && user != rel {
                        users.insert(user.to_string());
                    }
                }
            }
            // StrawberryShake (C#): `client.Orders.ExecuteAsync(…)` / `.Watch(…)` and `IOrdersResult`,
            // `IOrders_Orders` types. The bare name alone also matches namespaces and classes.
            let p = pascal(n);
            let marks = [format!(".{p}.ExecuteAsync"), format!(".{p}.Watch("), format!("I{p}Result"), format!("I{p}_")];
            for (user, _) in idx.files_using(&p).into_iter().chain(idx.files_using(&format!("I{p}Result"))) {
                if user.ends_with(".cs")
                    && top_dir(user) == scope
                    && idx.file_content(user).is_some_and(|t| marks.iter().any(|m| t.contains(m.as_str())))
                {
                    users.insert(user.to_string());
                }
            }
            for u in &users {
                for f in &wanted {
                    c.consumers
                        .entry(format!("graphql:{f}"))
                        .or_default()
                        .entry(u.clone())
                        .or_insert_with(|| format!("uses {} from {rel}", pascal(n)));
                }
            }
            c.document_users.entry(rel.clone()).or_default().extend(users);
        }
    }

    // 3. Queries embedded in code (another language than the resolver), and HTTP path literals.
    static EMBEDDED: OnceLock<Regex> = OnceLock::new();
    let embedded =
        re(&EMBEDDED, r"\b(?:query|mutation|subscription)\b\s*(\w+)?\s*(?:\([^)]*\))?\s*\{\s*(?:\w+\s*:\s*)?(\w+)");
    let routes: Vec<(String, String, String)> = provider_lang
        .iter()
        .filter_map(|(k, lang)| {
            let path = k.strip_prefix("http:")?.split_once(' ')?.1;
            let pre = static_prefix(path);
            (pre.len() >= 5 && pre.matches('/').count() >= 2)
                .then(|| (k.clone(), pre.trim_start_matches('/').to_string(), lang.clone()))
        })
        .collect();
    let route_ac = aho_corasick::AhoCorasickBuilder::new()
        .ascii_case_insensitive(true)
        .build(routes.iter().map(|r| r.1.as_str()))
        .ok();
    for f in &idx.files {
        let ext = f.path.rsplit('.').next().unwrap_or("");
        let text = &*f.text();
        if text.contains("query") || text.contains("mutation") || text.contains("subscription") {
            for m in embedded.captures_iter(text) {
                let field = &m[2];
                let key = format!("graphql:{field}");
                if provider_lang.contains_key(&key) && !c.providers.contains_key(&f.path) {
                    c.consumers
                        .entry(key)
                        .or_default()
                        .entry(f.path.clone())
                        .or_insert_with(|| format!("embedded {}", m.get(1).map_or(field, |n| n.as_str())));
                }
            }
        }
        if let Some(ac) = &route_ac {
            let py = ext == "py";
            let mut prose: Option<Vec<(usize, usize)>> = None;
            for m in ac.find_iter(text) {
                let (key, _, lang) = &routes[m.pattern().as_usize()];
                if lang == ext {
                    continue;
                }
                // Not prose: docstrings and comments name routes too.
                if !in_literal(text, m.start(), m.end(), py) {
                    continue;
                }
                let ranges = prose.get_or_insert_with(|| prose_ranges(text, py));
                if ranges.iter().any(|&(a, z)| m.start() >= a && m.start() < z) {
                    continue;
                }
                c.consumers
                    .entry(key.clone())
                    .or_default()
                    .entry(f.path.clone())
                    .or_insert_with(|| "calls the route".into());
            }
        }
    }
    // A provider file never consumes its own contract.
    for (path, ps) in &c.providers {
        for p in ps {
            if let Some(m) = c.consumers.get_mut(&p.key) {
                m.remove(path);
            }
        }
    }
    c.consumers.retain(|_, v| !v.is_empty());
    c.stats.linked_keys = c.consumers.len();
    c.stats.consumer_files = c.consumers.values().flat_map(|m| m.keys()).collect::<BTreeSet<_>>().len();
    c.stats.build_ms = start.elapsed().as_millis() as u64;
    c
}

impl Contracts {
    /// Consumers of the contracts a change to `path` touches (`symbols`: changed symbol names;
    /// a changed operation document stands for all its generated users).
    pub fn impacted_by(&self, path: &str, symbols: &BTreeSet<&str>) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(ps) = self.providers.get(path) {
            for p in ps.iter().filter(|p| symbols.contains(p.symbol.as_str())) {
                for (user, how) in self.consumers.get(&p.key).into_iter().flatten() {
                    out.push((user.clone(), format!("{} ({how})", p.key)));
                }
            }
        }
        if let Some(users) = self.document_users.get(path) {
            for u in users {
                out.push((u.clone(), format!("generated from {path}")));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_operations_and_providers() {
        let doc = "# c\nquery orderTotals($a: String!, $b: ID!) {\n  orderTotals(grouping: $a, storeId: $b) { unit x y }\n  me: currentUser { id }\n}\nfragment F on T { a }\nmutation { setOrder(id: 1) { ok } }\n";
        let ops = graphql_operations(doc);
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0].0.as_deref(), Some("orderTotals"));
        assert_eq!(ops[0].1, vec!["orderTotals", "currentUser"]);
        assert_eq!(ops[1].1, vec!["setOrder"]);

        let py = "import strawberry\n@strawberry.type\nclass Query:\n    @strawberry.field\n    async def order_totals(self, info) -> int:\n        return 1\n    @strawberry.field(name=\"me\")\n    def current_user(self) -> int: ...\n    order: int = strawberry.field(resolver=get_order)\n";
        let mut out = Vec::new();
        python_providers("api/schema.py", py, &mut out);
        let keys: Vec<(&str, &str)> = out.iter().map(|p| (p.key.as_str(), p.symbol.as_str())).collect();
        assert_eq!(
            keys,
            vec![
                ("graphql:orderTotals", "order_totals"),
                ("graphql:me", "current_user"),
                ("graphql:order", "get_order")
            ]
        );

        let fast = "router = APIRouter(prefix=\"/api/orders\")\n@router.get(\"/{order_id}/status\")\nasync def order_status(order_id: int): ...\n";
        let mut out = Vec::new();
        python_providers("api/orders.py", fast, &mut out);
        assert_eq!(out[0].key, "http:GET /api/orders/{}/status");

        let cs = "[ApiController]\n[Route(\"api/[controller]\")]\npublic class LoginController : ControllerBase\n{\n    [HttpPost(\"verify\")]\n    public async Task<IActionResult> Verify(VerifyRequest r)\n    { }\n}\n";
        let mut out = Vec::new();
        csharp_providers("Api/LoginController.cs", cs, &mut out);
        assert_eq!(out[0].key, "http:POST /api/login/verify");
        assert_eq!(out[0].symbol, "Verify");
        assert_eq!(pascal("orderTotals"), "OrderTotals");
    }

    #[test]
    fn a_route_written_over_several_lines_is_the_same_route() {
        let keys = |path: &str, text: &str| -> Vec<(String, String, usize)> {
            providers_in(path, text).into_iter().map(|p| (p.key, p.symbol, p.line)).collect()
        };
        let route = |k: &str, s: &str, l: usize| (k.to_string(), s.to_string(), l);
        let fast = r#"router = APIRouter()

@router.get(
    "/api/orders/{order_id}",
    summary="One order :) (with its lines",  # not a ")"
    description="""It's
    long (""",
    responses={
        404: {"description": "none"},
        410: {"description": "gone"},
        422: {"description": "bad id"},
        500: {"description": "ours"},
    },
)
@cached(
    seconds=60,
)
async def get_order(order_id: str): ...

@router.post(  # makes one
    path="/api/orders",
)
def make_order(): ...

@router.delete("/api/orders")
def clear(): ...
"#;
        assert_eq!(
            keys("shop/orders.py", fast),
            [
                route("http:GET /api/orders/{}", "get_order", 18),
                route("http:POST /api/orders", "make_order", 23),
                route("http:DELETE /api/orders", "clear", 26)
            ]
        );
        let gql = "import strawberry\nclass Query:\n    @strawberry.field(\n        name=\"bestSellers\",\n        description=\"The ten best\",\n    )\n    def top(self) -> int: ...\n";
        assert_eq!(keys("shop/schema.py", gql), [route("graphql:bestSellers", "top", 7)]);
        let cs = "app.MapGet(\n    \"/api/orders/{id}\",\n    GetOrder);\n// app.MapGet(\"/old\", Old);\napp.MapPost(\"/api/orders\", MakeOrder);\n";
        assert_eq!(
            keys("Api/Program.cs", cs),
            [route("http:GET /api/orders/{}", "GetOrder", 1), route("http:POST /api/orders", "MakeOrder", 5)]
        );
        let attributes = "    [ProducesResponseType(404)]\n".repeat(8);
        let cs = format!(
            "[Route(\"api/orders\")]\npublic class OrdersController\n{{\n    [HttpGet(\"{{id}}\")]\n{attributes}    public Order Get(int id) => null;\n    [HttpDelete] public void Clear() {{ }}\n    public void Other() {{ }}\n}}\n"
        );
        assert_eq!(
            keys("Api/OrdersController.cs", &cs),
            [route("http:GET /api/orders/{}", "Get", 13), route("http:DELETE /api/orders", "Clear", 14)]
        );
    }

    #[test]
    fn a_test_files_routes_are_not_served() {
        let go = "import \"net/http\"\nfunc main() {\n\thttp.HandleFunc(\"GET /items\", list)\n}\n";
        assert_eq!(providers_in("cmd/api/main.go", go)[0].key, "http:GET /items");
        assert!(providers_in("cmd/api/main_test.go", go).is_empty(), "a mock server in a test");
        let fast = "app = FastAPI()\n@app.post(\"/items\")\ndef create_item(): ...\n";
        assert!(!providers_in("api/items.py", fast).is_empty());
        assert!(providers_in("resources/test/fixtures/fastapi/FAST001.py", fast).is_empty(), "a lint rule's fixture");
        assert!(providers_in("documentation/examples/adapter/main.go", go).is_empty(), "an example's server");
    }
}
