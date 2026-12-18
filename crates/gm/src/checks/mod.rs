//! Enforced rules ("checks"): rules from CLAUDE.md / AGENTS.md written as machine checks in
//! `.gittem/checks.yaml`, verified on the whole tree or only on a change (vs a base revision).
//!
//! Prose rules can be ignored by an agent; checks can't. The same engine runs in the hub
//! (`GET /api/checks`), the CLI (`gm check`, usable as a git hook or in CI) and the MCP tool
//! `check_changes`. See docs/reference/checks.md for the file format.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use regex::{Regex, RegexBuilder};

mod imports;
pub mod suggest;
#[cfg(test)]
mod tests;

pub use imports::{imports, join_norm};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::index::skip_dir;

pub const CONFIG_PATH: &str = ".gittem/checks.yaml";
pub const KINDS: &[&str] = &[
    "forbid_pattern",
    "require_pattern",
    "forbid_import",
    "require_file",
    "forbid_file",
    "max_lines",
    "immutable",
    "command",
    "commit_message",
];
const MAX_VIOLATIONS: usize = 200;
const MAX_FILE_BYTES: u64 = 2_000_000;
const ALLOW_MARKER: &str = "gittem-allow:";

// ---------------------------------------------------------------------------------------------
// Definition file

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    ForbidPattern,
    RequirePattern,
    ForbidImport,
    RequireFile,
    ForbidFile,
    MaxLines,
    Immutable,
    Command,
    CommitMessage,
}

