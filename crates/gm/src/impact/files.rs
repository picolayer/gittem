//! Changed files the index has no symbols of: data (a JSON fixture, a template) that code reads
//! by its name, snapshots, and modules that were deleted while something still imports them.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use super::Link;
use super::names::loaders;
use super::reach::{Owner, owner_of};
use super::statements::{is_js, statements};
use super::users::{Follow, User};
use crate::index::{CodeIndex, Lang};
use crate::paths::{dir_of, normalize};

/// Files a program reads, so a change to one can change what a test sees.
const READ: &[&str] = &[
    "json",
    "jsonl",
    "ndjson",
    "json5",
    "yaml",
    "yml",
    "toml",
    "csv",
    "tsv",
    "xml",
    "sql",
    "graphql",
    "gql",
    "html",
    "htm",
    "jinja",
    "jinja2",
    "j2",
    "tmpl",
    "tpl",
    "hbs",
    "mustache",
    "ejs",
    "njk",
    "liquid",
    "erb",
    "snap",
    "ambr",
    "proto",
    "ini",
    "cfg",
    "po",
    "properties",
    "parquet",
    "sqlite",
    "db",
    "pem",
    "vue",
    "svelte",
    "astro",
];

/// Names many projects and tools share: alone, one says nothing about which file is meant.
const COMMON: &[&str] = &[
    "package.json",
    "tsconfig.json",
    "index.html",
    "config.json",
    "config.yaml",
    "config.yml",
    "config.toml",
    "settings.json",
    "manifest.json",
    "schema.json",
    "schema.sql",
    "schema.graphql",
    "data.json",
    "test.json",
    "pyproject.toml",
    "Cargo.toml",
    "docker-compose.yml",
    "README.md",
    "CHANGELOG.md",
];

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn ext_of(path: &str) -> &str {
    name_of(path).rsplit_once('.').map_or("", |(_, e)| e)
}

/// Whether code may read this file: data, a template, a fixture in a test folder; not docs, the
/// settings of editors, CI and build tools, or pictures.
pub(super) fn is_read(path: &str) -> bool {
    let folder = |d: &str| matches!(d, "testdata" | "fixtures" | "__fixtures__" | "data" | "snapshots");
    let (dir, name) = (dir_of(path), name_of(path));
    if path.split('/').any(|d| d.starts_with('.')) || dir.split('/').any(|d| matches!(d, "docs" | "doc")) {
        return false;
    }
    let tool = !dir.split('/').any(folder)
        && (dir.is_empty()
            || name.starts_with("tsconfig")
            || name.starts_with("docker-compose")
            || name.contains(".config.")
            || matches!(name, "package-lock.json" | "pnpm-lock.yaml" | "mkdocs.yml"));
    !tool && (READ.contains(&ext_of(path)) || (ext_of(path) == "txt" && dir.split('/').any(folder)))
}

/// The test a snapshot belongs to: `__snapshots__/cart.test.ts.snap` → `cart.test.ts`,
/// `__snapshots__/test_cart.ambr` → `test_cart.py`.
fn snapshot_of(path: &str) -> Option<String> {
    let dir = dir_of(path).strip_suffix("__snapshots__")?;
    let name = name_of(path);
    let test = name.strip_suffix(".snap").map(str::to_string);
    Some(format!("{dir}{}", test.or_else(|| Some(format!("{}.py", name.strip_suffix(".ambr")?)))?))
}

/// The path a mention of a file's name is the end of: `../data/orders.json` for the name at `at`.
fn written(text: &str, at: usize) -> &str {
    let part = |c: char| c.is_ascii_alphanumeric() || "_-./@~".contains(c);
    &text[text[..at].trim_end_matches(part).len()..at]
}

