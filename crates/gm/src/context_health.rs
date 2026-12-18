//! Stale and inconsistent agent context.
//!
//! Instructions rot quietly: a CLAUDE.md keeps telling agents to run a script that was renamed,
//! to look in a folder that moved, to call a function that was deleted, to use yarn in a repo that
//! switched to pnpm, or that the project runs on Node 18 when .nvmrc says 22. Agents follow these
//! literally. This module checks every instruction file (standing rules, commands and skills)
//! against the repository and against the other instruction files:
//!
//! - `stale`: paths, package scripts, make/just targets and code names that don't exist, and
//!   files that haven't changed while the code around them did;
//! - `inconsistent`: package managers and runtime versions that disagree with the repo's lockfiles
//!   and version files, or with each other;
//! - `bloat`: more standing instructions than an agent should load into every session.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use regex::Regex;

use crate::index::{CodeIndex, skip_dir};
use crate::rules::{AgentCoverage, Finding, Pointer, RuleFile, RuleRef};

/// Standing instructions above this many bytes (~10k tokens) cost every session real context.
const BLOAT_BYTES: u64 = 40 * 1024;
/// A file counts as out of date after this many days without a change...
const STALE_DAYS: u64 = 120;
/// ...while at least this many commits landed in what it covers.
const STALE_COMMITS: u64 = 200;
const MAX_REFS: usize = 40;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

// ---------------------------------------------------------------------------------------------
// What the repository actually has

#[derive(Default)]
struct Repo {
    /// Root and nested .gitignore files: paths they ignore are local or generated, so their
    /// absence in a checkout says nothing.
    ignores: Vec<(String, ignore::gitignore::Gitignore)>,
    /// Every file and folder (gitignore respected), project-relative.
    paths: HashSet<String>,
    /// Every path's ends after a `/` (`b/c.py` and `c.py` for `a/b/c.py`), built on first use.
    suffixes: OnceLock<HashSet<String>>,
    scripts: HashSet<String>,
    js_deps: HashSet<String>,
    make_targets: HashSet<String>,
    has_makefile: bool,
    just_recipes: HashSet<String>,
    has_justfile: bool,
    /// Lowercased pyproject / requirements / uv.lock text, to look Python tools up in.
    py_text: String,
    /// Lockfiles present: npm, pnpm, yarn, bun, uv, poetry, pipenv.
    locks: HashSet<&'static str>,
    poetry_project: bool,
    versions: Vec<Truth>,
}

/// A runtime version the repo pins or requires.
#[derive(Clone)]
struct Truth {
    runtime: &'static str,
    /// Exact pin (major for node, major.minor otherwise), or a minimum.
    version: String,
    exact: bool,
    source: String,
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

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default()
}

