---
type: fixed
scope: secrets
---
`agents.deny` also withholds a secret inside an app that strips its prefix: `DASHBOARD_ADMIN_TOKEN` denied by its stored name no longer reaches agents as `ADMIN_TOKEN`.
