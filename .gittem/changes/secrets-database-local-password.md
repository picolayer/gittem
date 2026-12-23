---
type: security
scope: secrets
---
For `secrets.agents.databases`, gm no longer sends the password itself to a server on this machine without a checked certificate: another program could listen on the port while the database is down. If a local server asks for the password in the clear, set it to `scram-sha-256`.
