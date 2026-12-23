---
type: added
scope: deps
---
`gm deps` and the `dependencies` tool say where a vulnerable package is pinned and what that exposes: the lockfiles that pin it, the packages that require it, and whether it ships (`runtime`), is only for development (`dev`) or is only pinned in a prototype, example or demo folder (`prototype`). Runtime ones are listed first. `prototypes` under `[deps]` in `gittem.toml` sets which folders are prototypes.
