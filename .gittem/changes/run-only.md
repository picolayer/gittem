---
type: added
scope: secrets
---
Give a command only the secrets it needs: `gm run --only API_KEY -- <command>` leaves out every other one, and runs nothing when that one can't be given.
