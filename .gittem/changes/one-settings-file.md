---
type: changed
scope: cli
---
All settings of a repository are in one `gittem.toml`, at its root or in `.gittem/`, and your own are in `~/.config/gittem/gittem.toml`. `gm config migrate` moves the old files (`.gittem/project.yaml`, `checks.yaml`, `~/.gittem/resources.yaml` and the rest) into them, comments included; until you run it they keep working. `gm config` shows the files, their sections and what in them nothing reads. Drafts of checks are now TOML, in the field `toml` instead of `yaml` (`gm check --json`, `gm notes to-check --json` and the hub's API).
