//! What instruction text mentions, and whether it holds in the repository: paths that should
//! exist, commands that should run, runtime versions, and names that should be in the code.

use std::collections::HashSet;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::re;
use super::repo::{Repo, major};
use crate::index::skip_dir;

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

pub(super) fn ignored(repo: &Repo, full: &str) -> bool {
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

pub(super) fn path_exists(root: &Path, repo: &Repo, file_dir: &str, scope: &str, p: &str) -> bool {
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
    suffixes(repo).contains(p)
}

/// Every path's ends after a `/`: `b/c.py` and `c.py` for `a/b/c.py`.
fn suffixes(repo: &Repo) -> &HashSet<String> {
    repo.suffixes.get_or_init(|| {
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
}

/// Without an extension, `owner/repo` or `client/server` read like paths: only check those whose
/// first folder exists, so `src/old-thing` is flagged but `picolayer/gittem` isn't. With one, a
/// product name (`Vercel/Next.js`, `Node/pnpm/Next.js`) still isn't a path: its first folder must
/// be one the repository has somewhere (in any case: `App.API` for `App.Api` is a stale path), or
/// be written like code (`src`, `.github`, `_build`).
pub(super) fn checkable(root: &Path, repo: &Repo, file_dir: &str, p: &str) -> bool {
    let first = p.split('/').next().unwrap_or("");
    let under = if file_dir.is_empty() { first.to_string() } else { format!("{file_dir}/{first}") };
    if repo.paths.contains(first) || repo.paths.contains(&under) || root.join(first).is_dir() {
        return true;
    }
    has_code_ext(p)
        && (!p.contains('/')
            || first.starts_with(['.', '_'])
            || first.chars().next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            || suffixes(repo).iter().any(|s| s.eq_ignore_ascii_case(first)))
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

/// Pieces of a line that are written as commands: inline code spans, the whole line inside a
/// fenced block or after a `$ ` prompt. Prose ("make sure", "just add") isn't a command.
pub(super) fn command_snippets(line: &str, in_fence: bool) -> Vec<&str> {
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
pub(super) fn commands(line: &str) -> Vec<(&'static str, Vec<String>)> {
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
pub(super) fn check_command(repo: &Repo, root: &Path, tool: &str, toks: &[String]) -> Option<String> {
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

pub(super) fn version_mentions(line: &str) -> Vec<(&'static str, String)> {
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
pub(super) fn code_names(line: &str, in_fence: bool) -> Vec<String> {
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
