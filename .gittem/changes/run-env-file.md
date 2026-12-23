---
type: added
scope: secrets
---
`gm run --env-file` gives programs that only read `.env` files one for as long as the command runs: outside the repository, readable only by you, and removed afterwards even if gm is killed. Agents' files hold only what the policy lets their commands have.
