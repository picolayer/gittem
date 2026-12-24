//! Which Go packages to test for a change. A Go package is a folder, its tests see everything in
//! it without importing it, and `go test` takes packages, not files: so the unit is the package.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::commands::{Packages, Planned, shell_quote};
use super::{ChangedFile, Impacted};
use crate::index::{CodeIndex, FileEntry};

/// Above this many packages the command names the whole module: the list would be longer than it
/// is useful, and most of the module runs anyway.
const MAX_LISTED: usize = 60;

/// A package to test, by folder from the project root, and why.
#[derive(Debug, Clone)]
pub(super) struct GoPackage {
    pub(super) dir: String,
    why: String,
}

fn folder(path: &str) -> &str {
    path.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn shown(dir: &str) -> &str {
    if dir.is_empty() { "." } else { dir }
}

/// `go test`'s folder flag for a module that isn't at the root: from outside it, go finds none of
/// its packages.
pub(super) fn test_in(module: &str) -> String {
    if module.is_empty() { "go test".into() } else { format!("go test -C {}", shell_quote(module)) }
}

/// The packages to test, by module folder: those with changed files, those whose code uses the
/// change, and those that import a changed package (a call through an interface names nothing the
/// index could follow).
pub(super) fn packages(
    idx: &CodeIndex,
    root: &Path,
    changed: &[ChangedFile],
    impacted: &[Impacted],
    pk: &mut Packages,
) -> BTreeMap<String, Vec<GoPackage>> {
    let dirs: BTreeSet<&str> = idx.files.iter().filter(|f| f.path.ends_with(".go")).map(|f| folder(&f.path)).collect();
    if dirs.is_empty() {
        return BTreeMap::new();
    }
    // A file that isn't Go (testdata, an embedded template) belongs to the package above it.
    let package_of = |path: &str| -> Option<String> {
        let mut d = folder(path);
        loop {
            if dirs.contains(d) {
                return Some(d.to_string());
            }
            if d.is_empty() || path.ends_with(".go") {
                return None;
            }
            d = folder(d);
        }
    };
    let mut why: BTreeMap<String, String> = BTreeMap::new();
    let prose = |p: &str| p.ends_with(".md") || p.ends_with(".txt") && !p.contains("testdata/");
    // Packages that are gone: nothing to test there, but whoever imports them.
    let mut gone: BTreeSet<String> = BTreeSet::new();
    for c in changed {
        match package_of(&c.path) {
            Some(d) if !prose(&c.path) || embedded(idx, &d, &c.path) => {
                why.entry(d).or_insert_with(|| format!("`{}` changed", c.path));
            }
            None if c.status == "deleted" && c.path.ends_with(".go") => {
                gone.insert(folder(&c.path).to_string());
            }
            _ => {}
        }
    }
    let edited: Vec<String> = why.keys().cloned().chain(gone).collect();
    for i in impacted.iter().filter(|i| i.path.ends_with(".go")) {
        why.entry(folder(&i.path).to_string()).or_insert_with(|| format!("`{}` uses {}", i.path, i.uses));
    }
    // Importers, by import path: the module's name and the package's folder in it.
    let mut paths: Vec<(String, String)> = Vec::new();
    for d in &edited {
        let Some(module) = pk.owner(&format!("{d}/x.go")).filter(|m| pk.manifest(m).is_some_and(|m| m.kind == "go"))
        else {
            continue;
        };
        let Some(name) = module_name(&root.join(&module)) else { continue };
        let inner = d.strip_prefix(&module).unwrap_or(d).trim_start_matches('/');
        let import = if inner.is_empty() { name } else { format!("{name}/{inner}") };
        paths.push((format!("\"{import}\""), d.clone()));
    }
    if !paths.is_empty() {
        let unknown = |f: &&FileEntry| f.path.ends_with(".go") && !why.contains_key(folder(&f.path));
        let others: Vec<&FileEntry> = idx.files.iter().filter(unknown).collect();
        for (f, of) in importers(&others, &paths) {
            let reason = || format!("imports `{}`", shown(of));
            why.entry(folder(&f.path).to_string()).or_insert_with(reason);
        }
    }
    let mut out: BTreeMap<String, Vec<GoPackage>> = BTreeMap::new();
    for (dir, why) in why {
        let Some(module) = pk.owner(&format!("{dir}/x.go")) else { continue };
        if pk.manifest(&module).is_some_and(|m| m.kind == "go") {
            out.entry(module).or_default().push(GoPackage { dir, why });
        }
    }
    out
}

/// Whether the package in `dir` embeds `path` (`//go:embed greeting.txt`, `*.txt`, `texts`).
fn embedded(idx: &CodeIndex, dir: &str, path: &str) -> bool {
    let inner = path.strip_prefix(dir).unwrap_or(path).trim_start_matches('/');
    let covers = |pattern: &str| {
        let p = pattern.trim_matches(['"', '`']);
        let p = p.strip_prefix("all:").unwrap_or(p);
        p == inner
            || inner.strip_prefix(p).is_some_and(|r| r.starts_with('/'))
            || globset::Glob::new(p).is_ok_and(|g| g.compile_matcher().is_match(inner))
    };
    idx.files.iter().filter(|f| f.path.ends_with(".go") && folder(&f.path) == dir).any(|f| {
        f.text().lines().filter_map(|l| l.strip_prefix("//go:embed ")).any(|l| l.split_whitespace().any(covers))
    })
}

/// Those of `files` that import one of `paths` (as (`"import/path"`, its folder)), each with the
/// folder of the first it does. Reads every file, so on several threads.
fn importers<'a>(files: &[&'a FileEntry], paths: &'a [(String, String)]) -> Vec<(&'a FileEntry, &'a str)> {
    let look = |part: &[&'a FileEntry]| -> Vec<(&'a FileEntry, &'a str)> {
        let first = |text: &str| paths.iter().find(|(p, _)| text.contains(p.as_str()));
        part.iter().filter_map(|f| first(&f.text()).map(|(_, of)| (*f, of.as_str()))).collect()
    };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    std::thread::scope(|s| {
        let parts = files.chunks(files.len().div_ceil(threads).max(64));
        let hs: Vec<_> = parts.map(|part| s.spawn(move || look(part))).collect();
        hs.into_iter().flat_map(|h| h.join().expect("reading a file doesn't panic")).collect()
    })
}

