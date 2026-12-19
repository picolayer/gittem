---
type: fixed
scope: effects
---
A here-document's body (`python3 - <<'EOF'` followed by a script) is read as text, not as commands, so an `&` in the script no longer records "left running in the background". The `pkill -f` that undoes a background process matches its command line as `ps` shows it, with the characters a regex reads specially escaped, and a background process that has already exited is closed instead of listed at the stop.
