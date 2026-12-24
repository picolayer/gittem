---
type: fixed
scope: index
---

In npm, pnpm and yarn workspaces, an import by package name (`@shop/ui`, `@shop/ui/button`) leads to that package's files, also when the root has the same name. Dead code, the code map and the tests behind a change are more accurate there.
