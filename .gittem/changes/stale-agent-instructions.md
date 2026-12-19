---
type: added
scope: context
---
An agent is told at the start of a session when the agent instructions on its base branch differ from the ones it loaded: `CLAUDE.md`, `AGENTS.md`, `.claude/rules` and the like, removed and added files first, with how to read the current ones. `gm base` shows the same, and advises a rebase when they changed. `branches: instructions:` in `.gittem/project.yaml` changes which files count.
