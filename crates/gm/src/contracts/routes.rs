//! HTTP routes declared in Rust (axum, actix-web, Rocket), JavaScript and TypeScript (Express,
//! Fastify, Hono, Koa, NestJS, Next.js) and Go (net/http, gin, echo, chi, gorilla, fiber), read
//! from a file's text. Paths are as the file writes them: a prefix added where another file mounts
//! the router isn't known here.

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

/// axum's `.route("/items/{id}", get(show).delete(remove))`, and actix-web's and Rocket's
/// `#[get("/items/{id}")]` on the handler.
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
        for c in route.captures_iter(text) {
            let line = line_at(text, c.get(0).map_or(0, |m| m.start()));
            for v in verb.captures_iter(&c[2]) {
                let method = if &v[1] == "any" { "ANY".to_string() } else { v[1].to_ascii_uppercase() };
                let symbol = v[2].rsplit("::").next().filter(|s| !s.is_empty()).map(String::from);
                push(out, path, &method, &c[1], symbol, line);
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
        for c in call.captures_iter(text) {
            let at = c.get(0).map_or(0, |m| m.start());
            let recv = receiver(text, at);
            if recv.is_empty() || CLIENTS.contains(&recv) {
                continue;
            }
            let method = if &c[1] == "all" { "ANY".to_string() } else { c[1].to_ascii_uppercase() };
            push(out, path, &method, &c[2], last_name(&c[3]), line_at(text, at));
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
