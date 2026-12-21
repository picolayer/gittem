---
type: added
scope: contracts
---
Go routes declared as data are read: go-restful services (`ws.Path("/run")`, `ws.Route(ws.POST("/{pod}").To(h))`, the path tracked as the variable is reused) and route tables of `{Pattern: "/load", Handler: h}`, with paths given as literals or string constants. On kubernetes the routes found went from 20 to 47, on caddy from 0 to 5.
