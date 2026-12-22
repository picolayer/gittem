---
type: added
scope: ci
---
gittem uses far fewer of your GitHub requests: it asks whether an answer changed before reading it again, keeps finished runs' jobs and logs, paces itself, leaves a fifth of your hourly limit to your own tools, and waits when GitHub refuses. `gm github`, Settings and the `github` tool (`kind: "limits"`) show what is left and what it was spent on.
