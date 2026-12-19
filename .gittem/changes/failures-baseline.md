---
type: added
scope: test
---
Failing tests now say whether they are your change's. After `gm test`, after an agent's own test command and with the new `gm failures` (MCP `failures`), each failure is labelled: this change's, failing on the base too (from a run on the base commit or the base branch's CI, with the run), flaky (here, in CI or quarantined), or this machine's setup (a service it can't reach, a missing program, port, package or variable, or BSD tools where GNU ones are expected). `gm failures --baseline` runs the unlabelled ones on the base commit in a snapshot outside your checkout. Session start says when the base branch's CI is failing tests, and `gm ci`, `ci_failure` and `ci_failed` events say when a failing test fails on the default branch too.
