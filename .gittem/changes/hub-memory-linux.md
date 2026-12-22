---
type: fixed
scope: hub
---
The hub no longer grows for hours on Linux: it returns freed memory to the system (one hub held 24 GB, of which it used 2). When the base branch moves, it traces only the worktrees a `base_moved` watch asks about, instead of up to 16 that nobody was waiting on.
