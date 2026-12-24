---
type: fixed
scope: worktrees
---
`gm worktree rm docs` removes the worktree or branch called `docs`, not the worktree you're in when that has a `docs` folder. A folder inside a worktree no longer stands for the whole one (`.` still does), and a name that fits two worktrees removes neither.
