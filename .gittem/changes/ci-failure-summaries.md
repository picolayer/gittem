---
type: added
scope: agents
---
Agents get why CI failed instead of the whole log. For each failed job of a GitHub Actions run, gittem gives:
- the step that failed;
- the failing tests, with their assertions and the lines around them, read from pytest, `go test`, `cargo test`, jest and vitest output;
- when no test failed, the errors that stopped the job;
- where the whole log is kept on the machine.

Jobs that failed the same way are named once.

A `ci_failed` event now carries this as `failure`, so `wait_for`, `gm wait` and the agents a watch wakes see it straight away. It also comes from the new MCP tool `ci_failure`, from `gm ci` and from `GET /api/ci/failure`.

On the three newest failed runs of 11 public repositories, the answers were a median of 19 lines, against logs of a median of 858 lines.
