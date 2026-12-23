---
type: fixed
scope: secrets
---
`gm secrets export` writes values with a `$` so that dotenv and Docker Compose read them back unchanged. They used to come out with `$$`.
