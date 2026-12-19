---
type: changed
scope: verify
---
`gm verify` no longer runs steps with side effects outside the checkout: cloud CLIs (`aws`, `gcloud`, `az`, `cdk`, `terraform`, `kubectl`, …), deploys and publishes, secret pulls, `pkill` and other ways of stopping processes, `git push`, and requests that send data to another machine. It reads the shell scripts, Makefile targets, package scripts and Python scripts a step runs to find them. The plan lists each such step with what it does and where, and leaves out the steps after it in the same job. `--allow-side-effects` (MCP `verify`: `allow_side_effects`) runs them; `verify: side_effects:` in `.gittem/project.yaml` adds patterns of your own. A job that reads a secret through its `env:` is left out as needing a secret.
