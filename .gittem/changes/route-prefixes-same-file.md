---
type: fixed
scope: contracts
---
A route mounted under a prefix in its own file now has the full path: axum's `.nest("/api", …)` of a local router, an inline `Router::new()` or a function of the same file, Express's `app.use("/api", v1)` and Hono's `app.route("/api", v1)` with `v1` made there. An axum `.nest` of a function in the same file no longer repeats its prefix.
