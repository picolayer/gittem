---
type: added
scope: agents
---
Agents learn which type and lint errors their edits introduced, including in files they didn't edit, such as the callers of a function whose signature they changed. The errors come with the agent's next step, once the project's checkers have run after the edit. Before stopping, the agent is held back while the change has new errors, with the list.
