---
type: added
scope: agents
---
The context engine puts what matters in front of an agent at each moment of its work, without the agent asking. `gm context install claude` adds Claude Code hooks for session start, the prompt, before reading or editing a file, after an edit, and before stopping. Agents are told where the session works and what it changed so far, where the code a prompt names lives, which docs name a file, who uses the code being edited, the enforced rules for a path, and the tests that use what changed. Before stopping, an agent is held back once with what's left: failing rules, a changelog entry, doc references the change broke. An edit to a file whose header says it's generated is refused. Every item says why it's there and is given once per session, within a budget. Selection uses rules and the code graph, with no model. The hooks take 10–20 ms around a file. With no hub they print nothing.

`gm context show` prints what an agent would be told, and `gm context ledger` what agents were told. The MCP `context` tool gives agents without hooks the same answer. The hub routes are `POST /api/context` and `GET /api/context/ledger`.
