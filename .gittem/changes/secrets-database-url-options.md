---
type: fixed
scope: secrets
---
A database URL with a space in a parameter, such as `options=-c%20search_path%3Dbooks`, works for agents as it does for you. `%20` reached Postgres as a plus.
