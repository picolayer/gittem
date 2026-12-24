---
type: fixed
scope: contracts
---
`gm check` reports three breaking API changes it missed: a request field that gets its first limit or its first list of allowed values in an OpenAPI file, a response that loses its body, and a required GraphQL argument or input field that loses its default. A GraphQL input field that becomes required with a default is no longer reported, since callers can still leave it out.
