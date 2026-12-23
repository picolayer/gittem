---
type: added
scope: secrets
---
In a project with secrets, `gm up` offers settings for the agents on this machine: Claude Code doesn't open the secrets store with its file tools, and Codex doesn't pass keys and tokens from your shell to commands. It shows the change and asks first, and `gm down` in the last project undoes it.
