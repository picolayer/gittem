---
type: added
scope: mcp
---
An agent in a container or on another machine can read code from the hub over MCP without `gm`: the hub serves its code tools at `/mcp`. Each agent machine gets a key of its own (`gm hub key add`) for the projects you choose, and answers come from the branch the agent names, or not at all. `gm hub --mcp-listen` opens that address, and nothing else, to other machines.
