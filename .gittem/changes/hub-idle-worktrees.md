---
type: changed
scope: hub
---
The hub uses far less processor time with many worktrees. It asks git about a worktree only after something in it changed, and then only about the changed files. On Linux it no longer reacts to files being opened. While nobody uses the hub, it leaves conflicts and pull requests until the next question, which brings them up to date first.
