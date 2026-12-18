---
type: added
scope: hub
---
The hub keeps the important branches current: every 5 minutes it fetches the default branch, `develop`, `dev` and `staging` (or `branches: keep_current:`), and fast-forwards local copies that are checked out nowhere. A branch that fell behind its base is told how far, and to rebase with the command, when it is 30 commits behind, missing a commit 3 days old, or changed a file the base changed too: at the start of an agent's session, when it gets worse, and with `gm base` or the `base` tool. `branches: fetch: false` or `GITTEM_FETCH=off` turns the fetching off.
