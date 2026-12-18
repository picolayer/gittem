---
type: added
scope: agents
---
Before stopping, an agent is told when it edited code after its last test run, with the test files that use that code. The hook recognizes test commands run through the shell, such as `pytest`, `uv run pytest`, `cargo test`, `pnpm test`, `go test` and `gm test`.
