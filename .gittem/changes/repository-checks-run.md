---
type: added
scope: verify
---
`gm verify` runs the repository's own checks after CI's steps: the `kind: command` checks in `.gittem/checks.yaml` whose paths the change touches, and the pre-commit hooks on the changed files when no workflow runs them. Without a checks file, `gm check`, `check_changes` and the Checks page list the checks the repository already has, each with a `kind: command` draft to paste.
