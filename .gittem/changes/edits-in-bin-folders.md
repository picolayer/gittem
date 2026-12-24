---
type: fixed
scope: index
---
Edits in folders named `bin`, `obj` or `coverage` (`src/bin/` in Rust projects, for example) reach the hub's index at once. Searches missed them until a file in another folder changed, while the index was called current.
