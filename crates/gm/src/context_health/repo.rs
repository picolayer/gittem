//! What the repository actually has: its files and folders, package scripts and dependencies,
//! make targets and just recipes, lockfiles, and the runtime versions it pins or requires.

use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::re;
use crate::index::skip_dir;

#[derive(Default)]
pub(super) struct Repo {
    /// Root and nested .gitignore files: paths they ignore are local or generated, so their
    /// absence in a checkout says nothing.
    pub(super) ignores: Vec<(String, ignore::gitignore::Gitignore)>,
    /// Every file and folder (gitignore respected), project-relative.
    pub(super) paths: HashSet<String>,
    /// Every path's ends after a `/` (`b/c.py` and `c.py` for `a/b/c.py`), built on first use.
    pub(super) suffixes: OnceLock<HashSet<String>>,
    pub(super) scripts: HashSet<String>,
    pub(super) js_deps: HashSet<String>,
    pub(super) make_targets: HashSet<String>,
    pub(super) has_makefile: bool,
    pub(super) just_recipes: HashSet<String>,
    pub(super) has_justfile: bool,
    /// Lowercased pyproject / requirements / uv.lock text, to look Python tools up in.
    pub(super) py_text: String,
    /// Lockfiles present: npm, pnpm, yarn, bun, uv, poetry, pipenv.
    pub(super) locks: HashSet<&'static str>,
    pub(super) poetry_project: bool,
    pub(super) versions: Vec<Truth>,
}

/// A runtime version the repo pins or requires.
#[derive(Clone)]
pub(super) struct Truth {
    pub(super) runtime: &'static str,
    /// Exact pin (major for node, major.minor otherwise), or a minimum.
    pub(super) version: String,
    pub(super) exact: bool,
    pub(super) source: String,
}

const LOCKS: &[(&str, &str)] = &[
    ("package-lock.json", "npm"),
    ("npm-shrinkwrap.json", "npm"),
    ("pnpm-lock.yaml", "pnpm"),
    ("yarn.lock", "yarn"),
    ("bun.lockb", "bun"),
    ("bun.lock", "bun"),
    ("uv.lock", "uv"),
    ("poetry.lock", "poetry"),
    ("Pipfile.lock", "pipenv"),
    ("Pipfile", "pipenv"),
];

pub(super) fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

