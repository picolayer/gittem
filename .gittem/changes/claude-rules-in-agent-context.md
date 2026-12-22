---
type: fixed
scope: rules
---
Agent context reads Claude Code's rule files (`.claude/rules/**/*.md`) and `.claude/CLAUDE.md`: they are listed, scored and counted in coverage. Rules limited to some paths, Claude's, Cursor's or Copilot's, no longer count as loaded in every session, and Cursor rules with globs such as `**/*.ts` are matched to the files they cover. A repository with thousands of rules is compared in a moment.
