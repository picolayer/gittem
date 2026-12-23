//! The apps and packages of a repository, for keeping a question about one app among its files:
//! the folder each file belongs to, and which of those folders use each other.
//!
//! A package's folder holds its manifest: `package.json`, `pyproject.toml`, `setup.py`,
//! `Cargo.toml`, `go.mod`, or a `.csproj`; a `.sln` makes the projects below it one app. A file
//! belongs to the deepest such folder above it, else to the repository root. `explore.apps` in
//! `.gittem/project.yaml` names the folders instead. Each language family in a folder is an app of
//! its own: the files a root folder collects (a Python package, scripts, a stray C# helper) don't
//! make everything they touch one app. Two apps are linked when a file of one imports a file of
//! the other (by name, for languages whose imports aren't resolved).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::index::CodeIndex;

const MANIFESTS: &[&str] = &["package.json", "pyproject.toml", "setup.py", "Cargo.toml", "go.mod"];

pub(super) struct Apps {
    /// Each file's app.
    of: Vec<u32>,
    /// Each app's folder.
    folder: Vec<u32>,
    /// Apps that use each other, both ways.
    linked: HashSet<(u32, u32)>,
}

impl Apps {
    pub(super) fn of(&self, file: usize) -> u32 {
        self.of[file]
    }

    /// Whether `b`'s files are part of the same work as `a`'s: the same folder, or an app that
    /// uses or is used by it.
    pub(super) fn related(&self, a: u32, b: u32) -> bool {
        self.folder[a as usize] == self.folder[b as usize] || self.linked.contains(&(a, b))
    }

    pub(super) fn build(idx: &CodeIndex, configured: &[String]) -> Apps {
        let paths: Vec<&str> = idx.files.iter().map(|f| f.path.as_str()).collect();
        let roots = if configured.is_empty() {
            manifest_roots(&idx.root, &paths)
        } else {
            configured_roots(&paths, configured)
        };
        let mut folders: HashMap<&str, u32> = HashMap::new();
        let mut index: HashMap<(u32, u8), u32> = HashMap::new();
        let mut folder = Vec::new();
        let mut of = Vec::with_capacity(paths.len());
        for (f, p) in paths.iter().enumerate() {
            let mut dir = parent(p);
            let root = loop {
                if roots.contains(dir) || dir.is_empty() {
                    break dir;
                }
                dir = parent(dir);
            };
            let next = folders.len() as u32;
            let d = *folders.entry(root).or_insert(next);
            let next = index.len() as u32;
            let id = *index.entry((d, idx.files[f].lang.family())).or_insert_with(|| {
                folder.push(d);
                next
            });
            of.push(id);
        }
        let mut linked = HashSet::new();
        let imports = idx.imports();
        for (f, &a) in of.iter().enumerate() {
            let targets: Vec<usize> = match imports.get(f) {
                Some(Some(set)) => set.iter().copied().collect(),
                _ => idx.deps_of(f).collect(),
            };
            for t in targets {
                let b = of[t];
                if a != b {
                    linked.insert((a, b));
                    linked.insert((b, a));
                }
            }
        }
        Apps { of, folder, linked }
    }
}

fn parent(p: &str) -> &str {
    p.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// Folders holding a package manifest, with the projects below a `.sln` folded into it.
fn manifest_roots<'a>(root: &Path, paths: &[&'a str]) -> HashSet<&'a str> {
    let mut dirs: HashSet<&str> = HashSet::new();
    for p in paths {
        let mut d = parent(p);
        while !d.is_empty() && dirs.insert(d) {
            d = parent(d);
        }
    }
    let mut roots: HashSet<&str> = HashSet::new();
    let mut solutions: HashSet<&str> = HashSet::new();
    for &d in &dirs {
        let Ok(rd) = std::fs::read_dir(root.join(d)) else { continue };
        for e in rd.flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".sln") {
                solutions.insert(d);
            } else if MANIFESTS.contains(&name.as_ref()) || name.ends_with(".csproj") {
                roots.insert(d);
            }
        }
    }
    // A project inside a solution's folder is part of that app.
    roots.retain(|r| !solutions.iter().any(|s| r.starts_with(s) && r.as_bytes().get(s.len()) == Some(&b'/')));
    roots.extend(solutions);
    roots
}

/// The folders `explore.apps` names, as globs (`apps/*`, `services/billing`), that hold files.
fn configured_roots<'a>(paths: &[&'a str], globs: &[String]) -> HashSet<&'a str> {
    let mut b = globset::GlobSetBuilder::new();
    for g in globs {
        if let Ok(g) = globset::Glob::new(g.trim_end_matches('/')) {
            b.add(g);
        }
    }
    let Ok(set) = b.build() else { return HashSet::new() };
    let mut roots = HashSet::new();
    for p in paths {
        let mut d = parent(p);
        while !d.is_empty() {
            if set.is_match(d) {
                roots.insert(d);
            }
            d = parent(d);
        }
    }
    roots
}
