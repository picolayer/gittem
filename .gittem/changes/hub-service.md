---
type: added
scope: hub
---
`gm hub install` starts the hub at every login (launchd on macOS, systemd on Linux), so agents find it after a restart. `gm hub status` says whether one runs, and `gm hub stop` and `gm hub uninstall` stop it.
