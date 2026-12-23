---
type: fixed
scope: verify
---
`gm verify` plans only the jobs CI would run for a pull request. Jobs that run only on a schedule or a manual dispatch are left out, and so are jobs a path filter turns off: the outputs of `dorny/paths-filter` and `tj-actions/changed-files` are worked out from the changed files, and a job that needs a skipped job is skipped too. Pull requests are taken to come from a branch of the repository, not a fork, unless the clone works from a fork. A job whose condition depends on what a CI script works out still runs, and the plan says CI may skip it; `undecided_jobs = "skip"` under `[verify]` in `gittem.toml` leaves those jobs to CI.
