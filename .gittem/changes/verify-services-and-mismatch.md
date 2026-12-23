---
type: added
scope: verify
---
`gm verify` can run jobs with `services:`: set `services = true` under `[verify]` in `gittem.toml`, and a job runs when each service's port is open on this machine. It's off by default, and the plan says how to turn it on. Steps that need GNU tools this machine lacks (`nproc`, `make --output-sync` with make 3.81, GNU `sed -i`, `grep -P`, `date -d`) are reported as an environment mismatch instead of a failure, both in the plan and when a step fails with one of their errors.
