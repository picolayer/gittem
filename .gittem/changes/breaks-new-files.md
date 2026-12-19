---
type: fixed
scope: conflicts
---
A break is flagged when the work that starts using a removed definition does it in a new file it hasn't committed yet. Before, a new untracked file was known only by its path, so an agent's new module never counted.
