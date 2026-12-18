---
type: added
scope: worktrees
---
`setup_new: true` in `.gittem/worktrees.yaml` makes the hub set up worktrees that other tools make (`git worktree add`, editors, agent apps) about 10 seconds after they appear, with no hook in the tool. Only the setting committed on the remote's default branch counts. Worktrees gittem made, or that a tool's own script set up, are left alone. `gm worktree setup` now takes a per-worktree lock, so it and the hub never set up the same worktree at once.
