---
type: added
scope: context
---
Before a file is read or edited, agents are pointed at the repository's own rule files for that path, whichever agent they were written for: `.claude/rules/*.md` whose `paths:` match, Cursor rules whose `globs:` match, Copilot instructions whose `applyTo:` matches, and the `CLAUDE.md`, `AGENTS.md` and `GEMINI.md` of the folders holding the file. Each comes once per session with what it's about and its first rules, the most specific first. `context: agent_rules: false` in `.gittem/project.yaml` turns this off.
