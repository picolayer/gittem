---
type: added
scope: cli
---
`gm down` undoes `gm up`: the hub forgets the repository and stops when it was the last one, and gittem's entries leave `.mcp.json` and the agent settings. It lists what is left with the command that removes each; `--purge` deletes that too, after asking.
