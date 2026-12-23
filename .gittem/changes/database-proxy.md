---
type: added
scope: secrets
---
Agents can use a Postgres database without its password: name it under `secrets.agents.databases` in `gittem.toml`, and gm logs in for the agent's command, which gets a placeholder.
