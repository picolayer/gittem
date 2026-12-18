---
type: added
scope: verify
---
CI can skip what's verified. `gm verify --record --publish` pushes the signed record to `origin` as `refs/gittem/verified/<commit>`, and `gm ci verified --job ${{ github.job }}` in a GitHub Actions job sets `verified=true` when a hub listed in `.gittem/verified-keys` on the base branch verified exactly the tree CI checked out, and that job's steps all passed. Later steps skip with `if: steps.<id>.outputs.verified != 'true'`. `gm verified --key` prints this hub's key line. Records now hold each step's job key and matrix values, and every step left out. Step log paths are relative to `~/.gittem/verified/`.
