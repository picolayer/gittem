---
type: added
scope: secrets
---
Agents can use an API key without having it: list it under `agents.proxy` in `.gittem/secrets.yaml` with the hosts it is for, and an agent's command gets a placeholder that gm replaces only in requests to those hosts.
