---
type: fixed
scope: code
---
`find_references` no longer calls an answer exact when the language server missed uses. Files that import the definition, directly or through a Python package that re-exports it (`__all__`, `TYPE_CHECKING` imports, a lazy `__getattr__` map), and use the name are listed as unconfirmed when the server didn't list them, and the answer then says it isn't exact. An alias (`Reader = InvoiceService`) points to the other name. While the language server is still loading, the answer now starts by saying these are name matches and to ask again in about 30 s.
