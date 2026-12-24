//! Uses of a symbol that don't have its name: another language's spelling of a GraphQL or JSON
//! field (`leaf_count` → `leafCount`), and the path of a route handler (`"/api/beds/dry"`).

use serde_json::{Value, json};

use super::search::{decorator, other_spelling};
use crate::contracts;
use crate::index::{CodeIndex, Lang, Symbol};

/// Most lines given per name or route.
const MAX_USES: usize = 200;

/// `spelled`: the name another language gives it and the lines there that have it; `routes`: each
/// route it handles and the lines with its path; `framework`: the decorator that hands it to a
/// framework. Only what applies is there; null when nothing does.
pub(crate) fn elsewhere(idx: &CodeIndex, s: &Symbol) -> Value {
    let mut out = serde_json::Map::new();
    // The file alone says whether it serves anything; the whole repository's contracts, built
    // once per index, add where a router is mounted.
    let text = idx.file_content(&s.path).unwrap_or_default();
    let serves = contracts::providers_in(&s.path, &text).iter().any(|p| p.symbol == s.name);
    let keys: Vec<&str> = match idx.contracts().providers.get(&s.path) {
        Some(all) if serves => all.iter().filter(|p| p.symbol == s.name).map(|p| p.key.as_str()).collect(),
        _ => vec![],
    };
    let field = keys.iter().find_map(|k| k.strip_prefix("graphql:")).filter(|f| *f != s.name).map(String::from);
    if let Some(name) = field.or_else(|| other_spelling(idx, s).map(|o| o.0)) {
        let uses = spelled(idx, s, &name);
        out.insert("spelled".into(), json!({ "name": name, "uses": uses }));
    }
    let routes: Vec<Value> = keys
        .iter()
        .filter_map(|k| k.strip_prefix("http:"))
        .map(|r| json!({ "route": r, "uses": routed(idx, s, r.split_once(' ').map_or(r, |(_, p)| p)) }))
        .collect();
    if !routes.is_empty() {
        out.insert("routes".into(), json!(routes));
    }
    if let Some(d) = decorator(idx, s) {
        out.insert("framework".into(), json!(d));
    }
    if out.is_empty() { Value::Null } else { Value::Object(out) }
}

fn hit(path: &str, text: &str, at: usize) -> Value {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = text[start..].lines().next().unwrap_or("").trim();
    let n = text[..at].bytes().filter(|&b| b == b'\n').count() + 1;
    json!({ "path": path, "line": n, "snippet": line.chars().take(160).collect::<String>() })
}

/// The lines of code in another language that have `name` as a word, in a query's text too.
fn spelled(idx: &CodeIndex, s: &Symbol, name: &str) -> Vec<Value> {
    let family = Lang::from_path(std::path::Path::new(&s.path)).map(|l| l.family());
    let word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'$');
    let mut out: Vec<Value> = Vec::new();
    for f in idx.files.iter().filter(|f| Some(f.lang.family()) != family) {
        let text = f.text();
        let b = text.as_bytes();
        for (at, _) in text.match_indices(name) {
            if !word(at.checked_sub(1).and_then(|i| b.get(i))) && !word(b.get(at + name.len())) {
                let h = hit(&f.path, &text, at);
                if out.last() != Some(&h) {
                    out.push(h);
                }
            }
            if out.len() >= MAX_USES {
                return out;
            }
        }
    }
    out
}

/// The lines, in any language, with a string that has the route's path, up to its first parameter.
fn routed(idx: &CodeIndex, s: &Symbol, route: &str) -> Vec<Value> {
    let fixed = contracts::static_prefix(route).trim_start_matches('/');
    if fixed.len() < 2 {
        return vec![];
    }
    let whole = !route.contains('{');
    let Ok(ac) = aho_corasick::AhoCorasickBuilder::new().ascii_case_insensitive(true).build([fixed]) else {
        return vec![];
    };
    let mut out: Vec<Value> = Vec::new();
    for f in idx.files.iter().filter(|f| f.path != s.path) {
        let text = f.text();
        let py = f.path.ends_with(".py");
        for m in ac.find_iter(&*text) {
            let rooted = text[..m.start()].ends_with('/');
            // `/api/beds` isn't a use in `/api/beds/dry`, nor `"health"` one of `/health`.
            let deeper =
                text[m.end()..].strip_prefix('/').is_some_and(|r| r.starts_with(|c: char| c.is_alphanumeric()));
            if !contracts::in_literal(&text, m.start(), m.end(), py)
                || whole && deeper
                || !rooted && !fixed.contains('/')
                || contracts::prose_ranges(&text, py).iter().any(|&(a, z)| m.start() >= a && m.start() < z)
            {
                continue;
            }
            let h = hit(&f.path, &text, m.start());
            if out.last() != Some(&h) {
                out.push(h);
            }
            if out.len() >= MAX_USES {
                return out;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_and_a_route_are_found_in_other_languages() {
        let t = std::env::temp_dir().join(format!("gm-elsewhere-{}", uuid::Uuid::new_v4().simple()));
        let files = [
            (
                "api/plants.py",
                "class Plant:\n    @field\n    def leaf_count(self):\n        return 12\n\n    @field\n    def root_depth(self):\n        return 3\n",
            ),
            (
                "api/routes.py",
                "from api.main import app\n\n@app.get(\"/api/beds/dry\")\ndef dry_beds():\n    return []\n",
            ),
            (
                "web/src/plant.ts",
                "export const PLANT = `query Plant { plant { leafCount } }`;\nexport function label(d: { leafCount: number }) { return `${d.leafCount} leaves`; }\n",
            ),
            (
                "web/src/beds.ts",
                "export async function dry() { return (await fetch(\"/api/beds/dry\")).json(); }\nexport const more = \"/api/beds/dry/more\";\n",
            ),
        ];
        for (p, c) in files {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), c).unwrap();
        }
        let idx = CodeIndex::build(&t).unwrap();
        let of = |name: &str| elsewhere(&idx, idx.search(name, 5).iter().find(|s| s.name == name).unwrap());
        let at = |v: &Value| -> Vec<String> {
            v.as_array().unwrap().iter().map(|u| format!("{}:{}", u["path"].as_str().unwrap(), u["line"])).collect()
        };
        let leaf = of("leaf_count");
        assert_eq!(leaf["spelled"]["name"], "leafCount");
        assert_eq!(at(&leaf["spelled"]["uses"]), ["web/src/plant.ts:1", "web/src/plant.ts:2"]);
        assert_eq!(leaf["framework"], "@field");
        let depth = of("root_depth");
        assert_eq!((&depth["spelled"]["name"], at(&depth["spelled"]["uses"]).len()), (&json!("rootDepth"), 0));
        let beds = of("dry_beds");
        assert_eq!(beds["routes"][0]["route"], "GET /api/beds/dry");
        assert_eq!(at(&beds["routes"][0]["uses"]), ["web/src/beds.ts:1"]);
        assert!(of("PLANT").is_null());
        std::fs::remove_dir_all(&t).ok();
    }
}
