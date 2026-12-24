---
type: fixed
scope: migrations
---
SQL migrations named by date, such as `2026-12-20-isbn.sql`, no longer all count as "migration number 2026", and `gm base` no longer says to rename one to the next year. The whole date, with a time if there is one, is its place in the order, and one day can have several.