fn module_name(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("go.mod")).ok()?;
    let name = text.lines().find_map(|l| l.trim().strip_prefix("module "))?;
    Some(name.split("//").next().unwrap_or(name).trim().trim_matches('"').to_string())
}

/// The command that tests one module's packages.
pub(super) fn command(module: &str, packages: &[GoPackage]) -> Option<Planned> {
    if packages.is_empty() {
        return None;
    }
    let of = |p: &GoPackage| match p.dir.strip_prefix(module).unwrap_or(&p.dir).trim_start_matches('/') {
        "" => ".".to_string(),
        d => shell_quote(&format!("./{d}")),
    };
    let args = if packages.len() > MAX_LISTED {
        "./...".into()
    } else {
        packages.iter().map(of).collect::<Vec<_>>().join(" ")
    };
    let why = match packages {
        [p] => p.why.clone(),
        _ => {
            let all: Vec<String> =
                packages.iter().take(5).map(|p| format!("`{}` ({})", shown(&p.dir), p.why)).collect();
            let more = packages.len().saturating_sub(all.len());
            let tail = if more > 0 { format!(", and {more} more") } else { String::new() };
            format!("{} packages: {}{tail}", packages.len(), all.join(", "))
        }
    };
    Some(Planned {
        command: format!("{} {args}", test_in(module)),
        package: Some(module.to_string()),
        tests: vec![],
        why,
    })
}
