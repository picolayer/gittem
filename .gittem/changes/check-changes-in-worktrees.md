---
type: fixed
scope: mcp
---
`check_changes` and `detect_changes` answer for the agent's own worktree. They checked the hub's main checkout instead, so an agent in a linked worktree could be told its change passed when the checks never saw it. `GET /api/checks` and `GET /api/code/changes` take `cwd` to do the same.
