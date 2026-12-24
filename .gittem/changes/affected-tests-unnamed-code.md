---
type: fixed
scope: tests
---
A change to code that runs without being named selects its tests: a method that a base class calls, a function inside a function, a module's `__getattr__`, and Python code after a long string constant, which gittem took for a docstring. For code that nothing names, such as a plugin's hook, the answer says that its tests can't be told.
