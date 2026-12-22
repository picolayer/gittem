---
type: added
scope: checks
---
Rules about the shape of code: `kind: code` in `.gittem/checks.yaml` takes a rule in ast-grep's format, such as "every `requests` call sets a timeout". The rules of a repository's own `sgconfig.yml` run too, in `gm check`, `check_changes` and on the Checks page, each file parsed once for all of them.
