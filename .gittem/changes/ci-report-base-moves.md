---
type: added
scope: ci
---
`gm ci report` and the **CI wait** page count how often a PR's base branch moved while it waited on CI, and how many PRs took it in (a merge of the base, or a rebase), with the runs that started for those updates. `GET /api/ci/report` has `base_moves_median`, `prs_updated_from_base`, `runs_after_base_updates`, and `base_moves` and `base_updates` per PR.
