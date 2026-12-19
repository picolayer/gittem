---
type: added
scope: context
---
gittem now keeps a ledger of what agents do outside the repository, each with the command that undoes it: containers and compose stacks, databases and kept test data, background servers, worktrees, global installs, cluster and cloud changes, pull requests, issues, releases, pushed branches and tags, deploys, and the hub watches and jobs an agent started. It's read from the shell commands the agent's hooks report, and an entry closes when a later command runs its undo. When an agent stops, it's told once what its session left that's usually only for a session (a container, a background server, a watch, a job still running), with everything else it made, so it can clean up and tell you what stays. `gm effects` (and the `effects` MCP tool) lists the ledger; `--done` marks one handled, removing a watch or cancelling a job. The `run_job` tool takes `cancel` to stop a job.
