---
type: fixed
scope: test
---
`gm test --affected` counts the files a Playwright config's `testMatch` names in its `testDir` as tests (such as `*.perf.ts`), so a change that reaches them through their helpers runs that suite.
