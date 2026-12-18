---
type: added
scope: ci
---
`gm ci times` and `GET /api/ci/times` show where CI runs' time goes: each job's time queued, in setup and in tests, the jobs the run waited on, and shards of one job that finished far apart, with how much sooner an even split by test time would finish. Without `--run`, it looks across the slowest successful pull request runs of the last two weeks and says which shard is slowest most often. A shard that was slow because its setup took far longer than the others' (a cache miss, a slow runner) is named apart from an uneven split. The **CI wait** page shows the shards and each slow run job by job.
