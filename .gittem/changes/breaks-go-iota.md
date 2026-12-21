---
type: fixed
scope: conflicts
---
Removing a Go constant that continues a `const (` block without a value of its own (as after an `iota`) is now noticed, both in the conflict report and in what an agent is told after an edit. The same line inside a struct, which embeds a type, still isn't taken for a definition.