/// Code that reads one of `changed` (files that aren't code, or that the index leaves out), by
/// changed file: each with the names in it that do (`*`: module-level code, or a test).
pub(super) fn readers(
    idx: &CodeIndex,
    root: &Path,
    changed: &[&str],
    skip: impl Fn(&str) -> bool,
) -> BTreeMap<String, Vec<(String, BTreeSet<String>)>> {
    let mut out: BTreeMap<String, Vec<(String, BTreeSet<String>)>> = BTreeMap::new();
    if changed.is_empty() {
        return out;
    }
    for p in changed {
        if let Some(t) = snapshot_of(p).filter(|t| idx.has_file(t)) {
            out.entry(p.to_string()).or_default().push((t, BTreeSet::from(["*".into()])));
        }
    }
    let names: Vec<&str> = changed.iter().map(|p| name_of(p)).collect();
    // Other files of the same name, which a mention can mean instead.
    let mut twins: BTreeMap<&str, Vec<&str>> = names.iter().map(|n| (*n, vec![])).collect();
    let listed = crate::git::read(root, &["ls-files", "-z"]).unwrap_or_default();
    for p in listed.split('\0') {
        if let Some(v) = twins.get_mut(name_of(p)) {
            v.push(p);
        }
    }
    let near = |a: &str, b: &str| a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y).count();
    // Whether the name at `at` of `user` is the file `path`.
    let means = |user: &str, text: &str, at: usize, path: &str| -> bool {
        let before = written(text, at);
        let name = name_of(path);
        if text[at + name.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
            return false;
        }
        if before.starts_with('.') && normalize(dir_of(user), &format!("{before}{name}")) == path {
            return true;
        }
        // An import is relative to its file and nothing else; a path in a string, to anywhere.
        let folders: Vec<&str> = before.split('/').filter(|s| !matches!(*s, "" | "." | ".." | "~" | "@")).collect();
        let imported = is_js(user) && {
            let line = &text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at];
            line.contains("from ") || line.trim_start().starts_with("import") || line.contains("require(")
        };
        if imported && before.starts_with('.') || before.ends_with(|c: char| c != '/') {
            return false;
        }
        if !folders.is_empty() {
            return dir_of(path) == folders.join("/") || dir_of(path).ends_with(&format!("/{}", folders.join("/")));
        }
        if name.len() < 8 || COMMON.contains(&name) {
            return false;
        }
        let same = twins.get(name).map(Vec::as_slice).unwrap_or_default();
        let mine = near(path, user);
        same.iter().all(|t| *t == path || near(t, user) <= mine)
            || dir_of(path)
                .rsplit('/')
                .next()
                .is_some_and(|d| d.len() >= 3 && ['"', '\''].iter().any(|q| text.contains(&format!("{q}{d}{q}"))))
    };
    let read: Vec<bool> = changed.iter().map(|p| is_read(p)).collect();
    // Only tests are asked about docs, pictures and settings.
    let wanted = |user: &str, i: usize| read[i] || super::is_test_path(user);
    for (user, i, around) in
        loaders(idx, &names, skip, |user, text, at, i| wanted(user, i) && means(user, text, at, changed[i]))
    {
        out.entry(changed[i].to_string()).or_default().push((user, around));
    }
    out
}

/// Whether a changed file is one the index has no code of.
pub(super) fn is_data(idx: &CodeIndex, path: &str) -> bool {
    Lang::from_path(Path::new(path)).is_none() && !idx.has_file(path)
}

/// What a deleted file defined at its top level.
pub(super) fn deleted_names(path: &str, old: Option<&str>) -> Vec<String> {
    let parsed = Lang::from_path(Path::new(path)).zip(old).and_then(|(l, o)| crate::index::parse_source(l, path, o));
    let syms = parsed.map(|p| p.syms).unwrap_or_default();
    syms.into_iter().filter(|s| s.container.is_none()).map(|s| s.name).collect()
}

