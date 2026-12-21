---
type: fixed
scope: contracts
---
HTTP routes include the prefix another file mounts their router under: axum's `.nest("/api", users::router())` and Express's `app.use("/api", usersRouter)`, through any number of routers. Calls from clients to `/api/...` now link to the routes they reach.
