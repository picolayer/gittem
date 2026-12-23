---
type: changed
scope: diagnostics
---
Type checks and lints the hub runs after an edit use a quarter of the cores (4 at most) at a low priority, stop when the next edit comes, and don't repeat for unchanged files. A check you or an agent asks for runs at full speed.
