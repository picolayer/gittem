---
type: fixed
scope: context
---
`gm context install` writes `gm`'s full path into user-level hooks, so they work in agents started without `~/.cargo/bin` on PATH.
