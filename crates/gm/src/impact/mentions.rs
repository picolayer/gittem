//! Tests that mention changed code without using its names: a changed module's import path,
//! file path or distinctive file name, and distinctive strings from the changed lines.

use std::collections::{BTreeMap, BTreeSet};

use super::ChangedFile;
use crate::index::CodeIndex;

/// A string from changed lines found in more test files than this doesn't single any out.
pub(super) const MAX_LITERAL_TESTS: usize = 12;

/// Distinctive string literals on the changed lines of code files, with the file: names with
/// `_`, `-`, `.` or `:` inside, such as option names, flags and keys. Plain words and prose are
/// left out.
pub(super) fn changed_literals(idx: &CodeIndex, changed: &[ChangedFile]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for c in changed.iter().filter(|c| !c.test && c.status == "modified") {
        let Some(content) = idx.file_content(&c.path) else { continue };
        let lines: Vec<&str> = content.lines().collect();
        for &(a, b) in &c.ranges {
            for l in a..=b.min(lines.len()) {
                let line = lines[l - 1];
                let t = line.trim_start();
                if t.starts_with('#') || t.starts_with("//") {
                    continue;
                }
                for q in ['"', '\''] {
                    let mut parts = line.split(q);
                    parts.next();
                    while let Some(lit) = parts.next() {
                        let ok = (6..=60).contains(&lit.len())
                            && lit.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b':'))
                            && lit.bytes().any(|b| matches!(b, b'_' | b'-' | b'.' | b':'))
                            && lit.bytes().filter(|b| b.is_ascii_alphabetic()).count() >= 4
                            && !lit.starts_with('.');
                        if ok && !out.iter().any(|x| x.0 == lit) {
                            out.push((lit.to_string(), c.path.clone()));
                        }
                        // Skip the text between this literal and the next.
                        parts.next();
                    }
                }
            }
        }
    }
    out
}

/// File stems too generic to identify a module on their own.
pub(super) const GENERIC_STEMS: &[&str] = &[
    "index",
    "utils",
    "util",
    "helpers",
    "helper",
    "types",
    "config",
    "constants",
    "main",
    "__init__",
    "models",
    "schema",
    "schemas",
    "common",
    "base",
    "client",
    "server",
    "service",
    "services",
    "handler",
    "handlers",
    "api",
    "routes",
    "settings",
    "lib",
    "mod",
    "app",
    "core",
    "test",
    "tests",
    "conftest",
    "setup",
    "errors",
    "exceptions",
];

/// A string whose presence in a test file links it to a changed file.
pub(super) struct Mention {
    pub pattern: String,
    /// `mentions src/pricing.py`
    pub label: String,
    /// The changed file.
    pub source: String,
}

/// Strings whose presence in a test file links it to a changed file. A module whose change is
/// module-level code (or that is new) counts wherever a test names it: by import path, file path
/// or distinctive file name. A change inside its functions and classes already reaches the tests
/// using them by name; then only a test that runs a changed script by path counts. (Tests named
/// after a changed module are found by name, in the same language.)
pub(super) fn mention_patterns(
    changed: &[ChangedFile],
    module_level: &BTreeMap<String, usize>,
    scripts: &BTreeSet<&str>,
) -> Vec<Mention> {
    let mut out: Vec<Mention> = Vec::new();
    let mut add = |p: String, source: &str| {
        if p.len() >= 6 && !out.iter().any(|m| m.pattern == p) {
            out.push(Mention { pattern: p, label: format!("mentions {source}"), source: source.to_string() });
        }
    };
    for c in changed.iter().filter(|c| !c.test && c.status != "deleted") {
        let p = c.path.as_str();
        let Some((noext, ext)) = p.rsplit_once('.') else { continue };
        if !["py", "rs", "go", "ts", "tsx", "js", "jsx", "mjs", "cjs"].contains(&ext) {
            // Config and data files (workflows, schemas, fixtures) are read by path.
            let segs: Vec<&str> = p.split('/').collect();
            if segs.len() >= 2 {
                add(segs[segs.len() - 2..].join("/"), p);
            } else if p.len() >= 10 {
                add(p.to_string(), p);
            }
            continue;
        }
        let parts: Vec<&str> = noext.split('/').collect();
        let stem = *parts.last().unwrap_or(&"");
        let generic = GENERIC_STEMS.contains(&stem);
        let module =
            if stem == "__init__" || stem == "index" || stem == "mod" { &parts[..parts.len() - 1] } else { &parts[..] };
        let whole = c.status == "added" || c.symbols.is_empty() || module_level.contains_key(p);
        if !whole {
            // A script's file by path (`scripts/rollup.py`: a test runs it). A library module
            // named by path is data to its test (a lint or CI rule's list of files), not code it
            // runs.
            let segs: Vec<&str> = p.split('/').collect();
            if segs.len() >= 2 && scripts.contains(p) {
                add(segs[segs.len() - 2..].join("/"), p);
            }
            continue;
        }
        if ext == "py" && module.len() >= 2 {
            // Last two module segments in dotted form: `permissions.lease_visibility`.
            add(module[module.len() - 2..].join("."), p);
        }
        if module.len() >= 2 {
            // Path form, for imports and scripts run by path: `drivers/trilift_cycles`.
            add(module[module.len() - 2..].join("/"), p);
        }
        if !generic && stem.len() >= 8 {
            add(stem.to_string(), p);
        }
    }
    out
}
