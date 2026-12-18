//! Agent instructions and MCP configs in a project.
//!
//! Every coding agent reads its own files (CLAUDE.md, AGENTS.md, .cursor/rules, ...). This module
//! finds them, extracts the individual rules, and reports where agents disagree: rules some agents
//! get and others don't, rules worded differently, conflicting rules, files that only point to
//! another file. It also reads the project's MCP server configs for each agent.
//!
//! MCP configs often carry secrets in `env` and `headers`. Only their names are ever returned.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;
use serde_json::Value;

use crate::index::skip_dir;

/// Agents gittem knows about: (id, display name, what it reads).
pub const AGENTS: &[(&str, &str, &str)] = &[
    ("claude", "Claude Code", "CLAUDE.md (any dir), CLAUDE.local.md, .claude/commands, .claude/skills"),
    ("codex", "Codex", "AGENTS.md (any dir)"),
    ("cursor", "Cursor", ".cursor/rules/*.mdc, .cursorrules, AGENTS.md"),
    ("copilot", "GitHub Copilot", ".github/copilot-instructions.md, .github/instructions/*.instructions.md, AGENTS.md"),
    ("gemini", "Gemini CLI", "GEMINI.md (any dir)"),
    ("windsurf", "Windsurf", ".windsurf/rules/*, .windsurfrules, AGENTS.md"),
    ("cline", "Cline", ".clinerules (file or dir)"),
    ("continue", "Continue", ".continue/rules/*"),
    ("junie", "Junie", ".junie/guidelines.md"),
    ("roo", "Roo Code", ".roo/rules*/, .roorules, AGENTS.md"),
    ("aider", "Aider", "CONVENTIONS.md (with `read:` in .aider.conf.yml)"),
    ("opencode", "opencode", "AGENTS.md, falls back to CLAUDE.md"),
];

fn agent_name(id: &str) -> &'static str {
    AGENTS.iter().find(|a| a.0 == id).map(|a| a.1).unwrap_or("agent")
}

const MAX_FILES: usize = 400;
const MAX_RULES_PER_FILE: usize = 500;
const MAX_CONTENT: usize = 64 * 1024;
/// Word-set similarity from which two rules count as the same rule worded differently.
const NEAR: f64 = 0.75;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    ClaudeMd,
    ClaudeLocal,
    AgentsMd,
    GeminiMd,
    CursorLegacy,
    CursorRule,
    CopilotInstructions,
    CopilotPath,
    WindsurfLegacy,
    WindsurfRule,
    Cline,
    Continue,
    Junie,
    Roo,
    Aider,
    ClaudeCommand,
    ClaudeSkill,
}

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Kind::ClaudeMd => "claude_md",
            Kind::ClaudeLocal => "claude_local_md",
            Kind::AgentsMd => "agents_md",
            Kind::GeminiMd => "gemini_md",
            Kind::CursorLegacy => "cursorrules",
            Kind::CursorRule => "cursor_rule",
            Kind::CopilotInstructions => "copilot_instructions",
            Kind::CopilotPath => "copilot_path_instructions",
            Kind::WindsurfLegacy => "windsurfrules",
            Kind::WindsurfRule => "windsurf_rule",
            Kind::Cline => "clinerules",
            Kind::Continue => "continue_rule",
            Kind::Junie => "junie_guidelines",
            Kind::Roo => "roo_rule",
            Kind::Aider => "aider_conventions",
            Kind::ClaudeCommand => "claude_command",
            Kind::ClaudeSkill => "claude_skill",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Kind::ClaudeMd => "CLAUDE.md",
            Kind::ClaudeLocal => "CLAUDE.local.md (personal)",
            Kind::AgentsMd => "AGENTS.md",
            Kind::GeminiMd => "GEMINI.md",
            Kind::CursorLegacy => ".cursorrules (legacy)",
            Kind::CursorRule => "Cursor rule",
            Kind::CopilotInstructions => "Copilot instructions",
            Kind::CopilotPath => "Copilot path instructions",
            Kind::WindsurfLegacy => ".windsurfrules (legacy)",
            Kind::WindsurfRule => "Windsurf rule",
            Kind::Cline => "Cline rules",
            Kind::Continue => "Continue rule",
            Kind::Junie => "Junie guidelines",
            Kind::Roo => "Roo rule",
            Kind::Aider => "Aider conventions",
            Kind::ClaudeCommand => "Claude command",
            Kind::ClaudeSkill => "Claude skill",
        }
    }
    fn readers(self) -> &'static [&'static str] {
        match self {
            Kind::ClaudeMd | Kind::ClaudeLocal | Kind::ClaudeCommand | Kind::ClaudeSkill => &["claude"],
            Kind::AgentsMd => &["codex", "cursor", "copilot", "windsurf", "roo", "opencode"],
            Kind::GeminiMd => &["gemini"],
            Kind::CursorLegacy | Kind::CursorRule => &["cursor"],
            Kind::CopilotInstructions | Kind::CopilotPath => &["copilot"],
            Kind::WindsurfLegacy | Kind::WindsurfRule => &["windsurf"],
            Kind::Cline => &["cline"],
            Kind::Continue => &["continue"],
            Kind::Junie => &["junie"],
            Kind::Roo => &["roo"],
            Kind::Aider => &["aider"],
        }
    }
    /// Loaded only when invoked (slash commands, skills): not standing instructions.
    fn on_demand(self) -> bool {
        matches!(self, Kind::ClaudeCommand | Kind::ClaudeSkill)
    }
    /// Personal, usually gitignored: not expected to match the team's files.
    fn personal(self) -> bool {
        matches!(self, Kind::ClaudeLocal)
    }
    /// Formats that can import other files with `@path`.
    fn imports(self) -> bool {
        matches!(self, Kind::ClaudeMd | Kind::ClaudeLocal | Kind::GeminiMd)
    }
}

fn text_ext(name: &str) -> bool {
    match name.rsplit_once('.') {
        None => true,
        Some((_, ext)) => matches!(ext, "md" | "mdc" | "txt" | "markdown"),
    }
}

/// Classify a project-relative path (with `/` separators). Returns the kind and the scope
/// directory the instructions apply to ("" is the project root).
fn classify(rel: &str) -> Option<(Kind, String)> {
    let comps: Vec<&str> = rel.split('/').collect();
    let name = *comps.last()?;
    let dir = comps[..comps.len() - 1].join("/");
    let simple = match name {
        "CLAUDE.md" => Some(Kind::ClaudeMd),
        "CLAUDE.local.md" => Some(Kind::ClaudeLocal),
        "AGENTS.md" => Some(Kind::AgentsMd),
        "GEMINI.md" => Some(Kind::GeminiMd),
        ".cursorrules" => Some(Kind::CursorLegacy),
        ".windsurfrules" => Some(Kind::WindsurfLegacy),
        ".clinerules" => Some(Kind::Cline),
        ".roorules" => Some(Kind::Roo),
        "CONVENTIONS.md" => Some(Kind::Aider),
        _ => None,
    };
    // Files named like CLAUDE.md inside a config dir (e.g. .claude/skills/x/CLAUDE.md) still count.
    if let Some(k) = simple
        && !comps[..comps.len() - 1].iter().any(|c| c.starts_with('.'))
    {
        return Some((k, dir));
    }
    for i in (0..comps.len().saturating_sub(1)).rev() {
        let scope = comps[..i].join("/");
        let rest = &comps[i + 1..];
        let k = match comps[i] {
            ".cursor" if rest.len() >= 2 && rest[0] == "rules" && (name.ends_with(".mdc") || name.ends_with(".md")) => {
                Kind::CursorRule
            }
            ".github" if rest == ["copilot-instructions.md"] => Kind::CopilotInstructions,
            ".github" if rest.len() >= 2 && rest[0] == "instructions" && name.ends_with(".instructions.md") => {
                Kind::CopilotPath
            }
            ".windsurf" if rest.len() >= 2 && rest[0] == "rules" && text_ext(name) => Kind::WindsurfRule,
            ".clinerules" if !rest.is_empty() && text_ext(name) => Kind::Cline,
            ".continue" if rest.len() >= 2 && rest[0] == "rules" && text_ext(name) => Kind::Continue,
            ".junie" if rest == ["guidelines.md"] => Kind::Junie,
            ".roo" if rest.len() >= 2 && rest[0].starts_with("rules") && text_ext(name) => Kind::Roo,
            ".claude" if rest.len() >= 2 && rest[0] == "commands" && name.ends_with(".md") => Kind::ClaudeCommand,
            ".claude" if rest.len() == 3 && rest[0] == "skills" && rest[2] == "SKILL.md" => Kind::ClaudeSkill,
            _ => continue,
        };
        return Some((k, scope));
    }
    None
}

