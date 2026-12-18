---
type: added
scope: services
---
Local services start again after a crash, after 1 s and then doubling to at most 30 s. A service stays down after 5 crashes within 2 minutes. `restart` in `.gittem/services.yaml` takes `on-failure` (the default), `always` or `no`. The services a person had running start again when the hub starts. A service waiting to start again shows as `restarting`, with its count in `restarts`.
