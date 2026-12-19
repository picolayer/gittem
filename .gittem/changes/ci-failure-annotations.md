---
type: fixed
scope: ci
---
`gm ci`, the `ci_failure` tool and **Why failed?** keep the errors linters and compilers print as GitHub Actions annotations (`path:line:col: message`, as golangci-lint does). Before, the summary showed the code and carets around each error but left out the lines that said where and what it was.
