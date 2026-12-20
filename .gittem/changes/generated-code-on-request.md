---
type: fixed
scope: code
---
`read_symbol` and `find_references` find a function only generated code defines (a `.pb.go` getter), reading the file when asked, since the index leaves generated files out. `find_references` also lists uses inside generated files when no language server answered.
