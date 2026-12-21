---
type: added
scope: ready
---
`gm wait --until ready`, the `ready` watch and the GUI's ready panel now say GitHub's own merge state (`CLEAN`, `UNSTABLE`, `BLOCKED`, `BEHIND`, `DIRTY`, `UNKNOWN`) and what it means for the pull request, naming the checks behind it. When GitHub would merge a pull request with failing checks because its base requires none, the blocker says so and why `ready` still counts them. A branch that must be brought up to date with its base before GitHub will merge it is now a blocker.
