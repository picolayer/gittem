---
type: fixed
scope: context
---
An agent that stays in the main checkout and works in a worktree with `cd ../shop-fix && …` is answered for the worktree: hints after its edits, the check before it stops, and where the work stands after a compaction. gittem looked only at the folder the agent was in, so such a session ended unchecked. `check_changes`, `detect_changes` and `diagnostics` take a `path` in the checkout to look at.
