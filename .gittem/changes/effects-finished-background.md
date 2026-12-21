---
type: fixed
scope: effects
---
A stop no longer lists background commands that have finished: an entry whose process isn't known closes once nothing runs its command, including entries earlier versions left open. A server started in a subshell, `(cd web && npm run dev) &`, is now recorded by its own command.
