//! HTTP routes declared in Rust (axum, actix-web, Rocket), JavaScript and TypeScript (Express,
//! Fastify, Hono, Koa, NestJS, Next.js), Go (net/http, gin, echo, chi, gorilla, fiber,
//! go-restful, route tables), Java and Kotlin (Spring, ktor), Ruby (Rails, Sinatra) and PHP
//! (Laravel), read from a file's text, under the prefixes the same file mounts them at (axum's
//! `.nest`, Express's `app.use`, Hono's `app.route`, gin's and echo's `Group`, Spring's class
//! mapping, Rails' `namespace`, Laravel's `prefix` groups); [`mount`] then adds the prefix
//! another file mounts a router's file under.

mod jvm;
mod php;
mod ruby;

pub(super) use jvm::jvm;
pub(super) use php::php;
pub(super) use ruby::ruby;

use std::collections::HashMap;
use std::sync::OnceLock;

use regex::Regex;

use super::{Provider, norm_path, re};

/// Whether `text` holds any of `marks`. Every file of a language is checked, so the marks are
/// few and distinctive: one `contains` reads vscode's 244 MB of TypeScript in about 10 ms, where
/// a multi-pattern search keyed on common first bytes took 400.
fn holds(marks: &[&str], text: &str) -> bool {
    marks.iter().any(|m| text.contains(m))
}

