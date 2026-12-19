---
type: fixed
scope: code
---
`gm explore` and the `explore` tool no longer rank a very large file (a generated schema, a models file of thousands of lines) near the top of questions it has nothing to do with. A long file now counts for the stretch of it that matches best, and a file most of the code uses no longer rises just for being next to the matches. Links in a question no longer add their host and path words to the search (a link to a file on a code host still finds the file), and an API's `camelCase` field finds the `snake_case` function that serves it.
