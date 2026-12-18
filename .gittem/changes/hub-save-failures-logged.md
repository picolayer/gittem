---
type: fixed
scope: hub
---
The hub logs a warning when it can't save its state, watches, running services, dependency facts, context-size history or coverage runs. Before, a full disk or a permission problem lost them without a word. It also logs when the team listener stops or file watching fails to start. Watches and the running-services list are written atomically, so a crash mid-write can't leave half a file.
