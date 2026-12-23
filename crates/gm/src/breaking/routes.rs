//! Routes served from code, before and after. A file's own routes are compared first; only when
//! one seems gone are the files that mount routers read too, so a route that moved under another
//! router's prefix is found again.

use std::collections::BTreeSet;

use super::{Change, Find, Format, Level, Side, Sides, Texts, unstable};
use crate::contracts::{Provider, mounted, providers_in};
use crate::git;

/// Files that mount routers, read to work out prefixes.
const MAX_MOUNTS: usize = 400;

fn split(key: &str) -> Option<(&str, &str)> {
    key.strip_prefix("http:")?.split_once(' ')
}

fn own(files: &[String], texts: &Texts) -> Vec<Provider> {
    files.iter().filter_map(|p| Some(providers_in(p, texts.get(p)?))).flatten().collect()
}

/// Whether a file serves a route or a GraphQL field.
pub fn any(path: &str, text: &str) -> bool {
    super::serves(path) && !providers_in(path, text).is_empty()
}

fn gone<'a>(before: &'a [Provider], after: &[Provider]) -> Vec<&'a Provider> {
    let keys: BTreeSet<&str> = after.iter().map(|p| p.key.as_str()).collect();
    let mut seen = BTreeSet::new();
    before
        .iter()
        .filter(|p| !keys.contains(p.key.as_str()) && seen.insert(p.key.as_str()))
        .filter(|p| split(&p.key).is_none_or(|(_, path)| !keys.contains(format!("http:ANY {path}").as_str())))
        .collect()
}

pub fn compare(sides: &Sides, files: &[String], before: &Texts, after: &Texts) -> Vec<Change> {
    let (mut was, mut is) = (own(files, before), own(files, after));
    if gone(&was, &is).is_empty() {
        return vec![];
    }
    if gone(&was, &is).iter().any(|p| p.key.starts_with("http:")) {
        let mounts = |rev: Option<&str>| -> Vec<String> {
            let mut args = vec!["grep", "-l", "-I", "-E", r"\.(nest|use)\("];
            args.extend(rev);
            args.extend(["--", "*.rs", "*.js", "*.ts", "*.mjs", "*.cjs", "*.jsx", "*.tsx", "*.mts", "*.cts"]);
            let out = git::read(sides.root, &args).unwrap_or_default();
            let cut = rev.map(|r| format!("{r}:")).unwrap_or_default();
            out.lines().filter_map(|l| l.strip_prefix(cut.as_str())).map(String::from).take(MAX_MOUNTS).collect()
        };
        let with = |texts: &Texts, more: Texts| -> Vec<(String, String)> {
            let mut all = more;
            all.extend(files.iter().filter_map(|p| Some((p.clone(), texts.get(p)?.clone()))));
            all.into_iter().collect()
        };
        let old = with(before, sides.before(&mounts(Some(sides.from))));
        let new = with(after, sides.after(&mounts(sides.to)));
        let pairs = |v: &[(String, String)], files: &[String]| {
            let all: Vec<(&str, &str)> = v.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
            mounted(&all).into_iter().filter(|p| files.contains(&p.path)).collect::<Vec<_>>()
        };
        (was, is) = (pairs(&old, files), pairs(&new, files));
    }
    let known: BTreeSet<&str> = was.iter().map(|p| p.key.as_str()).collect();
    let fresh: Vec<&Provider> = is.iter().filter(|p| !known.contains(p.key.as_str())).collect();
    let mut out = Vec::new();
    for p in gone(&was, &is) {
        let twin = fresh.iter().find(|q| q.symbol == p.symbol && q.path == p.path);
        let line = |q: &Provider| (q.path == p.path).then_some(q.line);
        let Some((method, path)) = split(&p.key) else {
            let field = p.key.strip_prefix("graphql:").unwrap_or(&p.key);
            let what = match twin {
                Some(q) => format!("renamed to `{}`", q.key.trim_start_matches("graphql:")),
                None => "removed".into(),
            };
            let fix = "keep the field, marked deprecated, until no query selects it";
            let mut c = Change::new(&p.path, Format::Route, format!("GraphQL field {field}"), what, Side::Readers, fix);
            c.line = twin.and_then(|q| line(q));
            c.find = Find::Field { ty: String::new(), field: field.to_string() };
            out.push(c);
            continue;
        };
        let at =
            |q: &&&Provider, m: Option<&str>| split(&q.key).is_some_and(|(n, r)| r == path && m.is_none_or(|m| m == n));
        let other = fresh.iter().find(|q| at(q, None));
        // The same function under another path: what mounts it may add what is missing.
        let moved = twin.and_then(|q| split(&q.key)).filter(|(m, _)| *m == method);
        let (what, level) = match (other, moved) {
            (Some(q), _) => (format!("method changed to {}", split(&q.key).map_or("?", |x| x.0)), Level::Breaking),
            (None, Some((m, r))) => {
                let tail = |a: &str, b: &str| a.len() > 1 && b.ends_with(a);
                let level = if tail(r, path) || tail(path, r) { Level::Unclear } else { Level::Breaking };
                (format!("moved to `{m} {r}`"), level)
            }
            _ => ("removed".into(), Level::Breaking),
        };
        let fix = "keep the old route answering next to the new one until its callers have moved";
        let mut c = Change::new(&p.path, Format::Route, format!("{method} {path}"), what, Side::Both, fix);
        c.level = if unstable(path) { Level::Unclear } else { level };
        c.line = other.or(twin).and_then(|q| line(q));
        let shared = is.iter().any(|q| split(&q.key).is_some_and(|(_, r)| r == path));
        c.find = Find::Route { method: method.to_string(), path: path.to_string(), shared, id: None };
        out.push(c);
    }
    out
}