pub(super) fn scan_repo(root: &Path) -> Repo {
    let mut r = Repo::default();
    if let Some(gi) = Some(ignore::gitignore::Gitignore::new(root.join(".git/info/exclude")).0) {
        r.ignores.push((String::new(), gi));
    }
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .max_depth(Some(12))
        .filter_entry(|e| e.file_name().to_str().is_none_or(|n| n != ".git" && !skip_dir(n)))
        .build();
    for e in walker.flatten() {
        let Ok(rel) = e.path().strip_prefix(root) else { continue };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if rel.is_empty() {
            continue;
        }
        let name = e.file_name().to_string_lossy().to_string();
        let is_file = e.file_type().is_some_and(|t| t.is_file());
        r.paths.insert(rel.clone());
        if is_file && name == ".gitignore" {
            let (gi, _) = ignore::gitignore::Gitignore::new(e.path());
            r.ignores.push((rel.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default(), gi));
        }
        if !is_file {
            continue;
        }
        if let Some((_, pm)) = LOCKS.iter().find(|(f, _)| *f == name) {
            r.locks.insert(pm);
        }
        match name.as_str() {
            "package.json" => {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&read(e.path())) else { continue };
                if let Some(s) = v.get("scripts").and_then(|s| s.as_object()) {
                    r.scripts.extend(s.keys().cloned());
                }
                for k in ["dependencies", "devDependencies", "peerDependencies", "optionalDependencies"] {
                    if let Some(d) = v.get(k).and_then(|d| d.as_object()) {
                        r.js_deps.extend(d.keys().cloned());
                    }
                }
                if let Some(pm) = v.get("packageManager").and_then(|p| p.as_str()) {
                    for name in ["npm", "pnpm", "yarn", "bun"] {
                        if pm.starts_with(&format!("{name}@")) {
                            r.locks.insert(name);
                        }
                    }
                }
                if rel == "package.json"
                    && let Some(node) = v.pointer("/engines/node").and_then(|n| n.as_str())
                    && let Some(m) = min_version(node, true)
                {
                    r.versions.push(Truth {
                        runtime: "Node",
                        version: m,
                        exact: false,
                        source: "package.json engines".into(),
                    });
                }
            }
            "Makefile" | "makefile" | "GNUmakefile" => {
                r.has_makefile = true;
                for line in read(e.path()).lines() {
                    if line.starts_with(['\t', ' ', '#', '.']) {
                        continue;
                    }
                    if let Some((head, rest)) = line.split_once(':') {
                        if rest.starts_with('=') || head.contains('=') || head.contains('$') {
                            continue;
                        }
                        r.make_targets.extend(head.split_whitespace().map(String::from));
                    }
                }
            }
            "justfile" | "Justfile" | ".justfile" => {
                r.has_justfile = true;
                for line in read(e.path()).lines() {
                    if line.starts_with([' ', '\t', '#', '[']) || line.contains(":=") {
                        continue;
                    }
                    if let Some((head, _)) = line.split_once(':')
                        && let Some(name) = head.trim_start_matches('@').split_whitespace().next()
                    {
                        r.just_recipes.insert(name.to_string());
                    }
                }
            }
            "pyproject.toml" | "uv.lock" | "setup.cfg" | "setup.py" | "Pipfile" => {
                let text = read(e.path());
                if name == "pyproject.toml" {
                    if text.contains("[tool.poetry") {
                        r.poetry_project = true;
                    }
                    if rel == "pyproject.toml" {
                        let rp = re(&RE_REQ_PY, r#"requires-python\s*=\s*["']([^"']+)"#);
                        if let Some(m) = rp.captures(&text).and_then(|c| min_version(&c[1], false)) {
                            r.versions.push(Truth {
                                runtime: "Python",
                                version: m,
                                exact: false,
                                source: "pyproject.toml requires-python".into(),
                            });
                        }
                    }
                }
                r.py_text.push_str(&text.to_lowercase());
                r.py_text.push('\n');
            }
            n if n.starts_with("requirements") && n.ends_with(".txt") => {
                r.py_text.push_str(&read(e.path()).to_lowercase());
                r.py_text.push('\n');
            }
            _ => {}
        }
        // Version files at the root.
        if !rel.contains('/') {
            let first = || read(e.path()).lines().next().unwrap_or("").trim().trim_start_matches('v').to_string();
            match name.as_str() {
                ".nvmrc" | ".node-version" => {
                    let v = first();
                    if let Some(m) = major(&v) {
                        r.versions.push(Truth { runtime: "Node", version: m, exact: true, source: name.clone() });
                    }
                }
                ".python-version" => {
                    let v = first();
                    if let Some(m) = major_minor(&v) {
                        r.versions.push(Truth { runtime: "Python", version: m, exact: true, source: name.clone() });
                    }
                }
                ".tool-versions" => {
                    for line in read(e.path()).lines() {
                        let mut it = line.split_whitespace();
                        match (it.next(), it.next()) {
                            (Some("nodejs" | "node"), Some(v)) => {
                                if let Some(m) = major(v) {
                                    r.versions.push(Truth {
                                        runtime: "Node",
                                        version: m,
                                        exact: true,
                                        source: name.clone(),
                                    });
                                }
                            }
                            (Some("python"), Some(v)) => {
                                if let Some(m) = major_minor(v) {
                                    r.versions.push(Truth {
                                        runtime: "Python",
                                        version: m,
                                        exact: true,
                                        source: name.clone(),
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                }
                "go.mod" => {
                    if let Some(v) =
                        read(e.path()).lines().find_map(|l| l.strip_prefix("go ")).and_then(|v| major_minor(v.trim()))
                    {
                        r.versions.push(Truth { runtime: "Go", version: v, exact: false, source: "go.mod".into() });
                    }
                }
                "rust-toolchain" | "rust-toolchain.toml" => {
                    let text = read(e.path());
                    let ch = text
                        .lines()
                        .find_map(|l| l.trim().strip_prefix("channel"))
                        .map(|l| l.trim_start_matches([' ', '=']).trim_matches(['"', ' ']).to_string())
                        .unwrap_or_else(|| text.trim().to_string());
                    if let Some(v) = major_minor(&ch) {
                        r.versions.push(Truth { runtime: "Rust", version: v, exact: true, source: name.clone() });
                    }
                }
                _ => {}
            }
        }
    }
    r
}

static RE_REQ_PY: OnceLock<Regex> = OnceLock::new();

pub(super) fn major(v: &str) -> Option<String> {
    let d: String = v.trim().trim_start_matches('v').chars().take_while(|c| c.is_ascii_digit()).collect();
    (!d.is_empty()).then_some(d)
}

fn major_minor(v: &str) -> Option<String> {
    let v = v.trim().trim_start_matches('v');
    let mut it = v.split('.');
    let a = it.next().filter(|a| !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()))?;
    let b: String = it.next().unwrap_or("").chars().take_while(|c| c.is_ascii_digit()).collect();
    Some(if b.is_empty() { a.to_string() } else { format!("{a}.{b}") })
}

/// The lowest version a constraint like `>=18`, `^20.1`, `~3.11`, `3.11.*` allows.
fn min_version(c: &str, node: bool) -> Option<String> {
    let first = c.split("||").next()?.trim();
    let first = first.split_whitespace().next()?;
    let v = first.trim_start_matches(['>', '=', '^', '~', 'v', ' ']);
    if node { major(v) } else { major_minor(v) }
}

/// Compare dotted versions numerically.
pub(super) fn cmp_ver(a: &str, b: &str) -> std::cmp::Ordering {
    let p = |s: &str| s.split('.').map(|x| x.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let (a, b) = (p(a), p(b));
    for i in 0..a.len().min(b.len()) {
        match a[i].cmp(&b[i]) {
            std::cmp::Ordering::Equal => continue,
            o => return o,
        }
    }
    std::cmp::Ordering::Equal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context_health::mentions::version_mentions;

    #[test]
    fn versions() {
        assert_eq!(
            version_mentions("Use Node 18 and Python 3.11+"),
            vec![("Node", "18".to_string()), ("Python", "3.11".to_string())]
        );
        assert_eq!(min_version(">=3.10,<4", false), Some("3.10".into()));
        assert_eq!(min_version("^20.1.0", true), Some("20".into()));
        assert!(cmp_ver("3.9", "3.10").is_lt());
    }
}