impl Kind {
    fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "forbid_pattern" => Kind::ForbidPattern,
            "require_pattern" => Kind::RequirePattern,
            "forbid_import" => Kind::ForbidImport,
            "require_file" => Kind::RequireFile,
            "forbid_file" | "forbid_path" => Kind::ForbidFile,
            "max_lines" => Kind::MaxLines,
            "immutable" => Kind::Immutable,
            "command" => Kind::Command,
            "commit_message" => Kind::CommitMessage,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum StrList {
    One(String),
    Many(Vec<String>),
}

impl StrList {
    fn into_vec(self) -> Vec<String> {
        match self {
            StrList::One(s) => vec![s],
            StrList::Many(v) => v,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    version: Option<u32>,
    base: Option<String>,
    checks: Option<Vec<serde_yaml_ng::Value>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCheck {
    id: String,
    kind: String,
    description: Option<String>,
    severity: Option<String>,
    paths: Option<StrList>,
    except: Option<StrList>,
    source: Option<String>,
    message: Option<String>,
    enabled: Option<bool>,
    // kind-specific
    pattern: Option<String>,
    ignore_case: Option<bool>,
    /// forbid_pattern: match code only, not comments (`//`, `/* */`, `#`, `<!-- -->` by file type).
    code_only: Option<bool>,
    within_lines: Option<usize>,
    modules: Option<StrList>,
    aliases: Option<BTreeMap<String, String>>,
    dirs: Option<StrList>,
    file: Option<StrList>,
    max: Option<usize>,
    run: Option<String>,
    /// commit_message: `conventional` (the only convention so far), the types allowed, and the
    /// longest first line.
    convention: Option<String>,
    types: Option<StrList>,
    max_header: Option<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParseError {
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub check: Option<String>,
    pub message: String,
}

enum Spec {
    ForbidPattern {
        re: Regex,
        code_only: bool,
    },
    RequirePattern {
        re: Regex,
        within: Option<usize>,
    },
    ForbidImport {
        modules: Vec<ModPat>,
        aliases: Vec<(String, String)>,
    },
    /// `root`: the repository root itself is one of the dirs (`dirs: .`).
    RequireFile {
        dirs: GlobSet,
        root: bool,
        files: Vec<String>,
    },
    ForbidFile,
    MaxLines {
        max: usize,
    },
    Immutable,
    Command,
    CommitMessage(crate::commits::Rules),
}

enum ModPat {
    Glob(globset::GlobMatcher),
    Prefix(String),
}

impl ModPat {
    fn matches(&self, cand: &str) -> bool {
        match self {
            ModPat::Glob(g) => g.is_match(cand),
            ModPat::Prefix(p) => {
                let p = p.trim_end_matches('/');
                cand == p || cand.strip_prefix(p).is_some_and(|rest| rest.starts_with(['/', ':', '.']))
            }
        }
    }
}

pub struct Check {
    pub id: String,
    pub description: String,
    pub kind: Kind,
    pub severity: String,
    pub paths: Vec<String>,
    pub except: Vec<String>,
    pub source: Option<String>,
    pub message: Option<String>,
    pub enabled: bool,
    /// 1-based line of the check in the YAML file.
    pub line: Option<usize>,
    /// Kind-specific parameters, as written (for display).
    pub params: Value,
    include: GlobSet,
    exclude: GlobSet,
    spec: Spec,
}

impl Check {
    /// Whether the check covers this repository path.
    pub fn applies_to(&self, path: &str) -> bool {
        self.enabled && self.include.is_match(path) && !self.exclude.is_match(path)
    }
}

/// Lightweight, serializable description of a check (no results).
#[derive(Debug, Clone, Serialize)]
pub struct CheckDef {
    pub id: String,
    pub description: String,
    pub kind: Kind,
    pub severity: String,
    pub paths: Vec<String>,
    pub except: Vec<String>,
    pub source: Option<String>,
    pub enabled: bool,
    pub line: Option<usize>,
    pub params: Value,
}

impl Check {
    pub fn def(&self) -> CheckDef {
        CheckDef {
            id: self.id.clone(),
            description: self.description.clone(),
            kind: self.kind,
            severity: self.severity.clone(),
            paths: self.paths.clone(),
            except: self.except.clone(),
            source: self.source.clone(),
            enabled: self.enabled,
            line: self.line,
            params: self.params.clone(),
        }
    }
}

pub struct Config {
    pub found: bool,
    pub base: Option<String>,
    pub checks: Vec<Check>,
    pub errors: Vec<ParseError>,
}

/// A path glob: `*` stays within a directory, `**` crosses directories, `{a,b}` alternates.
/// A pattern without `/` matches the name in any directory (like .gitignore).
fn glob_pattern(p: &str) -> String {
    let p = p.trim().trim_start_matches("./");
    if p == "**" || p.starts_with("**/") {
        return p.to_string();
    }
    // `dir/` means everything under dir.
    if let Some(d) = p.strip_suffix('/') {
        return format!("{}/**", glob_pattern(d));
    }
    if p.contains('/') { p.trim_start_matches('/').to_string() } else { format!("**/{p}") }
}

fn glob_set(pats: &[String]) -> Result<GlobSet, String> {
    let mut b = GlobSetBuilder::new();
    for p in pats {
        let g = GlobBuilder::new(&glob_pattern(p))
            .literal_separator(true)
            .build()
            .map_err(|e| format!("bad glob `{p}`: {e}"))?;
        b.add(g);
    }
    b.build().map_err(|e| e.to_string())
}

/// Lines where each item of the top-level `checks:` list starts (1-based).
fn item_lines(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines.iter().position(|l| l.trim_end() == "checks:" || l.starts_with("checks:")) else {
        return vec![];
    };
    let mut indent = None;
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate().skip(start + 1) {
        let t = l.trim_start();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let ind = l.len() - t.len();
        if ind == 0 && !t.starts_with('-') {
            break; // next top-level key
        }
        if t.starts_with("- ") || t == "-" {
            let want = *indent.get_or_insert(ind);
            if ind == want {
                out.push(i + 1);
            }
        }
    }
    out
}

/// Line of `field:` within an item (lines `from..to`, 1-based, `to` exclusive).
fn field_line(text: &str, from: usize, to: usize, field: &str) -> Option<usize> {
    text.lines().enumerate().skip(from.saturating_sub(1)).take(to.saturating_sub(from)).find_map(|(i, l)| {
        let t = l.trim_start().trim_start_matches("- ").trim_start();
        t.strip_prefix(field).filter(|r| r.trim_start().starts_with(':')).map(|_| i + 1)
    })
}

pub fn parse(text: &str) -> Config {
    let mut cfg = Config { found: true, base: None, checks: vec![], errors: vec![] };
    if text.lines().all(|l| l.trim().is_empty() || l.trim_start().starts_with('#')) {
        return cfg;
    }
    let raw: RawFile = match serde_yaml_ng::from_str(text) {
        Ok(r) => r,
        Err(e) => {
            let loc = e.location();
            cfg.errors.push(ParseError {
                line: loc.as_ref().map(|l| l.line()),
                column: loc.as_ref().map(|l| l.column()),
                check: None,
                message: e.to_string(),
            });
            return cfg;
        }
    };
    if let Some(v) = raw.version.filter(|v| *v != 1) {
        cfg.errors.push(ParseError {
            line: field_line(text, 1, usize::MAX, "version"),
            column: None,
            check: None,
            message: format!("unsupported version {v} (expected 1)"),
        });
    }
    cfg.base = raw.base;
    let starts = item_lines(text);
    let mut seen = BTreeSet::new();
    for (i, item) in raw.checks.unwrap_or_default().into_iter().enumerate() {
        let line = starts.get(i).copied();
        let end = starts.get(i + 1).copied().unwrap_or(usize::MAX);
        let id_hint = item.get("id").and_then(|v| v.as_str()).map(String::from);
        let at = |field: &str| line.and_then(|l| field_line(text, l, end, field)).or(line);
        let mut fail = |field: &str, message: String| {
            cfg.errors.push(ParseError { line: at(field), column: None, check: id_hint.clone(), message });
        };
        let rc: RawCheck = match serde_yaml_ng::from_value(item) {
            Ok(r) => r,
            Err(e) => {
                let msg = e.to_string();
                // "unknown field `foo`, expected ..." -> point at foo.
                let field = msg.split('`').nth(1).unwrap_or("id").to_string();
                fail(&field, format!("check #{}: {msg}", i + 1));
                continue;
            }
        };
        if rc.id.trim().is_empty() || !rc.id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        {
            fail("id", format!("check id `{}` must be non-empty and use only letters, digits, - _ .", rc.id));
            continue;
        }
        if !seen.insert(rc.id.clone()) {
            fail("id", format!("duplicate check id `{}`", rc.id));
            continue;
        }
        let Some(kind) = Kind::parse(&rc.kind) else {
            fail("kind", format!("`{}`: unknown kind `{}` (one of: {})", rc.id, rc.kind, KINDS.join(", ")));
            continue;
        };
        let severity = rc.severity.clone().unwrap_or_else(|| "error".into());
        if !matches!(severity.as_str(), "error" | "warn") {
            fail("severity", format!("`{}`: severity must be `error` or `warn`, not `{severity}`", rc.id));
            continue;
        }
        let paths = rc.paths.clone().map(StrList::into_vec).unwrap_or_else(|| vec!["**".into()]);
        let except = rc.except.clone().map(StrList::into_vec).unwrap_or_default();
        let (include, exclude) = match (glob_set(&paths), glob_set(&except)) {
            (Ok(a), Ok(b)) => (a, b),
            (Err(e), _) => {
                fail("paths", format!("`{}`: {e}", rc.id));
                continue;
            }
            (_, Err(e)) => {
                fail("except", format!("`{}`: {e}", rc.id));
                continue;
            }
        };
        let regex = |p: &Option<String>| -> Result<Regex, String> {
            let p = p.as_deref().ok_or_else(|| format!("`{}`: {} needs `pattern`", rc.id, rc.kind))?;
            RegexBuilder::new(p)
                .case_insensitive(rc.ignore_case.unwrap_or(false))
                .multi_line(true)
                .build()
                .map_err(|e| format!("`{}`: bad pattern: {e}", rc.id))
        };
        let mut params = serde_json::Map::new();
        let spec = match kind {
            Kind::ForbidPattern | Kind::RequirePattern => match regex(&rc.pattern) {
                Ok(re) => {
                    params.insert("pattern".into(), json!(rc.pattern));
                    if kind == Kind::ForbidPattern {
                        if rc.code_only == Some(true) {
                            params.insert("code_only".into(), json!(true));
                        }
                        Spec::ForbidPattern { re, code_only: rc.code_only.unwrap_or(false) }
                    } else {
                        if let Some(n) = rc.within_lines {
                            params.insert("within_lines".into(), json!(n));
                        }
                        Spec::RequirePattern { re, within: rc.within_lines }
                    }
                }
                Err(e) => {
                    fail("pattern", e);
                    continue;
                }
            },
            Kind::ForbidImport => {
                let mods = rc.modules.clone().map(StrList::into_vec).unwrap_or_default();
                if mods.is_empty() {
                    fail("modules", format!("`{}`: forbid_import needs `modules`", rc.id));
                    continue;
                }
                let mut modules = Vec::new();
                let mut bad = None;
                for m in &mods {
                    if m.contains(['*', '?', '[', '{']) {
                        match GlobBuilder::new(m).literal_separator(true).build() {
                            Ok(g) => modules.push(ModPat::Glob(g.compile_matcher())),
                            Err(e) => bad = Some(format!("`{}`: bad module glob `{m}`: {e}", rc.id)),
                        }
                    } else {
                        modules.push(ModPat::Prefix(m.clone()));
                    }
                }
                if let Some(e) = bad {
                    fail("modules", e);
                    continue;
                }
                params.insert("modules".into(), json!(mods));
                let aliases: Vec<(String, String)> = rc.aliases.clone().unwrap_or_default().into_iter().collect();
                if !aliases.is_empty() {
                    params.insert("aliases".into(), json!(rc.aliases));
                }
                Spec::ForbidImport { modules, aliases }
            }
            Kind::RequireFile => {
                let dirs = rc.dirs.clone().map(StrList::into_vec).unwrap_or_default();
                let files = rc.file.clone().map(StrList::into_vec).unwrap_or_default();
                if dirs.is_empty() || files.is_empty() {
                    fail(
                        if dirs.is_empty() { "dirs" } else { "file" },
                        format!("`{}`: require_file needs `dirs` and `file`", rc.id),
                    );
                    continue;
                }
                let set = match glob_set(&dirs.iter().map(|d| d.trim_end_matches('/').to_string()).collect::<Vec<_>>())
                {
                    Ok(s) => s,
                    Err(e) => {
                        fail("dirs", format!("`{}`: {e}", rc.id));
                        continue;
                    }
                };
                params.insert("dirs".into(), json!(dirs));
                params.insert("file".into(), json!(files));
                let root = dirs.iter().any(|d| matches!(d.trim(), "." | "./" | "/"));
                Spec::RequireFile { dirs: set, root, files }
            }
            Kind::ForbidFile => {
                if rc.paths.is_none() {
                    fail("paths", format!("`{}`: forbid_file needs `paths`", rc.id));
                    continue;
                }
                Spec::ForbidFile
            }
            Kind::MaxLines => match rc.max {
                Some(max) if max > 0 => {
                    params.insert("max".into(), json!(max));
                    Spec::MaxLines { max }
                }
                _ => {
                    fail("max", format!("`{}`: max_lines needs `max` (a positive number)", rc.id));
                    continue;
                }
            },
            Kind::Immutable => {
                if rc.paths.is_none() {
                    fail("paths", format!("`{}`: immutable needs `paths`", rc.id));
                    continue;
                }
                Spec::Immutable
            }
            Kind::Command => {
                params.insert("run".into(), json!(rc.run));
                Spec::Command
            }
            Kind::CommitMessage => {
                let convention = rc.convention.clone().unwrap_or_else(|| "conventional".into());
                if convention != "conventional" {
                    fail(
                        "convention",
                        format!(
                            "`{}`: convention `{convention}` is not known (conventional: Conventional Commits 1.0.0)",
                            rc.id
                        ),
                    );
                    continue;
                }
                let mut rules = crate::commits::Rules::default();
                if let Some(t) = rc.types.clone() {
                    rules.types = t
                        .into_vec()
                        .into_iter()
                        .map(|t| t.trim().to_ascii_lowercase())
                        .filter(|t| !t.is_empty())
                        .collect();
                }
                if let Some(n) = rc.max_header {
                    rules.max_header = n;
                }
                params.insert("convention".into(), json!(convention));
                params.insert("types".into(), json!(rules.types));
                params.insert("max_header".into(), json!(rules.max_header));
                Spec::CommitMessage(rules)
            }
        };
        cfg.checks.push(Check {
            description: rc.description.clone().unwrap_or_else(|| rc.id.clone()),
            id: rc.id,
            kind,
            severity,
            paths,
            except,
            source: rc.source,
            message: rc.message,
            enabled: rc.enabled.unwrap_or(true),
            line,
            params: Value::Object(params),
            include,
            exclude,
            spec,
        });
    }
    cfg
}

pub fn load(root: &Path) -> Config {
    match std::fs::read_to_string(root.join(CONFIG_PATH)) {
        Ok(t) => parse(&t),
        Err(_) => Config { found: false, base: None, checks: vec![], errors: vec![] },
    }
}

// ---------------------------------------------------------------------------------------------
// Git

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(crate::sysdetect::git()).arg("-C").arg(root).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn nul_list(s: &str) -> Vec<String> {
    s.split('\0').filter(|x| !x.is_empty()).map(String::from).collect()
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BaseInfo {
    /// The project is inside a git work tree.
    pub git: bool,
    /// The ref asked for or picked (e.g. `main`).
    pub base: Option<String>,
    /// The commit changes are compared to: the merge-base of `base` and HEAD.
    pub base_sha: Option<String>,
    /// Why there is no base, or what was done instead (e.g. checked the whole tree).
    #[serde(rename = "base_note")]
    pub note: Option<String>,
}

/// Pick the base revision: `requested`, else the file's `base:`, else main/master, else HEAD.
pub fn resolve_base(root: &Path, requested: Option<&str>, configured: Option<&str>) -> BaseInfo {
    if git(root, &["rev-parse", "--is-inside-work-tree"]).is_none() {
        return BaseInfo { note: Some("not a git repository".into()), ..Default::default() };
    }
    let mut info = BaseInfo { git: true, ..Default::default() };
    let Some(head) = git(root, &["rev-parse", "--verify", "-q", "HEAD"]).map(|s| s.trim().to_string()) else {
        info.note = Some("no commits yet".into());
        return info;
    };
    let explicit = requested.or(configured).filter(|s| !s.trim().is_empty());
    let candidates: Vec<&str> = match explicit {
        Some(r) => vec![r],
        None => vec!["main", "master", "origin/main", "origin/master", "HEAD"],
    };
    for c in candidates {
        let Some(sha) =
            git(root, &["rev-parse", "--verify", "-q", &format!("{c}^{{commit}}")]).map(|s| s.trim().to_string())
        else {
            continue;
        };
        let mb = git(root, &["merge-base", &sha, &head]).map(|s| s.trim().to_string()).unwrap_or(sha);
        info.base = Some(c.to_string());
        info.base_sha = Some(mb);
        return info;
    }
    info.note = Some(format!("base `{}` not found", explicit.unwrap_or("main")));
    info
}

/// Files changed vs the base commit: committed since the merge-base, staged, unstaged and
/// untracked (not ignored). Paths are relative to `root`.
pub fn changed_files(root: &Path, base: &BaseInfo) -> Option<Vec<String>> {
    if !base.git {
        return None;
    }
    let mut set = BTreeSet::new();
    match &base.base_sha {
        Some(sha) => {
            set.extend(nul_list(&git(root, &["diff", "--name-only", "--no-renames", "--relative", "-z", sha])?))
        }
        None if base.note.is_some() && base.note.as_deref().unwrap_or("").starts_with("no commits") => {
            set.extend(nul_list(&git(root, &["ls-files", "-z", "--cached"])?));
        }
        None => return None,
    }
    set.extend(nul_list(&git(root, &["ls-files", "-z", "--others", "--exclude-standard"])?));
    Some(set.into_iter().collect())
}

/// Files that existed in the base commit and were modified (`M`) or deleted (`D`) since.
fn modified_since(root: &Path, sha: &str) -> Vec<(String, char)> {
    let Some(out) = git(root, &["diff", "--name-status", "--no-renames", "--relative", "-z", sha]) else {
        return vec![];
    };
    let parts = nul_list(&out);
    parts
        .chunks(2)
        .filter_map(|c| {
            let status = c.first()?.chars().next()?;
            let path = c.get(1)?.clone();
            matches!(status, 'M' | 'D' | 'T').then_some((path, status))
        })
        .collect()
}

/// First changed line of `path` vs `sha` (for pointing at an edit).
fn first_changed_line(root: &Path, sha: &str, path: &str) -> Option<usize> {
    let out = git(root, &["diff", "-U0", "--relative", sha, "--", path])?;
    let hunk = out.lines().find(|l| l.starts_with("@@"))?;
    let plus = hunk.split_whitespace().find(|w| w.starts_with('+'))?;
    plus.trim_start_matches('+').split(',').next()?.parse::<usize>().ok().map(|n| n.max(1))
}

// ---------------------------------------------------------------------------------------------
// Tree

struct Tree {
    root: PathBuf,
    files: Vec<String>,
    dirs: Vec<String>,
    content: HashMap<String, Option<String>>,
}

impl Tree {
    fn walk(root: &Path) -> Tree {
        let mut files = Vec::new();
        let mut dirs = Vec::new();
        let walker = ignore::WalkBuilder::new(root)
            .hidden(false)
            .filter_entry(|e| !e.file_name().to_str().map(skip_dir).unwrap_or(false))
            .build();
        for e in walker.flatten() {
            let Ok(rel) = e.path().strip_prefix(root) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if rel.is_empty() {
                continue;
            }
            match e.file_type() {
                Some(t) if t.is_dir() => dirs.push(rel),
                Some(t) if t.is_file() => files.push(rel),
                _ => {}
            }
        }
        files.sort();
        dirs.sort();
        Tree { root: root.to_path_buf(), files, dirs, content: HashMap::new() }
    }

    /// Text content, or None for missing, binary and very large files.
    fn text(&mut self, rel: &str) -> Option<&str> {
        if !self.content.contains_key(rel) {
            let p = self.root.join(rel);
            let t = std::fs::metadata(&p)
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAX_FILE_BYTES)
                .and_then(|_| std::fs::read(&p).ok())
                .filter(|b| !b[..b.len().min(8192)].contains(&0))
                .map(|b| String::from_utf8_lossy(&b).into_owned());
            self.content.insert(rel.to_string(), t);
        }
        self.content.get(rel).and_then(|o| o.as_deref())
    }
}

// ---------------------------------------------------------------------------------------------
// Running

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Tree,
    Change,
}

#[derive(Debug, Clone, Serialize)]
pub struct Violation {
    pub path: String,
    pub line: Option<usize>,
    pub excerpt: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckResult {
    #[serde(flatten)]
    pub def: CheckDef,
    /// pass | fail | skipped | disabled | planned
    pub status: String,
    pub note: Option<String>,
    pub files_checked: usize,
    pub violation_count: usize,
    pub violations: Vec<Violation>,
    pub duration_us: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Summary {
    pub checks: usize,
    pub passed: usize,
    pub failed: usize,
    /// Failing checks with severity `error` (these fail `gm check`).
    pub errors: usize,
    /// Failing checks with severity `warn`.
    pub warnings: usize,
    pub skipped: usize,
    pub violations: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    pub root: String,
    pub config_path: String,
    pub config_found: bool,
    pub mode: Mode,
    #[serde(flatten)]
    pub base: BaseInfo,
    /// Files in the change (change mode only).
    pub changed_files: Option<Vec<String>>,
    pub files_scanned: usize,
    pub checked_at: u64,
    pub duration_ms: f64,
    pub parse_errors: Vec<ParseError>,
    pub checks: Vec<CheckResult>,
    pub summary: Summary,
    /// No parse errors and no failing `error` checks.
    pub ok: bool,
}

pub fn run(root: &Path, mode: Mode, base: Option<&str>) -> anyhow::Result<CheckReport> {
    let root = root.canonicalize()?;
    let cfg = load(&root);
    Ok(run_config(&root, &cfg, mode, base))
}

/// The code of each line with comments blanked out, by file type: C-style (`//`, `/* */`, JSX
/// `{/* */}`), `#` (Python, shell, YAML, TOML, Ruby) and `<!-- -->` (HTML, Markdown, Vue/Svelte
/// templates). String literals are kept, so `"#fff"` still matches; `//` inside a string is not a comment.
pub(crate) fn strip_comments(lines: &[&str], path: &str) -> Vec<String> {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let hash = matches!(
        ext.as_str(),
        "py" | "sh"
            | "bash"
            | "zsh"
            | "yaml"
            | "yml"
            | "toml"
            | "rb"
            | "pl"
            | "r"
            | "cfg"
            | "ini"
            | "dockerfile"
            | "mk"
    ) || path.ends_with("Makefile")
        || path.ends_with("Dockerfile");
    let html = matches!(ext.as_str(), "html" | "htm" | "md" | "mdx" | "vue" | "svelte" | "xml" | "svg");
    let cstyle = !hash;
    let mut out = Vec::with_capacity(lines.len());
    let mut in_block = false; // inside /* */
    let mut in_html = false; // inside <!-- -->
    for l in lines {
        let b = l.as_bytes();
        let mut o = String::with_capacity(l.len());
        let mut quote: Option<u8> = None;
        let mut k = 0;
        while k < b.len() {
            let c = b[k];
            let rest = &l[k..];
            if in_block {
                if rest.starts_with("*/") {
                    in_block = false;
                    k += 2;
                } else {
                    k += rest.chars().next().map_or(1, char::len_utf8);
                }
                continue;
            }
            if in_html {
                if rest.starts_with("-->") {
                    in_html = false;
                    k += 3;
                } else {
                    k += rest.chars().next().map_or(1, char::len_utf8);
                }
                continue;
            }
            if let Some(q) = quote {
                let ch = rest.chars().next().unwrap_or(' ');
                o.push(ch);
                k += ch.len_utf8();
                if c == b'\\' && k < b.len() {
                    let next = l[k..].chars().next().unwrap_or(' ');
                    o.push(next);
                    k += next.len_utf8();
                    continue;
                }
                if c == q {
                    quote = None;
                }
                continue;
            }
            if c == b'"' || c == b'\'' || c == b'`' {
                quote = Some(c);
                o.push(c as char);
                k += 1;
                continue;
            }
            if cstyle && rest.starts_with("//") {
                break;
            }
            if cstyle && rest.starts_with("/*") {
                in_block = true;
                k += 2;
                continue;
            }
            if hash && c == b'#' {
                break;
            }
            if html && rest.starts_with("<!--") {
                in_html = true;
                k += 4;
                continue;
            }
            // Keep multi-byte characters intact.
            let ch = rest.chars().next().unwrap_or(' ');
            o.push(ch);
            k += ch.len_utf8();
        }
        // Template literals span lines; an unclosed ' or " ends at the line.
        out.push(o);
    }
    out
}

fn truncate(s: &str, n: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= n { t.to_string() } else { format!("{}…", t.chars().take(n).collect::<String>()) }
}

fn allowed(lines: &[&str], i: usize, id: &str) -> bool {
    let has = |l: &str| {
        l.split(ALLOW_MARKER).skip(1).any(|r| {
            r.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty()).any(|s| s == id || s == "all")
        })
    };
    has(lines[i]) || (i > 0 && has(lines[i - 1]))
}

pub fn run_config(root: &Path, cfg: &Config, mode: Mode, base: Option<&str>) -> CheckReport {
    let start = Instant::now();
    let mut tree = Tree::walk(root);
    let needs_git = mode == Mode::Change || cfg.checks.iter().any(|c| c.kind == Kind::Immutable && c.enabled);
    let base_info =
        if needs_git && cfg.found { resolve_base(root, base, cfg.base.as_deref()) } else { BaseInfo::default() };
    let mut mode = mode;
    let mut base_info = base_info;
    let changed = if mode == Mode::Change && cfg.found {
        let c = changed_files(root, &base_info);
        if c.is_none() {
            mode = Mode::Tree;
            let why = base_info.note.clone().unwrap_or_else(|| "no base revision".into());
            base_info.note = Some(format!("{why}; checked the whole tree instead"));
        }
        c
    } else {
        None
    };
    let file_set: BTreeSet<String> = tree.files.iter().cloned().collect();
    // Candidate files: every file, or the changed files that still exist.
    // The definition file itself is full of the patterns it forbids, so it is never checked.
    let candidates: Vec<String> = match &changed {
        Some(ch) => ch.iter().filter(|f| file_set.contains(f.as_str())).cloned().collect(),
        None => tree.files.clone(),
    }
    .into_iter()
    .filter(|f| f != CONFIG_PATH)
    .collect();
    let modified = match (&base_info.base_sha, cfg.checks.iter().any(|c| c.kind == Kind::Immutable)) {
        (Some(sha), true) => modified_since(root, sha),
        _ => vec![],
    };

    let mut results = Vec::new();
    for check in &cfg.checks {
        let t0 = Instant::now();
        let mut res = CheckResult {
            def: check.def(),
            status: "pass".into(),
            note: None,
            files_checked: 0,
            violation_count: 0,
            violations: vec![],
            duration_us: 0,
        };
        let add = |res: &mut CheckResult, v: Violation| {
            res.violation_count += 1;
            if res.violations.len() < MAX_VIOLATIONS {
                res.violations.push(v);
            }
        };
        let in_scope = |f: &str| check.include.is_match(f) && !check.exclude.is_match(f);
        let msg = |default: String| check.message.clone().unwrap_or(default);
        if !check.enabled {
            res.status = "disabled".into();
        } else {
            match &check.spec {
                Spec::ForbidPattern { re, code_only } => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        let Some(text) = tree.text(f) else { continue };
                        res.files_checked += 1;
                        if !re.is_match(text) {
                            continue;
                        }
                        let lines: Vec<&str> = text.lines().collect();
                        let code: Option<Vec<String>> = code_only.then(|| strip_comments(&lines, f));
                        let mut hits = Vec::new();
                        for (i, l) in lines.iter().enumerate() {
                            let hay: &str = code.as_ref().map(|c| c[i].as_str()).unwrap_or(l);
                            if let Some(m) = re.find(hay) {
                                if !allowed(&lines, i, &check.id) {
                                    hits.push(Violation {
                                        path: f.clone(),
                                        line: Some(i + 1),
                                        excerpt: Some(truncate(l, 200)),
                                        message: msg(format!("`{}` is not allowed here", truncate(m.as_str(), 60))),
                                    });
                                }
                            }
                        }
                        for h in hits {
                            add(&mut res, h);
                        }
                    }
                }
                Spec::RequirePattern { re, within } => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        let Some(text) = tree.text(f) else { continue };
                        res.files_checked += 1;
                        let hay: String = match within {
                            Some(n) => text.lines().take(*n).collect::<Vec<_>>().join("\n"),
                            None => text.to_string(),
                        };
                        if !re.is_match(&hay) {
                            let where_ = within.map(|n| format!(" in the first {n} lines")).unwrap_or_default();
                            add(
                                &mut res,
                                Violation {
                                    path: f.clone(),
                                    line: Some(1),
                                    excerpt: text.lines().next().map(|l| truncate(l, 200)),
                                    message: msg(format!("missing `{}`{where_}", re.as_str())),
                                },
                            );
                        }
                    }
                }
                Spec::ForbidImport { modules, aliases } => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        let Some(text) = tree.text(f) else { continue };
                        res.files_checked += 1;
                        let imps = imports(f, text);
                        if imps.is_empty() {
                            continue;
                        }
                        let lines: Vec<&str> = text.lines().collect();
                        for imp in imps {
                            let mut cands = vec![imp.spec.clone()];
                            cands.extend(imp.resolved.clone());
                            for (from, to) in aliases {
                                if let Some(rest) = imp.spec.strip_prefix(from.as_str()) {
                                    cands.push(join_norm("", &format!("{}/{rest}", to.trim_end_matches('/'))));
                                }
                            }
                            if modules.iter().any(|m| cands.iter().any(|c| m.matches(c))) {
                                let i = imp.line - 1;
                                if lines.get(i).is_some() && allowed(&lines, i, &check.id) {
                                    continue;
                                }
                                let target = cands.last().cloned().unwrap_or_default();
                                add(
                                    &mut res,
                                    Violation {
                                        path: f.clone(),
                                        line: Some(imp.line),
                                        excerpt: lines.get(i).map(|l| truncate(l, 200)),
                                        message: msg(if target != imp.spec {
                                            format!("imports `{}` ({target})", imp.spec)
                                        } else {
                                            format!("imports `{}`", imp.spec)
                                        }),
                                    },
                                );
                            }
                        }
                    }
                }
                Spec::RequireFile { dirs, root: at_root, files } => {
                    let touched = |d: &str| match &changed {
                        None => true,
                        Some(ch) => d.is_empty() || ch.iter().any(|f| f.starts_with(&format!("{d}/"))),
                    };
                    let mut targets: Vec<&str> = if *at_root { vec![""] } else { vec![] };
                    targets.extend(
                        tree.dirs.iter().map(String::as_str).filter(|d| dirs.is_match(d) && !check.exclude.is_match(d)),
                    );
                    for d in targets.into_iter().filter(|d| touched(d)) {
                        res.files_checked += 1;
                        let join = |name: &str| if d.is_empty() { name.to_string() } else { format!("{d}/{name}") };
                        let ok = files.iter().any(|name| {
                            if name.contains(['*', '?', '[', '{']) {
                                let g = GlobBuilder::new(&join(name))
                                    .literal_separator(true)
                                    .build()
                                    .map(|g| g.compile_matcher());
                                g.map(|g| tree.files.iter().any(|f| g.is_match(f))).unwrap_or(false)
                            } else {
                                file_set.contains(join(name).as_str()) || root.join(join(name)).exists()
                            }
                        });
                        if !ok {
                            let shown = if d.is_empty() { "./".to_string() } else { format!("{d}/") };
                            add(
                                &mut res,
                                Violation {
                                    path: shown,
                                    line: None,
                                    excerpt: None,
                                    message: msg(format!("missing {}", files.join(" or "))),
                                },
                            );
                        }
                    }
                }
                Spec::ForbidFile => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        res.files_checked += 1;
                        add(
                            &mut res,
                            Violation {
                                path: f.clone(),
                                line: None,
                                excerpt: None,
                                message: msg("this file must not be in the repository".into()),
                            },
                        );
                    }
                }
                Spec::MaxLines { max } => {
                    for f in candidates.iter().filter(|f| in_scope(f)) {
                        let Some(text) = tree.text(f) else { continue };
                        res.files_checked += 1;
                        let n = text.lines().count();
                        if n > *max {
                            add(
                                &mut res,
                                Violation {
                                    path: f.clone(),
                                    line: Some(max + 1),
                                    excerpt: None,
                                    message: msg(format!("{n} lines (max {max})")),
                                },
                            );
                        }
                    }
                }
                Spec::Immutable => match &base_info.base_sha {
                    None => {
                        res.status = "skipped".into();
                        res.note = Some(base_info.note.clone().unwrap_or_else(|| "needs a git base revision".into()));
                    }
                    Some(sha) => {
                        for (f, st) in modified.iter().filter(|(f, _)| in_scope(f)) {
                            res.files_checked += 1;
                            let line = if *st == 'M' { first_changed_line(root, sha, f) } else { None };
                            let what = if *st == 'D' { "deleted" } else { "modified" };
                            add(
                                &mut res,
                                Violation {
                                    path: f.clone(),
                                    line,
                                    excerpt: None,
                                    message: msg(format!(
                                        "{what} since {}; files matching this rule are immutable once they exist",
                                        &sha[..sha.len().min(10)]
                                    )),
                                },
                            );
                        }
                    }
                },
                Spec::Command => {
                    res.status = "planned".into();
                    res.note =
                        Some("command checks will run as node jobs; the hub never executes them on request".into());
                }
                Spec::CommitMessage(rules) => match (&base_info.base_sha, mode) {
                    (Some(sha), Mode::Change) => match crate::commits::log(root, &format!("{sha}..HEAD"), rules) {
                        Ok(commits) => {
                            res.note = Some(format!(
                                "{} commit{} since {}",
                                commits.len(),
                                if commits.len() == 1 { "" } else { "s" },
                                &sha[..sha.len().min(10)]
                            ));
                            for c in commits {
                                res.files_checked += 1;
                                if let Some(p) = c.problem {
                                    add(
                                        &mut res,
                                        Violation {
                                            path: format!("commit {}", &c.sha[..c.sha.len().min(10)]),
                                            line: None,
                                            excerpt: Some(truncate(&c.header, 200)),
                                            message: msg(p),
                                        },
                                    );
                                }
                            }
                        }
                        Err(e) => {
                            res.status = "skipped".into();
                            res.note = Some(e.to_string());
                        }
                    },
                    _ => {
                        res.status = "skipped".into();
                        res.note = Some(
                            base_info
                                .note
                                .clone()
                                .filter(|_| mode == Mode::Change)
                                .unwrap_or_else(|| "checks the commits of a change, against a base".into()),
                        );
                    }
                },
            }
            if res.status == "pass" && res.violation_count > 0 {
                res.status = "fail".into();
            }
        }
        res.duration_us = t0.elapsed().as_micros() as u64;
        results.push(res);
    }

    let mut s = Summary { checks: results.len(), ..Default::default() };
    for r in &results {
        match r.status.as_str() {
            "pass" => s.passed += 1,
            "fail" => {
                s.failed += 1;
                s.violations += r.violation_count;
                if r.def.severity == "error" { s.errors += 1 } else { s.warnings += 1 }
            }
            _ => s.skipped += 1,
        }
    }
    CheckReport {
        root: root.display().to_string(),
        config_path: CONFIG_PATH.into(),
        config_found: cfg.found,
        mode,
        base: base_info,
        changed_files: changed,
        files_scanned: tree.files.len(),
        checked_at: crate::sysdetect::now_ms(),
        duration_ms: (start.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
        ok: cfg.errors.is_empty() && s.errors == 0,
        parse_errors: cfg.errors.clone(),
        checks: results,
        summary: s,
    }
}

