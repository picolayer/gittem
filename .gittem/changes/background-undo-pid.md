---
type: fixed
scope: effects
---
The undo for a process an agent left in the background is `kill` with its pid, not a `pkill -f` that also stops the same command in other worktrees. An entry closes when its own process ends, whatever else runs the same command.
