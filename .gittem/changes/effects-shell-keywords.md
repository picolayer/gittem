---
type: fixed
scope: effects
---
The side-effects ledger reads a command that follows a shell keyword: `if ! command -v jq; then sudo apt-get install -y jq; fi` records the install, and `until npm install -g pnpm; do sleep 5; done` the global install. Resources on demand read them the same way, so `until docker exec db healthcheck.sh; do sleep 1; done` starts the engine.
