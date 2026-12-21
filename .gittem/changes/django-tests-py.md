---
type: fixed
scope: tests
---
A Django app's `tests.py` counts as a test file: `gm test --affected` selects it, `gm onboard` counts it, and `dead_code` no longer offers it as unused.
