---
type: added
scope: extensions
---
Plug a tool of your team's into gittem: put a program that speaks MCP and a `gittem-extension.yaml` in `.gittem/extensions/`, and agents have its tools through `gm mcp`, you with `gm ext run`, and the Extensions page shows them. A hook in the manifest calls a tool when a worktree, pull request, CI run or job changes. `gm ext new` makes one to start from, in Python or TypeScript. Nothing runs until you trust it with `gm ext trust`, a change asks again, and `gm ext log` lists every call. `examples/extensions/` has one for a REST API. Extensions aren't sandboxed yet, and gittem says which permissions it enforces.
