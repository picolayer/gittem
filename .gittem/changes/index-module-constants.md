---
type: fixed
scope: code
---
Symbol search finds TypeScript and JavaScript functions behind a cast or `satisfies`, such as Vue's `export const createApp = ((...args) => {…}) as CreateAppFunction`. It also finds named function expressions, class fields that hold a function, and module-level constants in TypeScript, JavaScript, Python and Go. Constants and variables are found by name but rank only as file content, so search results on round 2's dev issues are unchanged.
