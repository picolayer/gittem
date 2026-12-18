---
type: fixed
scope: agents
---
Language servers behind `find_references` now see files changed on disk after they started, by an agent, an editor or an edit. Before, a server kept the first text it read for files it hadn't opened, so uses added since were missed.
