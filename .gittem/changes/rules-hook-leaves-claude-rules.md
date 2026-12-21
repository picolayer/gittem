---
type: fixed
scope: context
---
The read and edit hooks no longer repeat rule files Claude Code or Gemini CLI loads on its own for that file: path-scoped `.claude/rules` and a folder's `CLAUDE.md` for Claude Code, a folder's `GEMINI.md` for Gemini CLI. Other agents still get them.
