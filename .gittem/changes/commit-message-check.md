---
type: added
scope: checks
---
A `commit_message` check in `.gittem/checks.yaml` holds commit messages to Conventional Commits 1.0.0. `gm check` checks the commits of a change, `gm check --message-file` is the `commit-msg` hook, and agents check a message before committing with `check_changes` and `message`. Each problem says what to change, such as a missing type or a lowercase `BREAKING CHANGE:` footer.
