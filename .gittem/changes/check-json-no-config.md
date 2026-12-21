---
type: fixed
scope: checks
---
`gm check --json` and `GET /api/checks` say `"ok": null`, not `true`, when there's no checks file, and `git` is right without one.
