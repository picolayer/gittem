---
type: security
scope: secrets
---
`gm run` with secrets also leaves the shared compile cache out in a shell where `gm cache env` ran before you moved the cache's folder. It only looked for the folder in today's settings, so a value a crate compiles in could stay in the old one.
