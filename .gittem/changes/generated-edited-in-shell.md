---
type: fixed
scope: context
---
An agent that edits a generated file through the shell (`sed -i`, a script, a patch) is told so right away, as its edit tool would be refused, with the file it's written from. When it stops with that edit still there, it's told again. A run of the generator, or a change with its source, is left alone.
