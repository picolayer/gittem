---
type: added
scope: health
---
Test coverage over time. `gm coverage` runs the suite under the project's own coverage tool and keeps the result per commit; `--affected` runs only the tests a change affects and lists the changed lines none of them run. With `coverage: track` in `.gittem/project.yaml` the hub measures again each time the default branch moves. The **Coverage** page and the `coverage` MCP tool show the trend and the files with the most untested lines.
