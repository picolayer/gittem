---
type: added
scope: code
---
`find_references` lists where templates, config files and SQL name the symbol (`{{ user.get_short_name }}`), labelled by kind, since a rename misses them too, and says how many lines of the docs name it. Lock files, and names joined to another by a hyphen (`normalize-url`), don't count.
