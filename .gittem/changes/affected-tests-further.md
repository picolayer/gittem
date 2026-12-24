---
type: changed
scope: tests
---
Affected tests are followed through up to 5 files instead of 2, for as long as few tests are reached, so tests far from a framework's core code are selected. When more tests use the change from further away, `gm test --affected`, `detect_changes` and the GUI say how many, and `--depth` selects them.
