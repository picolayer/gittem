---
type: fixed
scope: verify
---
`gm verify` reads `paths:` and `branches:` as GitHub does: `**.md` matches at any depth, and `?` and `+` repeat the character before them. It left out workflows such a filter starts.
