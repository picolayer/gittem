---
type: fixed
scope: ci
---
A run that ended because no runner picked up a job is no longer reported as a failure of the change. `gm ci`, `ci_failure` and the `ci_failed` event say which job had no runner and how to run it again, `gm ci report` counts such runs on a line of their own with the labels, and they're left out of failed runs, flaky tests and escapes. The inbox and the CI page say "no runner" instead of "failed".