/// The problems of one commit message (for the `commit-msg` hook): (check id, severity, problem)
/// for each `commit_message` check it fails. Messages git writes itself pass.
pub fn check_message(cfg: &Config, text: &str) -> Vec<(String, String, String)> {
    let text = crate::commits::clean(text);
    if crate::commits::generated(&text) {
        return vec![];
    }
    cfg.checks
        .iter()
        .filter(|c| c.enabled)
        .filter_map(|c| match &c.spec {
            Spec::CommitMessage(rules) => crate::commits::parse(&text, rules)
                .err()
                .map(|e| (c.id.clone(), c.severity.clone(), c.message.clone().unwrap_or(e))),
            _ => None,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// CLI output

/// Human-readable report for `gm check`.
pub fn render(r: &CheckReport) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    if !r.config_found {
        let _ = writeln!(o, "gm check: no {CONFIG_PATH} in {} (nothing to check)", r.root);
        return o;
    }
    let scope = match (r.mode, &r.changed_files) {
        (Mode::Change, Some(ch)) => {
            let base = match (&r.base.base, &r.base.base_sha) {
                (Some(b), Some(s)) => format!("{b} @ {}", &s[..s.len().min(10)]),
                _ => "(no commits yet: every file counts)".into(),
            };
            format!("change vs {base} · {} changed file{}", ch.len(), if ch.len() == 1 { "" } else { "s" })
        }
        _ => format!("whole tree · {} files", r.files_scanned),
    };
    let _ = writeln!(
        o,
        "gm check · {} check{} · {scope} · {} ms",
        r.checks.len(),
        if r.checks.len() == 1 { "" } else { "s" },
        r.duration_ms
    );
    if let Some(n) = &r.base.note {
        let _ = writeln!(o, "  note: {n}");
    }
    for e in &r.parse_errors {
        let at = e.line.map(|l| format!(":{l}")).unwrap_or_default();
        let _ = writeln!(o, "  config error  {CONFIG_PATH}{at}  {}", e.message);
    }
    let w = r.checks.iter().map(|c| c.def.id.len()).max().unwrap_or(0);
    for c in &r.checks {
        let tag = match (c.status.as_str(), c.def.severity.as_str()) {
            ("pass", _) => "ok  ",
            ("fail", "error") => "FAIL",
            ("fail", _) => "warn",
            ("disabled", _) => "off ",
            ("planned", _) => "plan",
            _ => "skip",
        };
        let count = if c.violation_count > 0 {
            format!("  ({} violation{})", c.violation_count, if c.violation_count == 1 { "" } else { "s" })
        } else {
            String::new()
        };
        let _ = writeln!(o, "  {tag}  {:<w$}  {}{count}", c.def.id, c.def.description);
        if let Some(n) = &c.note {
            let _ = writeln!(o, "        {:<w$}  {n}", "");
        }
        for v in c.violations.iter().take(20) {
            let at = v.line.map(|l| format!(":{l}")).unwrap_or_default();
            let ex = v.excerpt.as_ref().map(|e| format!("  | {e}")).unwrap_or_default();
            let _ = writeln!(o, "        {}{at}  {}{ex}", v.path, v.message);
        }
        if c.violation_count > 20 {
            let _ = writeln!(o, "        … {} more", c.violation_count - 20);
        }
    }
    let s = &r.summary;
    let _ = writeln!(
        o,
        "{}: {} passed, {} failed ({} error, {} warn), {} skipped{}",
        if r.ok { "ok" } else { "failed" },
        s.passed,
        s.failed,
        s.errors,
        s.warnings,
        s.skipped,
        if r.parse_errors.is_empty() { String::new() } else { format!(", {} config error(s)", r.parse_errors.len()) }
    );
    o
}

#[cfg(test)]
mod strip_tests {
    use super::strip_comments;

    #[test]
    fn strips_comments_keeps_strings() {
        let src = [
            "const a = \"#fff\" // was #000",
            "/** PR #150 and `#e53935` */",
            "/* start",
            "   #1976d2 inside */ const b = 'x'",
            "const url = \"https://x.dev/#abc\"",
            "{/* JSX #123 */}<p>ok</p>",
            "/* — é #abc */ const c = \"é—\\\"#0f0\" // ünï #fff",
        ];
        let out = strip_comments(&src, "a.tsx");
        assert_eq!(out[0].trim_end(), "const a = \"#fff\"");
        assert_eq!(out[1].trim(), "");
        assert_eq!(out[2].trim(), "const b = 'x'".replace("const b = 'x'", "").as_str());
        assert_eq!(out[3].trim(), "const b = 'x'");
        assert!(out[4].contains("https://x.dev/#abc"));
        assert_eq!(out[5], "{}<p>ok</p>");
        assert_eq!(out[6].trim(), "const c = \"é—\\\"#0f0\"");
        let py = strip_comments(&["x = '#fff'  # red"], "a.py");
        assert_eq!(py[0].trim_end(), "x = '#fff'");
    }
}
