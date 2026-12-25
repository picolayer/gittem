---
type: added
scope: checks
---
gittem finds credentials in a change before they're committed: tokens and keys by their format, private keys, addresses with a password, and values of your own secrets store. An agent hears of one right after the edit, `gm check` and `gm verify` fail on it, and the inbox asks you to revoke one that was pushed. The value is never shown, and a repository's gitleaks settings are respected. `gm check --only ID` runs one check alone.
