---
type: added
scope: worktrees
---
Worktrees ready in about a second. `gm worktree new BRANCH` copies a hidden template with packages already installed (copy-on-write on APFS, Btrfs and XFS) and reruns only the setup steps whose inputs differ. Setup steps are detected from lockfiles or declared in `.gittem/worktrees.yaml`, and the hub keeps the template current as the default branch moves. Each worktree gets ports of its own for its services. `gm worktree remove` runs teardown and keeps the worktree restorable for 3 days, branch included, and `gm worktree clean` removes landed work. The **Worktrees** page and the `worktrees` MCP tool do the same, and `gm worktree integrate` makes Claude Code, Codex, Grok Build, T3 Code, Orca and Conductor use it.
