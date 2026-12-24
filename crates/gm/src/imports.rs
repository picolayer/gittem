//! Import resolution for languages with explicit imports (Python, TypeScript, JavaScript, C#,
//! and Rust, whose code reaches another module's items only through its path).
//!
//! The index links files by name: any file using `Button` depends on every file defining it.
//! That keeps impact analysis safe but draws false links between unrelated apps. This module
//! resolves each file's import statements to the files they name, so views that show
//! "what depends on what" can keep only links an import actually backs.

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::index::CodeIndex;
use crate::paths::{dir_of, normalize};

const EXTS: &[&str] = &[".ts", ".tsx", ".d.ts", ".js", ".jsx", ".mjs", ".cjs", ".py"];

/// For each file of the index: the files its imports resolve to, or `None` when its language
/// has no import resolution (keep its name-based links as they are).
pub fn resolve(idx: &CodeIndex) -> Vec<Option<HashSet<usize>>> {
    let files = idx.file_paths();
    // Module path (no extension, `/index` and `/__init__` dropped) → files, and last segment → module paths.
    let mut by_module: HashMap<String, Vec<usize>> = HashMap::new();
    let mut by_last: HashMap<String, Vec<String>> = HashMap::new();
    for (i, (path, _)) in files.iter().enumerate() {
        let m = module_of(path);
        let last = m.rsplit('/').next().unwrap_or(&m).to_string();
        let list = by_module.entry(m.clone()).or_default();
        if list.is_empty() {
            by_last.entry(last).or_default().push(m);
        }
        list.push(i);
    }
    // C#: a file sees the types of its own namespace (and its parents), of each `using`, and of
    // every `global using` in the repo.
    let ns_re = Regex::new(r"(?m)^\s*namespace\s+([A-Za-z_][\w.]*)").unwrap();
    let using_re =
        Regex::new(r"(?m)^\s*(global\s+)?using\s+(?:static\s+)?(?:\w+\s*=\s*)?([A-Za-z_][\w.]*)\s*;").unwrap();
    let mut namespace: Vec<Option<String>> = vec![None; files.len()];
    // `global using` applies to its own project only: keyed by the folder of the nearest .csproj.
    let mut global_usings: HashMap<String, HashSet<String>> = HashMap::new();
    let mut project_of_dir: HashMap<String, String> = HashMap::new();
    let mut project_of = |path: &str| -> String {
        let start = path.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        let mut d = start.clone();
        let found = loop {
            if let Some(p) = project_of_dir.get(&d) {
                break p.clone();
            }
            let has = std::fs::read_dir(idx.root.join(&d))
                .map(|rd| rd.flatten().any(|e| e.file_name().to_string_lossy().ends_with(".csproj")))
                .unwrap_or(false);
            if has || d.is_empty() {
                break d;
            }
            d = d.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default();
        };
        project_of_dir.insert(start, found.clone());
        found
    };
    let mut project: Vec<String> = vec![String::new(); files.len()];
    for (i, (path, lang)) in files.iter().enumerate() {
        if lang != "csharp" {
            continue;
        }
        let Some(content) = idx.file_content(path) else { continue };
        namespace[i] = ns_re.captures(&content).map(|c| c[1].to_string());
        project[i] = project_of(path);
        for c in using_re.captures_iter(&content) {
            if c.get(1).is_some() {
                global_usings.entry(project[i].clone()).or_default().insert(c[2].to_string());
            }
        }
    }
    let mut in_namespace: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut no_namespace: Vec<usize> = Vec::new();
    for (j, (_, lang)) in files.iter().enumerate() {
        match &namespace[j] {
            Some(ns) => in_namespace.entry(ns.as_str()).or_default().push(j),
            None if lang == "csharp" => no_namespace.push(j),
            None => {}
        }
    }
    // Python packages (folders with __init__.py), and the folders Python code is imported from:
    // the repository root and each folder holding pyproject.toml, setup.py or setup.cfg, or named
    // src, lib or python.
    let py_packages: HashSet<String> = files
        .iter()
        .filter(|(p, _)| p == "__init__.py" || p.ends_with("/__init__.py"))
        .map(|(p, _)| module_of(p))
        .collect();
    let mut roots: HashMap<String, bool> = HashMap::new();
    let mut source_root = |d: &str| -> bool {
        *roots.entry(d.to_string()).or_insert_with(|| {
            d.is_empty()
                || matches!(d.rsplit('/').next(), Some("src" | "lib" | "python"))
                || ["pyproject.toml", "setup.py", "setup.cfg"].iter().any(|f| idx.root.join(d).join(f).is_file())
        })
    };
    // A one-word Python import names a repository module when it is a top-level module or
    // package of a source root: `import mypkg` for src/mypkg/__init__.py.
    let py_modules: HashSet<String> = files.iter().filter(|(_, l)| l == "python").map(|(p, _)| module_of(p)).collect();
    let mut py_top: HashMap<String, Vec<String>> = HashMap::new();
    for m in &py_modules {
        let parent = m.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
        if !py_packages.contains(parent) && source_root(parent) {
            py_top.entry(m.rsplit('/').next().unwrap_or(m).to_string()).or_default().push(m.clone());
        }
    }
    let packages = npm_packages(idx, &files);
    let rust = RustModules::new(idx, &files);
    let js = Regex::new(r#"(?:\bfrom\s*|\bimport\s*\(?\s*|\brequire\s*\(\s*)["']([^"'\n]+)["']"#).unwrap();

    files
        .iter()
        .enumerate()
        .map(|(i, (path, lang))| {
            let content = idx.file_content(path)?;
            let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            let mut out = HashSet::new();
            let mut pick = |spec_mod: &str, relative: bool| {
                if relative {
                    if let Some(v) = by_module.get(spec_mod) {
                        out.extend(v.iter().copied());
                    }
                    return;
                }
                let segs: Vec<&str> = spec_mod.split('/').filter(|s| !s.is_empty()).collect();
                // A bare one-word specifier is a package (`react`, `os`), not a local file; in
                // Python it may also be a module next to the importing file (a script's folder is
                // on its path) or a source root's top-level module or package.
                if segs.len() < 2 {
                    if lang == "python" && segs.len() == 1 {
                        let w = segs[0];
                        let sibling = if dir.is_empty() { w.to_string() } else { format!("{dir}/{w}") };
                        if (!py_packages.contains(dir) || dir.is_empty())
                            && let Some(v) = by_module.get(&sibling)
                        {
                            out.extend(v.iter().copied());
                            return;
                        }
                        if let Some(m) = py_top.get(w).and_then(|ms| ms.iter().max_by_key(|m| common_prefix(m, path))) {
                            out.extend(by_module[m].iter().copied());
                        }
                    }
                    return;
                }
                let Some(cands) = by_last.get(*segs.last().unwrap()) else { return };
                let tail = segs.join("/");
                // The nearest file whose module path ends with the specifier.
                let best = cands
                    .iter()
                    .filter(|m| *m == &tail || m.ends_with(&format!("/{tail}")))
                    .max_by_key(|m| common_prefix(m, path));
                if let Some(m) = best {
                    out.extend(by_module[m].iter().copied());
                }
            };
            match lang.as_str() {
                "csharp" => {
                    let mut seen: HashSet<String> = global_usings.get(&project[i]).cloned().unwrap_or_default();
                    for c in using_re.captures_iter(&content) {
                        seen.insert(c[2].to_string());
                    }
                    if let Some(ns) = &namespace[i] {
                        let mut n = ns.as_str();
                        loop {
                            seen.insert(n.to_string());
                            match n.rsplit_once('.') {
                                Some((parent, _)) => n = parent,
                                None => break,
                            }
                        }
                    }
                    for ns in &seen {
                        if let Some(v) = in_namespace.get(ns.as_str()) {
                            out.extend(v.iter().copied());
                        }
                    }
                    // No namespace: the global one, visible everywhere.
                    out.extend(no_namespace.iter().copied());
                }
                "typescript" | "tsx" | "javascript" => {
                    for c in js.captures_iter(&content) {
                        let spec = &c[1];
                        if spec.starts_with('.') {
                            pick(&module_of(&normalize(dir, spec)), true);
                        } else if let Some(m) =
                            in_package(&packages, path, spec).into_iter().find(|m| by_module.contains_key(m))
                        {
                            pick(&m, true);
                        } else {
                            // `@/x`, `~/x`, `#/x` are app-root aliases: match on the rest.
                            let spec = spec.trim_start_matches(['@', '~', '#']).trim_start_matches('/');
                            pick(&module_of(spec), false);
                        }
                    }
                }
                "python" => {
                    for line in content.lines() {
                        let t = line.trim_start();
                        let (module, names): (&str, Vec<&str>) = if let Some(rest) = t.strip_prefix("from ") {
                            let Some((m, n)) = rest.split_once(" import ") else { continue };
                            (
                                m.trim(),
                                n.trim_matches(|c: char| c == '(' || c == ')' || c.is_whitespace())
                                    .split(',')
                                    .map(|x| x.split(" as ").next().unwrap_or("").trim())
                                    .collect(),
                            )
                        } else if let Some(rest) = t.strip_prefix("import ") {
                            for m in rest.split(',') {
                                let m = m.split(" as ").next().unwrap_or("").trim();
                                pick(&m.replace('.', "/"), false);
                            }
                            continue;
                        } else {
                            continue;
                        };
                        let dots = module.chars().take_while(|&c| c == '.').count();
                        let base = if dots > 0 {
                            let mut d: Vec<&str> = if dir.is_empty() { vec![] } else { dir.split('/').collect() };
                            for _ in 1..dots {
                                d.pop();
                            }
                            let rest = module[dots..].replace('.', "/");
                            let mut b = d.join("/");
                            if !rest.is_empty() {
                                b = if b.is_empty() { rest } else { format!("{b}/{rest}") };
                            }
                            Some(b)
                        } else {
                            None
                        };
                        let m = base.clone().unwrap_or_else(|| module.replace('.', "/"));
                        pick(&m, base.is_some());
                        // `from pkg import mod` may name a submodule.
                        for n in names.into_iter().filter(|n| !n.is_empty() && *n != "*") {
                            pick(&format!("{m}/{n}"), base.is_some());
                        }
                    }
                }
                "rust" => out = rust.links(i, &content),
                _ => return None,
            }
            Some(out)
        })
        .collect()
}

/// Rust modules: a file's items are reached from another module only through a path that names
/// its module (`procs::key`, `use crate::hub::{procs, state}`, `super::`, `crate::`). Declaring
/// `mod procs;` doesn't use procs' items: its parent still names them by path. One level of
/// `pub use` re-exports is followed.
struct RustModules {
    /// Module name → Rust files (`hub/procs.rs` and `hub/procs/mod.rs` are `procs`).
    by_name: HashMap<String, Vec<usize>>,
    /// Crate name (`-` as `_`) → its root file.
    crates: HashMap<String, usize>,
    paths: Vec<String>,
    is_rust: Vec<bool>,
    path_ix: HashMap<String, usize>,
    /// Files each file's `pub use` lines name.
    reexports: Vec<HashSet<usize>>,
    use_re: Regex,
    path_re: Regex,
}

const RUST_ROOTS: &[&str] = &["lib.rs", "main.rs"];

impl RustModules {
    fn new(idx: &CodeIndex, files: &[(String, String)]) -> Self {
        let mut m = RustModules {
            by_name: HashMap::new(),
            crates: HashMap::new(),
            paths: files.iter().map(|(p, _)| p.clone()).collect(),
            is_rust: files.iter().map(|(_, l)| l == "rust").collect(),
            path_ix: files
                .iter()
                .enumerate()
                .filter(|(_, (_, l))| l == "rust")
                .map(|(i, (p, _))| (p.clone(), i))
                .collect(),
            reexports: vec![HashSet::new(); files.len()],
            use_re: Regex::new(r"(?s)\buse\s+([^;]+);").unwrap(),
            path_re: Regex::new(r"\b[A-Za-z_]\w*(?:\s*::\s*[A-Za-z_]\w*)*\s*::").unwrap(),
        };
        if !m.is_rust.iter().any(|&r| r) {
            return m;
        }
        for (i, (p, l)) in files.iter().enumerate() {
            if l != "rust" {
                continue;
            }
            if let Some(name) = Self::module_name(p) {
                m.by_name.entry(name).or_default().push(i);
            }
            let file = p.rsplit('/').next().unwrap_or(p);
            if RUST_ROOTS.contains(&file) {
                // src/lib.rs → the crate folder's Cargo.toml names it.
                let dir = p.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
                let crate_dir = dir.strip_suffix("/src").or((dir == "src").then_some("")).unwrap_or(dir);
                let toml = std::fs::read_to_string(idx.root.join(crate_dir).join("Cargo.toml")).unwrap_or_default();
                let name = toml.lines().skip_while(|l| l.trim() != "[package]").find_map(|l| {
                    l.trim()
                        .strip_prefix("name")
                        .and_then(|r| r.trim().strip_prefix('='))
                        .map(|v| v.trim().trim_matches('"').replace('-', "_"))
                });
                if let Some(n) = name {
                    // lib.rs is what other crates reach.
                    if file == "lib.rs" || !m.crates.contains_key(&n) {
                        m.crates.insert(n, i);
                    }
                }
            }
        }
        for (i, (p, l)) in files.iter().enumerate() {
            if l != "rust" {
                continue;
            }
            let Some(content) = idx.file_content(p) else { continue };
            let mut out = HashSet::new();
            for c in m.use_re.captures_iter(&content) {
                let whole = c.get(0).unwrap();
                let start = content[..whole.start()].rfind('\n').map(|n| n + 1).unwrap_or(0);
                if content[start..whole.start()].trim_start().starts_with("pub") {
                    m.names_in(i, &c[1], &mut out);
                }
            }
            m.reexports[i] = out;
        }
        m
    }

    /// `hub/procs.rs` and `hub/procs/mod.rs` → procs; crate roots and binaries have none.
    fn module_name(p: &str) -> Option<String> {
        let mut parts: Vec<&str> = p.split('/').collect();
        let file = parts.pop()?;
        if RUST_ROOTS.contains(&file) || parts.last() == Some(&"bin") || file == "build.rs" {
            return None;
        }
        match file.strip_suffix(".rs")? {
            "mod" => parts.last().map(|d| d.to_string()),
            s => Some(s.to_string()),
        }
    }

    fn dir(p: &str) -> &str {
        p.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
    }

    fn file(&self, p: &str) -> Option<usize> {
        self.path_ix.get(p.trim_start_matches('/')).copied()
    }

    /// The module a file belongs to: `a/x.rs` (or `a/x/mod.rs`) → `a/mod.rs`, `a.rs`, or the
    /// crate root in `a`.
    fn parent(&self, i: usize) -> Option<usize> {
        let p = &self.paths[i];
        let module_dir = if p.ends_with("/mod.rs") { Self::dir(Self::dir(p)) } else { Self::dir(p) };
        let join = |f: &str| if module_dir.is_empty() { f.to_string() } else { format!("{module_dir}/{f}") };
        self.file(&join("mod.rs"))
            .or_else(|| self.file(&format!("{module_dir}.rs")))
            .or_else(|| RUST_ROOTS.iter().find_map(|r| self.file(&join(r))))
    }

    fn crate_root(&self, i: usize) -> Option<usize> {
        let mut d = Self::dir(&self.paths[i]).to_string();
        loop {
            let join = |f: &str| if d.is_empty() { f.to_string() } else { format!("{d}/{f}") };
            if let Some(r) = RUST_ROOTS.iter().find_map(|r| self.file(&join(r))) {
                return Some(r);
            }
            if d.is_empty() {
                return None;
            }
            d = Self::dir(&d).to_string();
        }
    }

    /// The files the module names in `text` stand for, seen from file `i`.
    fn names_in(&self, i: usize, text: &str, out: &mut HashSet<usize>) {
        for w in text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()) {
            match w {
                "self" | "Self" | "std" | "core" | "alloc" => {}
                "super" => out.extend(self.parent(i)),
                "crate" => out.extend(self.crate_root(i)),
                _ => {
                    if let Some(c) = self.crates.get(w) {
                        out.insert(*c);
                    }
                    if let Some(cands) = self.by_name.get(w) {
                        let here = &self.paths[i];
                        let best = cands.iter().map(|&c| common_prefix(&self.paths[c], here)).max().unwrap_or(0);
                        out.extend(cands.iter().copied().filter(|&c| common_prefix(&self.paths[c], here) == best));
                    }
                }
            }
        }
    }

    /// The files a path that says where it starts (`crate::`, `super::`, `self::`, a crate's name)
    /// goes through, with each one's module name: several modules can share a name, and only the
    /// path tells which it is. Empty when it names no module file.
    fn walk(&self, i: usize, path: &[&str]) -> Vec<(String, usize)> {
        let Some((first, mut rest)) = path.split_first() else { return vec![] };
        let mut at = match *first {
            "crate" => self.crate_root(i),
            "self" => Some(i),
            "super" => self.parent(i),
            name => self.crates.get(name).copied(),
        };
        while let ["super", tail @ ..] = rest {
            at = at.and_then(|a| self.parent(a));
            rest = tail;
        }
        let Some(at) = at else { return vec![] };
        let p = &self.paths[at];
        let file = p.rsplit('/').next().unwrap_or(p);
        let mut dir = if file == "mod.rs" || RUST_ROOTS.contains(&file) {
            Self::dir(p).to_string()
        } else {
            p.trim_end_matches(".rs").to_string()
        };
        let mut out = Vec::new();
        for seg in rest {
            dir = if dir.is_empty() { seg.to_string() } else { format!("{dir}/{seg}") };
            let Some(f) = self.file(&format!("{dir}.rs")).or_else(|| self.file(&format!("{dir}/mod.rs"))) else {
                break;
            };
            out.push((seg.to_string(), f));
        }
        out
    }

    fn links(&self, i: usize, content: &str) -> HashSet<usize> {
        let mut out = HashSet::new();
        // Module names this file's full paths settle: `effects` after `use crate::effects;`.
        let mut settled: HashSet<String> = HashSet::new();
        let mut loose = String::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut follow = |path: &str, loose: &mut String| {
            if !seen.insert(path.to_string()) {
                return;
            }
            let segs: Vec<&str> = path.split("::").map(str::trim).filter(|s| !s.is_empty()).collect();
            let found = self.walk(i, &segs);
            if found.is_empty() {
                loose.push_str(path);
            } else {
                // Where the path starts, as before: an item of the crate root, or of the parent.
                loose.push_str(segs[0]);
                for (name, f) in found {
                    settled.insert(name);
                    out.insert(f);
                }
            }
            loose.push(' ');
        };
        for c in self.use_re.captures_iter(content) {
            for path in use_paths(&c[1]) {
                follow(&path, &mut loose);
            }
        }
        for m in self.path_re.find_iter(content) {
            follow(m.as_str(), &mut loose);
        }
        let loose: Vec<&str> =
            loose.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !settled.contains(*w)).collect();
        self.names_in(i, &loose.join(" "), &mut out);
        let direct: Vec<usize> = out.iter().copied().collect();
        for m in direct {
            out.extend(self.reexports[m].iter().copied());
        }
        out.retain(|&f| f != i && self.is_rust[f]);
        out
    }
}

