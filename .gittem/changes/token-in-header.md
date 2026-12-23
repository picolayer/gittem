---
type: security
scope: hub
breaking: true
---
The hub's API takes its token only in the `Authorization: Bearer` header. `?token=` in the address, which ends up in logs and histories, now opens only the GUI, the event stream and a node's connection, so nodes that run an older gm still connect. A script of yours that calls another route with `?token=` gets a 401 that says what to send. `gm node` sends the header as well.
