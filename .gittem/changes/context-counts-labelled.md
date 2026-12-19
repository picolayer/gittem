---
type: fixed
scope: context
---
Counts in the context say what they count, and count it right. Before an edit, a file is "imported directly by" the files whose imports resolve to it, with the files that import it through a package's `__init__.py` or `index` file counted apart; it used to say "imported by" for every file that used any name it defines, several times the real number on a large repository. Where a language's imports aren't resolved, the count says it is by name. A prompt's hint about a function says how many other files import it and how many only use its name, as a search's does, instead of "the name appears in N files".
