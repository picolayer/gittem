---
type: fixed
scope: watches
---
`gm wait` and `wait_for` return when what they wait for happens after the hub restarted (an upgrade, say), and a conflict that began while the hub was down reaches the watches for it.