/// The files that still import a module that is gone, by what they call what they took from it.
/// `names` are those the module had at its top level: when another file is that module now
/// (`cart.ts` became `cart/index.ts`), only the names it doesn't have are gone.
pub(super) fn importers_of_deleted(idx: &CodeIndex, follow: &Follow, path: &str, names: &[String]) -> BTreeSet<User> {
    let module = crate::imports::module_of(path);
    let stem = module.rsplit('/').next().unwrap_or(&module);
    let Some(family) = Lang::from_path(Path::new(path)).map(|l| l.family()) else { return BTreeSet::new() };
    let now: Option<BTreeSet<&str>> = idx
        .files
        .iter()
        .find(|f| f.lang.family() == family && crate::imports::module_of(&f.path) == module)
        .map(|f| idx.symbols_in(&f.path).into_iter().filter(|s| s.container.is_none()).map(|s| s.name).collect());
    let still = |name: &str| match &now {
        Some(now) => now.contains(name) || !names.iter().any(|n| n == name),
        None => false,
    };
    let mut out = BTreeSet::new();
    for f in idx.files.iter().filter(|f| f.lang.family() == family) {
        let text = f.text();
        if !text.contains(stem) {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        for s in statements(&f.path, &lines).iter().filter(|s| !s.types && !s.module.is_empty()) {
            let this = follow.is(&f.path, &s.module, path);
            if this && s.binds.is_empty() && now.is_none() {
                out.insert((f.path.clone(), "*".to_string()));
            }
            for b in &s.binds {
                let dot = if s.module.ends_with('.') { "" } else { "." };
                let submodule =
                    f.path.ends_with(".py") && follow.is(&f.path, &format!("{}{dot}{}", s.module, b.name), path);
                if !(this || submodule) || still(&b.name) {
                    continue;
                }
                if s.export || f.path.ends_with(".py") {
                    out.extend(follow.importing(&f.path, &b.local));
                }
                out.insert((f.path.clone(), b.local.clone()));
            }
        }
    }
    out
}

/// The changes whose users weren't found, each with why: data that no code names, and symbols
/// (`lost`: file and name) whose name is everywhere, and code that no other names (`code`: a hook a
/// framework calls), in files nothing else was reached from.
pub(super) fn unfollowed(
    idx: &CodeIndex,
    data: Vec<String>,
    lost: Vec<(String, String)>,
    code: Vec<String>,
    links: &HashMap<String, Link>,
) -> Vec<String> {
    let mut out: Vec<String> = data.into_iter().map(|p| format!("`{p}` (no code names this file)")).collect();
    let from: BTreeSet<&str> = links.values().map(|l| l.from.as_str()).collect();
    let of = |p: &str| from.contains(p);
    let code = code.into_iter().filter(|p| !of(p) && !lost.iter().any(|(l, _)| l == p));
    out.extend(code.map(|p| format!("`{p}` (no other code names what changed in it)")));
    for (path, name) in lost.into_iter().filter(|(p, _)| !of(p)) {
        let syms = idx.symbols_in(&path);
        let what = syms.iter().find(|s| s.name == name).map_or(name.clone(), |s| s.qualified());
        out.push(format!("`{what}` in {path} (`{name}` is too common a name to tell its uses from others)"));
    }
    out
}

/// What reads the names: `import plans from "./plans.json"` is read where `plans` is used.
pub(super) fn owner_names(path: &str, syms: &[crate::index::Sym], text: &[&str], l: usize) -> Vec<String> {
    match owner_of(path, syms, text, l) {
        Owner::Sym(i) => vec![format!("={}", syms[i].name)],
        Owner::Nothing => statements(path, text)
            .into_iter()
            .filter(|s| s.lines.0 <= l && l <= s.lines.1)
            .flat_map(|s| s.binds)
            .map(|b| b.local)
            .collect(),
        Owner::Module => vec!["*".to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_is_what_code_may_read() {
        for p in ["shop/data/rates.json", "mail/hello.tmpl", "tests/data/names.txt", "web/src/Cart.vue"] {
            assert!(is_read(p), "{p}");
        }
        for p in ["README.md", ".github/workflows/ci.yml", "tsconfig.json", "web/tsconfig.json", "docs/api.yaml"] {
            assert!(!is_read(p), "{p}");
        }
        assert_eq!(snapshot_of("web/__snapshots__/a.test.ts.snap").as_deref(), Some("web/a.test.ts"));
        assert_eq!(snapshot_of("tests/__snapshots__/test_a.ambr").as_deref(), Some("tests/test_a.py"));
    }
}