/// The paths a `use` brings in: `crate::hub::{procs::{self, key}, state as st}` →
/// `crate::hub::procs::self`, `crate::hub::procs::key`, `crate::hub::state`.
fn use_paths(text: &str) -> Vec<String> {
    use_names(text).into_iter().map(|(path, _)| path).collect()
}

/// The same, each with the name it is given (`st`).
pub(crate) fn use_names(text: &str) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    // What stands before each open brace.
    let mut before: Vec<String> = vec![String::new()];
    let mut path = String::new();
    let mut end = |before: &[String], path: &mut String| {
        let (p, alias) = path.split_once(" as ").map_or((path.trim(), None), |(p, a)| (p.trim(), Some(a.trim())));
        if !p.is_empty() {
            let whole = format!("{}{p}", before.last().map(String::as_str).unwrap_or(""));
            out.push((whole, alias.map(str::to_string)));
        }
        path.clear();
    };
    for c in text.chars() {
        match c {
            '{' => {
                let base = format!("{}{}", before.last().map(String::as_str).unwrap_or(""), path.trim());
                before.push(base);
                path.clear();
            }
            '}' => {
                end(&before, &mut path);
                if before.len() > 1 {
                    before.pop();
                }
            }
            ',' => end(&before, &mut path),
            c => path.push(c),
        }
    }
    end(&before, &mut path);
    out
}

