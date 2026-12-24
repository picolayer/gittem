---
type: fixed
scope: tests
---

`gm test --affected` finds more of the tests behind a framework's core. It follows a method to the code that gets the object from a function, as in `Test.createTestingModule(…).compile()`, and knows a workspace's packages by the names they are imported by, such as `@shop/orders`. When other tests load the changed code and weren't seen to use what changed, the answer says how many, on the command line, in MCP and in the GUI.
