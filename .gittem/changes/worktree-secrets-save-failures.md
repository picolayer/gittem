---
type: fixed
scope: worktree
---
`gm worktree` and `gm secrets` warn when they can't save a record. Before, a worktree's metadata or port slot, a line of the secrets audit log, or the secrets folder's owner-only permissions could fail to be written or set, and nothing said so.