/// For history: who reads the instruction file at this path, its scope, and whether it's
/// loaded on demand only (skills, commands) or personal.
pub(crate) fn classify_path(rel: &str) -> Option<(&'static [&'static str], String, bool, bool)> {
    classify(rel).map(|(k, scope)| (k.readers(), scope, k.on_demand(), k.personal()))
}

// ---------------------------------------------------------------------------------------------
// Report types

#[derive(Debug, Clone, Serialize)]
pub struct Heading {
    pub level: usize,
    pub text: String,
    pub line: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Rule {
    pub text: String,
    pub norm: String,
    pub line: usize,
    pub section: Option<String>,
    /// Ids of checks in .gittem/checks.yaml that enforce this rule.
    pub enforced_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Pointer {
    pub from: String,
    pub to: String,
    /// symlink | import (`@file`) | reference (a short file that says "see X")
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleFile {
    pub path: String,
    pub kind: String,
    pub kind_label: String,
    pub agents: Vec<String>,
    pub scope: String,
    pub size: u64,
    pub lines: usize,
    pub headings: Vec<Heading>,
    pub rules: Vec<Rule>,
    pub symlink_to: Option<String>,
    /// The file only points elsewhere (symlink, or a stub that says "see CLAUDE.md").
    pub is_pointer: bool,
    pub on_demand: bool,
    pub personal: bool,
    /// Frontmatter: globs / applyTo the rule is limited to.
    pub applies_to: Option<String>,
    pub always_apply: Option<bool>,
    pub description: Option<String>,
    pub content: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuleRef {
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    /// missing | drift | conflict | duplicate | pointer | uncovered | config | stale | inconsistent | bloat
    pub kind: String,
    /// warning | info
    pub severity: String,
    pub scope: String,
    pub title: String,
    pub detail: String,
    pub present_in: Vec<String>,
    pub missing_for: Vec<String>,
    pub missing_files: Vec<String>,
    pub rules: Vec<RuleRef>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AgentCoverage {
    pub id: String,
    pub name: String,
    pub reads: String,
    pub files: Vec<String>,
    /// Unique standing rules the agent gets (commands, skills and personal files excluded).
    pub rules: usize,
    /// Rules other agents get that this one doesn't.
    pub missing: usize,
    pub has_instructions: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct UnifiedRule {
    pub text: String,
    pub norm: String,
    pub scope: String,
    pub sources: Vec<RuleRef>,
    pub agents: Vec<String>,
    pub missing_for: Vec<String>,
    /// Ids of checks in .gittem/checks.yaml that enforce this rule.
    pub enforced_by: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RulesReport {
    pub root: String,
    pub scanned_at: u64,
    pub duration_ms: u64,
    pub files: Vec<RuleFile>,
    pub agents: Vec<AgentCoverage>,
    pub findings: Vec<Finding>,
    pub pointers: Vec<Pointer>,
    pub unified: Vec<UnifiedRule>,
    /// Enforced rules: the checks in .gittem/checks.yaml, and drafts for prose rules that could be.
    pub checks: crate::checks::suggest::ChecksSummary,
    pub suggested_checks: Vec<crate::checks::suggest::SuggestedCheck>,
}

// ---------------------------------------------------------------------------------------------
// Parsing

/// Lowercase, expand contractions, drop markdown and punctuation, collapse whitespace.
pub fn normalize(s: &str) -> String {
    let mut t = s.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    for (a, b) in [
        ("don't", "do not"),
        ("doesn't", "does not"),
        ("can't", "cannot"),
        ("won't", "will not"),
        ("isn't", "is not"),
        ("aren't", "are not"),
        ("shouldn't", "should not"),
        ("mustn't", "must not"),
        ("didn't", "did not"),
        ("it's", "it is"),
    ] {
        t = t.replace(a, b);
    }
    let cleaned: String = t.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let mut words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.first() == Some(&"please") {
        words.remove(0);
    }
    words.join(" ")
}

const STOP: &[&str] = &[
    "the", "a", "an", "to", "of", "in", "and", "or", "for", "with", "on", "is", "be", "it", "that", "this", "any",
    "all", "your", "you", "we", "our", "every", "each",
];
const NEG: &[&str] = &["not", "never", "no", "dont", "avoid", "without"];

/// Crude stemming so "committing" and "commits" match "commit".
fn stem(w: &str) -> &str {
    for suf in ["ing", "ed", "s"] {
        if let Some(s) = w.strip_suffix(suf)
            && s.len() >= 3
            && !w.ends_with("ss")
        {
            let b = s.as_bytes();
            // committ(ing) -> commit
            if suf != "s" && b.len() > 3 && b[b.len() - 1] == b[b.len() - 2] {
                return &s[..s.len() - 1];
            }
            return s;
        }
    }
    w
}

fn words(norm: &str) -> HashSet<&str> {
    norm.split(' ').filter(|w| !w.is_empty() && !STOP.contains(w)).map(stem).collect()
}

/// Jaccard similarity of the content words of two normalized rules.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (wa, wb) = (words(a), words(b));
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    wa.intersection(&wb).count() as f64 / wa.union(&wb).count() as f64
}

fn negated(norm: &str) -> bool {
    norm.split(' ').any(|w| NEG.contains(&w))
}

/// Same rule, possibly worded differently (and not one forbidding the other).
pub fn same_rule(a: &str, b: &str) -> bool {
    a == b || (negated(a) == negated(b) && similarity(a, b) >= NEAR)
}

/// Two rules that say the same thing, except one forbids what the other asks for.
pub fn conflicts(a: &str, b: &str) -> bool {
    if negated(a) == negated(b) {
        return false;
    }
    let strip = |s: &str| {
        s.split(' ')
            .filter(|w| !NEG.contains(w) && !matches!(*w, "do" | "always" | "must" | "should"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let (sa, sb) = (strip(a), strip(b));
    words(&sa).len() >= 2 && similarity(&sa, &sb) >= 0.8
}

const IMPERATIVE: &[&str] = &[
    "always", "never", "do", "don't", "dont", "avoid", "prefer", "use", "run", "keep", "make", "ensure", "write",
    "add", "follow", "put", "place", "call", "return", "check", "test", "lint", "format", "commit", "push", "create",
    "update", "remove", "delete", "must", "only", "treat", "name", "import", "export", "store", "read", "wrap",
    "handle", "log", "validate", "document", "comment", "respect", "stay", "ask", "include", "exclude", "skip",
    "build", "install", "start", "stop", "describe", "explain", "verify", "fix", "limit", "split", "reuse", "match",
    "no", "please", "you", "split", "rebase", "squash", "pin", "mock", "prefer", "favor", "favour", "minimize",
    "default", "type", "use",
];

fn is_imperative(line: &str) -> bool {
    let first = line
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_lowercase();
    if IMPERATIVE.contains(&first.as_str()) {
        return true;
    }
    let n = normalize(line);
    line.len() <= 160 && n.split(' ').any(|w| matches!(w, "must" | "never" | "always" | "should"))
}

struct Parsed {
    headings: Vec<Heading>,
    rules: Vec<Rule>,
    applies_to: Option<String>,
    always_apply: Option<bool>,
    description: Option<String>,
    nonblank: usize,
}

fn parse(content: &str) -> Parsed {
    let lines: Vec<&str> = content.lines().collect();
    let mut start = 0;
    let (mut applies_to, mut always_apply, mut description) = (None, None, None);
    if lines.first().map(|l| l.trim() == "---").unwrap_or(false)
        && let Some(end) = lines.iter().skip(1).position(|l| l.trim() == "---")
    {
        for l in &lines[1..=end] {
            let Some((k, v)) = l.split_once(':') else { continue };
            let v = v.trim().trim_matches('"').trim_matches('\'').to_string();
            match k.trim() {
                "globs" | "applyTo" | "paths" if !v.is_empty() => applies_to = Some(v),
                "alwaysApply" => always_apply = Some(v == "true"),
                "description" if !v.is_empty() => description = Some(v),
                _ => {}
            }
        }
        start = end + 2;
    }
    let mut headings = Vec::new();
    let mut rules = Vec::new();
    let mut section: Option<String> = None;
    let mut in_fence = false;
    let mut nonblank = 0;
    for (i, raw) in lines.iter().enumerate().skip(start) {
        let t = raw.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.is_empty() {
            continue;
        }
        nonblank += 1;
        if t.starts_with('#') {
            let level = t.chars().take_while(|&c| c == '#').count();
            let rest = &t[level..];
            if level <= 6 && rest.starts_with(' ') {
                let text = rest.trim().trim_end_matches('#').trim().to_string();
                headings.push(Heading { level, text: text.clone(), line: i + 1 });
                section = Some(text);
                continue;
            }
        }
        if t.starts_with('|') || t.starts_with("<!--") || t.starts_with('<') {
            continue;
        }
        let t = t.trim_start_matches('>').trim();
        let bullet = strip_bullet(t);
        let candidate = match bullet {
            Some(b) => b,
            None if is_imperative(t) && t.len() <= 200 => t,
            None => continue,
        };
        let candidate = candidate.trim();
        if candidate.ends_with(':') || candidate.is_empty() {
            continue;
        }
        let norm = normalize(candidate);
        if norm.split(' ').count() < 2 {
            continue;
        }
        if rules.len() < MAX_RULES_PER_FILE {
            let text: String = candidate.chars().take(400).collect();
            rules.push(Rule { text, norm, line: i + 1, section: section.clone(), enforced_by: vec![] });
        }
    }
    Parsed { headings, rules, applies_to, always_apply, description, nonblank }
}

fn strip_bullet(t: &str) -> Option<&str> {
    let rest = if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")) {
        r
    } else {
        let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || digits > 3 {
            return None;
        }
        let r = &t[digits..];
        r.strip_prefix(". ").or_else(|| r.strip_prefix(") "))?
    };
    let rest = rest.trim_start();
    Some(
        rest.strip_prefix("[ ] ")
            .or_else(|| rest.strip_prefix("[x] "))
            .or_else(|| rest.strip_prefix("[X] "))
            .unwrap_or(rest),
    )
}

const INSTRUCTION_NAMES: &[&str] = &[
    "CLAUDE.md",
    "AGENTS.md",
    "GEMINI.md",
    ".cursorrules",
    "copilot-instructions.md",
    "CONVENTIONS.md",
    ".windsurfrules",
    ".clinerules",
    "guidelines.md",
];

/// `@path` imports in a CLAUDE.md / GEMINI.md, resolved relative to the file's directory.
fn imports(content: &str, dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        for tok in t.split_whitespace() {
            let Some(p) = tok.strip_prefix('@') else { continue };
            let p = p.trim_end_matches([',', ')', ';', '`']);
            if p.starts_with('~') || p.starts_with('/') || !(p.contains('/') || p.contains('.')) || p.contains('@') {
                continue;
            }
            out.push(join_rel(dir, p.trim_start_matches("./")));
        }
    }
    out
}

fn join_rel(dir: &str, p: &str) -> String {
    let mut parts: Vec<&str> = if dir.is_empty() { Vec::new() } else { dir.split('/').collect() };
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    parts.join("/")
}

// ---------------------------------------------------------------------------------------------
// Scan

fn rel_of(root: &Path, p: &Path) -> String {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// Walk the project for agent instruction files. Respects .gitignore and the index's skip dirs,
/// but also picks up gitignored CLAUDE.local.md files, which are personal by design.
fn find_files(root: &Path) -> Vec<(String, PathBuf, bool)> {
    let mut found: BTreeMap<String, (PathBuf, bool)> = BTreeMap::new();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .max_depth(Some(16))
        .filter_entry(|e| {
            !e.file_name().to_str().map(|n| skip_dir(n) || matches!(n, ".next" | ".turbo" | ".cache")).unwrap_or(false)
        })
        .build();
    for entry in walker.flatten() {
        if found.len() >= MAX_FILES {
            break;
        }
        let path = entry.path();
        let is_link = entry.path_is_symlink();
        let ft = entry.file_type();
        if ft.map(|t| t.is_dir()).unwrap_or(false) {
            let local = path.join("CLAUDE.local.md");
            if local.is_file() {
                let rel = rel_of(root, &local);
                let link = local.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false);
                found.entry(rel).or_insert((local, link));
            }
            continue;
        }
        let is_file = ft.map(|t| t.is_file()).unwrap_or(false) || (is_link && path.is_file());
        if !is_file {
            continue;
        }
        let rel = rel_of(root, path);
        if classify(&rel).is_some() {
            found.insert(rel, (path.to_path_buf(), is_link));
        }
    }
    found.into_iter().map(|(rel, (p, l))| (rel, p, l)).collect()
}

pub fn scan(root: &Path) -> anyhow::Result<RulesReport> {
    scan_with(root, None)
}

/// With the code index, instructions are also checked for names no longer in the code.
pub fn scan_with(root: &Path, idx: Option<&crate::index::CodeIndex>) -> anyhow::Result<RulesReport> {
    let start = Instant::now();
    let root = root.canonicalize()?;
    let mut files = Vec::new();
    let mut pointers = Vec::new();
    for (rel, path, is_link) in find_files(&root) {
        let Some((kind, scope)) = classify(&rel) else { continue };
        let Ok(content) = std::fs::read_to_string(&path) else { continue };
        let size = content.len() as u64;
        let dir = rel.rsplit_once('/').map(|(d, _)| d.to_string()).unwrap_or_default();
        let symlink_to = if is_link {
            std::fs::canonicalize(&path)
                .ok()
                .map(|t| if t.starts_with(&root) { rel_of(&root, &t) } else { t.display().to_string() })
        } else {
            None
        };
        if let Some(t) = &symlink_to {
            pointers.push(Pointer { from: rel.clone(), to: t.clone(), kind: "symlink".into() });
        }
        if kind.imports() {
            for target in imports(&content, &dir) {
                if root.join(&target).is_file() {
                    pointers.push(Pointer { from: rel.clone(), to: target, kind: "import".into() });
                }
            }
        }
        let p = parse(&content);
        // A stub: a handful of lines that name another instruction file.
        let mut is_pointer = symlink_to.is_some();
        if !is_pointer && p.nonblank <= 12 && p.rules.len() <= 3 {
            let own = rel.rsplit('/').next().unwrap_or("");
            if let Some(name) = INSTRUCTION_NAMES.iter().find(|n| **n != own && content.contains(**n)) {
                is_pointer = true;
                if !pointers.iter().any(|x| x.from == rel) {
                    pointers.push(Pointer { from: rel.clone(), to: name.to_string(), kind: "reference".into() });
                }
            }
        }
        files.push(RuleFile {
            path: rel,
            kind: kind.id().into(),
            kind_label: kind.label().into(),
            agents: kind.readers().iter().map(|s| s.to_string()).collect(),
            scope,
            size,
            lines: content.lines().count(),
            headings: p.headings,
            rules: p.rules,
            symlink_to,
            is_pointer,
            on_demand: kind.on_demand(),
            personal: kind.personal(),
            applies_to: p.applies_to,
            always_apply: p.always_apply,
            description: p.description,
            content: (content.len() <= MAX_CONTENT).then_some(content),
        });
    }
    // Resolve "reference" pointers to a concrete detected file (same scope first, then root).
    for ptr in pointers.iter_mut().filter(|p| p.kind == "reference") {
        let scope = files.iter().find(|f| f.path == ptr.from).map(|f| f.scope.clone()).unwrap_or_default();
        let cands = [join_rel(&scope, &ptr.to), ptr.to.clone()];
        if let Some(f) = cands.iter().find_map(|c| {
            files.iter().find(|f| &f.path == c || f.path.ends_with(&format!("/{}", ptr.to)) && f.scope == scope)
        }) {
            ptr.to = f.path.clone();
        }
    }
    let aider_configured =
        std::fs::read_to_string(root.join(".aider.conf.yml")).map(|s| s.contains("CONVENTIONS")).unwrap_or(false);
    let (agents, mut findings, mut unified) = analyze(&files, &pointers, aider_configured);
    findings.extend(crate::context_health::analyze(&root, &files, &pointers, &agents, idx));
    let (checks, suggested_checks) = crate::checks::suggest::annotate(&root, &mut files, &mut unified);
    Ok(RulesReport {
        root: root.display().to_string(),
        scanned_at: crate::sysdetect::now_ms(),
        duration_ms: start.elapsed().as_millis() as u64,
        files,
        agents,
        findings,
        pointers,
        unified,
        checks,
        suggested_checks,
    })
}

// ---------------------------------------------------------------------------------------------
// Analysis

/// Standing instruction files an agent reads at `scope`, following imports and pointers.
pub(crate) fn effective<'a>(
    files: &'a [RuleFile],
    pointers: &[Pointer],
    agent: &str,
    scope: &str,
) -> Vec<&'a RuleFile> {
    let in_scope = |f: &&RuleFile| f.scope == scope && !f.on_demand && !f.personal;
    let mut set: Vec<&RuleFile> =
        files.iter().filter(in_scope).filter(|f| f.agents.iter().any(|a| a == agent)).collect();
    if agent == "opencode" && !files.iter().any(|f| f.kind == "agents_md") {
        set = files.iter().filter(in_scope).filter(|f| f.kind == "claude_md").collect();
    }
    let mut i = 0;
    while i < set.len() {
        let from = set[i].path.clone();
        for p in pointers.iter().filter(|p| p.from == from) {
            if let Some(t) = files.iter().find(|f| f.path == p.to)
                && !set.iter().any(|f| f.path == t.path)
            {
                set.push(t);
            }
        }
        i += 1;
    }
    set
}

fn has_rule(set: &[&RuleFile], norm: &str) -> (bool, Option<RuleRef>) {
    let mut near: Option<RuleRef> = None;
    for f in set {
        for r in &f.rules {
            if r.norm == norm {
                return (true, None);
            }
            if near.is_none() && same_rule(&r.norm, norm) {
                near = Some(RuleRef { path: f.path.clone(), line: r.line, text: r.text.clone() });
            }
        }
    }
    (near.is_some(), near)
}

fn list(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} and {}", items[0], items[1]),
        n => format!("{}, and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

fn finding(kind: &str, severity: &str, scope: &str, title: String, detail: String) -> Finding {
    Finding {
        kind: kind.into(),
        severity: severity.into(),
        scope: scope.into(),
        title,
        detail,
        present_in: vec![],
        missing_for: vec![],
        missing_files: vec![],
        rules: vec![],
    }
}

fn analyze(
    files: &[RuleFile],
    pointers: &[Pointer],
    aider_configured: bool,
) -> (Vec<AgentCoverage>, Vec<Finding>, Vec<UnifiedRule>) {
    let mut findings = Vec::new();
    let mut unified: Vec<UnifiedRule> = Vec::new();
    let mut missing_count: HashMap<&str, usize> = HashMap::new();
    let scopes: BTreeSet<&str> =
        files.iter().filter(|f| !f.on_demand && !f.personal).map(|f| f.scope.as_str()).collect();

    for scope in scopes {
        let sets: Vec<(&str, Vec<&RuleFile>)> = AGENTS
            .iter()
            .map(|a| (a.0, effective(files, pointers, a.0, scope)))
            .filter(|(_, s)| !s.is_empty())
            .collect();
        let disp = if scope.is_empty() { "project root".to_string() } else { format!("{scope}/") };

        // Every distinct rule in this scope, near-duplicates merged.
        let mut seen: Vec<usize> = Vec::new(); // indexes into `unified` for this scope
        for f in files.iter().filter(|f| f.scope == scope && !f.on_demand && !f.personal) {
            for r in &f.rules {
                let rr = RuleRef { path: f.path.clone(), line: r.line, text: r.text.clone() };
                if let Some(&u) = seen.iter().find(|&&u| same_rule(&unified[u].norm, &r.norm)) {
                    if !unified[u].sources.iter().any(|s| s.path == rr.path && s.line == rr.line) {
                        unified[u].sources.push(rr);
                    }
                } else {
                    seen.push(unified.len());
                    unified.push(UnifiedRule {
                        text: r.text.clone(),
                        norm: r.norm.clone(),
                        scope: scope.to_string(),
                        sources: vec![rr],
                        agents: vec![],
                        missing_for: vec![],
                        enforced_by: vec![],
                    });
                }
            }
        }

        // Which agents get each rule; group the gaps by (where it is, which agents lack it).
        #[derive(Default)]
        struct Gap {
            /// The files of the agents that lack the rules.
            missing_files: BTreeSet<String>,
            rules: Vec<RuleRef>,
        }
        let mut gaps: BTreeMap<(Vec<String>, Vec<String>), Gap> = BTreeMap::new();
        let mut drift_seen: HashSet<(String, String)> = HashSet::new();
        for &u in &seen {
            let mut have = Vec::new();
            let mut lack = Vec::new();
            for (agent, set) in &sets {
                let exact = set.iter().any(|f| f.rules.iter().any(|r| r.norm == unified[u].norm));
                let (any, near) = if exact { (true, None) } else { has_rule(set, &unified[u].norm) };
                if any {
                    have.push(agent.to_string());
                } else {
                    lack.push(agent.to_string());
                }
                if let Some(n) = near {
                    let first = &unified[u].sources[0];
                    let key = if first.path < n.path {
                        (first.path.clone() + &first.text, n.path.clone() + &n.text)
                    } else {
                        (n.path.clone() + &n.text, first.path.clone() + &first.text)
                    };
                    if first.path != n.path && drift_seen.insert(key) {
                        let mut fd = finding(
                            "drift",
                            "info",
                            scope,
                            format!("Same rule, worded differently in {} and {}", first.path, n.path),
                            "Agents get slightly different instructions. Pick one wording so a change lands everywhere.".into(),
                        );
                        fd.present_in = vec![first.path.clone(), n.path.clone()];
                        fd.rules = vec![first.clone(), n];
                        findings.push(fd);
                    }
                }
            }
            unified[u].agents = have.clone();
            unified[u].missing_for = lack.clone();
            if !have.is_empty() && !lack.is_empty() {
                for a in &lack {
                    *missing_count.entry(AGENTS.iter().find(|x| x.0 == a).map(|x| x.0).unwrap_or("")).or_default() += 1;
                }
                let present: BTreeSet<String> = unified[u].sources.iter().map(|s| s.path.clone()).collect();
                let missing_files: BTreeSet<String> = sets
                    .iter()
                    .filter(|(a, _)| lack.iter().any(|l| l == a))
                    .flat_map(|(_, s)| s.iter().filter(|f| !f.is_pointer).map(|f| f.path.clone()))
                    .collect();
                let e = gaps.entry((present.into_iter().collect(), lack)).or_default();
                e.missing_files.extend(missing_files);
                e.rules.push(unified[u].sources[0].clone());
            }
        }
        for ((present, lack), Gap { missing_files, rules }) in gaps {
            let n = rules.len();
            let names: Vec<String> = lack.iter().map(|a| agent_name(a).to_string()).collect();
            let mf: Vec<String> = missing_files.into_iter().collect();
            let mut fd = finding(
                "missing",
                "warning",
                scope,
                format!(
                    "{n} rule{} in {} missing from {}",
                    if n == 1 { "" } else { "s" },
                    list(&present),
                    if mf.is_empty() { list(&names) } else { list(&mf) }
                ),
                format!(
                    "{} {} not get {}. ({})",
                    list(&names),
                    if lack.len() == 1 { "does" } else { "do" },
                    if n == 1 { "this rule" } else { "these rules" },
                    disp
                ),
            );
            fd.present_in = present;
            fd.missing_for = lack;
            fd.missing_files = mf;
            fd.rules = rules;
            findings.push(fd);
        }

        // Conflicts between files read by different agents, and duplicates within a file.
        let scoped: Vec<&RuleFile> = files.iter().filter(|f| f.scope == scope && !f.on_demand && !f.personal).collect();
        for (i, fa) in scoped.iter().enumerate() {
            for fb in &scoped[i..] {
                for (ia, ra) in fa.rules.iter().enumerate() {
                    for (ib, rb) in fb.rules.iter().enumerate() {
                        if fa.path == fb.path && ib <= ia {
                            continue;
                        }
                        let a = RuleRef { path: fa.path.clone(), line: ra.line, text: ra.text.clone() };
                        let b = RuleRef { path: fb.path.clone(), line: rb.line, text: rb.text.clone() };
                        if conflicts(&ra.norm, &rb.norm) {
                            let mut fd = finding(
                                "conflict",
                                "warning",
                                scope,
                                if fa.path == fb.path {
                                    format!("Contradicting rules in {}", fa.path)
                                } else {
                                    format!("{} and {} contradict each other", fa.path, fb.path)
                                },
                                "One file asks for what the other forbids. Agents reading both get mixed signals."
                                    .into(),
                            );
                            fd.present_in = vec![fa.path.clone(), fb.path.clone()];
                            fd.rules = vec![a, b];
                            findings.push(fd);
                        } else if fa.path == fb.path && (ra.norm == rb.norm || similarity(&ra.norm, &rb.norm) >= 0.9) {
                            let mut fd = finding(
                                "duplicate",
                                "info",
                                scope,
                                format!("Repeated rule in {}", fa.path),
                                "The same rule appears twice in one file.".into(),
                            );
                            fd.present_in = vec![fa.path.clone()];
                            fd.rules = vec![a, b];
                            findings.push(fd);
                        }
                    }
                }
            }
        }
    }

    for p in pointers {
        let (sev, detail) = match p.kind.as_str() {
            "symlink" => ("info", "Both names resolve to one file, so the agents stay in sync."),
            "import" => ("info", "The file pulls the other in with an @import, so its rules apply too."),
            _ => (
                "warning",
                "The file only points elsewhere. Agents that don't follow the pointer get no rules from it.",
            ),
        };
        let mut fd = finding("pointer", sev, "", format!("{} → {} ({})", p.from, p.to, p.kind), detail.into());
        fd.present_in = vec![p.from.clone(), p.to.clone()];
        findings.push(fd);
    }

    // Coverage per agent.
    let mut agents = Vec::new();
    for (id, name, reads) in AGENTS {
        let mut paths: Vec<String> =
            files.iter().filter(|f| f.agents.iter().any(|a| a == id)).map(|f| f.path.clone()).collect();
        let mut note = None;
        if *id == "opencode"
            && !files.iter().any(|f| f.kind == "agents_md")
            && files.iter().any(|f| f.kind == "claude_md")
        {
            paths.extend(files.iter().filter(|f| f.kind == "claude_md").map(|f| f.path.clone()));
            note = Some("No AGENTS.md, so opencode falls back to CLAUDE.md.".to_string());
        }
        if *id == "aider" && paths.iter().any(|p| p.ends_with("CONVENTIONS.md")) && !aider_configured {
            note = Some(
                "CONVENTIONS.md is only loaded with `read: CONVENTIONS.md` in .aider.conf.yml or --read.".to_string(),
            );
        }
        let mut norms: HashSet<&str> = HashSet::new();
        for scope in files.iter().map(|f| f.scope.as_str()).collect::<BTreeSet<_>>() {
            for f in effective(files, pointers, id, scope) {
                norms.extend(f.rules.iter().map(|r| r.norm.as_str()));
            }
        }
        let standing = files.iter().any(|f| paths.contains(&f.path) && !f.on_demand && !f.personal);
        agents.push(AgentCoverage {
            id: id.to_string(),
            name: name.to_string(),
            reads: reads.to_string(),
            files: paths,
            rules: norms.len(),
            missing: missing_count.get(id).copied().unwrap_or(0),
            has_instructions: standing,
            note,
        });
    }
    let covered = agents.iter().filter(|a| a.has_instructions).count();
    let uncovered: Vec<&AgentCoverage> = agents.iter().filter(|a| !a.has_instructions).collect();
    if covered > 0 && !uncovered.is_empty() {
        let names: Vec<String> = uncovered.iter().map(|a| a.name.clone()).collect();
        let mut fd = finding(
            "uncovered",
            "info",
            "",
            format!(
                "{} agent{} get no project instructions",
                uncovered.len(),
                if uncovered.len() == 1 { "" } else { "s" }
            ),
            format!("{} read none of the files in this project.", list(&names)),
        );
        fd.missing_for = uncovered.iter().map(|a| a.id.clone()).collect();
        findings.push(fd);
    }
    let rank = |f: &Finding| {
        (
            match f.kind.as_str() {
                "conflict" => 0,
                "missing" => 1,
                "drift" => 2,
                "pointer" => 3,
                "duplicate" => 4,
                _ => 5,
            },
            f.severity != "warning",
        )
    };
    findings.sort_by_key(|f| rank(f));
    (agents, findings, unified)
}

// ---------------------------------------------------------------------------------------------
// MCP configs

#[derive(Debug, Clone, Serialize)]
pub struct McpServer {
    pub name: String,
    pub agent: String,
    pub file: String,
    /// stdio | http | sse
    pub transport: String,
    /// Command line with secret-looking arguments redacted.
    pub command: Option<String>,
    /// URL without credentials or query values.
    pub url: Option<String>,
    /// Names of environment variables passed to the server. Values are never returned.
    pub env_keys: Vec<String>,
    /// Names of HTTP headers sent to the server. Values are never returned.
    pub header_keys: Vec<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpConfigFile {
    pub path: String,
    pub agents: Vec<String>,
    pub servers: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpRow {
    pub name: String,
    pub agents: Vec<String>,
    pub missing_for: Vec<String>,
    /// Distinct command/url definitions across agents (1 = consistent).
    pub variants: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpReport {
    pub root: String,
    pub scanned_at: u64,
    pub files: Vec<McpConfigFile>,
    pub agents_with_config: Vec<String>,
    pub servers: Vec<McpServer>,
    pub matrix: Vec<McpRow>,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Copy)]
enum McpFormat {
    /// `{ "mcpServers": { name: {...} } }` (Claude Code, Cursor, Gemini, Roo)
    McpServers,
    /// `{ "servers": { name: {...} } }` (VS Code / Copilot)
    VsCode,
    /// `{ "mcp": { name: {...} } }` (opencode)
    OpenCode,
    /// `[mcp_servers.name]` (Codex)
    CodexToml,
}

const MCP_FILES: &[(&str, &str, McpFormat)] = &[
    (".mcp.json", "claude", McpFormat::McpServers),
    (".cursor/mcp.json", "cursor", McpFormat::McpServers),
    (".vscode/mcp.json", "copilot", McpFormat::VsCode),
    (".gemini/settings.json", "gemini", McpFormat::McpServers),
    ("opencode.json", "opencode", McpFormat::OpenCode),
    ("opencode.jsonc", "opencode", McpFormat::OpenCode),
    (".codex/config.toml", "codex", McpFormat::CodexToml),
    (".roo/mcp.json", "roo", McpFormat::McpServers),
];

/// Remove // and /* */ comments and trailing commas (JSONC, as VS Code and opencode allow).
fn strip_jsonc(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i] as char;
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1] as char);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
        } else if c == '/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    // Byte-wise copy above is only safe for ASCII; fall back to the original for anything else.
    let out = if s.is_ascii() { out } else { s.to_string() };
    let mut res = String::with_capacity(out.len());
    let chars: Vec<char> = out.chars().collect();
    let mut in_str = false;
    let mut j = 0;
    while j < chars.len() {
        let c = chars[j];
        if in_str {
            res.push(c);
            if c == '\\' && j + 1 < chars.len() {
                res.push(chars[j + 1]);
                j += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            res.push(c);
        } else if c == ',' {
            let next = chars[j + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                res.push(c);
            }
        } else {
            res.push(c);
        }
        j += 1;
    }
    res
}

fn secretish_key(k: &str) -> bool {
    let k = k.to_lowercase();
    ["key", "token", "secret", "password", "passwd", "auth", "credential", "bearer"].iter().any(|s| k.contains(s))
}

/// A long opaque token (API keys, PATs) rather than a path, package name or flag.
fn looks_like_token(s: &str) -> bool {
    let known = ["sk-", "sk_", "ghp_", "gho_", "github_pat_", "xox", "glpat-", "AKIA", "AIza", "pk_", "rk_"];
    if known.iter().any(|p| s.starts_with(p)) && s.len() >= 12 {
        return true;
    }
    s.len() >= 24
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && s.chars().any(|c| c.is_ascii_digit())
        && s.chars().any(|c| c.is_ascii_alphabetic())
        && !s.starts_with('-')
}

const REDACTED: &str = "‹redacted›";

fn redact_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut prev_secret = false;
    for a in args {
        let r = if prev_secret && !a.starts_with('-') {
            REDACTED.to_string()
        } else if let Some((k, v)) = a.split_once('=') {
            if (secretish_key(k) && !v.is_empty()) || looks_like_token(v) {
                format!("{k}={REDACTED}")
            } else {
                a.clone()
            }
        } else if looks_like_token(a) {
            REDACTED.to_string()
        } else {
            a.clone()
        };
        prev_secret = a.starts_with('-') && !a.contains('=') && secretish_key(a);
        out.push(r);
    }
    out
}

/// Drop userinfo and query values from a URL.
fn redact_url(u: &str) -> String {
    let (base, query) = match u.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (u, None),
    };
    let base = match base.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, String::new()));
            let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
            format!("{scheme}://{host}{path}")
        }
        None => base.to_string(),
    };
    match query {
        Some(q) => {
            let keys: Vec<String> = q
                .split('&')
                .map(|kv| kv.split_once('=').map(|(k, _)| format!("{k}=…")).unwrap_or_else(|| kv.to_string()))
                .collect();
            format!("{base}?{}", keys.join("&"))
        }
        None => base,
    }
}

