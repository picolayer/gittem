---
type: fixed
scope: worktrees
---
In big repositories, making a worktree no longer stalls file operations elsewhere on the disk, and the first `git status` in a new worktree is fast again (it took 10 seconds or more on a 300,000-file JavaScript monorepo). A `new` that comes while the spare copy is being made waits for it instead of copying a second time, and an outdated spare is deleted in the background. The next spare copy starts two seconds after `new` returns, so it doesn't compete with the first commands in the worktree you just took. A `new` that needs it sooner starts it at once.
