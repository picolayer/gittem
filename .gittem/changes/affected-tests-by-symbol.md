---
type: changed
scope: test
---
`gm test --affected` and `detect_changes` trace a change by symbol: a one-line change inside a method selects the tests that reach that method, not every test that imports its file or class. Comments, docstrings and blank lines change no code, and a GraphQL resolver or HTTP route links to its consumers only when the change touches it. Helpers and builders next to the tests are no longer handed to pytest; they carry the change on to the tests that use them, and only files pytest collects (its `python_files`) are run. A conftest hook or autouse fixture runs the full suite only when the change reaches it, and the reason names the changed code that does.
