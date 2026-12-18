---
type: added
scope: in-flight
---
`gm ci flaky` lists the tests that failed in GitHub Actions and then passed on a re-run of the same commit. It reads the failed attempt's logs of each such run in the last 30 days (`--days`, up to 90), with how often each test failed and in which jobs. Jobs that failed and passed with no test named are listed by name, leaving out jobs that only check the others passed. It is also at `GET /api/ci/flaky`.

When a failing test is on that list, `gm ci`, the MCP tool `ci_failure` and `ci_failed` events say so with how often, so an agent re-runs the job before changing code for it. So do the context notes after a local test run where it failed, and before an edit to its file. The list is read the first time a failure needs it and kept for an hour.

GitHub API reads in the CI report and here are now tried up to three times when a connection drops or GitHub answers with a server error.
