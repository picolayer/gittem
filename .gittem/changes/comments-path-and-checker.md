---
type: fixed
scope: code
---
The `comments` tool's totals count only the folder or file given in `path`; before, they were always the whole project's, and items outside the first few hundred could be missed. Suppressions are now judged against the project's own checker: one it doesn't read, such as a mypy-coded `# type: ignore[arg-type]` under ty or `eslint-disable` under biome, is marked inert with what to write instead. `# ty: ignore[...]` comments are counted too.
