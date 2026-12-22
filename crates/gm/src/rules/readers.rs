//! What each coding agent reads, in one place. It changes between their versions, so each entry
//! names the page it was read from and when: check that page before changing one, and update the
//! date.

/// An agent gittem knows about.
pub struct Agent {
    pub id: &'static str,
    pub name: &'static str,
    /// The files it reads, for people.
    pub reads: &'static str,
    /// The documentation that says so.
    pub source: &'static str,
    /// When that page was last checked.
    pub checked: &'static str,
}

const fn agent(
    id: &'static str,
    name: &'static str,
    reads: &'static str,
    source: &'static str,
    checked: &'static str,
) -> Agent {
    Agent { id, name, reads, source, checked }
}

pub const AGENTS: &[Agent] = &[
    agent(
        "claude",
        "Claude Code",
        "CLAUDE.md (any dir), CLAUDE.local.md, .claude/rules, .claude/commands, .claude/skills; AGENTS.md when no CLAUDE.md is in its folder or above",
        "https://code.claude.com/docs/en/memory",
        "2026-12-22",
    ),
    agent(
        "codex",
        "Codex",
        "AGENTS.md (any dir)",
        "https://developers.openai.com/codex/guides/agents-md",
        "2026-12-22",
    ),
    agent(
        "cursor",
        "Cursor",
        ".cursor/rules/*.mdc, .cursorrules, AGENTS.md",
        "https://cursor.com/docs/rules",
        "2026-12-22",
    ),
    agent(
        "copilot",
        "GitHub Copilot",
        ".github/copilot-instructions.md, .github/instructions/*.instructions.md, AGENTS.md",
        "https://docs.github.com/en/copilot/how-tos/configure-custom-instructions/add-repository-instructions",
        "2026-12-22",
    ),
    agent(
        "gemini",
        "Gemini CLI",
        "GEMINI.md (any dir)",
        "https://github.com/google-gemini/gemini-cli/blob/main/docs/cli/gemini-md.md",
        "2026-12-22",
    ),
    agent(
        "windsurf",
        "Windsurf",
        ".devin/rules/*, .windsurf/rules/*, .windsurfrules, AGENTS.md",
        "https://docs.windsurf.com/windsurf/cascade/memories",
        "2026-12-22",
    ),
    agent(
        "cline",
        "Cline",
        ".clinerules (file or dir), AGENTS.md",
        "https://docs.cline.bot/customization/cline-rules",
        "2026-12-22",
    ),
    agent(
        "continue",
        "Continue",
        ".continue/rules/*",
        "https://docs.continue.dev/customize/deep-dives/rules",
        "2026-12-22",
    ),
    agent(
        "junie",
        "Junie",
        ".junie/AGENTS.md, .junie/guidelines.md, AGENTS.md",
        "https://junie.jetbrains.com/docs/guidelines-and-memory.html",
        "2026-12-22",
    ),
    agent(
        "roo",
        "Roo Code",
        ".roo/rules*/, .roorules, AGENTS.md",
        "https://docs.roocode.com/features/custom-instructions",
        "2026-12-22",
    ),
    agent(
        "aider",
        "Aider",
        "CONVENTIONS.md (with `read:` in .aider.conf.yml)",
        "https://aider.chat/docs/usage/conventions.html",
        "2026-12-22",
    ),
    agent(
        "opencode",
        "opencode",
        "AGENTS.md (any dir), CLAUDE.md in a folder without one",
        "https://opencode.ai/docs/rules",
        "2026-12-22",
    ),
];

pub(super) fn agent_name(id: &str) -> &'static str {
    AGENTS.iter().find(|a| a.id == id).map_or("agent", |a| a.name)
}
