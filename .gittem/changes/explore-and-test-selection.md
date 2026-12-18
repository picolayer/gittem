---
type: added
scope: code
---
`explore`, a new MCP tool, and `gm explore` find the code for a question or a pasted issue. They return the files to read, best first, each with its matching functions and the reason it's there, then the best functions' code within a budget. Files are ranked by their text, by what the question names exactly (paths, traceback lines, modules, `Class.method`, identifiers) and by the dependency graph, with no model involved. On 30 SWE-bench Verified issues, the first 10 results held 83% of the files each fix changed, on average. `search_symbols` falls back to `explore` when a query of several words matches no name. The hub route is `POST /api/code/explore`.

`find_references` asks gopls for Go code, as it already asks tsserver, ty and rust-analyzer. When no language server answers, the result says it was matched by name.

Affected tests follow the change by symbol: past the first file, only the functions and classes that use it carry it on. A `conftest.py` selects the tests that use the fixtures the change reaches, and its whole folder only when a hook, an autouse fixture or module-level code does. A root `conftest.py` no longer runs the full suite by itself. Tests that mention a distinctive string from the changed lines, such as an option name, are selected. When the selection covers every test file in pytest's `testpaths`, `full_suite` says so. On pytest's history, the median selection fell from 106 test files to 28, with every changed test still found.

The hub reindexes 0.15 s after a save instead of 0.8 s; larger bursts such as a checkout still wait 0.8 s.
