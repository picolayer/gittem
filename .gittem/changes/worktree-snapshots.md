---
type: added
scope: worktrees
---
Uncommitted work survives an agent's `git reset --hard`, `git checkout -- .`, `git clean`, `git stash drop` or `rm -r`. gittem takes a snapshot before the command and at the end of each turn, and tells the agent what was lost and how to get it back. `gm worktree snapshots` lists them, `gm worktree back ID` puts back the files, the index and the branch (`--file` for one file), and going back can be undone. They are on each row of the Worktrees page too.
