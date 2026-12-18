---
type: added
scope: context
---
Context hooks for Codex and Gemini CLI: `gm context install codex` (`~/.codex/hooks.json`) and `gm context install gemini` (`~/.gemini/settings.json`), or the repository's files with `--project`. `gm context hook --agent codex|gemini` answers in each agent's format. Codex's shell reads of one file count as reads, and each file a patch changes gets its edit moment. For Gemini CLI, what comes before a tool is delivered with its result, and an edit to a generated file is still refused before it happens.
