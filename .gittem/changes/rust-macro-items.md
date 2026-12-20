---
type: fixed
scope: index
---
Functions, types and calls inside a Rust macro's braces at item level (`cfg_rt! { pub fn spawn… }`) are indexed, so `read_symbol`, `find_references` and the other code tools see them. A macro whose braces aren't Rust items, like `select! { … }`, is left as it was.
