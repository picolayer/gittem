---
type: fixed
scope: checks
---
The `gittem.toml` that `gm init` and `gm onboard` write no longer sets `base`, which measured every change against the local `main`. Changes are measured against the base branch, as `gm base` shows it: the remote copy of the default branch, whatever it is called.
