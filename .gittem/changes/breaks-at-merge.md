---
type: added
scope: conflicts
---
gittem now flags work that removes or renames a function, class or constant that other in-flight work starts using: both merge cleanly, and the second one doesn't build. The break shows up in `conflicts`, wakes a watch with the `conflict` event, and is part of the session start for both agents. After an edit removes a definition its branch started with, the agent is told who still uses it outside its checkout: other worktrees and open pull requests that start using it, and the uses the target branch gained since the checkout branched. `find_references` ends with the same list.
