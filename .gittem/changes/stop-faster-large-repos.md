---
type: changed
scope: context
---
The check before an agent stops is faster on large repositories: about 0.35 s on kubernetes, down from 1–2 s. The docs check runs only when the change deletes or renames files, which is the only time it can find something to say. A repository with no checks in `gittem.toml` is no longer walked for checks it doesn't have.
