---
type: fixed
scope: code
---
Uses inside nested functions are grouped under the full name of the code they're in (`make_parser._parse`), so many helpers sharing a name no longer merge into one. With a `limit`, `find_references` counts the files of every use, not only of those shown.
