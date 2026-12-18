---
type: changed
scope: agents
---
`gm mcp` lists six tools by default instead of all 42: `explore`, `read_symbol`, `find_references`, `check_changes`, `notes`, and a new `gittem` tool. The `gittem` tool runs any other tool by name, and its description lists them in a line each. The tool list an agent reads up front drops from about 8,700 tokens to 1,800. `--tools all` (or `GITTEM_MCP_TOOLS=all`) lists every tool as before, and `--tools default,worktrees` adds to the default set. Every tool still answers when called by its own name.
