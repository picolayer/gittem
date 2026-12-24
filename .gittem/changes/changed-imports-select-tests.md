---
type: fixed
scope: tests
---
`gm test --affected` follows a changed import: pointing `from shop.vat_v1 import vat` at another module, in a file or in a barrel or `__init__.py` that hands the name on, now selects the tests of the code that uses it. A changed line inside a multi-line call at module level counts too. Both used to affect no tests.
