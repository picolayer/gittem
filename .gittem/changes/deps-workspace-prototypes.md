---
type: fixed
scope: deps
---
In a pnpm workspace, a package the root lockfile pins only for prototype, example or demo packages, directly or through their dependencies, counts as `prototype`, not as shipping. The Dependencies page now says when a vulnerable package is dev-only or used only by prototypes.
