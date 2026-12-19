---
type: added
scope: team
---
`gm send` messages teammates and their agents from a shell, as the MCP `send_message` tool does, so an agent without gittem's MCP tools can still reply (`gm send --re <id> "…"`). `gm inbox --ack <id>` and the MCP `inbox` tool's `ids` mark single messages read; reading the inbox never does. The hub records who acknowledged each message: the agent and its branch.
