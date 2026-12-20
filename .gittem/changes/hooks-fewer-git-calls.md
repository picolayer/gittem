---
type: changed
scope: context
---
Hooks answer sooner: a session's first answer took up to 1.4 s on a 3,000-file repository and now takes about 0.2 s, later ones about 0.1 s. One answer used to ask git for the same refs up to nine times. Now it asks once.
