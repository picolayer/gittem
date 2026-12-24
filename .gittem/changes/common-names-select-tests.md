---
type: fixed
scope: tests
---
Changing a method or function called `run`, `get`, `new` or `set`, or one with a two-letter name, selects its tests: gittem follows a method by its class and a function by its import. When it can't tell the users apart, `gm test --affected`, `gm verify`, `detect_changes` and the GUI name the symbol instead of saying that no tests are affected.
