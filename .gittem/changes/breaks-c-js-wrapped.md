---
type: fixed
scope: conflicts
---
Removing a definition is noticed in more of the ways C, JavaScript, TypeScript and Go write it: a C function whose parameters go on the next lines, C function types and `static struct` definitions, a JavaScript function assigned to a property (`app.listen = function listen() {`), a class member whose signature wraps (`private decrypt = async (`), and Go generic types in `type (` blocks. Removals detected went from 68% to 98% on curl, from 81% to 94% on express, from 78% to 93% on nest and from 76% to 89% on redis.
