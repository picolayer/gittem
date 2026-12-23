---
type: added
scope: generate
---
`gm generate --merges on` makes conflicts in generated files resolve themselves in a clone: git keeps one side, and after the merge or rebase the generator writes the file again from the merged inputs. The Conflicts page and the `conflicts` tool list those files apart. It is off by default, a person turns it on, and `--merges off` takes out everything it wrote.
