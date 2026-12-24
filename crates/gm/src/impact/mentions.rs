//! Tests that mention changed code without using its names: a changed module's import path,
//! file path or distinctive file name, and distinctive strings from the changed lines.

use std::collections::{BTreeMap, BTreeSet};

use super::{ChangedFile, Link, is_test_path};
use crate::index::CodeIndex;

/// A string from changed lines found in more test files than this doesn't single any out.
const MAX_LITERAL_TESTS: usize = 12;

/// Distinctive string literals on the changed lines of code files, with the file: names with
/// `_`, `-`, `.` or `:` inside, such as option names, flags and keys. Plain words and prose are
/// left out.
fn changed_literals(idx: &CodeIndex, changed: &[ChangedFile]) -> Vec<(String, String)> {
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
struct Mention {
    pattern: String,
    /// `mentions src/pricing.py`
    label: String,
    /// The changed file.
    source: String,
}

/// Strings whose presence in a test file links it to a changed file. A module whose change is
/// module-level code (or that is new) counts wherever a test names it: by import path, file path
/// or distinctive file name. A change inside its functions and classes already reaches the tests
/// using them by name; then only a test that runs a changed script by path counts. (Tests named
/// after a changed module are found by name, in the same language.)
fn mention_patterns(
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
            // Data files are read by name: `files::readers`.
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
            // Last two module segments in dotted form: `permissions.order_visibility`.
            add(module[module.len() - 2..].join("."), p);
        }
        if module.len() >= 2 {
            // Path form, for imports and scripts run by path: `jobs/nightly_export`.
            add(module[module.len() - 2..].join("/"), p);
        }
        if !generic && stem.len() >= 8 {
            add(stem.to_string(), p);
        }
    }
    out
}

/// The tests that mention a changed module (`code_changed`, those whose code changed), or a
/// distinctive string from the changed lines: an option, a flag, a setting or a key
/// (`"max_warnings"`, `"--strict-markers"`). Strings in many tests say nothing about which ones;
/// nor do comments.
pub(super) fn tests(
    idx: &CodeIndex,
    changed: &[ChangedFile],
    code_changed: &[ChangedFile],
    module_level: &BTreeMap<String, usize>,
    scripts: &BTreeSet<&str>,
) -> Vec<(String, Link)> {
    let mut out = Vec::new();
    let mentions = mention_patterns(code_changed, module_level, scripts);
    let search = |patterns: Vec<&str>| aho_corasick::AhoCorasick::new(&patterns).ok().filter(|_| !patterns.is_empty());
    let ac = search(mentions.iter().map(|m| m.pattern.as_str()).collect());
    let literals = changed_literals(idx, changed);
    let literal = search(literals.iter().map(|l| l.0.as_str()).collect());
    if ac.is_none() && literal.is_none() {
        return out;
    }
    let paths: BTreeSet<&str> = changed.iter().map(|c| c.path.as_str()).collect();
    let mut hits: Vec<Vec<&str>> = vec![Vec::new(); literals.len()];
    for f in idx.files.iter().filter(|f| is_test_path(&f.path) && !paths.contains(f.path.as_str())) {
        let text = f.text();
        let prose = std::cell::OnceCell::new();
        let in_prose = |at: usize| {
            let ranges = prose.get_or_init(|| crate::contracts::prose_ranges(&text, f.path.ends_with(".py")));
            ranges.iter().any(|&(a, z)| at >= a && at < z)
        };
        if let Some(m) = ac.iter().flat_map(|ac| ac.find_iter(text.as_bytes())).find(|m| !in_prose(m.start())) {
            let m = &mentions[m.pattern().as_usize()];
            out.push((f.path.clone(), Link { depth: 1, from: m.source.clone(), uses: m.label.clone() }));
        }
        let mut seen = std::collections::HashSet::new();
        for m in literal.iter().flat_map(|ac| ac.find_overlapping_iter(text.as_bytes())) {
            if !in_prose(m.start()) && seen.insert(m.pattern().as_usize()) {
                hits[m.pattern().as_usize()].push(&f.path);
            }
        }
    }
    for ((lit, source), tests) in literals.iter().zip(&hits).filter(|(_, t)| t.len() <= MAX_LITERAL_TESTS) {
        let link = Link { depth: 1, from: source.clone(), uses: format!("mentions \"{lit}\"") };
        out.extend(tests.iter().map(|t| (t.to_string(), link.clone())));
    }
    out
}
