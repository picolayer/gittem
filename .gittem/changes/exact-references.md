---
type: changed
scope: code
---
`find_references` is exact for TypeScript, JavaScript, Python, Rust and Go: the hub asks the language's own server (tsserver, `ty server`, rust-analyzer, gopls), kept running per checkout, which knows which definition each use refers to. Answers say `exact, from <server>`; other languages still match by name.
