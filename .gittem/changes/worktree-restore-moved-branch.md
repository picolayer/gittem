---
type: fixed
scope: worktrees
---
`gm worktree restore` says when the branch has moved since the worktree was removed, and no longer shows the newer commits as staged for removal. Without uncommitted changes the worktree comes back at the branch's new commit; with them, at the old commit without a branch, with the commands to bring them over.
