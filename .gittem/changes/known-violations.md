---
type: added
scope: checks
---
A new rule can be an `error` in an old repository: `gm check --record ID` records what already breaks it as a count per file, only new violations fail, and the counts can only go down. The Checks page shows how many are left. Checks can carry `valid:` and `invalid:` examples that run with them, reports name rules and exemptions that do nothing, and drafted checks say how many places break them today.
