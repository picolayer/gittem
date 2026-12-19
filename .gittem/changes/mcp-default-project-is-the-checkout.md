---
type: fixed
scope: mcp
---
MCP tools called without `project` answer for the repository the agent works in: the hub project that holds its checkout (or the main checkout of its worktree). Before, they answered for the hub's default project, which could be another repository. When no hub project holds the checkout, the answer says it came from the hub's default project. `gm mcp --repo PATH` names the repository, and clients that share their MCP roots get the same without it.
