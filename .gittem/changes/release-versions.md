---
type: added
scope: changelog
---
`gm changelog release` sets the new version in the files listed under `release: files:` in `.gittem/project.yaml` (Cargo.toml with its Cargo.lock entry, pyproject.toml, package.json), keeps the compare links at the end of `CHANGELOG.md` current, and prints the commands to commit, tag and push the release. `pending` and `release` also read the commits since the last release tag and say when they ask for a bigger version than the entries, such as a `feat!:` commit with no breaking entry.
