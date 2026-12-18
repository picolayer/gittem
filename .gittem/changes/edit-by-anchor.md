---
type: added
scope: agents
---
The `edit` MCP tool changes code by its anchor instead of matching its text: replace, insert before or after, or delete a function, class or block, with the indentation fixed. A delete is refused while the code is still used, with the uses listed. Renames go through the project's language server and are previewed before they're written. Edits that would leave a file unparsable, or change a generated file, are refused.
