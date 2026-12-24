---
type: fixed
scope: context
---
Tests started through a script of the project (`./ci/slot cargo test`) or with `nice` and `timeout` options count as run, so an agent isn't told at its stop that it didn't test its edits.
