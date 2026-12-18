---
type: added
scope: ci
---
`gm ci escapes` (and `GET /api/ci/escapes`) lists failures on the default branch that the merged pull request's own checks didn't catch, with the reason for each: the workflow or job didn't run on the PR, it merged while red or running, the base moved between the PR's last run and the merge, or it passed on the PR. Tests that broke the branch more than once are marked. `.gittem/ci.yaml` on the base branch (`verified_skips`, `full_suite`) now decides which pull requests `gm ci verified` may skip jobs for. A file that doesn't parse skips nothing.
