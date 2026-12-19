---
type: fixed
scope: deps
---
`gm deps` finds licenses it reported as "no license found": a package that names no license in its package.json but ships a LICENSE, LICENCE or COPYING file, and a license the registry index calls non-standard (such as FSL-1.1-MIT), which is now read from the version's own npm or PyPI manifest. The Functional Source License is recognized and classed as restricted (source-available).
