---
type: fixed
scope: checks
---
A Python project that moved from mypy to ty is told to run ty, also when `pyproject.toml` still has a `[tool.mypy]` section or only `[tool.ty.rules]`. `gm check`, `check_changes` and `gm diag` pick the same type checker: the one CI or pre-commit runs, then the one the project depends on. `check_changes` lists at most five of the repository's own checks, those CI runs first.
