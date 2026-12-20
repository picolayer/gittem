---
type: fixed
scope: code
---
`ast_search` returns its matches in file and line order, so a smaller `limit` shows the same first matches and paging neither skips nor repeats one. A page of over 50 matches lists each match's first line, as grep does, so a long answer is about a quarter the size.
