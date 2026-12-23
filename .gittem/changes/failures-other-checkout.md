---
type: fixed
scope: failures
---
A failing test in a change is no longer called "fails on the base too" or "flaky" because of a run in another worktree. When an agent in one checkout runs the tests of another (`cd ../other && cargo test`, `make -C`, `--manifest-path`), the run counts for the checkout the tests ran in, and one that can't be placed for sure isn't kept. A test the base doesn't have never gets that label, and runs kept before this fix no longer count.
