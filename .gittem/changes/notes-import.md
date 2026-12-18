---
type: added
scope: agents
---
`gm notes import` brings in notes written for other tools: sgx's `.sgx/notes/` with their anchors, Serena's `.serena/memories/` and architecture decision records. Each note remembers where it came from, so running it again imports only what's new, and the originals stay as they are.