fn scan_repo(root: &Path) -> Repo {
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
                if rel == "package.json" {
                    if let Some(node) = v.pointer("/engines/node").and_then(|n| n.as_str()) {
                        if let Some(m) = min_version(node, true) {
                            r.versions.push(Truth {
                                runtime: "Node",
                                version: m,
                                exact: false,
                                source: "package.json engines".into(),
                            });
                        }
                    }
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
                    if let Some((head, _)) = line.split_once(':') {
                        if let Some(name) = head.trim_start_matches('@').split_whitespace().next() {
                            r.just_recipes.insert(name.to_string());
                        }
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

fn major(v: &str) -> Option<String> {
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
fn cmp_ver(a: &str, b: &str) -> std::cmp::Ordering {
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

// ---------------------------------------------------------------------------------------------
// What the instructions say

struct Line<'a> {
    path: &'a str,
    no: usize,
    text: &'a str,
}

fn reference(l: &Line, note: Option<String>) -> RuleRef {
    let t = l.text.trim().trim_start_matches(['-', '*', '>', ' ']).trim();
    let mut text: String = t.chars().take(180).collect();
    if t.chars().count() > 180 {
        text.push('…');
    }
    if let Some(n) = note {
        text = format!("{n} · {text}");
    }
    RuleRef { path: l.path.to_string(), line: l.no, text }
}

const PLACEHOLDERS: &[&str] = &[
    "path/to", "foo", "bar/", "/bar", "example", "your-", "your_", "xxx", "my-", "my_", "some/", "...", "…", "<", ">",
    "{", "}", "$", "%", "<name>", "yyyy",
];

const CODE_EXT: &[&str] = &[
    "py", "ts", "tsx", "js", "jsx", "mjs", "cjs", "rs", "go", "cs", "java", "kt", "rb", "php", "md", "mdx", "mdc",
    "json", "yaml", "yml", "toml", "sql", "sh", "css", "scss", "html", "tf", "proto", "graphql", "swift", "c", "cc",
    "cpp", "h", "hpp", "txt", "ini", "cfg", "env", "lock", "vue", "svelte", "dart", "ex", "exs", "lua",
];

fn has_code_ext(s: &str) -> bool {
    s.rsplit('/')
        .next()
        .and_then(|f| f.rsplit_once('.'))
        .is_some_and(|(stem, ext)| !stem.is_empty() && CODE_EXT.contains(&ext))
}

/// Path-like tokens in a line: in backticks, markdown links, or bare with a known extension.
pub fn path_tokens(line: &str) -> Vec<String> {
    static TICK: OnceLock<Regex> = OnceLock::new();
    static LINK: OnceLock<Regex> = OnceLock::new();
    static BARE: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    for c in re(&TICK, r"`([^`\s]{3,160})`").captures_iter(line) {
        out.push(c[1].to_string());
    }
    for c in re(&LINK, r"\]\(([^)\s#]+)").captures_iter(line) {
        out.push(c[1].to_string());
    }
    for c in re(&BARE, r"(?:^|[\s(])((?:\./|\.\./)?[A-Za-z0-9_@.-]+(?:/[A-Za-z0-9_@.-]+)+)").captures_iter(line) {
        if has_code_ext(&c[1]) {
            out.push(c[1].to_string());
        }
    }
    out
}

/// Normalize a token to a candidate repo path, or None if it isn't one we can check.
pub fn as_repo_path(tok: &str) -> Option<String> {
    let t = tok.trim_start_matches(['"', '\'', '(']).trim_end_matches(['.', ',', ';', ':', '"', '\'', ')']);
    let t = t.strip_prefix("./").unwrap_or(t);
    if !t.contains('/') || t.contains("://") || t.starts_with(['/', '~', '-', '@', '#']) || t.starts_with("mailto:") {
        return None;
    }
    let low = t.to_lowercase();
    if PLACEHOLDERS.iter().any(|p| low.contains(p)) {
        return None;
    }
    // file.py:42, file.py:42:7, tests/x.py::test_y, a/b#L10
    let t = t.split("::").next().unwrap_or(t);
    let t = t.split('#').next().unwrap_or(t);
    let t = match t.rsplit_once(':') {
        Some((a, b)) if b.chars().all(|c| c.is_ascii_digit()) => a,
        _ => t,
    };
    let t = match t.rsplit_once(':') {
        Some((a, b)) if b.chars().all(|c| c.is_ascii_digit()) => a,
        _ => t,
    };
    if !t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '*' | '@' | '+' | '[' | ']'))
    {
        return None;
    }
    // Globs: check the folder before the first wildcard.
    let t = match t.find(['*', '[']) {
        // `src/components/**` → src/components; `src/comp*.ts` → src.
        Some(i) if t[..i].ends_with('/') => t[..i].trim_end_matches('/'),
        Some(i) => t[..i].rsplit_once('/').map(|(d, _)| d).unwrap_or(""),
        None => t.trim_end_matches('/'),
    };
    if t.is_empty() || t.starts_with("../") || !t.contains('/') && !has_code_ext(t) {
        return None;
    }
    Some(t.to_string())
}

fn ignored(repo: &Repo, full: &str) -> bool {
    if full.split('/').any(|c| skip_dir(c) || c == "dist" || c == "build" || c.starts_with(".env"))
        || full.rsplit('/').next().is_some_and(|n| n.starts_with(".env") || n.ends_with(".key") || n.ends_with(".pem"))
    {
        return true;
    }
    repo.ignores.iter().any(|(dir, gi)| {
        let sub =
            if dir.is_empty() { Some(full) } else { full.strip_prefix(dir.as_str()).and_then(|s| s.strip_prefix('/')) };
        sub.is_some_and(|sub| {
            gi.matched_path_or_any_parents(sub, false).is_ignore()
                || gi.matched_path_or_any_parents(sub, true).is_ignore()
        })
    })
}

fn path_exists(root: &Path, repo: &Repo, file_dir: &str, scope: &str, p: &str) -> bool {
    let mut bases = vec![file_dir.to_string(), scope.to_string(), String::new()];
    bases.dedup();
    // `services/auth/auth_service.AuthService` is a module and a member: check the module.
    let mut cands = vec![p.to_string()];
    if !has_code_ext(p) {
        let (dir, last) = p.rsplit_once('/').unwrap_or(("", p));
        let module = last.split('.').next().unwrap_or(last);
        let base = if dir.is_empty() { module.to_string() } else { format!("{dir}/{module}") };
        for ext in ["", ".py", ".ts", ".tsx", ".js", ".rs", ".go", ".cs", ".md", ".sh"] {
            cands.push(format!("{base}{ext}"));
        }
    }
    for b in &bases {
        for c in &cands {
            let full = if b.is_empty() { c.to_string() } else { format!("{b}/{c}") };
            if repo.paths.contains(&full) || root.join(&full).exists() || ignored(repo, &full) {
                return true;
            }
        }
    }
    // Written relative to some package ("src/app.ts" in a monorepo): any path ending with it.
    repo.suffixes
        .get_or_init(|| {
            let mut set = HashSet::new();
            for x in &repo.paths {
                let mut s = x.as_str();
                while let Some((_, rest)) = s.split_once('/') {
                    set.insert(rest.to_string());
                    s = rest;
                }
            }
            set
        })
        .contains(p)
}

/// Without an extension, `owner/repo` or `client/server` read like paths: only check those whose
/// first folder exists, so `src/old-thing` is flagged but `picolayer/gittem` isn't.
fn checkable(root: &Path, repo: &Repo, file_dir: &str, p: &str) -> bool {
    if has_code_ext(p) {
        return true;
    }
    let first = p.split('/').next().unwrap_or("");
    let under = if file_dir.is_empty() { first.to_string() } else { format!("{file_dir}/{first}") };
    repo.paths.contains(first) || repo.paths.contains(&under) || root.join(first).is_dir()
}

const NPM_BUILTIN: &[&str] = &[
    "install",
    "i",
    "ci",
    "add",
    "remove",
    "rm",
    "uninstall",
    "un",
    "up",
    "update",
    "upgrade",
    "dlx",
    "exec",
    "x",
    "create",
    "init",
    "why",
    "outdated",
    "link",
    "unlink",
    "publish",
    "pack",
    "audit",
    "list",
    "ls",
    "config",
    "store",
    "import",
    "rebuild",
    "prune",
    "dedupe",
    "patch",
    "patch-commit",
    "workspace",
    "workspaces",
    "info",
    "view",
    "set",
    "cache",
    "global",
    "login",
    "logout",
    "version",
    "help",
    "start",
    "stop",
    "restart",
    "env",
    "bin",
    "root",
    "prefix",
    "fund",
    "doctor",
    "setup",
    "node",
    "licenses",
    "plugin",
    "constraints",
    "dedup",
    "approve-builds",
    "self-update",
    "pm",
    "whoami",
    "search",
    "owner",
    "deprecate",
    "token",
    "team",
    "access",
    "explain",
    "query",
    "pkg",
    "sbom",
    "diff",
    "ping",
    "outdated",
    "upgrade-interactive",
    "npm",
    "install-test",
    "it",
    "cit",
];

/// A binary a package provides, without reading node_modules: the dependency itself, or a
/// scoped package named after it (@playwright/test → playwright), or a well-known alias.
fn js_bin_known(repo: &Repo, root: &Path, x: &str) -> bool {
    const ALIASES: &[(&str, &str)] = &[
        ("tsc", "typescript"),
        ("tsx", "tsx"),
        ("vite", "vite"),
        ("next", "next"),
        ("playwright", "@playwright/test"),
        ("biome", "@biomejs/biome"),
        ("changeset", "@changesets/cli"),
        ("turbo", "turbo"),
        ("nx", "nx"),
        ("ng", "@angular/cli"),
        ("vue-tsc", "vue-tsc"),
        ("tsup", "tsup"),
        ("ts-node", "ts-node"),
    ];
    repo.js_deps.contains(x)
        || repo.js_deps.iter().any(|d| {
            d.strip_prefix('@')
                .and_then(|d| d.split_once('/'))
                .is_some_and(|(scope, name)| scope == x || name == x || name == format!("{x}-cli"))
        })
        || ALIASES.iter().any(|(b, p)| *b == x && repo.js_deps.contains(*p))
        || root.join("node_modules/.bin").join(x).exists()
}

#[derive(Default)]
struct Mentions<'a> {
    pm: BTreeMap<&'static str, Vec<RuleRef>>,
    versions: BTreeMap<&'static str, Vec<(String, RuleRef, &'a str)>>,
}

