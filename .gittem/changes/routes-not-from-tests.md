---
type: fixed
scope: contracts
---
Routes declared in tests, fixtures and example folders no longer count as what the code serves, in any language. Ruff's FastAPI lint fixtures had counted as 68 routes. Go routers that use Title-case methods (`r.Get("/query", handler)`, as prometheus does) are read, and a handler written in place is named by its method and path rather than by its last argument.
