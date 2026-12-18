---
type: added
---
`gm changelog`: a semantic changelog. It works out what a change does to the public surface from the code (declarations, HTTP routes, GraphQL fields, migrations), keeps one entry file per change in `.gittem/changes/`, checks in CI that a change which can break callers says whether it does, and writes releases with semantic versions. Agents get it as the `changelog` MCP tool.
