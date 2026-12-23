---
type: security
scope: secrets
breaking: true
---
Agents get no secrets under a `.gittem/secrets.yaml` with a top-level key gm doesn't know: `agent:` for `agents:` used to be ignored, with every rule in it. People can still use the policy, and `gm run`, `gm secrets` and `gm up` warn them and name the nearest key.
