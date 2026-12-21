---
type: fixed
scope: tests
---
`gm test --affected` and `gm verify` select the tests of classes that inherit a changed method, and follow functions imported or re-exported under another name (`import make_widget as build`).
