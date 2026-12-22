---
type: fixed
scope: test
---
`gm test --affected` tests the Go packages a change reaches (the changed ones, those whose code uses the change, and those that import a changed package) instead of the whole module, and says why each runs. A module that isn't at the repository's root is tested from its own folder, where `go` can find it.
