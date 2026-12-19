---
type: changed
scope: code
---
Questions about how the tests run (their fixtures, conftest files, the test database or session) now get conftest files and test helpers ranked like code by `gm explore` and the `explore` tool, a root `conftest.py` included; test cases still come after. `explore.test_infrastructure` in `.gittem/project.yaml` names other test machinery.
