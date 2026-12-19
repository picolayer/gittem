//! Third-party packages installed in the repository (`.venv`, `node_modules`). A doc that explains
//! a library names its API (`resume_trace()` of a tracing SDK): a name the package defines is that
//! package's, not code missing from the repository.

use std::path::{Path, PathBuf};

/// Folders a Python environment lives in, at the root or one folder down.
const VENVS: &[&str] = &[".venv", "venv", "env"];
/// Source files a package's API is read from.
const SOURCE_EXT: &[&str] = &["py", "pyi", "js", "mjs", "cjs", "ts", "mts", "cts"];
/// How much of one package is read before giving up on it.
const MAX_FILES: usize = 6000;
const MAX_FILE_BYTES: u64 = 2 << 20;

pub(super) struct Installed {
    /// (name as imported or installed, its folder).
    pkgs: Vec<(String, PathBuf)>,
}

impl Installed {
    pub(super) fn scan(root: &Path) -> Installed {
        let mut bases = vec![root.to_path_buf()];
        if let Ok(rd) = std::fs::read_dir(root) {
            bases.extend(
                rd.flatten()
                    .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
                    .filter(|e| e.file_name().to_str().is_some_and(|n| !n.starts_with('.') && n != "node_modules"))
                    .map(|e| e.path()),
            );
        }
        let mut pkgs = Vec::new();
        for base in &bases {
            for v in VENVS {
                // lib/python3.x/site-packages, or Lib/site-packages on Windows.
                let mut sites: Vec<PathBuf> = std::fs::read_dir(base.join(v).join("lib"))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|py| py.path().join("site-packages"))
                    .collect();
                sites.push(base.join(v).join("Lib").join("site-packages"));
                for site in sites {
                    let Ok(entries) = std::fs::read_dir(&site) else { continue };
                    for e in entries.flatten() {
                        let n = e.file_name().to_string_lossy().to_string();
                        if e.path().is_dir()
                            && !n.starts_with(['_', '.'])
                            && !n.ends_with(".dist-info")
                            && !n.ends_with(".egg-info")
                        {
                            pkgs.push((n, e.path()));
                        }
                    }
                }
            }
            let Ok(rd) = std::fs::read_dir(base.join("node_modules")) else { continue };
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with('.') || !e.path().is_dir() {
                    continue;
                }
                if n.starts_with('@') {
                    for s in std::fs::read_dir(e.path()).into_iter().flatten().flatten() {
                        pkgs.push((format!("{n}/{}", s.file_name().to_string_lossy()), s.path()));
                    }
                } else {
                    pkgs.push((n, e.path()));
                }
            }
        }
        pkgs.sort();
        pkgs.dedup_by(|a, b| a.1 == b.1);
        Installed { pkgs }
    }

    /// The installed packages a text names: `tracing_sdk`, `tracing-sdk`, `@tracing/node`.
    pub(super) fn named_in(&self, text: &str) -> Vec<&Path> {
        let low = text.to_lowercase();
        let mut pats: Vec<(String, usize)> = Vec::new();
        for (i, (n, _)) in self.pkgs.iter().enumerate() {
            let n = n.to_lowercase();
            if n.len() < 3 {
                continue;
            }
            if n.contains('_') {
                pats.push((n.replace('_', "-"), i));
            }
            pats.push((n, i));
        }
        let Ok(ac) = aho_corasick::AhoCorasick::new(pats.iter().map(|p| p.0.as_str())) else { return Vec::new() };
        let bytes = low.as_bytes();
        let edge = |b: Option<&u8>| b.is_none_or(|b| !(b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'@')));
        let mut hit: Vec<usize> = ac
            .find_overlapping_iter(bytes)
            .filter(|m| edge(m.start().checked_sub(1).and_then(|i| bytes.get(i))) && edge(bytes.get(m.end())))
            .map(|m| pats[m.pattern().as_usize()].1)
            .collect();
        hit.sort();
        hit.dedup();
        hit.into_iter().map(|i| self.pkgs[i].1.as_path()).collect()
    }
}

/// The names (of `names`) that a package's sources contain as a word.
pub(super) fn defined_in(dir: &Path, names: &[String]) -> Vec<String> {
    let Ok(ac) = aho_corasick::AhoCorasick::new(names) else { return Vec::new() };
    let mut found = vec![false; names.len()];
    let walker = ignore::WalkBuilder::new(dir).standard_filters(false).follow_links(false).build();
    let word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
    for e in walker.flatten().filter(|e| e.file_type().is_some_and(|t| t.is_file())).take(MAX_FILES) {
        let p = e.path();
        if !p.extension().and_then(|x| x.to_str()).is_some_and(|x| SOURCE_EXT.contains(&x))
            || e.metadata().is_ok_and(|m| m.len() > MAX_FILE_BYTES)
        {
            continue;
        }
        let Ok(text) = std::fs::read(p) else { continue };
        for m in ac.find_iter(&text) {
            if !word(m.start().checked_sub(1).and_then(|i| text.get(i))) && !word(text.get(m.end())) {
                found[m.pattern().as_usize()] = true;
            }
        }
        if found.iter().all(|f| *f) {
            break;
        }
    }
    names.iter().zip(found).filter(|(_, f)| *f).map(|(n, _)| n.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_an_installed_package_defines_is_its_api() {
        let d = std::env::temp_dir().join(format!("gm-installed-{}", uuid::Uuid::new_v4().simple()));
        let pkg = d.join(".venv/lib/python3.12/site-packages/tracing_sdk");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("api.py"), "def resume_trace(headers):\n    pass\n").unwrap();
        std::fs::create_dir_all(d.join(".venv/lib/python3.12/site-packages/tracing_sdk-1.0.dist-info")).unwrap();
        let npm = d.join("web/node_modules/@acme/charts");
        std::fs::create_dir_all(&npm).unwrap();
        std::fs::write(npm.join("index.d.ts"), "export declare function drawAxis(): void;\n").unwrap();
        let i = Installed::scan(&d);
        let named = i.named_in("The tracing-sdk wraps each call; `@acme/charts` draws.");
        assert_eq!(named.len(), 2, "{named:?}");
        assert!(i.named_in("tracing_sdkx is another").is_empty());
        let names = vec!["resume_trace".to_string(), "start_span".to_string(), "drawAxis".to_string()];
        assert_eq!(defined_in(&pkg, &names), vec!["resume_trace"]);
        assert_eq!(defined_in(&npm, &names), vec!["drawAxis"]);
        std::fs::remove_dir_all(&d).ok();
    }
}
