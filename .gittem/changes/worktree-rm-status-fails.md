---
type: fixed
scope: worktrees
---
`gm worktree rm` refuses a worktree where `git status` fails, as it does one with uncommitted changes, instead of removing it as if it had none.
