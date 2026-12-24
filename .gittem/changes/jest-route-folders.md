---
type: fixed
scope: tests
---
Affected jest and Playwright tests in Next.js folders such as `[slug]` and `(shop)` run; jest used to match none of them and pass. When a runner finds no test in the files it was given, `gm test` names them, and `gm verify` doesn't count the step as passed: it exits with 1.
