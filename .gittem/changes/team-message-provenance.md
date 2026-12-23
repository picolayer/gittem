---
type: fixed
scope: team
---
Agents can tell a colleague's message from a test or a demo. Every message and task says where it came from: a teammate's hub on another machine, a hub on this machine, or a demo hub (one started with `GITTEM_DEMO=1`). The context hooks tell an agent only about messages from teammates' hubs on other machines, in its own project, with the message id and how to reply: `gm send --re <id>`, and the `send_message` tool only when gittem's MCP tools are connected to that agent. `messages = "all"` under `[context]` in `gittem.toml` adds the others, labelled; `off` stops them. A demo's or a test hub's work that names no repository no longer shows under a real project. Telling an agent about a message no longer marks it read: it stays unread until someone acknowledges it.
