---
type: added
scope: design
---
`gm design --check` fails when DESIGN.md no longer matches the code, for CI. The file no longer lists how many files use a component, which made it out of date with every change, and the suggested checks include one against Tailwind palette classes (`text-red-600`) where tokens exist.
