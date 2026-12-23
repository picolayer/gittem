---
type: security
scope: secrets
---
gm refuses a secrets policy with an unknown key under `agents`, a pattern that can't match, or a `personal` rule that isn't a regular expression. Before, `denied` for `deny` or a missing `]` meant the rule silently didn't apply.