/// Pieces of a line that are written as commands: inline code spans, the whole line inside a
/// fenced block or after a `$ ` prompt. Prose ("make sure", "just add") isn't a command.
fn command_snippets(line: &str, in_fence: bool) -> Vec<&str> {
    static TICK: OnceLock<Regex> = OnceLock::new();
    let t = line.trim_start();
    if in_fence {
        // Shell comments inside a fence are prose.
        return if t.starts_with('#') || t.starts_with("//") { vec![] } else { vec![t.trim_start_matches("$ ")] };
    }
    if let Some(rest) = t.strip_prefix("$ ") {
        return vec![rest];
    }
    re(&TICK, r"`([^`\n]+)`").captures_iter(line).map(|c| c.get(1).map(|m| m.as_str()).unwrap_or("")).collect()
}

/// Commands in a line: (tool, following tokens).
fn commands(line: &str) -> Vec<(&'static str, Vec<String>)> {
    static CMD: OnceLock<Regex> = OnceLock::new();
    let r = re(
        &CMD,
        r#"(?:^|[;&|(]\s*|\$\(\s*)(npm|pnpm|yarn|bun|make|just|uv|poetry|pipenv)\b((?:[ \t]+[^\s`'"|;&)]+){0,4})"#,
    );
    let mut out = Vec::new();
    for c in r.captures_iter(line) {
        let tool = match &c[1] {
            "npm" => "npm",
            "pnpm" => "pnpm",
            "yarn" => "yarn",
            "bun" => "bun",
            "make" => "make",
            "just" => "just",
            "uv" => "uv",
            "poetry" => "poetry",
            _ => "pipenv",
        };
        out.push((tool, c.get(2).map(|m| m.as_str()).unwrap_or("").split_whitespace().map(String::from).collect()));
    }
    out
}

/// Skip flags (and the value of those that take one) to the first real argument.
fn args_after_flags(toks: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut skip_next = false;
    for t in toks {
        if skip_next {
            skip_next = false;
            continue;
        }
        if t.starts_with('-') {
            skip_next = matches!(
                t.as_str(),
                "--filter" | "-F" | "--cwd" | "-C" | "--dir" | "--workspace" | "-w" | "--prefix" | "-f" | "--file" | "--project" | "--directory" | "--package" | "-p"
                    // uv and uvx: packages, interpreters, groups and env files, not the tool to run.
                    | "--with" | "--with-editable" | "--with-requirements" | "--from" | "--python" | "--extra" | "--group" | "--only-group" | "--no-group" | "--env-file" | "--index" | "--index-url" | "--config-file"
            );
            continue;
        }
        out.push(t.as_str());
    }
    out
}

