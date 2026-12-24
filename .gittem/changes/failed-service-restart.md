---
type: fixed
scope: services
---
A service that crashed and stayed down is still shown as failed, with its exit code and last output, after the hub restarts, and its inbox item stays open. `gm services stop` on it closes the item.
