//! Laravel routes: `Route::get('/x', …)`, `Route::resource` and `apiResource`, under the
//! prefixes of the `group`s around them, and `routes/api.php`'s `/api`.

use std::sync::OnceLock;

use regex::Regex;

use super::{line_at, push};
use crate::contracts::{Provider, re};

pub(in crate::contracts) fn php(path: &str, text: &str, out: &mut Vec<Provider>) {
    if !text.contains("Route::") {
        return;
    }
    static VERB: OnceLock<Regex> = OnceLock::new();
    static RES: OnceLock<Regex> = OnceLock::new();
    static PREFIX: OnceLock<Regex> = OnceLock::new();
    static HANDLER: OnceLock<Regex> = OnceLock::new();
    // `Route::get(…)`, or `->get(…)` at the end of a chain of route builders
    // (`Route::middleware('auth')->get(…)`), not `Route::getRoutes()->get('GET')`.
    let verb = re(
        &VERB,
        r#"(?:Route::|Route::(?:(?:middleware|prefix|name|domain|controller|where|withoutMiddleware)\([^)]*\)->)+)(get|post|put|patch|delete|any|options)\(\s*['"]([^'"]*)['"]"#,
    );
    let res = re(&RES, r#"Route::(resource|apiResource)\(\s*['"]([^'"]+)['"]"#);
    let prefix = re(&PREFIX, r#"(?:->|::)prefix\(\s*['"]([^'"]*)['"]|['"]prefix['"]\s*=>\s*['"]([^'"]*)['"]"#);
    let handler = re(&HANDLER, r#"\[\s*\\?([\w\\]+)::class\s*,\s*['"](\w+)['"]\s*\]|['"]([\w\\]+@\w+)['"]"#);
    // Laravel serves routes/api.php under /api.
    let file_base = if path.ends_with("routes/api.php") { "/api" } else { "" };
    let mut stack: Vec<(i32, String)> = Vec::new();
    let mut depth = 0i32;
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        let code = l.split("//").next().unwrap_or(l);
        let base = format!(
            "{file_base}{}",
            stack.iter().map(|(_, p)| format!("/{}", p.trim_matches('/'))).collect::<String>()
        );
        let group = code.contains("group(");
        let pre = prefix.captures(code).map(|c| c.get(1).or(c.get(2)).map_or("", |m| m.as_str()).to_string());
        if !group || pre.is_none() {
            for c in verb.captures_iter(code) {
                let method = if &c[1] == "any" { "ANY".to_string() } else { c[1].to_ascii_uppercase() };
                let h = handler.captures(code).map(|h| {
                    h.get(2).or(h.get(3)).map_or("", |m| m.as_str()).rsplit('@').next().unwrap_or("").to_string()
                });
                let full = format!("{}/{}", base.trim_end_matches('/'), c[2].trim_start_matches('/'));
                push(out, path, &method, &full, h.filter(|s| !s.is_empty()), line_at(text, at));
            }
            for c in res.captures_iter(code) {
                let coll = format!("{}/{}", base.trim_end_matches('/'), c[2].trim_matches('/'));
                let api = &c[1] == "apiResource";
                let actions: &[(&str, &str, &str)] = &[
                    ("index", "GET", ""),
                    ("create", "GET", "/create"),
                    ("store", "POST", ""),
                    ("show", "GET", "/{id}"),
                    ("edit", "GET", "/{id}/edit"),
                    ("update", "PUT", "/{id}"),
                    ("update", "PATCH", "/{id}"),
                    ("destroy", "DELETE", "/{id}"),
                ];
                for (name, method, sub) in actions {
                    if api && matches!(*name, "create" | "edit") {
                        continue;
                    }
                    push(out, path, method, &format!("{coll}{sub}"), Some((*name).to_string()), line_at(text, at));
                }
            }
        }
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
        if group && let Some(p) = pre {
            // The group's closure opened on this line; its routes are one level in.
            if code.contains('{') {
                stack.push((depth, p));
            }
        }
        at += l.len();
    }
}
