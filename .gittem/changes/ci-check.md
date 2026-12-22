---
type: added
scope: ci
---
`gm ci check` finds gaps in GitHub Actions workflows before they let something through: source files no job checks, path filters that match nothing or the opposite of what they say, a pull request's own text run as code, jobs that never run, gates that pass although a job failed, and tools a scheduled job never installs. Also in the `ci` tool and on the CI wait page.
