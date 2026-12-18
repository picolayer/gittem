---
type: added
scope: ci
---
Quarantined tests: `.gittem/quarantine.yaml` on the default branch lists flaky tests, each with an owner. They still run but don't block. `gm verify` counts a test step whose only failures are quarantined as passed, and records them in the step's `quarantined`. `gm ci quarantined --log FILE` does the same in a CI job, and CI failure reports name the owner. `gm ci quarantine` proposes entries from the CI flaky list (`--min`, default 2 re-runs), with owners from CODEOWNERS or the test's history; `--write` adds them. A change can't quarantine its own failing test.
