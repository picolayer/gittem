---
type: fixed
scope: deps
---
Home, Dependencies and `gm deps` say when packages weren't looked up for vulnerabilities (offline, or a lookup failed) instead of showing 0. `gm deps` and `gm sbom` honour `GITTEM_OFFLINE`, and `gm deps --fail-on` fails when it couldn't look.
