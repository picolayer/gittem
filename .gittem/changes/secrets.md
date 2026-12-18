---
type: added
scope: secrets
---
Secrets without `.env` files. `gm secrets sync` fetches a project's secrets from AWS Secrets Manager into a store on this machine, encrypted with a key kept in the macOS keychain and shared by all its checkouts. `.gittem/secrets.yaml` holds the policy, never values: stages, shared names, per-person and per-app sets. `gm run` runs any command with them as environment variables. Agents use secrets only as the reviewed policy on `origin` allows and see each value as `[secret:NAME]`; every sync, run, get and refusal is logged. The **Secrets** page shows names and activity, never values.
