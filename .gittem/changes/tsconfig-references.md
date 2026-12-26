---
type: fixed
scope: diagnostics
---
Type errors are found in projects whose `tsconfig.json` only refers to other configs, as Vite's templates do: gittem checks each of them. Before, it checked nothing there and reported no problems.
