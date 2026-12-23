---
type: added
scope: hub
---
Say how much memory the hub may use on each machine: on Settings, with `gm resources memory 2GB`, or as `memory` in `resources.yaml`. Over it, gittem moves files' text to disk, then unloads projects nobody used for 30 minutes until they're asked for. Answers stay the same.
