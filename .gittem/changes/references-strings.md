---
type: added
scope: code
---
`find_references` lists the strings that name a symbol (`patch.object(Cls, "name")`, `getattr(x, "name")`, a list of names a test checks) apart from its calls, since a rename misses them. The uses on other branches and in pull requests no longer read as a complete list, and the answer says what it can't see: other repositories, deployed clients and names built at run time.