fn is_word(s: &str) -> bool {
    s.chars().any(|c| c.is_ascii_alphanumeric())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.' | '/'))
}

/// Why a command can't run here, if it can't.
fn check_command(repo: &Repo, root: &Path, tool: &str, toks: &[String]) -> Option<String> {
    let args = args_after_flags(toks);
    let first = *args.first()?;
    if !is_word(first) {
        return None;
    }
    match tool {
        "npm" | "pnpm" | "yarn" | "bun" => {
            let script = match first {
                "run" | "run-script" => args.get(1).copied().filter(|s| is_word(s))?,
                "test" | "t" | "tst" => "test",
                x if NPM_BUILTIN.contains(&x) => return None,
                _ if tool == "npm" => return None,
                x => {
                    if repo.scripts.contains(x) || js_bin_known(repo, root, x) || x.contains('/') || x.contains('.') {
                        return None;
                    }
                    return Some(format!("no package.json script or installed tool `{x}`"));
                }
            };
            if repo.scripts.contains(script)
                || (script == "test" && repo.scripts.is_empty())
                || (tool != "npm" && first != "run" && js_bin_known(repo, root, script))
            {
                None
            } else {
                Some(format!("no package.json script `{script}`"))
            }
        }
        "make" => {
            if first.contains('=') {
                return None;
            }
            if !repo.has_makefile {
                Some("there's no Makefile".into())
            } else if !repo.make_targets.contains(first) {
                Some(format!("no make target `{first}`"))
            } else {
                None
            }
        }
        "just" => {
            if !repo.has_justfile {
                Some("there's no justfile".into())
            } else if !repo.just_recipes.contains(first) {
                Some(format!("no just recipe `{first}`"))
            } else {
                None
            }
        }
        "uv" | "poetry" | "pipenv" => {
            if first != "run" {
                return None;
            }
            let x = args.get(1).copied()?;
            const ALWAYS: &[&str] = &["python", "python3", "pip", "python -m"];
            if ALWAYS.contains(&x) || x.contains('/') || x.ends_with(".py") || !is_word(x) {
                return None;
            }
            let low = x.to_lowercase();
            if repo.py_text.contains(&format!("\"{low}"))
                || repo.py_text.contains(&format!("{low} ="))
                || repo.py_text.contains(&format!("\n{low}"))
                || repo.py_text.contains(&format!("'{low}"))
            {
                return None;
            }
            Some(format!("`{x}` isn't a dependency or script of this project"))
        }
        _ => None,
    }
}

fn version_mentions(line: &str) -> Vec<(&'static str, String)> {
    static V: OnceLock<Regex> = OnceLock::new();
    let r = re(&V, r"(?i)\b(node(?:\.?js)?|python|golang|go|rust)\s+(?:version\s+)?v?(\d+(?:\.\d+)?)(?:\.x|\+)?\b");
    let mut out = Vec::new();
    for c in r.captures_iter(line) {
        let name = c[1].to_lowercase();
        let v = c[2].to_string();
        let (runtime, ok) = if name.starts_with("node") {
            ("Node", major(&v).is_some_and(|m| (8..=40).contains(&m.parse::<u32>().unwrap_or(0))))
        } else if name == "python" {
            ("Python", v.starts_with('3') || v.starts_with('2'))
        } else if name.starts_with("go") {
            ("Go", v.starts_with("1.") && name != "go" || v.starts_with("1.") && line.to_lowercase().contains("go 1."))
        } else {
            ("Rust", v.starts_with("1.") && v.len() > 3)
        };
        if ok {
            let v = if runtime == "Node" { major(&v).unwrap_or(v) } else { v };
            out.push((runtime, v));
        }
    }
    out
}

