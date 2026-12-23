---
type: added
scope: generate
---
`gm generate` regenerates the generated files a change makes stale: it runs only the generators whose inputs changed, in the order their inputs and outputs give, from `.gittem/generate.yaml` or recognized from buf, sqlc, GraphQL Code Generator, OpenAPI and Prisma configuration. `gm generate --check`, which `gm verify` also runs, names what is out of date and changes nothing. `gm check` names the generator of a generated file edited by hand. Agents have the MCP tool `generate`, and the GUI lists the generators under Agent context, Checks.
