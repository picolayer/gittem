---
type: added
scope: extensions
---
Plug a tool of your team's into gittem: put a program that speaks MCP and a `gittem-extension.yaml` in `.gittem/extensions/`, and call its tools with `gm ext run`. Nothing runs until you trust it with `gm ext trust`, a change asks again, and `gm ext log` lists every call. Extensions aren't sandboxed yet, and gittem says which permissions it enforces.
