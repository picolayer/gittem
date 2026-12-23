---
type: added
scope: check
---
`gm check` and `check_changes` report a change that breaks an API, a schema or an event others rely on: OpenAPI, AsyncAPI, JSON Schema, GraphQL and protobuf files, and routes in code. Each break comes with who uses it, in the repository and in other worktrees, and how to avoid it. Agents hear it right after the edit. A commit marked as breaking, or `gm check --record contract-breaks`, accepts it.
