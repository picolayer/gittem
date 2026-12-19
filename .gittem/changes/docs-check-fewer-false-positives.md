---
type: fixed
scope: docs
---
`gm docs check` no longer reports product names such as `Vercel/Next.js` as missing paths, or a library's API that a doc explains (a function of an SDK installed in `.venv` or `node_modules` that the doc names) as missing code. A path is reported only when its first folder is one the repository has, in any case, or is written like code.
