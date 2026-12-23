---
type: security
scope: secrets
---
Agents get a stored secret only under the name the reviewed policy gives it. Before, a sync under the policy of a worktree (`gm up` run by an agent, or **Sync** in the GUI) could store a production or denied secret under a harmless name, and `gm run` then handed it to agents. If gm says it left a secret out, run `gm secrets sync`.
