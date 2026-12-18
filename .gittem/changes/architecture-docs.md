---
type: added
---
`gm docs check`: architecture docs checked against the code. It lists references to files, commands and functions that don't exist, the references a change breaks by deleting or renaming files (`--fix` rewrites renamed ones), and the services, apps and Lambdas no doc names. Agents get it as the `architecture_docs` MCP tool, which also lists the docs that describe a file before they change it.
