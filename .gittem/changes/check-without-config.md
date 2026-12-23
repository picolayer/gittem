---
type: changed
scope: check
---
Without checks in `gittem.toml`, `check_changes` answers `ok: null` and says nothing was checked, instead of `ok: true`. It and `gm check` list the checks the repository already runs some other way (pre-commit, ty, mypy, ruff, package lint scripts, its own check scripts), with the command for each.
