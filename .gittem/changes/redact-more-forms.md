---
type: changed
scope: secrets
---
Redaction finds secret values in hex, JSON and URL-safe base64, inside longer base64 text, and split over lines. It also finds the password in a database URL and the passwords and keys in a JSON secret on their own. Everyday values such as `postgres` or `eu-west-1` are no longer replaced.
