---
type: fixed
scope: team
---
The hub's team identity, which holds its private signing key, is written owner-only from its first byte, and so are its peers, settings and read state. Before, each file was written with the default permissions and restricted only afterwards, and a failure in either step went unreported. Failures to write these files or the team log are now logged.
