---
type: added
scope: services
---
Local services: declare the API, web app and workers once in `.gittem/services.yaml` with their folder, port, dependencies and secrets stage. `gm services start`, the `local_services` MCP tool or the **Services** page start one with what it depends on. It's ready once its port answers, its last 3,000 lines of output are kept with secrets redacted, and each worktree runs its own copy on ports of its own.