/// Names written as code, so they should exist in it: `name()`, `Type.method()`,
/// `Type::method()`, and in fenced code what's imported or constructed. Bare
/// CamelCase words are left alone: in prose they are as often tool names, handles or AWS
/// metrics as types.
fn code_names(line: &str, in_fence: bool) -> Vec<String> {
    static TICK: OnceLock<Regex> = OnceLock::new();
    static CALL: OnceLock<Regex> = OnceLock::new();
    static IMPORT: OnceLock<Regex> = OnceLock::new();
    let mut out = Vec::new();
    if in_fence {
        let t = line.trim_start();
        if let Some(c) =
            re(&IMPORT, r"^(?:import\s*\{([^}]+)\}\s*from|from\s+[\w.]+\s+import\s+([\w, ]+)$)").captures(t)
        {
            let list = c.get(1).or(c.get(2)).map(|m| m.as_str()).unwrap_or("");
            out.extend(
                list.split(',')
                    .filter_map(|x| x.split_whitespace().next())
                    .filter(|x| x.len() > 3 && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                    .map(String::from),
            );
        }
        return out;
    }
    for c in re(&TICK, r"`([^`\n]{3,80})`").captures_iter(line) {
        let s = c[1].trim();
        if let Some(m) = re(&CALL, r"^(?:[A-Za-z_][A-Za-z0-9_]*(?:\.|::))*([A-Za-z_][A-Za-z0-9_]{3,})\(\)$").captures(s)
        {
            out.push(m[1].to_string());
        }
    }
    out.retain(|n| !["Xxx", "Foo", "Bar", "Example", "My"].iter().any(|p| n.contains(p)));
    out
}

// ---------------------------------------------------------------------------------------------
// Git: when each instruction file last changed

/// (root, HEAD) → path → (last change, commits since in its scope). Instructions change rarely,
/// so a reindex doesn't ask git again until HEAD moves.
type AgeCache = HashMap<(String, String), HashMap<String, Option<(u64, u64)>>>;
static AGES: OnceLock<Mutex<AgeCache>> = OnceLock::new();

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn ages(root: &Path, files: &[(&str, &str)]) -> HashMap<String, Option<(u64, u64)>> {
    let Some(head) = git(root, &["rev-parse", "HEAD"]) else { return HashMap::new() };
    let key = (root.display().to_string(), head);
    let cache = AGES.get_or_init(Default::default);
    if let Some(v) = cache.lock().unwrap().get(&key) {
        if files.iter().all(|(p, _)| v.contains_key(*p)) {
            return v.clone();
        }
    }
    let got: Vec<(String, Option<(u64, u64)>)> = std::thread::scope(|s| {
        let hs: Vec<_> = files
            .chunks(files.len().div_ceil(4).max(1))
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .map(|(path, scope)| {
                            let ts = git(root, &["log", "-1", "--format=%ct", "--", path])
                                .and_then(|t| t.parse::<u64>().ok());
                            let v = ts.and_then(|ts| {
                                let since = format!("--since={ts}");
                                let target = if scope.is_empty() { "." } else { scope };
                                let n =
                                    git(root, &["rev-list", "--count", "--no-merges", &since, "HEAD", "--", target])?
                                        .parse::<u64>()
                                        .ok()?;
                                Some((ts, n))
                            });
                            (path.to_string(), v)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut c = cache.lock().unwrap();
    c.retain(|k, _| k.0 != key.0);
    let e = c.entry(key).or_default();
    e.extend(got);
    e.clone()
}

// ---------------------------------------------------------------------------------------------

fn finding(
    kind: &str,
    severity: &str,
    scope: &str,
    title: String,
    detail: String,
    present_in: Vec<String>,
    rules: Vec<RuleRef>,
) -> Finding {
    Finding {
        kind: kind.into(),
        severity: severity.into(),
        scope: scope.into(),
        title,
        detail,
        present_in,
        missing_for: vec![],
        missing_files: vec![],
        rules,
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn kb(b: u64) -> String {
    format!("{} KB", (b + 512) / 1024)
}

/// What a text says about the repository that isn't true any more: paths that don't exist,
/// commands that can't run, names no code has.
#[derive(Default)]
pub struct Stale {
    pub paths: Vec<RuleRef>,
    pub commands: Vec<RuleRef>,
    pub names: Vec<RuleRef>,
}

/// Checks texts against one repository, scanning it once.
pub struct Checker<'r> {
    root: &'r Path,
    repo: Repo,
    idx: Option<&'r CodeIndex>,
}

impl<'r> Checker<'r> {
    pub fn new(root: &'r Path, idx: Option<&'r CodeIndex>) -> Self {
        Checker { root, repo: scan_repo(root), idx }
    }

    /// What each text says that isn't true. A text's path is its own place in the repository,
    /// which relative references start from. Names are looked up in one pass over the code.
    pub fn stale(&self, texts: &[(&str, &str)]) -> Vec<Stale> {
        let mut out: Vec<Stale> =
            texts.iter().map(|(path, text)| check_lines(self.root, &self.repo, None, path, "", text, None)).collect();
        if let Some(idx) = self.idx {
            for (s, (path, text)) in out.iter_mut().zip(texts) {
                s.names = unknown_names(&self.repo, idx, path, text);
            }
            let all: Vec<String> = out
                .iter()
                .flat_map(|s| s.names.iter().filter_map(|r| r.text.split('`').nth(1).map(String::from)))
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let t = std::time::Instant::now();
            let found = idx.files_containing(&all);
            tracing::debug!("docs: {} names looked up in the code in {} ms", all.len(), t.elapsed().as_millis());
            for s in &mut out {
                s.names.retain(|r| r.text.split('`').nth(1).is_none_or(|n| !found.contains_key(n)));
            }
        }
        out
    }

    /// Whether a project-relative path exists (or is ignored, so its absence says nothing).
    pub fn exists(&self, p: &str) -> bool {
        self.repo.paths.contains(p) || self.root.join(p).exists() || ignored(&self.repo, p)
    }

    /// Whether `p`, written in a file in `dir`, names something that exists: relative to the file,
    /// to the root, as a module and member, or as the end of some path.
    pub fn resolves(&self, dir: &str, p: &str) -> bool {
        path_exists(self.root, &self.repo, dir, "", p)
    }
}

/// `../src/a.py` from `docs/arch` → `docs/src/a.py`; None when it leaves the repository.
pub fn resolve_up(dir: &str, rel: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|c| !c.is_empty()).collect();
    for c in rel.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            c => parts.push(c),
        }
    }
    Some(parts.join("/")).filter(|p| !p.is_empty())
}

static UP_LINK: OnceLock<Regex> = OnceLock::new();

/// Names in backticks that no identifier in the index has (before looking for them as text).
fn unknown_names(repo: &Repo, idx: &CodeIndex, path: &str, text: &str) -> Vec<RuleRef> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut in_fence = false;
    for (i, raw) in text.lines().enumerate() {
        let tt = raw.trim_start();
        if tt.starts_with("```") || tt.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        let l = Line { path, no: i + 1, text: raw };
        for name in code_names(raw, in_fence) {
            if seen.insert(name.clone())
                && !idx.knows_identifier(&name)
                && !repo.js_deps.iter().any(|d| d.eq_ignore_ascii_case(&name))
            {
                out.push(reference(&l, Some(format!("`{name}` isn't in the code"))));
            }
        }
    }
    out
}

fn check_lines<'a>(
    root: &Path,
    repo: &Repo,
    idx: Option<&CodeIndex>,
    path: &'a str,
    scope: &str,
    text: &str,
    mut mentions: Option<&mut Mentions<'a>>,
) -> Stale {
    let file_dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let mut missing_paths: Vec<RuleRef> = Vec::new();
    let mut broken_cmds: Vec<RuleRef> = Vec::new();
    let mut gone_names: Vec<RuleRef> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut in_fence = false;
    for (i, raw) in text.lines().enumerate() {
        let l = Line { path, no: i + 1, text: raw };
        let tt = raw.trim_start();
        if tt.starts_with("```") || tt.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        for tok in path_tokens(raw) {
            let Some(p) = as_repo_path(&tok) else { continue };
            if !seen.insert(format!("p:{p}")) || !checkable(root, repo, file_dir, &p) {
                continue;
            }
            if !path_exists(root, repo, file_dir, scope, &p) {
                missing_paths.push(reference(&l, Some(format!("`{p}` doesn't exist"))));
            }
        }
        // Links up and out of the file's folder: `[x](../src/a.py)`.
        for c in re(&UP_LINK, r"\]\((\.\./[^)\s#?%]+)").captures_iter(raw) {
            let Some(p) = resolve_up(file_dir, &c[1]) else { continue };
            if seen.insert(format!("p:{p}"))
                && !(repo.paths.contains(&p) || root.join(&p).exists() || ignored(repo, &p))
            {
                missing_paths.push(reference(&l, Some(format!("`{}` doesn't exist", &c[1]))));
            }
        }
        let global = raw.contains(" -g ") || raw.contains("--global") || raw.contains("npm i -g");
        let mut pm_here: HashSet<&str> = HashSet::new();
        for (tool, toks) in command_snippets(raw, in_fence).into_iter().flat_map(commands) {
            if let Some(m) = mentions.as_deref_mut().filter(|_| {
                matches!(tool, "npm" | "pnpm" | "yarn" | "bun" | "uv" | "poetry" | "pipenv")
                    && !global
                    && pm_here.insert(tool)
            }) {
                m.pm.entry(tool).or_default().push(reference(&l, None));
            }
            if let Some(why) = check_command(repo, root, tool, &toks) {
                if seen.insert(format!("c:{why}")) {
                    broken_cmds.push(reference(&l, Some(why)));
                }
            }
        }
        if let Some(m) = mentions.as_deref_mut() {
            for (runtime, v) in version_mentions(raw) {
                m.versions.entry(runtime).or_default().push((v, reference(&l, None), path));
            }
        }
        if let Some(idx) = idx {
            for name in code_names(raw, in_fence) {
                if !seen.insert(format!("n:{name}")) {
                    continue;
                }
                if !idx.knows_identifier(&name) && !repo.js_deps.iter().any(|d| d.eq_ignore_ascii_case(&name)) {
                    gone_names.push(reference(&l, Some(format!("`{name}` isn't in the code"))));
                }
            }
        }
    }
    // Names that are no identifier may still be in the code as text (a metric name, a GraphQL
    // field, a config key): only those found nowhere are gone.
    if let (Some(idx), false) = (idx, gone_names.is_empty()) {
        let names: Vec<String> = gone_names.iter().filter_map(|r| r.text.split('`').nth(1).map(String::from)).collect();
        let found = idx.files_containing(&names);
        gone_names.retain(|r| r.text.split('`').nth(1).is_none_or(|n| !found.contains_key(n)));
    }
    Stale { paths: missing_paths, commands: broken_cmds, names: gone_names }
}

pub fn analyze(
    root: &Path,
    files: &[RuleFile],
    pointers: &[Pointer],
    agents: &[AgentCoverage],
    idx: Option<&CodeIndex>,
) -> Vec<Finding> {
    let repo = scan_repo(root);
    let mut out = Vec::new();
    let mut mentions = Mentions::default();
    let mut texts: Vec<(&RuleFile, String)> = Vec::new();
    for f in files.iter().filter(|f| f.symlink_to.is_none()) {
        let text = f.content.clone().unwrap_or_else(|| read(&root.join(&f.path)));
        texts.push((f, text));
    }

    for (f, text) in &texts {
        let Stale { paths: mut missing_paths, commands: mut broken_cmds, names: mut gone_names } =
            check_lines(root, &repo, idx, &f.path, &f.scope, text, Some(&mut mentions));
        let what = if f.on_demand {
            format!("the {}", f.kind_label.replace("Claude ", ""))
        } else {
            "these instructions".to_string()
        };
        if !missing_paths.is_empty() {
            let n = missing_paths.len();
            missing_paths.truncate(MAX_REFS);
            out.push(finding(
                "stale",
                "warning",
                &f.scope,
                format!("{} points to {} that {} exist", f.path, plural(n, "path", "paths"), if n == 1 { "doesn't" } else { "don't" }),
                format!("Agents reading {what} will look for files and folders that were moved or removed. Update or delete the references."),
                vec![f.path.clone()],
                missing_paths,
            ));
        }
        if !broken_cmds.is_empty() {
            let n = broken_cmds.len();
            broken_cmds.truncate(MAX_REFS);
            out.push(finding(
                "stale",
                "warning",
                &f.scope,
                format!("{} tells agents to run {} that can't run here", f.path, plural(n, "command", "commands")),
                "The scripts, targets or tools these commands name aren't defined in package.json, the Makefile, the justfile or the Python project. An agent will run them, fail, and improvise.".into(),
                vec![f.path.clone()],
                broken_cmds,
            ));
        }
        if !gone_names.is_empty() {
            let n = gone_names.len();
            gone_names.truncate(MAX_REFS);
            out.push(finding(
                "stale",
                if n >= 3 { "warning" } else { "info" },
                &f.scope,
                format!("{} names {} no longer in the code", f.path, plural(n, "function or type", "functions or types")),
                "Nothing in the indexed code defines or uses these names any more: they were probably renamed or removed.".into(),
                vec![f.path.clone()],
                gone_names,
            ));
        }
    }

    // Package managers the instructions use that the repo doesn't.
    let js_locks: Vec<&str> = ["npm", "pnpm", "yarn", "bun"].into_iter().filter(|p| repo.locks.contains(p)).collect();
    for (pm, refs) in &mentions.pm {
        let (family_locks, present) = match *pm {
            "npm" | "pnpm" | "yarn" | "bun" => (js_locks.clone(), repo.locks.contains(pm)),
            "poetry" => (vec![], repo.locks.contains("poetry") || repo.poetry_project),
            "pipenv" => (vec![], repo.locks.contains("pipenv")),
            "uv" => {
                (vec![], repo.locks.contains("uv") || !(repo.locks.contains("poetry") || repo.locks.contains("pipenv")))
            }
            _ => continue,
        };
        if present {
            continue;
        }
        if matches!(*pm, "npm" | "pnpm" | "yarn" | "bun") && family_locks.is_empty() {
            continue;
        }
        let uses = match *pm {
            "npm" | "pnpm" | "yarn" | "bun" => family_locks.join(" and "),
            _ => ["uv", "poetry", "pipenv"]
                .into_iter()
                .filter(|p| repo.locks.contains(p) || (*p == "poetry" && repo.poetry_project))
                .collect::<Vec<_>>()
                .join(" and "),
        };
        let mut rs = refs.clone();
        let paths: Vec<String> =
            rs.iter().map(|r| r.path.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        rs.truncate(MAX_REFS);
        out.push(finding(
            "inconsistent",
            "warning",
            "",
            format!("Instructions use {pm}{}", if uses.is_empty() { format!(", but the repo has no {pm} lockfile") } else { format!(", the repo uses {uses}") }),
            format!("{} in {} run {pm}. Following them creates a second lockfile or installs different versions than CI does.", plural(refs.len(), "line", "lines"), plural(paths.len(), "file", "files")),
            paths,
            rs,
        ));
    }

    // Runtime versions: against the repo's version files, and between instruction files.
    for (runtime, ms) in &mentions.versions {
        let truths: Vec<&Truth> = repo.versions.iter().filter(|t| t.runtime == *runtime).collect();
        let mut wrong: Vec<RuleRef> = Vec::new();
        let mut why = String::new();
        for (v, r, _) in ms {
            for t in &truths {
                let bad = if t.exact {
                    // Compare at the precision the instruction gives (Python 3 vs 3.12 is fine).
                    let prec = v.split('.').count();
                    let tv: Vec<&str> = t.version.split('.').collect();
                    tv[..prec.min(tv.len())].join(".") != *v
                } else {
                    cmp_ver(v, &t.version) == std::cmp::Ordering::Less
                };
                if bad {
                    let mut r = r.clone();
                    r.text = format!("{runtime} {v} · {}", r.text);
                    wrong.push(r);
                    why = format!("{} {} {}", t.source, if t.exact { "pins" } else { "requires at least" }, t.version);
                    break;
                }
            }
        }
        if !wrong.is_empty() {
            let paths: Vec<String> =
                wrong.iter().map(|r| r.path.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
            out.push(finding(
                "inconsistent",
                "warning",
                "",
                format!("Instructions say {runtime} {}, but {why}", wrong.iter().map(|r| r.text.split(' ').nth(1).unwrap_or("").to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(" / ")),
                format!("The {runtime} version in the instructions disagrees with the repo. Agents will write code for the wrong version and pick incompatible dependencies."),
                paths,
                wrong,
            ));
            continue;
        }
        // No repo truth (or it agrees): do the files agree with each other?
        // Only files that apply to the same folder: a package may run its own version.
        let scope_of: HashMap<&str, &str> = files.iter().map(|f| (f.path.as_str(), f.scope.as_str())).collect();
        let mut by_scope: BTreeMap<&str, Vec<&(String, RuleRef, &str)>> = BTreeMap::new();
        for m in ms {
            by_scope.entry(scope_of.get(m.2).copied().unwrap_or("")).or_default().push(m);
        }
        for (_, ms) in by_scope {
            let distinct: std::collections::BTreeSet<&str> = ms.iter().map(|(v, _, _)| v.as_str()).collect();
            let files_with: std::collections::BTreeSet<&str> = ms.iter().map(|(_, _, p)| *p).collect();
            if distinct.len() > 1 && files_with.len() > 1 {
                let refs: Vec<RuleRef> = ms
                    .iter()
                    .map(|(v, r, _)| RuleRef { text: format!("{runtime} {v} · {}", r.text), ..r.clone() })
                    .take(MAX_REFS)
                    .collect();
                out.push(finding(
                "inconsistent",
                "warning",
                "",
                format!("Instruction files disagree on the {runtime} version: {}", distinct.iter().copied().collect::<Vec<_>>().join(" vs ")),
                format!("Different agents are told different {runtime} versions. Pin it once (a version file) and refer to that."),
                files_with.iter().map(|s| s.to_string()).collect(),
                refs,
            ));
            }
        }
    }

    // Standing files that haven't kept up with the code they describe.
    let standing: Vec<(&str, &str)> = files
        .iter()
        .filter(|f| !f.on_demand && !f.personal && !f.is_pointer)
        .take(30)
        .map(|f| (f.path.as_str(), f.scope.as_str()))
        .collect();
    if !standing.is_empty() {
        let now = crate::sysdetect::now_ms() / 1000;
        let ages = ages(root, &standing);
        for (path, scope) in &standing {
            let Some(Some((ts, commits))) = ages.get(*path) else { continue };
            let days = now.saturating_sub(*ts) / 86_400;
            if days >= STALE_DAYS && *commits >= STALE_COMMITS {
                let months = days / 30;
                out.push(finding(
                    "stale",
                    "info",
                    scope,
                    format!(
                        "{path} hasn't changed in {} while {} landed",
                        if months >= 2 { format!("{months} months") } else { format!("{days} days") },
                        plural(*commits as usize, "commit", "commits")
                    ),
                    format!(
                        "The code {} kept moving; the instructions didn't. Worth a read-through for outdated advice.",
                        if scope.is_empty() { "in this repo".to_string() } else { format!("under {scope}/") }
                    ),
                    vec![path.to_string()],
                    vec![],
                ));
            }
        }
    }

    // Too much standing context.
    let size: HashMap<&str, u64> = files.iter().map(|f| (f.path.as_str(), f.size)).collect();
    let mut by_set: BTreeMap<Vec<String>, (u64, Vec<String>)> = BTreeMap::new();
    for a in agents.iter().filter(|a| a.has_instructions) {
        let set: Vec<String> =
            crate::rules::effective(files, pointers, &a.id, "").iter().map(|f| f.path.clone()).collect();
        let total: u64 = set.iter().filter_map(|p| size.get(p.as_str())).sum();
        if total > BLOAT_BYTES {
            let mut fs = set;
            fs.sort();
            let e = by_set.entry(fs).or_insert((total, vec![]));
            e.1.push(a.name.clone());
        }
    }
    for (fs, (total, names)) in by_set {
        out.push(finding(
            "bloat",
            "info",
            "",
            format!("{} {} {} (~{}k tokens) of instructions into every session", names.join(", "), if names.len() == 1 { "loads" } else { "load" }, kb(total), total / 4 / 1000),
            "Long standing instructions crowd out the task and get followed less reliably. Move detail into scoped files (a CLAUDE.md or AGENTS.md per package), skills or docs the agent opens on demand.".into(),
            fs,
            vec![],
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_paths() {
        assert_eq!(as_repo_path("`src/app.ts:42`".trim_matches('`')), Some("src/app.ts".into()));
        assert_eq!(as_repo_path("tests/test_x.py::test_y"), Some("tests/test_x.py".into()));
        assert_eq!(as_repo_path("src/components/**/*.tsx"), Some("src/components".into()));
        assert_eq!(as_repo_path("https://x.com/a/b"), None);
        assert_eq!(as_repo_path("path/to/file.py"), None);
        assert_eq!(as_repo_path("@scope/pkg"), None);
        assert_eq!(as_repo_path("/api/users"), None);
    }

    #[test]
    fn command_parsing() {
        let c: Vec<_> = command_snippets("Run `pnpm --filter web test:e2e` then `make lint`", false)
            .into_iter()
            .flat_map(commands)
            .collect();
        assert_eq!(c[0].0, "pnpm");
        assert_eq!(args_after_flags(&c[0].1), vec!["test:e2e"]);
        assert_eq!(c[1].0, "make");
    }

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

    #[test]
    fn names() {
        assert_eq!(
            code_names("call `build_index()` or `Hub::relink_prs()`, render `<AppCard>`, see `CodeIndex`", false),
            vec!["build_index", "relink_prs"]
        );
        assert_eq!(code_names("import { AppTable, useThing } from '@/x'", true), vec!["AppTable", "useThing"]);
        assert!(commands("`bunx gitnexus analyze`").is_empty());
        assert_eq!(commands("make sure it works").len(), 1);
        assert!(command_snippets("make sure it works", false).is_empty());
    }
}
