---
type: added
scope: in-flight
---
`gm verify` runs what CI would run for a change, in its worktree, before the push. It reads the GitHub Actions workflows and keeps the jobs a pull request with this change would start, using their triggers and `paths` filters. Lint and type checks run as CI writes them. Test steps are narrowed to the tests the change reaches: affected test files for pytest, vitest and jest, affected packages for `go test`, affected crates for `cargo test` and `cargo nextest`. Installs, checkouts, caches, uploads and steps that need secrets are left out, each with its reason; `--setup` runs the installs too.

A matrix runs on this machine's OS and the newest toolchain, and on every value of its other axes. `if:` conditions are evaluated as GitHub would for a push to a fork's open pull request with no labels, so steps and jobs that run only on pushes, tags, labels, other repositories or with secrets are left out. A failed step shows its failing tests and the lines that say why, as `gm ci` does for CI. `--plan` shows what would run and what's left out, without running anything. The MCP tool `verify` runs it for agents.
