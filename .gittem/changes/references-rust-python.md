---
type: fixed
scope: code
---
Who uses a symbol is no longer guessed from its name in Rust or across languages: a Rust use counts only when the file reaches the item through its module's path, a private Rust item only in its module, and a same-named symbol in another language never. Python modules imported by one word (`from calc import add`, `import mypkg` with `src/mypkg`) are found. Affects `find_references` and the hints agents get before a search or an edit.
