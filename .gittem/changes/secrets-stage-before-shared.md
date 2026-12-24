---
type: fixed
scope: secrets
---
With `API_KEY` and `DEVELOPMENT_API_KEY` in the source, development always uses its own. Before, the order the source listed them in decided. `gm secrets sync` and `--dry-run` name the secret left out.
