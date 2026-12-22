---
type: added
scope: checks
---
Rules about what a change brings along: `kind: change_together` in `.gittem/checks.yaml` asks for a rollback with a new migration, regenerated clients with an edited schema, or a section in the pull request. What is missing shows in `gm check`, before an agent stops and in the ready-to-merge answer.
