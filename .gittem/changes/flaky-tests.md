---
type: added
scope: agents
---
gittem now spots flaky tests. It keeps which tests failed and which passed in each test run, together with the exact code the run saw: the commit plus every changed or untracked file. Runs come from `gm test` and, through a new after-the-run hook, from the test commands agents run themselves. pytest, `go test` and `cargo test` output is read. A test that failed and passed on the same code is flaky.

The hooks tell the agent in three places:
- before a run that selects a flaky test;
- after a run in which it failed, or in which it passed right after failing on the same code;
- before an edit to the test.

That way the agent runs the test again instead of changing code to fix chance. `gm test` prints the same after a run, and `gm test --flaky` lists the flaky tests.

Existing hook installs need `gm context install claude` again to get the after-the-run hook.
