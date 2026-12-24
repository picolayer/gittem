---
type: fixed
scope: secrets
---
Stopping `gm run` stops its command: signals reach the command, and gm waits for it, so what it prints while shutting down isn't lost. A command that a signal ended gives 128 plus the signal's number, as in a shell, instead of 1.
