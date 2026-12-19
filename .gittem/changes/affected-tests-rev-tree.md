---
type: fixed
scope: test
---
`gm test --affected --rev` and `detect_changes` with `rev` trace a commit that isn't checked out through that commit's own code, read from git, instead of the checkout's, whose symbols could be hundreds of commits apart. The plan says which tree its graph came from.
