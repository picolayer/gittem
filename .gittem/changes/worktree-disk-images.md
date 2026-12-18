---
type: changed
scope: worktrees
---
On macOS, in a repository of 10,000 files or more, the template and every worktree live on APFS disk images. A new worktree is a copy of the template's image file, mounted at the worktree's path, so making one takes about the same time however many files it has, spare or not. It used to grow with the number of files: 15 seconds on next.js without a spare, about a second now. A worktree on its own volume also takes less disk. `gm worktree mount` mounts worktrees again after a restart, and the hub does it when it starts. Smaller repositories keep plain folders, which copy faster than an image mounts. `store: image` or `store: dir` in `.gittem/worktrees.yaml`, or `GITTEM_WORKTREE_STORE`, picks one whatever the size. An existing template moves into a disk image at its next rebuild.

A new branch that starts at the template's commit now only moves `HEAD` instead of running a full checkout; a post-checkout hook still runs. The template's index is refreshed after its setup steps, so the first `git status` in a new worktree no longer hashes again the files those steps touched.
