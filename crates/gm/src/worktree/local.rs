//! Finding local files (`.env` and the like) in the main checkout, for new worktrees to copy.
//!
//! They're ignored by git, so git can't list them cheaply, and a big repository has tens of
//! thousands of folders. The search remembers each folder's modification time, which changes when
//! an entry is added, removed or renamed in it: the next search lists only the folders that
//! changed, and checks the others with one `stat` each (the idea of git's untracked cache).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

/// Folders not searched: installs, builds and caches.
const SKIP: &[&str] = &[
    ".git",
    "node_modules",
    ".venv",
    "venv",
    "target",
    "dist",
    "build",
    ".next",
    ".turbo",
    ".cache",
    "coverage",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".tox",
    ".gradle",
    "_build",
    "deps",
    ".yarn",
    ".pnpm-store",
    "vendor",
];
const MAX_DEPTH: usize = 8;

#[derive(Default, Serialize, Deserialize)]
struct Cache {
    /// What the matches were found with.
    patterns: Vec<String>,
    /// Folder (relative, "" for the top) → its mtime, its searchable subfolders and its matches.
    dirs: HashMap<String, Dir>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Dir {
    mtime: u128,
    subdirs: Vec<String>,
    files: Vec<String>,
}

fn mtime(p: &Path) -> Option<u128> {
    std::fs::symlink_metadata(p).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_nanos())
}

/// Files under `root` (relative paths) whose path matches one of `patterns`. `cache` is where the
/// folder times are kept between calls.
pub fn find(root: &Path, patterns: &[String], cache: &Path) -> Vec<PathBuf> {
    let mut b = globset::GlobSetBuilder::new();
    for p in patterns {
        if let Ok(g) = globset::GlobBuilder::new(p).literal_separator(true).build() {
            b.add(g);
        }
    }
    let Ok(set) = b.build() else { return Vec::new() };
    let old: Cache = std::fs::read(cache)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .filter(|c: &Cache| c.patterns == patterns)
        .unwrap_or_default();
    let mut new = Cache { patterns: patterns.to_vec(), dirs: HashMap::with_capacity(old.dirs.len()) };
    let mut changed = old.dirs.is_empty();
    // The folders seen last time, checked on a few threads: one stat each, but tens of thousands.
    let known: Vec<&String> = old.dirs.keys().collect();
    let times: HashMap<&str, Option<u128>> = {
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
        let chunk = known.len().div_ceil(threads).max(1);
        std::thread::scope(|sc| {
            let hs: Vec<_> = known
                .chunks(chunk)
                .map(|c| {
                    sc.spawn(move || {
                        c.iter()
                            .map(|r| (r.as_str(), mtime(&if r.is_empty() { root.to_path_buf() } else { root.join(r) })))
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
        })
    };
    let mut out = Vec::new();
    let mut stack: Vec<(String, usize)> = vec![(String::new(), 0)];
    while let Some((rel, depth)) = stack.pop() {
        let abs = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
        let Some(t) = times.get(rel.as_str()).copied().unwrap_or_else(|| mtime(&abs)) else {
            changed = true;
            continue;
        };
        let d = match old.dirs.get(&rel).filter(|d| d.mtime == t) {
            Some(d) => d.clone(),
            None => {
                changed = true;
                list(&abs, &rel, depth, t, &set)
            }
        };
        for f in &d.files {
            out.push(PathBuf::from(f));
        }
        for s in &d.subdirs {
            stack.push((s.clone(), depth + 1));
        }
        new.dirs.insert(rel, d);
    }
    changed |= new.dirs.len() != old.dirs.len();
    if changed && let Ok(b) = serde_json::to_vec(&new) {
        if let Some(p) = cache.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let tmp = cache.with_extension("tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(&tmp, cache);
        }
    }
    out
}

fn list(abs: &Path, rel: &str, depth: usize, mtime: u128, set: &globset::GlobSet) -> Dir {
    let mut d = Dir { mtime, ..Default::default() };
    let Ok(rd) = std::fs::read_dir(abs) else { return d };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        let child = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        if ft.is_dir() {
            if depth + 1 < MAX_DEPTH && !SKIP.contains(&name.as_str()) {
                d.subdirs.push(child);
            }
        } else if ft.is_file() && set.is_match(&child) {
            d.files.push(child);
        }
    }
    d
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_new_files_and_forgets_removed_ones() {
        let base = std::env::temp_dir().join(format!("gm-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("repo");
        std::fs::create_dir_all(root.join("apps/web")).unwrap();
        std::fs::create_dir_all(root.join("node_modules/x")).unwrap();
        std::fs::write(root.join(".env"), "A=1").unwrap();
        std::fs::write(root.join("node_modules/x/.env"), "no").unwrap();
        let pats = vec!["**/.env".to_string(), "**/.env.local".to_string()];
        let cache = base.join("cache.json");
        let sorted = |mut v: Vec<std::path::PathBuf>| {
            v.sort();
            v
        };
        assert_eq!(super::find(&root, &pats, &cache), vec![std::path::PathBuf::from(".env")]);
        // Cached: same answer. Then a new file in a folder seen before, and one in a new folder.
        assert_eq!(super::find(&root, &pats, &cache), vec![std::path::PathBuf::from(".env")]);
        std::fs::write(root.join("apps/web/.env.local"), "B=2").unwrap();
        std::fs::create_dir_all(root.join("apps/api")).unwrap();
        std::fs::write(root.join("apps/api/.env"), "C=3").unwrap();
        assert_eq!(
            sorted(super::find(&root, &pats, &cache)),
            vec![".env", "apps/api/.env", "apps/web/.env.local"]
                .into_iter()
                .map(std::path::PathBuf::from)
                .collect::<Vec<_>>()
        );
        std::fs::remove_file(root.join(".env")).unwrap();
        assert_eq!(
            sorted(super::find(&root, &pats, &cache)),
            vec!["apps/api/.env", "apps/web/.env.local"].into_iter().map(std::path::PathBuf::from).collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
