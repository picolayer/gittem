---
type: changed
scope: mcp
---
Long tool answers come a page at a time, so they fit an agent's context: `agent_rules`, `changelog` (diff and check), `design_system` with `issues` and `file_outline` give a summary with counts first, then about 8 KB of the list, and say how to get the next page (`offset`, `limit`) or everything (`detail: true`). `list_nodes` gives each machine's CPU and memory history as min, average, max and last. On a large monorepo, `agent_rules` went from 235 KB to under 8 KB.
