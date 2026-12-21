---
type: added
scope: index
---
The code index reads Java, Kotlin, Ruby, PHP and C: their classes, interfaces, functions, methods, constants and types, with containers. `explore`, `read_symbol`, `file_outline`, `find_references` (matched by name), `symbol_context`, dead code and comments now reach them. Tests aren't selected for their changes yet. Breaks between work in flight also read their definitions: Kotlin `fun`, Ruby `def self.`, Java and PHP constants, C functions, macros and typedefs.
