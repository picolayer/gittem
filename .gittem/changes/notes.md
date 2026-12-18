---
type: added
scope: agents
---
Notes anchored in the code. `gm notes add` writes a decision, rule, gotcha, concept, question or lesson to `.gittem/notes/`. Its anchor can be the repository, a folder, a file, a function (`path#Class.method`), or a block inside a function (`path:LINE`). Each note keeps a fingerprint of its code, without comments, docstrings, whitespace or its own name. `gm notes check` says whether each is current, moved, needs a look or orphaned, and `--fix` follows moved ones: through git's renames, a rename in place, or a move to another file. `gm notes verify` records that a note still holds. An agent's notes start as proposed.

Agents' hooks show the notes on what they read and edit: on the file, inside it, on the folders holding it, and on the code it calls. After an edit and before stopping, they're asked to check the notes on code they changed. The MCP `notes` tool lists and proposes notes, and the hub routes are `GET` and `POST /api/notes`. On round 1's 20 django anchors, gittem judged 17 right watching bodies, against sgx's 13 by the same labels. It ignored comment-only edits that sgx flagged, and followed two moves that sgx only flagged.
