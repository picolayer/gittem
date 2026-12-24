---
type: fixed
scope: context
---
When an agent stops, it's told only of what it left running since the last stop, also after a compaction or a restart of the hub. What it was told before, and what can't be undone, is only counted. An agent that still waits for a command or a subagent isn't held, and isn't asked to stop a server a subagent uses.
