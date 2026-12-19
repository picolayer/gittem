---
type: fixed
scope: test
---
`gm test --affected` runs the tests of an affected Rust or Go package (`cargo test -p …`, `go test ./…`) when the change selects no test files of its own, as for a change to a crate whose tests live in its code. It used to say no tests were affected and run nothing.