fn keys_of(v: Option<&Value>) -> Vec<String> {
    let mut k: Vec<String> = match v {
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    k.sort();
    k
}

fn server_from(name: &str, agent: &str, file: &str, v: &Value) -> McpServer {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    let mut cmd: Vec<String> = match v.get("command") {
        Some(Value::String(c)) => vec![c.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    if let Some(Value::Array(a)) = v.get("args") {
        cmd.extend(a.iter().filter_map(|x| x.as_str().map(String::from)));
    }
    let url = s("url").or_else(|| s("httpUrl")).or_else(|| s("serverUrl"));
    let ty = s("type").or_else(|| s("transport")).unwrap_or_default().to_lowercase();
    let transport = if ty == "sse"
        || (ty.is_empty() && url.as_deref().map(|u| u.trim_end_matches('/').ends_with("/sse")).unwrap_or(false))
    {
        "sse"
    } else if url.is_some() || matches!(ty.as_str(), "http" | "remote" | "streamable-http" | "streamablehttp") {
        "http"
    } else {
        "stdio"
    };
    let mut env_keys = keys_of(v.get("env").or_else(|| v.get("environment")));
    env_keys.extend(keys_of(v.get("env_vars")));
    if let Some(e) = s("bearer_token_env_var") {
        env_keys.push(e);
    }
    env_keys.sort();
    env_keys.dedup();
    let header_keys = keys_of(v.get("headers").or_else(|| v.get("http_headers")));
    let disabled = v.get("disabled").and_then(|x| x.as_bool()).unwrap_or(false)
        || v.get("enabled").and_then(|x| x.as_bool()) == Some(false);
    McpServer {
        name: name.to_string(),
        agent: agent.to_string(),
        file: file.to_string(),
        transport: transport.into(),
        command: (!cmd.is_empty()).then(|| redact_args(&cmd).join(" ")),
        url: url.map(|u| redact_url(&u)),
        env_keys,
        header_keys,
        disabled,
    }
}

fn parse_mcp(format: McpFormat, agent: &str, file: &str, text: &str) -> Result<Vec<McpServer>, String> {
    let root: Value = match format {
        McpFormat::CodexToml => {
            let t: toml::Table = toml::from_str(text).map_err(|e| format!("invalid TOML: {}", e.message()))?;
            serde_json::to_value(t).map_err(|e| e.to_string())?
        }
        _ => serde_json::from_str(&strip_jsonc(text)).map_err(|e| format!("invalid JSON: {e}"))?,
    };
    let key = match format {
        McpFormat::McpServers => "mcpServers",
        McpFormat::VsCode => "servers",
        McpFormat::OpenCode => "mcp",
        McpFormat::CodexToml => "mcp_servers",
    };
    let Some(map) = root.get(key).and_then(|v| v.as_object()) else { return Ok(vec![]) };
    Ok(map.iter().filter(|(_, v)| v.is_object()).map(|(name, v)| server_from(name, agent, file, v)).collect())
}

fn server_signature(s: &McpServer) -> String {
    format!("{}|{}|{}", s.transport, s.command.as_deref().unwrap_or(""), s.url.as_deref().unwrap_or(""))
}

pub fn scan_mcp(root: &Path) -> anyhow::Result<McpReport> {
    let root = root.canonicalize()?;
    let mut files = Vec::new();
    let mut servers: Vec<McpServer> = Vec::new();
    for (rel, agent, format) in MCP_FILES {
        let p = root.join(rel);
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        match parse_mcp(*format, agent, rel, &text) {
            Ok(s) => {
                files.push(McpConfigFile {
                    path: rel.to_string(),
                    agents: vec![agent.to_string()],
                    servers: s.len(),
                    error: None,
                });
                servers.extend(s);
            }
            Err(e) => files.push(McpConfigFile {
                path: rel.to_string(),
                agents: vec![agent.to_string()],
                servers: 0,
                error: Some(e),
            }),
        }
    }
    let agents_with_config: Vec<String> =
        AGENTS.iter().map(|a| a.0.to_string()).filter(|a| files.iter().any(|f| f.agents.contains(a))).collect();
    let mut by_name: BTreeMap<String, Vec<&McpServer>> = BTreeMap::new();
    for s in &servers {
        by_name.entry(s.name.clone()).or_default().push(s);
    }
    let mut matrix = Vec::new();
    let mut findings = Vec::new();
    for (name, list_) in &by_name {
        let agents: Vec<String> =
            agents_with_config.iter().filter(|a| list_.iter().any(|s| &s.agent == *a)).cloned().collect();
        let missing_for: Vec<String> = agents_with_config.iter().filter(|a| !agents.contains(a)).cloned().collect();
        let variants = list_.iter().map(|s| server_signature(s)).collect::<BTreeSet<_>>().len();
        if !missing_for.is_empty() {
            let names: Vec<String> = missing_for.iter().map(|a| agent_name(a).to_string()).collect();
            let present: Vec<String> = list_.iter().map(|s| s.file.clone()).collect();
            let mut fd = finding(
                "missing",
                "warning",
                "",
                format!("MCP server `{name}` is missing for {}", list(&names)),
                format!("Configured in {}, but not for every agent that has an MCP config.", list(&present)),
            );
            fd.present_in = present;
            fd.missing_for = missing_for.clone();
            fd.missing_files = MCP_FILES
                .iter()
                .filter(|f| missing_for.iter().any(|a| a == f.1) && files.iter().any(|x| x.path == f.0))
                .map(|f| f.0.to_string())
                .collect();
            findings.push(fd);
        }
        if variants > 1 {
            let mut fd = finding(
                "drift",
                "warning",
                "",
                format!("MCP server `{name}` is defined {variants} different ways"),
                "Agents start a different command or connect to a different URL under the same name.".into(),
            );
            fd.present_in = list_.iter().map(|s| s.file.clone()).collect();
            findings.push(fd);
        }
        matrix.push(McpRow { name: name.clone(), agents, missing_for, variants });
    }
    for f in files.iter().filter(|f| f.error.is_some()) {
        findings.push(finding(
            "config",
            "warning",
            "",
            format!("{} could not be read", f.path),
            f.error.clone().unwrap_or_default(),
        ));
    }
    Ok(McpReport {
        root: root.display().to_string(),
        scanned_at: crate::sysdetect::now_ms(),
        files,
        agents_with_config,
        servers,
        matrix,
        findings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ignores_case_punctuation_markdown_and_contractions() {
        assert_eq!(normalize("**Don't** use `unwrap()` in library code."), "do not use unwrap in library code");
        assert_eq!(normalize("Please run   cargo fmt!"), "run cargo fmt");
        assert_eq!(normalize("Do NOT use unwrap() in library code"), normalize("don’t use unwrap in library code"));
    }

    #[test]
    fn parse_extracts_bullets_numbered_and_imperatives_but_not_code_or_prose() {
        let md = "---\nglobs: src/**/*.ts\nalwaysApply: false\n---\n# Style\n\nThis project is a demo.\n- Use pnpm, not npm.\n1. Run tests before pushing\n* [ ] Keep PRs small\nNever commit secrets.\n```\n- not a rule\n```\n## Notes\nSome long prose paragraph that explains nothing in particular.\n";
        let p = parse(md);
        let texts: Vec<&str> = p.rules.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["Use pnpm, not npm.", "Run tests before pushing", "Keep PRs small", "Never commit secrets."]
        );
        assert_eq!(p.headings.len(), 2);
        assert_eq!(p.rules[0].section.as_deref(), Some("Style"));
        assert_eq!(p.applies_to.as_deref(), Some("src/**/*.ts"));
        assert_eq!(p.always_apply, Some(false));
    }

    #[test]
    fn similarity_and_conflicts() {
        let a = normalize("Use pnpm for installing packages");
        let b = normalize("Use pnpm for installing all packages.");
        assert!(similarity(&a, &b) >= NEAR);
        assert!(similarity(&a, &normalize("Write tests first")) < 0.3);
        assert!(conflicts(
            &normalize("Always use semicolons in TypeScript"),
            &normalize("Never use semicolons in TypeScript")
        ));
        assert!(!conflicts(&normalize("Never use semicolons"), &normalize("Never use semicolons")));
    }

    #[test]
    fn classify_known_files() {
        let k = |p: &str| classify(p).map(|(k, s)| (k.id(), s));
        assert_eq!(k("CLAUDE.md"), Some(("claude_md", "".into())));
        assert_eq!(k("web/CLAUDE.md"), Some(("claude_md", "web".into())));
        assert_eq!(k("web/AGENTS.md"), Some(("agents_md", "web".into())));
        assert_eq!(k(".cursor/rules/style.mdc"), Some(("cursor_rule", "".into())));
        assert_eq!(k("pkg/.cursor/rules/a/b.md"), Some(("cursor_rule", "pkg".into())));
        assert_eq!(k(".github/copilot-instructions.md"), Some(("copilot_instructions", "".into())));
        assert_eq!(k(".github/instructions/ts.instructions.md"), Some(("copilot_path_instructions", "".into())));
        assert_eq!(k(".github/instructions/readme.md"), None);
        assert_eq!(k(".clinerules"), Some(("clinerules", "".into())));
        assert_eq!(k(".clinerules/01-style.md"), Some(("clinerules", "".into())));
        assert_eq!(k(".roo/rules-code/a.md"), Some(("roo_rule", "".into())));
        assert_eq!(k(".claude/skills/deploy/SKILL.md"), Some(("claude_skill", "".into())));
        assert_eq!(k(".claude/commands/review.md"), Some(("claude_command", "".into())));
        assert_eq!(k(".junie/guidelines.md"), Some(("junie_guidelines", "".into())));
        assert_eq!(k("README.md"), None);
        assert_eq!(k("src/main.rs"), None);
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gm-rules-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn scan_finds_gaps_between_agents_and_pointers() {
        let d = tmp("scan");
        std::fs::write(d.join("CLAUDE.md"), "# Rules\n- Use pnpm, not npm\n- Run cargo fmt before committing\n- Never commit secrets\n- Always use semicolons in TypeScript\n").unwrap();
        std::fs::write(d.join("AGENTS.md"), "# Rules\n- Use pnpm, not npm\n- Run `cargo fmt` before every commit\n- Never use semicolons in TypeScript\n").unwrap();
        std::fs::write(d.join("GEMINI.md"), "See AGENTS.md for instructions.\n").unwrap();
        std::fs::create_dir_all(d.join("node_modules/x")).unwrap();
        std::fs::write(d.join("node_modules/x/CLAUDE.md"), "- ignored\n").unwrap();
        let r = scan(&d).unwrap();
        let paths: Vec<&str> = r.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["AGENTS.md", "CLAUDE.md", "GEMINI.md"]);
        let missing = r
            .findings
            .iter()
            .find(|f| f.kind == "missing" && f.present_in == vec!["CLAUDE.md".to_string()])
            .expect("missing finding");
        assert!(missing.rules.iter().any(|x| x.text == "Never commit secrets"));
        assert!(missing.missing_for.contains(&"codex".to_string()));
        assert!(missing.missing_files.contains(&"AGENTS.md".to_string()));
        assert!(r.findings.iter().any(|f| f.kind == "conflict"));
        assert!(r.findings.iter().any(|f| f.kind == "drift"));
        let gemini = r.files.iter().find(|f| f.path == "GEMINI.md").unwrap();
        assert!(gemini.is_pointer);
        assert!(r.pointers.iter().any(|p| p.from == "GEMINI.md" && p.to == "AGENTS.md" && p.kind == "reference"));
        // Gemini follows the pointer, so it gets the AGENTS.md rules.
        let g = r.agents.iter().find(|a| a.id == "gemini").unwrap();
        assert!(g.rules >= 3);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.join("CLAUDE.md"), d.join("CONVENTIONS.md")).unwrap();
            let r = scan(&d).unwrap();
            let f = r.files.iter().find(|f| f.path == "CONVENTIONS.md").unwrap();
            assert_eq!(f.symlink_to.as_deref(), Some("CLAUDE.md"));
            assert!(r.pointers.iter().any(|p| p.kind == "symlink" && p.from == "CONVENTIONS.md"));
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn mcp_parsing_never_returns_secret_values() {
        let secret = "sk-live-SUPERSECRET-123456789";
        let claude = format!(
            r#"{{ "mcpServers": {{
                "github": {{ "command": "npx", "args": ["-y", "@modelcontextprotocol/server-github", "--token", "{secret}"], "env": {{ "GITHUB_TOKEN": "{secret}" }} }},
                "linear": {{ "type": "http", "url": "https://user:{secret}@mcp.linear.app/sse?api_key={secret}", "headers": {{ "Authorization": "Bearer {secret}" }} }}
            }} }}"#
        );
        let s = parse_mcp(McpFormat::McpServers, "claude", ".mcp.json", &claude).unwrap();
        let out = serde_json::to_string(&s).unwrap();
        assert!(!out.contains("SUPERSECRET"), "secret leaked: {out}");
        let gh = s.iter().find(|x| x.name == "github").unwrap();
        assert_eq!(gh.transport, "stdio");
        assert_eq!(gh.env_keys, vec!["GITHUB_TOKEN"]);
        assert!(gh.command.as_deref().unwrap().starts_with("npx -y @modelcontextprotocol/server-github --token"));
        let lin = s.iter().find(|x| x.name == "linear").unwrap();
        assert_eq!(lin.transport, "http");
        assert_eq!(lin.header_keys, vec!["Authorization"]);
        assert_eq!(lin.url.as_deref(), Some("https://mcp.linear.app/sse?api_key=…"));

        let vscode = format!(
            "{{\n // comment\n \"servers\": {{ \"github\": {{ \"type\": \"stdio\", \"command\": \"npx\", \"env\": {{ \"API_KEY\": \"{secret}\" }}, }}, }}\n}}"
        );
        let v = parse_mcp(McpFormat::VsCode, "copilot", ".vscode/mcp.json", &vscode).unwrap();
        assert_eq!(v.len(), 1);
        assert!(!serde_json::to_string(&v).unwrap().contains("SUPERSECRET"));

        let codex = format!(
            "model = \"o3\"\n[mcp_servers.github]\ncommand = \"npx\"\nargs = [\"-y\", \"server-github\"]\nenv = {{ GITHUB_TOKEN = \"{secret}\" }}\n"
        );
        let c = parse_mcp(McpFormat::CodexToml, "codex", ".codex/config.toml", &codex).unwrap();
        assert_eq!(c[0].env_keys, vec!["GITHUB_TOKEN"]);
        assert!(!serde_json::to_string(&c).unwrap().contains("SUPERSECRET"));

        let oc = format!(
            r#"{{ "mcp": {{ "db": {{ "type": "local", "command": ["bunx", "db-mcp"], "environment": {{ "DB_PASSWORD": "{secret}" }}, "enabled": false }} }} }}"#
        );
        let o = parse_mcp(McpFormat::OpenCode, "opencode", "opencode.json", &oc).unwrap();
        assert_eq!(o[0].command.as_deref(), Some("bunx db-mcp"));
        assert!(o[0].disabled);
        assert!(!serde_json::to_string(&o).unwrap().contains("SUPERSECRET"));
    }

    #[test]
    fn scan_mcp_reports_servers_missing_for_some_agents() {
        let d = tmp("mcp");
        std::fs::write(d.join(".mcp.json"), r#"{"mcpServers":{"github":{"command":"npx","args":["gh-mcp"],"env":{"T":"secret-value-1"}},"sentry":{"url":"https://mcp.sentry.dev/mcp"}}}"#).unwrap();
        std::fs::create_dir_all(d.join(".cursor")).unwrap();
        std::fs::write(
            d.join(".cursor/mcp.json"),
            r#"{"mcpServers":{"github":{"command":"npx","args":["gh-mcp@2"]}}}"#,
        )
        .unwrap();
        let r = scan_mcp(&d).unwrap();
        assert_eq!(r.agents_with_config, vec!["claude", "cursor"]);
        let sentry = r.matrix.iter().find(|m| m.name == "sentry").unwrap();
        assert_eq!(sentry.missing_for, vec!["cursor"]);
        let gh = r.matrix.iter().find(|m| m.name == "github").unwrap();
        assert_eq!(gh.variants, 2);
        assert!(!serde_json::to_string(&r).unwrap().contains("secret-value-1"));
        std::fs::remove_dir_all(&d).ok();
    }
}
