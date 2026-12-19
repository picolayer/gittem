---
type: changed
scope: mcp
---
`detect_changes` answers with counts first, then the changed symbols, the most relevant tests with a command for them, and a page of the selected tests with why each runs, in at most about 8 KB; a large change used to return hundreds of KB. It says what it left out: `detail: true` gives a longer answer, `offset` and `limit` page through the tests.