/// The repository's own npm packages, by name: the folders of their package.json. (A workspace
/// imports its parts by these names: `@shop/ui/button`.) Several may have one name: the root's own
/// is often its main package's, and templates and fixtures repeat others.
fn npm_packages(idx: &CodeIndex, files: &[(String, String)]) -> HashMap<String, Vec<String>> {
    let mut seen: HashSet<&str> = HashSet::new();
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for (path, _) in files.iter().filter(|(_, l)| matches!(l.as_str(), "typescript" | "tsx" | "javascript")) {
        let mut d = dir_of(path);
        while seen.insert(d) {
            if let Ok(t) = std::fs::read_to_string(idx.root.join(d).join("package.json"))
                && let Ok(v) = serde_json::from_str::<serde_json::Value>(&t)
                && let Some(name) = v["name"].as_str().filter(|n| !n.is_empty())
            {
                out.entry(name.to_string()).or_default().push(d.to_string());
            }
            d = dir_of(d);
        }
    }
    out
}

/// The module paths `spec`, in the file `from`, may stand for when it names one of `packages`: its
/// entry point, or a file in it, in the package nearest to `from` first. What a package builds
/// (`dist/`) comes from `src/`.
fn in_package(packages: &HashMap<String, Vec<String>>, from: &str, spec: &str) -> Vec<String> {
    let cut = spec.match_indices('/').nth(usize::from(spec.starts_with('@'))).map_or(spec.len(), |(i, _)| i);
    let Some(dirs) = packages.get(&spec[..cut]) else { return vec![] };
    let mut dirs: Vec<&String> = dirs.iter().collect();
    dirs.sort_by_key(|d| (std::cmp::Reverse(common_prefix(d, from)), d.split('/').count(), *d));
    let rest = module_of(spec[cut..].trim_start_matches('/'));
    let built = ["dist/", "lib/", "build/"].iter().find_map(|b| rest.strip_prefix(b)).unwrap_or(&rest);
    let inner = match rest.as_str() {
        "" | "index" => vec!["index.ts".to_string(), "src/index.ts".to_string()],
        _ => vec![rest.clone(), format!("src/{rest}"), format!("src/{built}")],
    };
    dirs.iter().flat_map(|d| inner.iter().map(|i| module_of(&normalize(d, i)))).collect()
}

