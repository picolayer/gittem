---
type: added
scope: effects
---
Side effects recognize more of what CI files and READMEs tell agents to run: system packages (`apt-get`, `apt`, `dnf`, `yum`, `zypper` and `apk` installs, with the command that removes each), `npm publish` (and pnpm, yarn and bun; not `--dry-run`), `gh release upload` (undone with `gh release delete-asset`), and `go install` of a local package (`go install ./cmd/tool`).
