//! Enforced rules ("checks"): rules from CLAUDE.md / AGENTS.md written as machine checks in
//! `gittem.toml`, verified on the whole tree or only on a change (vs a base revision).
//!
//! Prose rules can be ignored by an agent; checks can't. The same engine runs in the hub
//! (`GET /api/checks`), the CLI (`gm check`, usable as a git hook or in CI) and the MCP tool
//! `check_changes`. See docs/reference/checks.md for the file format.

use std::path::Path;

use globset::GlobSet;
use regex::Regex;

mod change;
mod code;
#[cfg(test)]
mod code_tests;
mod comments;
mod engine;
mod existing;
mod files;
mod generated;
mod imports;
pub mod known;
mod parse;
mod render;
pub mod suggest;
#[cfg(test)]
mod tests;
pub mod together;

pub use change::{changed_files, resolve_base};
pub use engine::{check_message, run_config};
pub use existing::{Existing, existing};
pub use imports::{imports, join_norm};
pub use parse::{parse, parse_toml};
pub use render::render;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where checks go, and how messages name it. The file they were read from is `Config::path`.
pub const CONFIG_PATH: &str = crate::config::FILE;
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
    "change_together",
    "code",
    "contract_breaks",
    "credentials",
];
const MAX_VIOLATIONS: usize = 200;
pub const MAX_FILE_BYTES: u64 = 2_000_000;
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
    ChangeTogether,
    Code,
    /// Contracts the change breaks. gittem adds it by itself; written in the file, it sets the
    /// severity and leaves paths out.
    ContractBreaks,
    /// Credentials the change adds. gittem adds it by itself too, with the same use of an entry.
    Credentials,
    /// gittem's own: generated files edited by hand. Not written in the checks file.
    Generated,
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
            "change_together" => Kind::ChangeTogether,
            "code" => Kind::Code,
            "contract_breaks" => Kind::ContractBreaks,
            "credentials" => Kind::Credentials,
            _ => return None,
        })
    }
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
    ChangeTogether(together::Together),
    Code(code::Code),
    ContractBreaks,
    Credentials,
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
    /// Code the rule must accept, and code it must report: run with the check every time.
    pub valid: Vec<String>,
    pub invalid: Vec<String>,
    include: GlobSet,
    exclude: GlobSet,
    spec: Spec,
}

impl Check {
    /// Whether the check covers this repository path.
    pub fn applies_to(&self, path: &str) -> bool {
        let read = |c: &code::Code| c.covers(path);
        let read = if let Spec::Code(c) = &self.spec { read(c) } else { true };
        self.enabled && read && self.include.is_match(path) && !self.exclude.is_match(path)
    }

