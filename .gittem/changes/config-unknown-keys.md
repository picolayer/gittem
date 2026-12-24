---
type: fixed
scope: config
---
A misspelled key or a value that isn't allowed in `gittem.toml` (or in the older files) no longer goes unnoticed: `gm check`, `check_changes`, `gm config` and the Checks page name it with its line and the setting it's probably meant to be, and commands that then use the defaults say so. `gm verify` runs nothing while its own settings have a mistake, so a typo in `side_effects` can't start a step it was told to leave out.
