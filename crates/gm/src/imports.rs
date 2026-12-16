//! Import resolution for languages with explicit imports (Python, TypeScript, JavaScript).
//!
//! The index links files by name: any file using `Button` depends on every file defining it.
//! That keeps impact analysis safe but draws false links between unrelated apps. This module
//! resolves each file's import statements to the files they name, so views that show
//! "what depends on what" can keep only links an import actually backs.

use std::collections::{HashMap, HashSet};

use regex::Regex;

use crate::index::CodeIndex;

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
    let using_re = Regex::new(r"(?m)^\s*(global\s+)?using\s+(?:static\s+)?(?:\w+\s*=\s*)?([A-Za-z_][\w.]*)\s*;").unwrap();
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
                break d.clone();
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
                // A bare one-word specifier is a package (`react`, `os`), not a local file.
                if segs.len() < 2 {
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
                            (m.trim(), n.trim_matches(|c: char| c == '(' || c == ')' || c.is_whitespace()).split(',').map(|x| x.split(" as ").next().unwrap_or("").trim()).collect())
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
                _ => return None,
            }
            Some(out)
        })
        .collect()
}

/// `a/b/button.tsx` → `a/b/button`; `a/b/index.ts` and `a/b/__init__.py` → `a/b`.
fn module_of(path: &str) -> String {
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

fn normalize(base: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = if base.is_empty() { vec![] } else { base.split('/').collect() };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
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
}
