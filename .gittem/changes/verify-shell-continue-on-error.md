---
type: fixed
scope: verify
---
`gm verify` no longer fails steps that GitHub passes: a step without a `shell:` runs without `pipefail`, as on GitHub, a `shell:` template's own options are used, and `continue-on-error` on a job, or one that comes from the matrix, counts for its steps.
