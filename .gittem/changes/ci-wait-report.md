---
type: added
scope: in-flight
---
`gm ci report` and a **CI wait** page show where the time goes between push and merge. They cover the pull requests merged in the last 7 to 90 days and show:
- how long each waited on CI, over every commit pushed to it;
- how many runs each took, and how many had a failed run;
- runs that failed and then passed on a re-run of the same commit;
- PRs merged while checks were still running or after one failed;
- the same by author, marking bots and the coding agent that wrote a PR when it says so;
- by workflow;
- the critical path of the slowest runs, with how much of the job they waited on went to setup.

The numbers come from GitHub Actions through the hub, also at `GET /api/ci/report`. GitHub stops linking a run to its PR once the branch is deleted, and it changes the run's `updated_at` at that point. So runs are matched by branch, and the true end of a doubtful run is read from its jobs.
