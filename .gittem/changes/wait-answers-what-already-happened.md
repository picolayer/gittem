---
type: fixed
scope: wait
---
`gm wait` and the MCP `wait_for` tool return at once when what they wait for has already happened: the pull request already merged or closed, or CI already finished on the commit checked out here. `gm wait` now gives up after an hour by default (`--timeout 0` waits until it happens), reads the hub token from `~/.gittem/hub.token` when `GITTEM_TOKEN` isn't set, and removes its watch when it times out or is stopped. A `wait_for` that timed out no longer leaves its watch behind for a day: it expires 10 minutes later unless the wait is continued.
