---
type: added
scope: context
---
The Agent context page and `agent_rules` report setup that has silently stopped working: rules limited to paths no file has, settings an agent ignores (`globs:` in `.claude/rules`), an `AGENTS.md` that a `CLAUDE.md` hides from Claude Code, and commit hooks that don't run, each with the fix. A session is told at its start when commit hooks don't run, and `gm worktree rm` says when a hook ran from the worktree it removes.
