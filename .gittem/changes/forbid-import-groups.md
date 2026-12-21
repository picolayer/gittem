---
type: fixed
scope: checks
---
`forbid_import` sees every path in a grouped Rust `use` (`use crate::{hub::state, util}`), over several lines too, and the modules in Python's `from pkg import module`.
