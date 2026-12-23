---
type: fixed
scope: code
---
References in Rust are found when several modules have the same name: `crate::effects::undo` now leads to that module, not to the nearest `effects.rs`.
