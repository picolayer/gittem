---
type: fixed
scope: deps
---
`gm deps` and `gm sbom` read the two-document `pnpm-lock.yaml` that current pnpm writes with config dependencies. `gm deps --check` fails when a lockfile can't be read, and an SBOM says which lockfiles are missing from it.
