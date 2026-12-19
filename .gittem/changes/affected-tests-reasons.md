---
type: added
scope: test
---
The test plan says why each test and command was selected, as a chain from the changed symbol to the test (`api/schema.py:order_status → tests/ops.py:STATUS_QUERY → tests/test_status.py`), estimates its size (test files and cases, against the suite), and names the 5 most relevant tests with a command that runs just them, pytest by node id where only some of a file's tests are reached. A JS package whose test script is one vitest or jest command runs just its selected test files. New `test:` project settings: `commands` (a package's own test command), `python_files`, `infrastructure` and `shortlist`.