/// The 1-based line `at` (a byte offset) is on.
fn line_at(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// The handler a route's arguments end with, when it's a name: `auth, users::list)` is `list`.
/// None for a handler written in place: `(req, res) => this.handle(req, res))` isn't named `res`.
fn last_name(args: &str) -> Option<String> {
    if args.contains("=>") || args.contains("function") || args.contains("func(") {
        return None;
    }
    let last = args.rsplit(',').map(str::trim).find(|a| !a.is_empty())?;
    let last = last.trim_end_matches([')', ';', ' ']);
    let name = last.rsplit(['.', ':']).next()?;
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')).then(|| name.to_string())
}

/// The name a call at `at` (the `.` of `app.get(`) is made on: `app`.
fn receiver(text: &str, at: usize) -> &str {
    let before = &text[..at];
    let start = before.rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$')).map_or(0, |i| i + 1);
    &before[start..]
}

fn push(out: &mut Vec<Provider>, path: &str, method: &str, route: &str, symbol: Option<String>, line: usize) {
    let key = format!("http:{method} {}", norm_path(route));
    if out.iter().any(|p| p.key == key && p.path == path) {
        return;
    }
    let symbol = symbol.unwrap_or_else(|| format!("{method} {route}"));
    out.push(Provider { key, path: path.into(), symbol, line });
}

/// A Rust file's code: up to its `#[cfg(test)]` module, with comment lines blank, so a mock
/// server in a test or an example in a doc comment isn't a route. Lines keep their numbers.
fn rust_code(text: &str) -> String {
    let end = text.find("\n#[cfg(test)]").map_or(text.len(), |at| at + 1);
    text[..end].lines().map(|l| if l.trim_start().starts_with("//") { "" } else { l }).collect::<Vec<_>>().join("\n")
}

/// The byte just past the bracket that closes the one opening at `open` (`(`, `{` or `[`),
/// skipping strings.
fn closing(text: &str, open: usize) -> Option<usize> {
    let b = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i];
        if in_str {
            if c == b'\\' {
                i += 1;
            } else if c == b'"' {
                in_str = false;
            }
        } else {
            match c {
                b'"' => in_str = true,
                b'(' | b'{' | b'[' => depth += 1,
                b')' | b'}' | b']' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(i + 1);
                    }
                }
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// What an axum `.nest("/api", x)` puts under its prefix in the same file: `x` written in place
/// (`Router::new().route(…)`), a `let x = Router::new()…;` binding, or a function this file
/// defines. Each is `(prefix, where the nest is, the span it covers)`.
fn rust_nests(code: &str) -> Vec<(String, usize, std::ops::Range<usize>)> {
    static NEST: OnceLock<Regex> = OnceLock::new();
    let nest = re(&NEST, r#"\.nest\(\s*"([^"]*)"\s*,\s*"#);
    let mut out = Vec::new();
    for c in nest.captures_iter(code) {
        let (at, arg) = (c.get(0).map_or(0, |m| m.start()), c.get(0).map_or(0, |m| m.end()));
        let call_end = code[..arg].rfind('(').and_then(|o| closing(code, o)).unwrap_or(code.len());
        let rest = &code[arg..call_end];
        let ident: String = rest.chars().take_while(|ch| ch.is_alphanumeric() || *ch == '_' || *ch == ':').collect();
        let after = rest[ident.len()..].trim_start();
        let span = if ident.is_empty() || ident.contains("::new") || rest.starts_with("Router::") {
            Some(arg..call_end)
        } else if after.starts_with('(') && !ident.contains("::") {
            // A function of this file: its body.
            let def = Regex::new(&format!(r"\bfn\s+{}\s*[(<]", regex::escape(&ident))).ok();
            def.and_then(|d| d.find(code)).and_then(|m| {
                let open = m.end() + code[m.end()..].find('{')?;
                Some(m.start()..closing(code, open)?)
            })
        } else if !after.starts_with('(') {
            // A binding made earlier: `let api = Router::new()…;`.
            let def = Regex::new(&format!(r"\blet\s+(?:mut\s+)?{}\s*(?::[^=]+)?=", regex::escape(&ident))).ok();
            def.and_then(|d| d.find_iter(&code[..at]).last()).map(|m| {
                let end = code[m.end()..].find(';').map_or(at, |e| m.end() + e);
                m.start()..end
            })
        } else {
            None
        };
        if let Some(span) = span.filter(|s| !s.contains(&at)) {
            out.push((c[1].to_string(), at, span));
        }
    }
    out
}

/// The prefixes the nests in this file put a route at `at` under, outermost first.
fn nested_prefix(nests: &[(String, usize, std::ops::Range<usize>)], mut at: usize) -> String {
    let mut parts = Vec::new();
    for _ in 0..6 {
        let Some((p, site, _)) = nests.iter().filter(|n| n.2.contains(&at)).min_by_key(|n| n.2.len()) else { break };
        parts.push(p.trim_matches('/'));
        at = *site;
    }
    parts.iter().rev().filter(|p| !p.is_empty()).fold(String::new(), |acc, p| format!("{acc}/{p}"))
}

/// axum's `.route("/items/{id}", get(show).delete(remove))`, under the `.nest` prefixes of the
/// same file, and actix-web's and Rocket's `#[get("/items/{id}")]` on the handler.
pub(super) fn rust(path: &str, text: &str, out: &mut Vec<Provider>) {
    if !holds(&[".route(", "#[get(", "#[post(", "#[put(", "#[patch(", "#[delete(", "::get(\"", "::post(\""], text) {
        return;
    }
    let code = rust_code(text);
    let text = code.as_str();
    static ROUTE: OnceLock<Regex> = OnceLock::new();
    static VERB: OnceLock<Regex> = OnceLock::new();
    static ATTR: OnceLock<Regex> = OnceLock::new();
    static FN: OnceLock<Regex> = OnceLock::new();
    if text.contains(".route(") {
        // The arguments, with parentheses nested two deep: `get(a).post(b)`, `get(h::list)`.
        let route = re(&ROUTE, r#"\.route\(\s*"([^"]+)"\s*,((?:[^()]|\((?:[^()]|\([^()]*\))*\))*)\)"#);
        let verb = re(&VERB, r"\b(get|post|put|patch|delete|head|options|any)\(\s*([\w:]*)");
        let nests = if text.contains(".nest(") { rust_nests(text) } else { Vec::new() };
        for c in route.captures_iter(text) {
            let at = c.get(0).map_or(0, |m| m.start());
            let line = line_at(text, at);
            let pre = nested_prefix(&nests, at);
            let full =
                if pre.is_empty() { c[1].to_string() } else { format!("{pre}/{}", c[1].trim_start_matches('/')) };
            for v in verb.captures_iter(&c[2]) {
                let method = if &v[1] == "any" { "ANY".to_string() } else { v[1].to_ascii_uppercase() };
                let symbol = v[2].rsplit("::").next().filter(|s| !s.is_empty()).map(String::from);
                push(out, path, &method, &full, symbol, line);
            }
        }
    }
    if text.contains("#[") {
        let attr = re(&ATTR, r#"^\s*#\[(?:\w+::)?(get|post|put|patch|delete|head)\(\s*"([^"]*)""#);
        let func = re(&FN, r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)");
        let lines: Vec<&str> = text.lines().collect();
        for (i, l) in lines.iter().enumerate() {
            let Some(c) = attr.captures(l) else { continue };
            let handler = lines.iter().enumerate().skip(i + 1).take(6).find_map(|(j, x)| Some((j, func.captures(x)?)));
            if let Some((j, f)) = handler {
                push(out, path, &c[1].to_ascii_uppercase(), &c[2], Some(f[1].to_string()), j + 1);
            }
        }
    }
}

/// Programs that send requests rather than serve them: `axios.get("/api/x")` is a consumer.
const CLIENTS: &[&str] =
    &["axios", "http", "https", "request", "superagent", "supertest", "got", "ky", "fetch", "client"];

/// Express, Fastify, Hono and Koa's `app.get("/path", …)`, NestJS controllers, and Next.js route
/// handlers (`app/**/route.ts`) and API routes (`pages/api/**`).
pub(super) fn javascript(path: &str, text: &str, out: &mut Vec<Provider>) {
    static NEXT_APP: OnceLock<Regex> = OnceLock::new();
    static CALL: OnceLock<Regex> = OnceLock::new();
    static CONTROLLER: OnceLock<Regex> = OnceLock::new();
    static DECORATOR: OnceLock<Regex> = OnceLock::new();
    static METHOD: OnceLock<Regex> = OnceLock::new();
    if let Some((route, app)) = next_route(path) {
        if app {
            let export = re(
                &NEXT_APP,
                r"(?m)^export\s+(?:async\s+function|function|const)\s+(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\b",
            );
            for c in export.captures_iter(text) {
                let line = line_at(text, c.get(0).map_or(0, |m| m.start()));
                push(out, path, &c[1], &route, Some(c[1].to_string()), line);
            }
        } else if text.contains("export default") {
            push(out, path, "ANY", &route, Some("default".into()), 1);
        }
        return;
    }
    // Imports, not words: "express" alone is in every "expression".
    let server = [
        "express'",
        "express\"",
        "express.Router",
        "fastify'",
        "fastify\"",
        "hono'",
        "hono\"",
        "koa-router",
        "itty-router",
    ];
    if holds(&server, text) {
        // From the `.`, which a search can jump to; the receiver is read backwards from there.
        let call = re(&CALL, r#"\.(get|post|put|patch|delete|all)\(\s*['"`](/[^'"`]*)['"`]\s*,([^\n]*)"#);
        let calls: Vec<_> = call
            .captures_iter(text)
            .map(|c| {
                let at = c.get(0).map_or(0, |m| m.start());
                (receiver(text, at).to_string(), c, at)
            })
            .filter(|(r, _, _)| !r.is_empty() && !CLIENTS.contains(&r.as_str()))
            .collect();
        let receivers: std::collections::HashSet<&str> = calls.iter().map(|(r, _, _)| r.as_str()).collect();
        let prefix = js_local_mounts(text, &receivers);
        for (recv, c, at) in &calls {
            let method = if &c[1] == "all" { "ANY".to_string() } else { c[1].to_ascii_uppercase() };
            let route = match prefix.get(recv.as_str()) {
                Some(p) => format!("{}/{}", p.trim_end_matches('/'), c[2].trim_start_matches('/')),
                None => c[2].to_string(),
            };
            push(out, path, &method, &route, last_name(&c[3]), line_at(text, *at));
        }
    }
    if text.contains("@Controller(") {
        let controller = re(&CONTROLLER, r#"@Controller\(\s*(?:['"`]([^'"`]*)['"`])?"#);
        let decorator = re(&DECORATOR, r#"^\s*@(Get|Post|Put|Patch|Delete|All)\(\s*(?:['"`]([^'"`]*)['"`])?"#);
        let method = re(&METHOD, r"^\s*(?:(?:public|private|protected|static|async)\s+)*([A-Za-z_$][\w$]*)\s*\(");
        let lines: Vec<&str> = text.lines().collect();
        let mut base = String::new();
        for (i, l) in lines.iter().enumerate() {
            if let Some(c) = controller.captures(l) {
                base = c.get(1).map_or("", |m| m.as_str()).to_string();
                continue;
            }
            let Some(c) = decorator.captures(l) else { continue };
            let sub = c.get(2).map_or("", |m| m.as_str());
            let full = format!("/{}/{}", base.trim_matches('/'), sub.trim_start_matches('/'));
            let verb = if &c[1] == "All" { "ANY".to_string() } else { c[1].to_ascii_uppercase() };
            // The method under the decorators (and any other decorators between).
            let handler = lines
                .iter()
                .enumerate()
                .skip(i + 1)
                .take(8)
                .filter(|(_, x)| !x.trim_start().starts_with('@'))
                .find_map(|(j, x)| Some((j, method.captures(x)?[1].to_string())));
            if let Some((j, m)) = handler {
                push(out, path, &verb, full.trim_end_matches('/'), Some(m), j + 1);
            }
        }
    }
}

/// The prefix each router of a JS file is mounted under in the same file: `app.use("/api", v1)`
/// or Hono's `app.route("/api", v1)`, where `v1` declares routes here and isn't imported. Through
/// routers mounted on routers.
fn js_local_mounts(text: &str, receivers: &std::collections::HashSet<&str>) -> HashMap<String, String> {
    static MOUNT: OnceLock<Regex> = OnceLock::new();
    let mut out = HashMap::new();
    if !(text.contains(".use(") || text.contains(".route(")) {
        return out;
    }
    let mount = re(&MOUNT, r#"\.(?:use|route)\(\s*['"`](/[^'"`]*)['"`]\s*,([^\n]*)"#);
    // child → (parent, prefix)
    let mut parent: HashMap<String, (String, String)> = HashMap::new();
    for c in mount.captures_iter(text) {
        let at = c.get(0).map_or(0, |m| m.start());
        let args = c[2].trim().trim_end_matches([';', ' ']).trim_end_matches(')');
        let last = args.rsplit(',').next().unwrap_or(args).trim();
        if receivers.contains(last) && import_of(text, last).is_none() {
            parent.insert(last.to_string(), (receiver(text, at).to_string(), c[1].to_string()));
        }
    }
    for child in parent.keys() {
        let (mut at, mut parts) = (child.as_str(), Vec::new());
        while let Some((up, p)) = parent.get(at) {
            if parts.len() == 6 {
                break;
            }
            parts.push(p.trim_matches('/'));
            at = up;
        }
        let full = parts.iter().rev().filter(|p| !p.is_empty()).fold(String::new(), |acc, p| format!("{acc}/{p}"));
        out.insert(child.clone(), full);
    }
    out
}

/// A Next.js route from a file's path: `app/api/items/[id]/route.ts` is `/api/items/{id}` (a route
/// handler: true), `pages/api/items/index.ts` is `/api/items` (an API route: false).
fn next_route(path: &str) -> Option<(String, bool)> {
    let segs: Vec<&str> = path.split('/').collect();
    let (file, dirs) = segs.split_last()?;
    let (stem, ext) = file.rsplit_once('.')?;
    if !matches!(ext, "ts" | "js" | "tsx" | "jsx" | "mjs") {
        return None;
    }
    let param = |s: &str| -> String {
        let inner = s.trim_start_matches('[').trim_end_matches(']').trim_start_matches("...");
        if s.starts_with('[') { format!("{{{inner}}}") } else { s.to_string() }
    };
    if stem == "route"
        && let Some(at) = dirs.iter().position(|d| *d == "app")
    {
        // Route groups `(admin)` and parallel slots `@modal` aren't in the URL.
        let parts: Vec<String> = dirs[at + 1..]
            .iter()
            .filter(|d| !(d.starts_with('(') && d.ends_with(')')) && !d.starts_with('@'))
            .map(|d| param(d))
            .collect();
        return Some((format!("/{}", parts.join("/")), true));
    }
    let at = dirs.windows(2).position(|w| w == ["pages", "api"])?;
    let mut parts: Vec<String> = dirs[at + 1..].iter().map(|d| param(d)).collect();
    if stem != "index" {
        parts.push(param(stem));
    }
    Some((format!("/{}", parts.join("/")), false))
}

/// net/http's `mux.HandleFunc("GET /items/{id}", show)`, gorilla's `.HandleFunc(…).Methods("GET")`,
/// gin's and echo's `r.GET(…)` (with `Group` prefixes), chi's and fiber's `r.Get(…)`.
pub(super) fn go(path: &str, text: &str, out: &mut Vec<Provider>) {
    static GROUP: OnceLock<Regex> = OnceLock::new();
    static HANDLE: OnceLock<Regex> = OnceLock::new();
    static METHODS: OnceLock<Regex> = OnceLock::new();
    static VERB: OnceLock<Regex> = OnceLock::new();
    let frameworks = ["net/http", "gin-gonic", "labstack/echo", "go-chi", "gorilla/mux", "gofiber"];
    if !holds(&frameworks, text) {
        return;
    }
    // `v1 := r.Group("/v1")`: what each group variable adds in front.
    let group = re(&GROUP, r#"(\w+)\s*:?=\s*(\w+)\.Group\(\s*"([^"]*)""#);
    let mut prefix: HashMap<String, String> = HashMap::new();
    for c in group.captures_iter(text) {
        let parent = prefix.get(&c[2]).cloned().unwrap_or_default();
        prefix.insert(c[1].to_string(), format!("{}/{}", parent.trim_end_matches('/'), c[3].trim_start_matches('/')));
    }
    let under = |recv: &str, route: &str| match prefix.get(recv) {
        Some(p) => format!("{}/{}", p.trim_end_matches('/'), route.trim_start_matches('/')),
        None => route.to_string(),
    };
    let handle = re(&HANDLE, r#"\.(?:HandleFunc|Handle)\(\s*"([^"]+)"\s*,([^\n]*)"#);
    let methods = re(&METHODS, r#"\.Methods\(\s*"([A-Z]+)""#);
    for c in handle.captures_iter(text) {
        let at = c.get(0).map_or(0, |m| m.start());
        // Go 1.22 patterns carry the method: "GET /items/{id}".
        let (method, route) = match c[1].split_once(' ') {
            Some((m, r)) if m.chars().all(|ch| ch.is_ascii_uppercase()) => (m.to_string(), r.trim().to_string()),
            _ => (methods.captures(&c[2]).map_or("ANY".to_string(), |m| m[1].to_string()), c[1].to_string()),
        };
        let args = c[2].split(").Methods(").next().unwrap_or(&c[2]);
        push(out, path, &method, &under(receiver(text, at), &route), last_name(args), line_at(text, at));
    }
    // Title-case verbs are chi's, fiber's and most routers' (`r.Get("/query", h)`); a client's
    // `Get(url)` takes no handler, and the pattern wants one.
    let verb =
        re(&VERB, r#"\.(GET|POST|PUT|PATCH|DELETE|Any|Get|Post|Put|Patch|Delete|All)\(\s*"(/[^"]*)"\s*,([^\n]*)"#);
    for c in verb.captures_iter(text) {
        let m = &c[1];
        let at = c.get(0).map_or(0, |m| m.start());
        // A request's body or options (`c.Post("/x", "application/json", body)`, `c.Get("/x", nil)`),
        // not a handler.
        let arg = c[3].trim_start();
        if CLIENTS.contains(&receiver(text, at)) || arg.starts_with(['"', '`']) || arg.starts_with("nil") {
            continue;
        }
        let method = if matches!(m, "Any" | "All") { "ANY".to_string() } else { m.to_ascii_uppercase() };
        push(out, path, &method, &under(receiver(text, at), &c[2]), last_name(&c[3]), line_at(text, at));
    }
    go_data(path, text, out);
}

/// A Go string constant of this file: `podsPath = "/pods"` (in a `const` block or alone).
fn go_const(text: &str, name: &str) -> Option<String> {
    let def =
        Regex::new(&format!(r#"(?m)^\s*(?:const\s+)?{}\s*(?:string\s*)?=\s*"([^"]*)""#, regex::escape(name))).ok()?;
    def.captures(text).map(|c| c[1].to_string())
}

/// Routes Go declares as data: go-restful's `ws.Path("/run")` then
/// `ws.Route(ws.POST("/{pod}").To(h))`, the receiver's path read in order since one variable is
/// often reused for the next service; and route tables, `{Pattern: "/load", Handler: h}`, as
/// caddy's admin API declares them. A path may be a string constant of the file.
fn go_data(path: &str, text: &str, out: &mut Vec<Provider>) {
    static WS_PATH: OnceLock<Regex> = OnceLock::new();
    static WS_ROUTE: OnceLock<Regex> = OnceLock::new();
    static TO: OnceLock<Regex> = OnceLock::new();
    static TABLE: OnceLock<Regex> = OnceLock::new();
    let value = |lit: Option<regex::Match>, name: Option<regex::Match>| match (lit, name) {
        (Some(l), _) => Some(l.as_str().to_string()),
        (None, Some(n)) => go_const(text, n.as_str()),
        _ => None,
    };
    if text.contains("go-restful") {
        // Any argument: one that isn't a literal or a constant (`Path(root())`) makes the path unknown.
        let ws_path = re(&WS_PATH, r#"(\w+)\s*\.\s*Path\(\s*(?:"([^"]*)"\s*\)|(\w+)\s*\)|[^\n]*)"#);
        let ws_route =
            re(&WS_ROUTE, r#"\b(\w+)\.(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\(\s*(?:"([^"]*)"|(\w+))\s*\)"#);
        let to = re(&TO, r"\.\s*To\(([^\n]*)");
        let mut paths: Vec<(usize, String, Option<String>)> = ws_path
            .captures_iter(text)
            .map(|c| (c.get(0).map_or(0, |m| m.start()), c[1].to_string(), value(c.get(2), c.get(3))))
            .collect();
        paths.sort_by_key(|p| p.0);
        for c in ws_route.captures_iter(text) {
            let (at, end) = (c.get(0).map_or(0, |m| m.start()), c.get(0).map_or(0, |m| m.end()));
            let Some(route) = value(c.get(3), c.get(4)) else { continue };
            let base = paths.iter().rev().find(|p| p.0 < at && p.1 == c[1]).map(|p| p.2.clone());
            // A service whose path isn't a literal or a constant of this file: its routes' full
            // paths aren't known.
            let Some(base) = base.unwrap_or(Some(String::new())) else { continue };
            let full = format!("{}/{}", base.trim_end_matches('/'), route.trim_start_matches('/'));
            let full = if full.len() > 1 { full.trim_end_matches('/').to_string() } else { full };
            // The handler: `.To(h)` before the next route.
            let window = &text[end..text.len().min(end + 300)];
            let window = window.split(".Route(").next().unwrap_or(window);
            let handler = to.captures(window).and_then(|t| {
                let a = t[1].trim_end();
                let a = a.strip_suffix(").").or_else(|| a.strip_suffix(')')).unwrap_or(a);
                last_name(a)
            });
            push(out, path, &c[2], &full, handler, line_at(text, at));
        }
    }
    if text.contains("Pattern:") && text.contains("Handler:") {
        let table = re(&TABLE, r#"Pattern:\s*(?:"([^"]*)"|(\w+))\s*,\s*Handler:\s*([^\n]*)"#);
        for c in table.captures_iter(text) {
            let Some(route) = value(c.get(1), c.get(2)).filter(|r| r.starts_with('/')) else { continue };
            let at = c.get(0).map_or(0, |m| m.start());
            let h = c[3].trim_end().trim_end_matches([',', '}']);
            push(out, path, "ANY", &route, last_name(h), line_at(text, at));
        }
    }
}

/// The file a JS module specifier names from `from`: `./routes/users` is `routes/users.ts`, or
/// `routes/users/index.js`, whichever is in `known`.
fn resolve_js(from: &str, spec: &str, known: &dyn Fn(&str) -> bool) -> Option<String> {
    let mut parts: Vec<&str> = from.split('/').collect();
    parts.pop();
    for seg in spec.split('/') {
        match seg {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    let base = parts.join("/");
    let exts = ["ts", "tsx", "js", "mjs", "cjs", "jsx", "mts", "cts"];
    std::iter::once(base.clone())
        .chain(exts.iter().map(|e| format!("{base}.{e}")))
        .chain(exts.iter().map(|e| format!("{base}/index.{e}")))
        .find(|c| known(c))
}

/// Where `name` comes from in a JS file: the specifier of its default or named import, or of the
/// `require` it is assigned.
fn import_of(text: &str, name: &str) -> Option<String> {
    let n = regex::escape(name);
    let pats = [
        format!(r#"import\s+{n}\s*(?:,\s*\{{[^}}]*\}})?\s*from\s*['"]([^'"]+)['"]"#),
        format!(r#"import\s*(?:\w+\s*,\s*)?\{{[^}}]*\b(?:\w+\s+as\s+)?{n}\b[^}}]*\}}\s*from\s*['"]([^'"]+)['"]"#),
        format!(r#"(?:const|let|var)\s+{n}\s*=\s*require\(\s*['"]([^'"]+)['"]\s*\)"#),
    ];
    pats.iter().find_map(|p| Regex::new(p).ok()?.captures(text).map(|c| c[1].to_string()))
}

/// Whether a file may mount other files' routes under a prefix.
pub(super) fn mounts(text: &str) -> bool {
    text.contains(".nest(") || text.contains(".use(")
}

/// The files mounted under a prefix by `path`: `(prefix, file)`. `files` gives the files that
/// declare routes, with their text.
fn mounts_in(path: &str, text: &str, files: &HashMap<&str, &str>) -> Vec<(String, String)> {
    static NEST: OnceLock<Regex> = OnceLock::new();
    static USE: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    if path.ends_with(".rs") && text.contains(".nest(") {
        // `.nest("/api", users::router())`: the file of the routes that defines `fn router`.
        let nest = re(&NEST, r#"\.nest\(\s*"([^"]*)"\s*,\s*([\w:]+)\s*\("#);
        let code = rust_code(text);
        for c in nest.captures_iter(&code) {
            let callee = &c[2];
            let name = callee.rsplit("::").next().unwrap_or(callee);
            let module = callee.rsplit("::").nth(1);
            let def = format!("fn {name}(");
            // A function of this file: `rust` already put its routes under the prefix.
            if module.is_none() && code.contains(&def) {
                continue;
            }
            let mut found: Vec<&str> = files
                .iter()
                .filter(|(p, t)| {
                    p.ends_with(".rs") && (t.contains(".route(") || t.contains(".nest(")) && t.contains(&def)
                })
                .map(|(p, _)| *p)
                .collect();
            if found.len() > 1
                && let Some(m) = module
            {
                found.retain(|p| p.split('/').any(|seg| seg == m || seg == format!("{m}.rs")));
            }
            if let [one] = found.as_slice()
                && *one != path
            {
                out.push((c[1].to_string(), one.to_string()));
            }
        }
    }
    let js = matches!(path.rsplit('.').next(), Some("js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts"));
    if js && text.contains(".use(") {
        // `app.use("/api", auth, usersRouter)`, `app.use("/v1", require("./v1"))`.
        let usage = re(&USE, r#"\.use\(\s*['"`](/[^'"`]*)['"`]\s*,([^\n]*)"#);
        let known = |c: &str| files.contains_key(c);
        for c in usage.captures_iter(text) {
            let args = c[2].trim().trim_end_matches([';', ' ']).trim_end_matches(')');
            let last = args.rsplit(',').next().unwrap_or(args).trim();
            let spec = match last.strip_prefix("require(") {
                Some(r) => Some(r.trim_end_matches(')').trim_matches(['"', '\'', '`', ' ']).to_string()),
                None if last.chars().all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '$') && !last.is_empty() => {
                    import_of(text, last)
                }
                None => None,
            };
            if let Some(file) = spec.filter(|s| s.starts_with('.')).and_then(|s| resolve_js(path, &s, &known))
                && file != path
            {
                out.push((c[1].to_string(), file));
            }
        }
    }
    out
}

/// Add to each route the prefixes its file is mounted under, through every file that mounts it
/// (a router mounted under `/api` that is itself mounted under `/v1` serves `/v1/api/...`). A
/// file mounted in several places serves its routes under each. `files`: every file that serves,
/// with its text.
pub(super) fn mount(providers: &mut Vec<Provider>, files: &[(&str, &str)]) {
    if !providers.iter().any(|x| x.key.starts_with("http:")) {
        return;
    }
    // Files that declare routes or mount others: a router may only gather routers.
    let with_routes: std::collections::HashSet<&str> =
        providers.iter().filter(|x| x.key.starts_with("http:")).map(|x| x.path.as_str()).collect();
    let routed: HashMap<&str, &str> =
        files.iter().filter(|(p, t)| with_routes.contains(p) || mounts(t)).map(|(p, t)| (*p, *t)).collect();
    // Mounted file → (mounting file, prefix).
    let mut parents: HashMap<String, Vec<(String, String)>> = HashMap::new();
    for (path, text) in files {
        if !mounts(text) {
            continue;
        }
        for (prefix, target) in mounts_in(path, text, &routed) {
            parents.entry(target).or_default().push((path.to_string(), prefix));
        }
    }
    if parents.is_empty() {
        return;
    }
    fn prefixes(file: &str, parents: &HashMap<String, Vec<(String, String)>>, depth: usize) -> Vec<String> {
        match parents.get(file) {
            Some(ps) if depth < 6 => ps
                .iter()
                .flat_map(|(from, p)| {
                    prefixes(from, parents, depth + 1)
                        .into_iter()
                        .map(move |above| format!("{}/{}", above.trim_end_matches('/'), p.trim_matches('/')))
                })
                .collect(),
            _ => vec![String::new()],
        }
    }
    let old = std::mem::take(providers);
    for p in old {
        let Some(route) = p.key.strip_prefix("http:").and_then(|r| r.split_once(' ')) else {
            providers.push(p);
            continue;
        };
        if !parents.contains_key(&p.path) {
            providers.push(p);
            continue;
        }
        let (method, path) = (route.0.to_string(), route.1.to_string());
        for pre in prefixes(&p.path, &parents, 0) {
            let full = format!("{}/{}", pre.trim_end_matches('/'), path.trim_start_matches('/'));
            let key = format!("http:{method} {}", norm_path(&full));
            if !providers.iter().any(|x| x.key == key && x.path == p.path) {
                providers.push(Provider { key, ..p.clone() });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_the_prefix_another_file_mounts_a_router_under() {
        let files = [
            ("src/main.rs", "fn app() -> Router {\n    Router::new().nest(\"/api\", users::router())\n}\n"),
            ("src/users.rs", "pub fn router() -> Router {\n    Router::new().route(\"/users/{id}\", get(show))\n}\n"),
            (
                "server/app.ts",
                "import express from 'express'\nimport v1 from './v1'\nconst app = express()\napp.use('/v1', v1)\n",
            ),
            (
                "server/v1/index.ts",
                "import { Router } from 'express'\nconst items = require('../routes/items')\nconst r = Router()\nr.use(\"/shop\", auth, items)\nexport default r\n",
            ),
            (
                "server/routes/items.js",
                "const express = require('express')\nconst router = express.Router()\nrouter.get('/items', list)\nmodule.exports = router\n",
            ),
        ];
        let mut out = Vec::new();
        for (p, t) in files {
            if p.ends_with(".rs") {
                rust(p, t, &mut out);
            } else {
                javascript(p, t, &mut out);
            }
        }
        mount(&mut out, &files);
        let keys: Vec<&str> = out.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(keys, ["http:GET /api/users/{}", "http:GET /v1/shop/items"], "{out:?}");
        assert_eq!(out[1].path, "server/routes/items.js");
    }

    #[test]
    fn adds_the_prefix_the_same_file_mounts_a_router_under() {
        let axum = r#"
pub fn app() -> Router {
    let admin = Router::new()
        .route("/stats", get(stats));
    Router::new()
        .route("/health", get(health))
        .nest("/api", api())
        .nest("/admin", admin)
        .nest("/v2", Router::new().route("/ping", get(ping)))
}

fn api() -> Router {
    Router::new().route("/users/{id}", get(show)).nest("/billing", Router::new().route("/plans", get(plans)))
}
"#;
        let mut out = Vec::new();
        rust("src/app.rs", axum, &mut out);
        mount(&mut out, &[("src/app.rs", axum)]);
        let mut got: Vec<&str> = out.iter().map(|p| p.key.as_str()).collect();
        got.sort();
        assert_eq!(
            got,
            [
                "http:GET /admin/stats",
                "http:GET /api/billing/plans",
                "http:GET /api/users/{}",
                "http:GET /health",
                "http:GET /v2/ping"
            ],
            "{out:?}"
        );

        let express = "import express from 'express'\nimport users from './users'\nconst app = express()\nconst v1 = express.Router()\nconst admin = express.Router()\nadmin.get('/stats', stats)\nv1.get('/items/:id', show)\nv1.use('/admin', requireAdmin, admin)\napp.use('/api/v1', v1)\napp.use('/users', users)\napp.get('/health', health)\n";
        let mut got: Vec<(String, String)> = keys(javascript, "server/app.ts", express);
        got.sort();
        assert_eq!(
            got,
            pairs(&[
                ("http:GET /api/v1/admin/stats", "stats"),
                ("http:GET /api/v1/items/{}", "show"),
                ("http:GET /health", "health")
            ])
        );
        let hono = "import { Hono } from 'hono'\nconst app = new Hono()\nconst books = new Hono()\nbooks.get('/', list)\napp.route('/books', books)\n";
        assert_eq!(keys(javascript, "src/index.ts", hono), pairs(&[("http:GET /books", "list")]));
    }

    fn keys(f: fn(&str, &str, &mut Vec<Provider>), path: &str, text: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        f(path, text, &mut out);
        out.into_iter().map(|p| (p.key, p.symbol)).collect()
    }

    fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
        v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn reads_rust_routes() {
        let axum = r#"
pub fn router() -> Router {
    Router::new()
        .route("/items", get(items::list).post(items::create))
        .route(
            "/items/{id}",
            get(show).delete(remove),
        )
}
"#;
        assert_eq!(
            keys(rust, "src/api.rs", axum),
            pairs(&[
                ("http:GET /items", "list"),
                ("http:POST /items", "create"),
                ("http:GET /items/{}", "show"),
                ("http:DELETE /items/{}", "remove"),
            ])
        );
        let actix = "#[get(\"/health\")]\nasync fn health() -> impl Responder { \"ok\" }\n";
        assert_eq!(keys(rust, "src/main.rs", actix), pairs(&[("http:GET /health", "health")]));
        // A map's `.get(` isn't a route, nor is an example in a comment or a test's mock server.
        assert!(keys(rust, "src/x.rs", "let v = map.get(&k);").is_empty());
        let mock = "/// `.route(\"/a\", get(a))`\nfn f() {}\n#[cfg(test)]\nmod tests {\n    fn s() { Router::new().route(\"/runs\", get(list)); }\n}\n";
        assert!(keys(rust, "src/gh.rs", mock).is_empty());
    }

    #[test]
    fn reads_javascript_routes() {
        let express = r#"
const express = require("express");
const router = express.Router();
router.get("/users/:id", auth, users.show);
app.post('/users', createUser);
app.delete('/mcp', (req, res) => this.handle(req, res));
const r = await axios.get("/users/1");
"#;
        assert_eq!(
            keys(javascript, "server/routes.js", express),
            pairs(&[
                ("http:GET /users/{}", "show"),
                ("http:POST /users", "createUser"),
                ("http:DELETE /mcp", "DELETE /mcp")
            ])
        );
        // Without a server framework, `api.get("/x")` is a client.
        assert!(keys(javascript, "web/src/api.ts", "api.get('/users/1')").is_empty());
        let nest = "@Controller('users')\nexport class UsersController {\n  @Get(':id')\n  @UseGuards(Auth)\n  async findOne(@Param('id') id: string) {}\n}\n";
        assert_eq!(keys(javascript, "src/users.controller.ts", nest), pairs(&[("http:GET /users/{}", "findOne")]));
        let next = "export async function GET(req: Request) {}\nexport const POST = handler\n";
        assert_eq!(
            keys(javascript, "src/app/(shop)/api/items/[id]/route.ts", next),
            pairs(&[("http:GET /api/items/{}", "GET"), ("http:POST /api/items/{}", "POST")])
        );
        assert_eq!(
            keys(javascript, "pages/api/items/index.ts", "export default function handler(req, res) {}"),
            pairs(&[("http:ANY /api/items", "default")])
        );
    }

    #[test]
    fn reads_go_routes() {
        let std = "import \"net/http\"\nmux.HandleFunc(\"GET /items/{id}\", s.showItem)\nr.HandleFunc(\"/old\", legacy).Methods(\"POST\")\n";
        assert_eq!(
            keys(go, "cmd/server/main.go", std),
            pairs(&[("http:GET /items/{}", "showItem"), ("http:POST /old", "legacy")])
        );
        let gin = "import \"github.com/gin-gonic/gin\"\nv1 := r.Group(\"/api/v1\")\nv1.GET(\"/users/:id\", getUser)\n";
        assert_eq!(keys(go, "routes.go", gin), pairs(&[("http:GET /api/v1/users/{}", "getUser")]));
        // A client's `Get` isn't chi's.
        assert!(keys(go, "c.go", "import \"net/http\"\nresp, err := c.Get(\"/status\", nil)").is_empty());
        assert!(keys(go, "c.go", "import \"net/http\"\nc.Post(\"/items\", \"application/json\", body)").is_empty());
        // A router of its own, as prometheus's: Title-case verbs, a wrapped handler.
        assert_eq!(
            keys(go, "web/api/v1/api.go", "import \"net/http\"\nr.Get(\"/query\", wrapAgent(api.query))"),
            vec![("http:GET /query".to_string(), "query".to_string())]
        );
        assert_eq!(
            keys(go, "r.go", "import \"github.com/go-chi/chi/v5\"\nr.Get(\"/ping\", ping)"),
            pairs(&[("http:GET /ping", "ping")])
        );
    }

    #[test]
    fn reads_go_routes_declared_as_data() {
        let restful = r#"import (
	"net/http"
	"github.com/emicklei/go-restful/v3"
)
const ordersPath = "/orders"
func install() {
	ws := new(restful.WebService)
	ws.
		Path("/run")
	ws.Route(ws.POST("/{shop}/{id}").
		To(s.runJob).
		Operation("runJob"))
	ws = new(restful.WebService)
	ws.Path(ordersPath)
	ws.Route(ws.GET("").To(s.listOrders))
	other := new(restful.WebService)
	other.Path(dynamicRoot())
	other.Route(other.GET("/x").To(s.unknown))
}
"#;
        assert_eq!(
            keys(go, "pkg/server/server.go", restful),
            pairs(&[("http:POST /run/{}/{}", "runJob"), ("http:GET /orders", "listOrders")])
        );
        let table = r#"import "net/http"
const pkiBase = "/pki/"
func (a adminAPI) Routes() []caddy.AdminRoute {
	return []caddy.AdminRoute{
		{
			Pattern: "/load",
			Handler: caddy.AdminHandlerFunc(a.handleLoad),
		},
		{Pattern: pkiBase, Handler: caddy.AdminHandlerFunc(a.handlePKI)},
	}
}
"#;
        assert_eq!(
            keys(go, "admin/load.go", table),
            pairs(&[("http:ANY /load", "handleLoad"), ("http:ANY /pki", "handlePKI")])
        );
    }

    #[test]
    fn reads_spring_and_ktor_routes() {
        let java = r#"package shop.web;

@Controller
@RequestMapping("/baskets")
class BasketController {

    @GetMapping("/{basketId}")
    public String showBasket(@PathVariable int basketId) { return "basket"; }

    @PostMapping(value = "/{basketId}/items", produces = "application/json")
    public Item addItem(@PathVariable int basketId) { return null; }

    @RequestMapping(path = "/legacy", method = RequestMethod.DELETE)
    public void dropLegacy() { }

    @GetMapping
    String listBaskets() { return "list"; }
}
"#;
        assert_eq!(
            keys(jvm, "src/main/java/shop/web/BasketController.java", java),
            pairs(&[
                ("http:GET /baskets/{}", "showBasket"),
                ("http:POST /baskets/{}/items", "addItem"),
                ("http:DELETE /baskets/legacy", "dropLegacy"),
                ("http:GET /baskets", "listBaskets"),
            ])
        );
        let kt = r#"import io.ktor.server.routing.*

fun Application.routes() {
    routing {
        get("/health") { call.respondText("ok") }
        route("/v2") {
            route("/plans") {
                get { call.respond(plans) }
                post("/{id}/renew") { renew(call) }
            }
            delete("/cache") { clear() }
        }
    }
}
"#;
        let got: Vec<String> = keys(jvm, "server/Routes.kt", kt).into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            got,
            ["http:GET /health", "http:GET /v2/plans", "http:POST /v2/plans/{}/renew", "http:DELETE /v2/cache"]
        );
    }

    #[test]
    fn reads_rails_sinatra_and_laravel_routes() {
        let rails = r#"Rails.application.routes.draw do
  root 'home#index'
  get '/status', to: 'status#show'
  namespace :api do
    namespace :v1 do
      resources :invoices, only: [:index, :show] do
        member do
          post :send_reminder
        end
        resources :lines, only: :create
      end
      resource :profile, only: [:show, :update]
    end
  end
end
"#;
        let got: Vec<String> = keys(ruby, "config/routes.rb", rails).into_iter().map(|(k, _)| k).collect();
        assert_eq!(
            got,
            [
                "http:GET /status",
                "http:GET /api/v1/invoices",
                "http:GET /api/v1/invoices/{}",
                "http:POST /api/v1/invoices/{}/send_reminder",
                "http:POST /api/v1/invoices/{}/lines",
                "http:GET /api/v1/profile",
                "http:PATCH /api/v1/profile",
                "http:PUT /api/v1/profile",
            ]
        );
        let sinatra = "require 'sinatra/base'\n\nclass Board < Sinatra::Base\n  get '/notes/:id' do\n    note(params[:id])\n  end\n\n  post('/notes') { create }\nend\n";
        let got: Vec<String> = keys(ruby, "lib/board.rb", sinatra).into_iter().map(|(k, _)| k).collect();
        assert_eq!(got, ["http:GET /notes/{}", "http:POST /notes"]);
        let laravel = r#"<?php
use Illuminate\Support\Facades\Route;

Route::get('/ping', [PingController::class, 'show']);
Route::prefix('team')->middleware('auth')->group(function () {
    Route::post('/invite', [TeamController::class, 'invite']);
    Route::apiResource('members', MemberController::class);
});
"#;
        let got: Vec<(String, String)> = keys(php, "routes/api.php", laravel);
        assert_eq!(got[0], ("http:GET /api/ping".to_string(), "show".to_string()));
        assert_eq!(got[1], ("http:POST /api/team/invite".to_string(), "invite".to_string()));
        let rest: Vec<&str> = got[2..].iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            rest,
            [
                "http:GET /api/team/members",
                "http:POST /api/team/members",
                "http:GET /api/team/members/{}",
                "http:PUT /api/team/members/{}",
                "http:PATCH /api/team/members/{}",
                "http:DELETE /api/team/members/{}",
            ]
        );
    }
}