    /// Whether its violations are in files, so they can be counted and recorded per file.
    fn counts_per_file(&self) -> bool {
        matches!(
            self.kind,
            Kind::ForbidPattern
                | Kind::RequirePattern
                | Kind::ForbidImport
                | Kind::MaxLines
                | Kind::ForbidFile
                | Kind::Code
        ) && !self.id.contains(['/', ' '])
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
    /// The file they are in.
    pub path: &'static str,
    pub base: Option<String>,
    pub checks: Vec<Check>,
    pub errors: Vec<ParseError>,
    /// What of the setup isn't read.
    pub notes: Vec<String>,
}

pub fn load(root: &Path) -> Config {
    let mut cfg = load_at(root, None);
    cfg.notes.extend(crate::config::unread(root));
    code::add_sgconfig(root, &mut cfg);
    cfg
}

/// The checks of the settings file alone; `rev`: as of a commit.
pub fn load_at(root: &Path, rev: Option<&str>) -> Config {
    let own = crate::config::file(root, rev);
    match own {
        Err(message) => {
            let mut cfg = Config::none();
            cfg.found = true;
            cfg.errors.push(ParseError { line: None, column: None, check: None, message });
            return cfg;
        }
        Ok(Some((name, text))) => {
            let mut cfg = parse_toml(&text);
            cfg.path = name;
            if cfg.found {
                return cfg;
            }
        }
        Ok(None) => {}
    }
    match crate::config::section(root, rev, crate::config::Section::Checks) {
        Ok(Some(t)) => parse(&t),
        _ => Config::none(),
    }
}

impl Config {
    fn none() -> Config {
        Config { found: false, path: CONFIG_PATH, base: None, checks: vec![], errors: vec![], notes: vec![] }
    }
}

// ---------------------------------------------------------------------------------------------
// Git

#[derive(Debug, Clone, Default, Serialize)]
pub struct BaseInfo {
    /// The project is inside a git work tree.
    pub git: bool,
    /// The ref asked for or picked (e.g. `main`).
    pub base: Option<String>,
    /// The commit changes are compared to: the merge-base of `base` and HEAD.
    pub base_sha: Option<String>,
    /// Why this base: asked for, configured, the default branch of the remote, the branch this
    /// one was started from…
    #[serde(rename = "base_reason", skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Why there is no base, or what was done instead (e.g. checked the whole tree).
    #[serde(rename = "base_note")]
    pub note: Option<String>,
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
    /// pass | fail | open (needs a pull request to tell) | skipped | disabled | planned
    pub status: String,
    pub note: Option<String>,
    pub files_checked: usize,
    pub violation_count: usize,
    pub violations: Vec<Violation>,
    /// Recorded in `.gittem/known/<id>.txt` and still there: not reported, and not to grow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub known: Option<usize>,
    /// Parts of the rule that do nothing: paths no file matches, exemptions no line needs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub idle: Vec<String>,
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
    /// None without a checks file: nothing was checked, so it's no pass.
    pub ok: Option<bool>,
    /// Without a config: the checks the repository already runs some other way, so "nothing
    /// configured" doesn't read as a pass.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub existing: Vec<Existing>,
    /// About the setup as a whole, not one check.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// What the change does to API, schema and event contracts, unclear and accepted included.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<crate::breaking::Change>,
}

/// Whether one of these lines has a `gittem-allow:` for check `id`, or for all.
pub fn allowed(lines: &str, id: &str) -> bool {
    let ids = [id].into();
    lines.lines().any(|l| files::allows(l, &ids, id).is_some())
}

/// As the hub runs them, by itself and for the pages: it doesn't open the secrets store, whose key
/// the system may ask a person for.
pub fn run(root: &Path, mode: Mode, base: Option<&str>) -> anyhow::Result<CheckReport> {
    all(root, mode, base, &Asked::default())
}

/// What a command asks for besides the change.
#[derive(Default)]
pub struct Asked<'a> {
    /// The description of the change's pull request, for the rules that ask for a section.
    pub body: Option<&'a str>,
    /// Only the check with this id.
    pub only: Option<&'a str>,
    /// Look for the values of the project's secrets too.
    pub store: bool,
}

pub fn run_with(root: &Path, mode: Mode, base: Option<&str>, asked: &Asked) -> anyhow::Result<CheckReport> {
    all(root, mode, base, asked)
}

fn all(root: &Path, mode: Mode, base: Option<&str>, asked: &Asked) -> anyhow::Result<CheckReport> {
    let root = root.canonicalize()?;
    let mut cfg = load(&root);
    let wanted = |id: &str| asked.only.is_none_or(|o| o == id);
    cfg.checks.retain(|c| wanted(&c.id));
    let mut report = run_config(&root, &cfg, mode, base, asked.body);
    // Fills in the change for the ones after it.
    generated::add(&root, &mut report, base, wanted(generated::ID));
    let own = |k: Kind| cfg.checks.iter().find(|c| c.kind == k);
    if wanted(crate::breaking::check::ID) || own(Kind::ContractBreaks).is_some() {
        let own = own(Kind::ContractBreaks);
        crate::breaking::check::add(&root, &mut report, |p| own.is_none_or(|c| c.applies_to(p)));
    }
    if wanted(crate::credentials::check::ID) || own(Kind::Credentials).is_some() {
        crate::credentials::check::add(&root, &mut report, asked.store);
    }
    if let Some(id) = asked.only
        && !report.checks.iter().any(|c| c.def.id == id)
        && ![generated::ID, crate::breaking::check::ID, crate::credentials::check::ID].contains(&id)
    {
        anyhow::bail!("no check `{id}` in {}", cfg.path);
    }
    Ok(report)
}
