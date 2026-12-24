---
type: fixed
scope: verify
---
`gm verify` leaves out a deploy, a publish or another step that reaches outside the checkout when it's behind a `just` recipe, a `mise` task or a `task` (Taskfile) task, as it already did for `make` and package scripts. A step behind a runner it can't read is marked "not checked for side effects" in the plan.
