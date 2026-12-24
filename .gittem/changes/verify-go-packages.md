---
type: fixed
scope: verify
---
`gm verify` runs the same Go packages as `gm test --affected`, including those a change reaches through an embedded file or an embedded struct. It used to leave the step out.
