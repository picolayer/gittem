---
type: changed
scope: verify
---
A verified result carries over a rebase: `gm verify --since auto` (and `--record`) finds the branch's last passing result in its reflog when a rebase took it out of the history. It diffs from that commit itself, so a test step reached by neither the change nor the base's new commits isn't run again.
