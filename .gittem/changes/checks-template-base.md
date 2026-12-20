---
type: fixed
scope: checks
---
The `.gittem/checks.yaml` that `gm init` and `gm onboard` write no longer sets `base: main`, which measured every change against the local `main`. Changes are measured against the base branch, as `gm base` shows it: the remote copy of the default branch, whatever it is called.
