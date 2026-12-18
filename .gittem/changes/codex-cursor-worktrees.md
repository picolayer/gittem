---
type: added
scope: worktrees
---
`gm worktree integrate codex` puts gittem's setup and teardown first in the Codex app's `.codex/environments/environment.toml`, editing only those scripts. `gm worktree integrate cursor` (or `grok`) puts gittem's setup first in `.cursor/worktrees.json`, which Grok Build, formerly Cursor, reads. The hub stops the local services of a worktree whose folder was deleted with no teardown run, as Grok Build does.
