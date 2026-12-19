---
type: fixed
scope: checks
---
A change is now measured against the right branch in repositories whose default branch isn't main. `gm check`, `gm test --affected`, `gm verify`, `gm quality`, `gm changelog`, `gm docs check` and the session-start context used to pick a local `main` or `master` first, even a stale one, so a clean checkout of `develop` showed thousands of changed files. They now share one rule: on a long-lived branch, its copy on the remote; elsewhere, the long-lived branch it was started from; the default branch comes from the remote's HEAD. Each output names the base and why it was picked. Set `branches: default:` in `.gittem/project.yaml` where the remote's HEAD isn't the branch changes merge into.