/// `a/b/button.tsx` → `a/b/button`; `a/b/index.ts` and `a/b/__init__.py` → `a/b`.
pub(crate) fn module_of(path: &str) -> String {
    let mut p = path;
    for e in EXTS {
        if let Some(s) = p.strip_suffix(e) {
            p = s;
            break;
        }
    }
    for tail in ["/index", "/__init__"] {
        if let Some(s) = p.strip_suffix(tail) {
            return s.to_string();
        }
    }
    p.to_string()
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_paths() {
        assert_eq!(module_of("web/src/components/ui/button.tsx"), "web/src/components/ui/button");
        assert_eq!(module_of("pkg/sub/__init__.py"), "pkg/sub");
        assert_eq!(module_of("app/lib/index.ts"), "app/lib");
        assert_eq!(normalize("a/b", "../c/./d"), "a/c/d");
    }

    /// Rust: a file uses another module's item when it names the item by path or brings it in
    /// with `use`; a private item stays in its module; another language's same name never counts.
    #[test]
    fn rust_uses_follow_paths_and_visibility() {
        let d = std::env::temp_dir().join(format!("gm-rust-imports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let w = |p: &str, s: &str| {
            let f = d.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("Cargo.toml", "[package]\nname = \"demo\"\n");
        w("src/main.rs", "mod a;\nmod b;\nmod c;\nfn main() {\n    a::run();\n}\n");
        w("src/a.rs", "pub fn run() {}\npub fn key() -> u8 {\n    helper()\n}\nfn helper() -> u8 {\n    1\n}\n");
        w("src/b.rs", "use crate::a::key;\npub fn x() -> u8 {\n    run();\n    key()\n}\nfn run() {}\n");
        w(
            "src/c.rs",
            "use crate::a;\npub fn y() -> u8 {\n    a::run();\n    let key = 2;\n    helper(key)\n}\nfn helper(k: u8) -> u8 {\n    k\n}\n",
        );
        w("web/app.ts", "export function go() {\n  run();\n  key();\n}\n");
        let idx = crate::index::CodeIndex::build(&d).unwrap();
        let uses = |name: &str| -> Vec<(String, Option<bool>)> {
            let i = idx.symbol_at("src/a.rs", name, None).unwrap();
            let mut v: Vec<(String, Option<bool>)> = idx
                .references(i, 100, true)
                .0
                .into_iter()
                .filter(|r| r.path != "src/a.rs")
                .map(|r| (r.path, r.linked))
                .collect();
            v.sort();
            v.dedup();
            v
        };
        // b.rs's `run` is its own; c.rs reaches a's by path; main.rs too; app.ts is another language.
        assert_eq!(
            uses("run"),
            vec![("src/b.rs".into(), Some(false)), ("src/c.rs".into(), Some(true)), ("src/main.rs".into(), Some(true))]
        );
        // b.rs brings `key` in with `use`; c.rs imports the module but its `key` is a local.
        assert_eq!(uses("key"), vec![("src/b.rs".into(), Some(true)), ("src/c.rs".into(), Some(false))]);
        // A private function is seen nowhere else, whatever else shares its name.
        assert!(uses("helper").iter().all(|(_, l)| *l == Some(false)), "{:?}", uses("helper"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_use_lists_its_paths() {
        assert_eq!(
            use_paths("crate::hub::{procs::{self, key}, state as st}"),
            ["crate::hub::procs::self", "crate::hub::procs::key", "crate::hub::state"]
        );
        assert_eq!(use_paths("super::store"), ["super::store"]);
    }

    /// Modules that share a name are told apart by the path, not by which is nearer.
    #[test]
    fn a_full_rust_path_names_one_of_several_modules() {
        let d = std::env::temp_dir().join(format!("gm-rust-same-name-{}", uuid::Uuid::new_v4().simple()));
        let w = |p: &str, s: &str| {
            let f = d.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("Cargo.toml", "[package]\nname = \"demo\"\n");
        w("src/main.rs", "mod paint;\nmod shop;\nfn main() {}\n");
        w("src/paint.rs", "pub fn dry() {}\npub fn mix() {}\n");
        w("src/shop.rs", "mod api;\nmod shelf;\nmod till;\n");
        w("src/shop/api.rs", "mod paint;\n");
        w("src/shop/api/paint.rs", "pub fn dry() {}\n");
        w("src/shop/shelf.rs", "pub fn a() {\n    crate::paint::dry();\n}\n");
        w("src/shop/till.rs", "use crate::{paint, shop};\npub fn b() {\n    paint::mix();\n}\n");
        w("src/shop/api/till.rs", "use super::paint;\npub fn c() {\n    paint::dry();\n}\n");
        let idx = crate::index::CodeIndex::build(&d).unwrap();
        let linked = |file: &str, name: &str| -> Vec<String> {
            let i = idx.symbol_at(file, name, None).unwrap();
            let refs = idx.references(i, 100, false).0;
            let mut v: Vec<String> = refs.into_iter().map(|r| r.path).filter(|p| p != file).collect();
            v.dedup();
            v
        };
        assert_eq!(linked("src/paint.rs", "dry"), ["src/shop/shelf.rs"]);
        assert_eq!(linked("src/paint.rs", "mix"), ["src/shop/till.rs"]);
        assert_eq!(linked("src/shop/api/paint.rs", "dry"), ["src/shop/api/till.rs"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// One-word Python imports: a script's sibling module, a source root's package, and never
    /// a same-named file in a folder Python code isn't imported from.
    #[test]
    fn python_top_level_imports() {
        let d = std::env::temp_dir().join(format!("gm-imports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let w = |p: &str, s: &str| {
            let f = d.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("scripts/calc.py", "def add(a, b):\n    return a + b\n");
        w("scripts/use.py", "from calc import add\nprint(add(1, 2))\n");
        w("pyproject.toml", "[project]\nname = 'x'\n");
        w("src/mypkg/__init__.py", "def thing():\n    return 1\n");
        w(
            "tests/test_thing.py",
            "from mypkg import thing\nimport json\n\ndef test_thing():\n    assert thing() == 1\n",
        );
        w("tools/fixtures/json.py", "X = 1\n");
        w("src/mypkg/inner.py", "import json\n");
        let idx = crate::index::CodeIndex::build(&d).unwrap();
        let g = resolve(&idx);
        let paths = idx.file_paths();
        let deps = |p: &str| -> Vec<String> {
            let i = paths.iter().position(|(x, _)| x == p).unwrap();
            let mut v: Vec<String> = g[i].clone().unwrap_or_default().into_iter().map(|j| paths[j].0.clone()).collect();
            v.sort();
            v
        };
        assert_eq!(deps("scripts/use.py"), vec!["scripts/calc.py"]);
        assert_eq!(
            deps("tests/test_thing.py"),
            vec!["src/mypkg/__init__.py"],
            "`import json` isn't tools/fixtures/json.py"
        );
        assert!(deps("src/mypkg/inner.py").is_empty(), "inside a package, `import json` is absolute: not a sibling");
        let _ = std::fs::remove_dir_all(&d);
    }
    /// A package that re-exports a name lazily (PEP 562 `__getattr__`, `TYPE_CHECKING`, `__all__`):
    /// callers importing the package use the definition; a module with its own one doesn't.
    #[test]
    fn python_package_reexports_link_callers() {
        let d = std::env::temp_dir().join(format!("gm-reexports-{}", uuid::Uuid::new_v4().simple()));
        let w = |p: &str, s: &str| {
            let f = d.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("pyproject.toml", "[project]\nname = 'shop'\n");
        w("src/shop/__init__.py", "");
        w(
            "src/shop/billing/__init__.py",
            "from typing import TYPE_CHECKING\n\nif TYPE_CHECKING:\n    from .ledger import InvoiceReader, InvoiceService\n\n__all__ = [\"InvoiceReader\", \"InvoiceService\"]\n\n_LAZY = {\"InvoiceReader\": \".ledger\", \"InvoiceService\": \".ledger\"}\n\n\ndef __getattr__(name):\n    import importlib\n\n    return getattr(importlib.import_module(_LAZY[name], __name__), name)\n",
        );
        w(
            "src/shop/billing/ledger.py",
            "class InvoiceService:\n    def total(self):\n        return 0\n\n\nInvoiceReader = InvoiceService\n",
        );
        w(
            "src/shop/api/reports.py",
            "from shop.billing import InvoiceReader\n\n\ndef monthly():\n    return InvoiceReader().total()\n",
        );
        w("src/shop/api/direct.py", "from shop.billing.ledger import InvoiceReader\n\nREADER = InvoiceReader()\n");
        w("src/shop/legacy.py", "class InvoiceReader:\n    pass\n\n\ndef old():\n    return InvoiceReader()\n");
        let idx = crate::index::CodeIndex::build(&d).unwrap();
        let i = idx.symbol_at("src/shop/billing/ledger.py", "InvoiceReader", None).unwrap();
        let mut uses: Vec<(String, Option<bool>)> = idx
            .references(i, 100, true)
            .0
            .into_iter()
            .filter(|r| r.path != "src/shop/billing/ledger.py")
            .map(|r| (r.path, r.linked))
            .collect();
        uses.sort();
        uses.dedup();
        assert_eq!(
            uses,
            vec![
                ("src/shop/api/direct.py".into(), Some(true)),
                ("src/shop/api/reports.py".into(), Some(true)),
                ("src/shop/billing/__init__.py".into(), Some(true)),
                ("src/shop/legacy.py".into(), Some(false)),
            ]
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Parts of a workspace import each other by package name, not by folder.
    #[test]
    fn workspace_packages_are_found_by_name() {
        let d = std::env::temp_dir().join(format!("gm-npm-imports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let w = |p: &str, s: &str| {
            let f = d.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        // The root has the name of its main package, as nest's does.
        w("package.json", "{\"name\": \"@shop/ui\"}");
        w("packages/ui-kit/package.json", "{\"name\": \"@shop/ui\"}");
        w("packages/ui-kit/index.ts", "export * from './button.js'\n");
        w("packages/ui-kit/button.ts", "export const button = 1\n");
        w("packages/money/package.json", "{\"name\": \"money\"}");
        w("packages/money/src/index.ts", "export const cents = 1\n");
        w("packages/money/src/round.ts", "export const round = 1\n");
        w("app/ui.ts", "export const other = 1\n");
        w(
            "app/main.ts",
            "import { button } from '@shop/ui'\nimport { cents } from 'money'\nimport { round } from 'money/dist/round.js'\n",
        );
        w("app/direct.ts", "const b = await import('@shop/ui/button.js')\nimport react from 'react'\n");
        let idx = crate::index::CodeIndex::build(&d).unwrap();
        let of = |p: &str| {
            let to = idx.imports()[idx.file_index(p).unwrap()].as_ref().unwrap();
            let mut v: Vec<&str> = to.iter().map(|&i| idx.files[i].path.as_str()).collect();
            v.sort();
            v
        };
        assert_eq!(
            of("app/main.ts"),
            ["packages/money/src/index.ts", "packages/money/src/round.ts", "packages/ui-kit/index.ts"]
        );
        assert_eq!(of("app/direct.ts"), ["packages/ui-kit/button.ts"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
