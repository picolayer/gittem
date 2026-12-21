---
type: added
scope: context
---
Edits an agent makes through the shell (`sed -i`, `perl -pi`, a script, a formatter, or an edit committed in the same command) now count as its edits, so after them it hears what an edit tool would bring and its stop is checked. After an edit, an agent is told when other work in flight changes the same file, and whether it changes the same lines. Before it stops, it's told when the base branch moved and changed the same lines as its change, with the rebase command to run now.
