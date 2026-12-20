---
type: fixed
scope: effects
---
Installs run through a wrapper are recorded: `xargs -a packages.txt sudo apt install` (with the file the names come from), `timeout`, `nice`, retry scripts such as `./ci/apt-retry.sh sudo apt-get install …`, and a command after a `case` arm's label (`dnf) dnf install -y git ;;`). `go install` of the current module's package by its path (no `@version`) is recorded too.
