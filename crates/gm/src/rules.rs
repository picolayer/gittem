//! Agent instructions and MCP configs in a project.
//!
//! Every coding agent reads its own files (CLAUDE.md, AGENTS.md, .cursor/rules, ...). This module
//! finds them, extracts the individual rules, and reports where agents disagree: rules some agents
//! get and others don't, rules worded differently, conflicting rules, files that only point to
//! another file. It also reads the project's MCP server configs for each agent.
//!
//! MCP configs often carry secrets in `env` and `headers`. Only their names are ever returned.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;

use crate::index::skip_dir;
use crate::paths;

mod analysis;
mod mcp_config;
mod parse;
mod readers;
mod scoped;
mod terms;

use analysis::analyze;
pub(crate) use analysis::effective;
pub use mcp_config::scan_mcp;
use parse::{INSTRUCTION_NAMES, imports, join_rel, parse};
pub use parse::{normalize, same_rule, similarity};
use readers::{AGENTS, agent_name};
pub(crate) use scoped::front_matter;
pub use scoped::{applying_to, warm as warm_scoped};

const MAX_FILES: usize = 400;
const MAX_CONTENT: usize = 64 * 1024;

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
    ClaudeRule,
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
            Kind::ClaudeRule => "claude_rule",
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
            Kind::ClaudeRule => "Claude rule",
            Kind::ClaudeCommand => "Claude command",
            Kind::ClaudeSkill => "Claude skill",
        }
    }
    fn readers(self) -> &'static [&'static str] {
        match self {
            Kind::ClaudeMd | Kind::ClaudeLocal | Kind::ClaudeRule | Kind::ClaudeCommand | Kind::ClaudeSkill => {
                &["claude"]
            }
            // And Claude Code, where no CLAUDE.md hides it: see `hides_agents_md`.
            Kind::AgentsMd => &["codex", "cursor", "copilot", "windsurf", "cline", "junie", "roo", "opencode"],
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
    /// The front matter settings this kind's agent reads to load a file only for some paths.
    fn path_keys(self) -> &'static [&'static str] {
        match self {
            Kind::ClaudeRule => &["paths"],
            Kind::CursorRule | Kind::WindsurfRule | Kind::Continue => &["globs"],
            Kind::CopilotPath => &["applyTo"],
            Kind::Cline => &["paths"],
            _ => &[],
        }
    }
    /// The globs a file of this kind is limited to; none when it loads in every session.
    fn globs(self, content: &str) -> Vec<String> {
        match self.path_keys() {
            [] => vec![],
            // Claude Code reads the front matter as YAML; the others' own examples aren't valid
            // YAML (`globs: **/*.ts`).
            keys => scoped::globs(content, keys, self != Kind::ClaudeRule),
        }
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
            ".windsurf" | ".devin" if rest.len() >= 2 && rest[0] == "rules" && text_ext(name) => Kind::WindsurfRule,
            ".clinerules" if !rest.is_empty() && text_ext(name) => Kind::Cline,
            ".continue" if rest.len() >= 2 && rest[0] == "rules" && text_ext(name) => Kind::Continue,
            ".junie" if rest == ["guidelines.md"] || rest == ["AGENTS.md"] => Kind::Junie,
            ".roo" if rest.len() >= 2 && rest[0].starts_with("rules") && text_ext(name) => Kind::Roo,
            ".claude" if rest == ["CLAUDE.md"] => Kind::ClaudeMd,
            ".claude" if rest.len() >= 2 && rest[0] == "rules" && name.ends_with(".md") => Kind::ClaudeRule,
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

/// Whether the instruction file at this path, with this content, loads only for some paths.
pub(crate) fn path_scoped(rel: &str, content: &str) -> bool {
    classify(rel).is_some_and(|(k, _)| !k.globs(content).is_empty())
}

/// How an agent limits one of its rule files to paths.
pub(crate) struct PathSetting {
    pub agent: &'static str,
    pub keys: &'static [&'static str],
    /// Whether front matter that isn't valid YAML is ignored whole.
    pub strict: bool,
}

/// The setting that limits the rule file at this path to some files; none for a kind without one.
pub(crate) fn path_setting(rel: &str) -> Option<PathSetting> {
    let (k, _) = classify(rel)?;
    let keys = k.path_keys();
    (!keys.is_empty()).then(|| PathSetting { agent: agent_name(k.readers()[0]), keys, strict: k == Kind::ClaudeRule })
}

/// The globs the instruction file at this path, with this content, is limited to.
pub(crate) fn path_globs(rel: &str, content: &str) -> Vec<String> {
    classify(rel).map(|(k, _)| k.globs(content)).unwrap_or_default()
}

/// Whether Claude Code reads this file instead of an AGENTS.md in `scope`: a CLAUDE.md or
/// CLAUDE.local.md there or in a folder above.
pub(crate) fn hides_agents_md(f: &RuleFile, scope: &str) -> bool {
    matches!(f.kind.as_str(), "claude_md" | "claude_local_md")
        && (f.scope.is_empty() || f.scope == scope || scope.starts_with(&format!("{}/", f.scope)))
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
    /// Front matter: the globs the rule is limited to.
    pub applies_to: Option<String>,
    /// Loaded only when the agent works on a matching file, not in every session.
    pub path_scoped: bool,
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
    /// missing | drift | conflict | duplicate | pointer | uncovered | config | stale | inconsistent | bloat | silent | hooks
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
    /// The documentation `reads` is from, and when it was checked.
    pub source: String,
    pub checked: String,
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
// Scan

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
                let rel = paths::rel(root, &local);
                let link = local.symlink_metadata().map(|m| m.file_type().is_symlink()).unwrap_or(false);
                found.entry(rel).or_insert((local, link));
            }
            continue;
        }
        let is_file = ft.map(|t| t.is_file()).unwrap_or(false) || (is_link && path.is_file());
        if !is_file {
            continue;
        }
        let rel = paths::rel(root, path);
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
                .map(|t| if t.starts_with(&root) { paths::rel(&root, &t) } else { t.display().to_string() })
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
        let globs = kind.globs(&content);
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
            path_scoped: !globs.is_empty(),
            applies_to: if globs.is_empty() { p.applies_to } else { Some(globs.join(", ")) },
            always_apply: p.always_apply,
            description: p.description,
            content: (content.len() <= MAX_CONTENT).then_some(content),
        });
    }
    let read_by_claude: Vec<bool> =
        files.iter().map(|f| f.kind == "agents_md" && !files.iter().any(|g| hides_agents_md(g, &f.scope))).collect();
    for (f, _) in files.iter_mut().zip(read_by_claude).filter(|(_, read)| *read) {
        f.agents.insert(0, "claude".into());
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
    findings.extend(crate::commit_hooks::findings(&root));
    let (checks, mut suggested_checks) = crate::checks::suggest::annotate(&root, &mut files, &mut unified);
    // In the hub, with the index; a command answers without waiting for it.
    if idx.is_some() && !suggested_checks.is_empty() {
        crate::checks::suggest::measure(&root, &mut suggested_checks);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(k(".claude/rules/db.md"), Some(("claude_rule", "".into())));
        assert_eq!(k("web/.claude/rules/ui/forms.md"), Some(("claude_rule", "web".into())));
        assert_eq!(k(".claude/rules/notes.txt"), None);
        assert_eq!(k(".claude/CLAUDE.md"), Some(("claude_md", "".into())));
        assert_eq!(k(".claude/commands/review.md"), Some(("claude_command", "".into())));
        assert_eq!(k(".junie/guidelines.md"), Some(("junie_guidelines", "".into())));
        assert_eq!(k("README.md"), None);
        assert_eq!(k("src/main.rs"), None);
    }

    #[test]
    fn a_rule_worded_differently_is_not_missing() {
        let d = tmp("reworded");
        std::fs::write(
            d.join("CLAUDE.md"),
            "# Rules\n- Write commit subjects in the imperative mood\n- Use uv for Python, never pip\n- Never edit applied migrations\n",
        )
        .unwrap();
        std::fs::write(
            d.join("AGENTS.md"),
            "# Rules\n- Commit messages: imperative, under 72 characters (\"Add X\", not \"Added X\")\n- Run Python tools through `uv run`\n- Keep functions short\n",
        )
        .unwrap();
        let r = scan(&d).unwrap();
        let missing: Vec<&str> = r
            .findings
            .iter()
            .filter(|f| f.kind == "missing" && f.present_in == vec!["CLAUDE.md".to_string()])
            .flat_map(|f| f.rules.iter().map(|x| x.text.as_str()))
            .collect();
        assert_eq!(missing, vec!["Never edit applied migrations"]);
        assert!(r.findings.iter().any(|f| f.kind == "drift" && f.rules.iter().any(|x| x.text.contains("uv run"))));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn claude_rules_are_read_and_say_which_paths_they_load_for() {
        let d = tmp("claude-rules");
        let rules = d.join(".claude/rules");
        std::fs::create_dir_all(&rules).unwrap();
        std::fs::write(rules.join("style.md"), "# Style\n- Use pnpm, not npm\n").unwrap();
        std::fs::write(
            rules.join("orders.md"),
            "---\npaths:\n  - \"orders/**/*.py\"\n  - lib/tax.py\n---\n- Keep totals in cents\n",
        )
        .unwrap();
        // Claude Code reads `paths`, not Cursor's `globs`: this one loads in every session.
        std::fs::write(rules.join("web.md"), "---\nglobs: web/*.ts\n---\n- Use the design tokens\n").unwrap();
        std::fs::create_dir_all(d.join(".cursor/rules")).unwrap();
        std::fs::write(d.join(".cursor/rules/ts.mdc"), "---\nglobs: **/*.ts\nalwaysApply: false\n---\n- No any\n")
            .unwrap();
        let r = scan(&d).unwrap();
        let file = |p: &str| r.files.iter().find(|f| f.path == p).unwrap_or_else(|| panic!("{p}"));
        assert!(!file(".claude/rules/style.md").path_scoped);
        assert!(!file(".claude/rules/web.md").path_scoped);
        assert_eq!(file(".claude/rules/orders.md").applies_to.as_deref(), Some("orders/**/*.py, lib/tax.py"));
        assert!(file(".claude/rules/orders.md").path_scoped);
        assert!(file(".cursor/rules/ts.mdc").path_scoped);
        let claude = r.agents.iter().find(|a| a.id == "claude").unwrap();
        assert!(claude.has_instructions);
        assert_eq!((claude.files.len(), claude.rules), (3, 3));
        std::fs::remove_dir_all(&d).ok();
    }

    pub(super) fn tmp(name: &str) -> PathBuf {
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
}
