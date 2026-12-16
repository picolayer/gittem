#!/usr/bin/env bash
# gittem demo launcher.
#   scripts/demo.sh [repo-path]   start hub + this machine + a cloud node (container)
#   scripts/demo.sh stop          stop everything
# Env: PORT (default 7420), SIM_DESKTOP=1 to add a simulated always-on desktop node.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PORT="${PORT:-7420}"
RUN="$ROOT/target/demo"
GM="$ROOT/target/release/gm"
mkdir -p "$RUN"

stop() {
  for f in "$RUN"/*.pid; do
    [ -e "$f" ] || continue
    kill "$(cat "$f")" 2>/dev/null || true
    rm -f "$f"
  done
  docker rm -f gittem-cloud-1 >/dev/null 2>&1 || true
  echo "gittem demo stopped"
}
if [ "${1:-}" = "stop" ]; then stop; exit 0; fi
stop >/dev/null

REPO="$(cd "${1:-$ROOT}" && pwd)"
TOKEN="${GITTEM_TOKEN:-$(cat "$HOME/.gittem/hub.token" 2>/dev/null || echo "gt_$(uuidgen | tr -d - | tr 'A-Z' 'a-z')")}"
mkdir -p "$HOME/.gittem" && printf '%s' "$TOKEN" > "$HOME/.gittem/hub.token" && chmod 600 "$HOME/.gittem/hub.token"

echo "› building web GUI"
if [ -f "$ROOT/web/package.json" ]; then
  (cd "$ROOT/web" && pnpm install --silent && pnpm build >/dev/null)
fi
echo "› building gm"
cargo build --release -q -p gm --manifest-path "$ROOT/Cargo.toml"

echo "› starting hub (repo: $REPO)"
"$GM" hub --listen "127.0.0.1:$PORT" --repo "$REPO" --token "$TOKEN" --name "personal hub" >"$RUN/hub.log" 2>&1 &
echo $! >"$RUN/hub.pid"
sleep 1

echo "› connecting this machine"
"$GM" node --hub "http://127.0.0.1:$PORT" --token "$TOKEN" --workdir "$REPO" >"$RUN/node-local.log" 2>&1 &
echo $! >"$RUN/node-local.pid"

if [ "${SIM_DESKTOP:-0}" = "1" ]; then
  echo "› starting simulated always-on desktop node"
  "$GM" node --hub "http://127.0.0.1:$PORT" --token "$TOKEN" --name mac-mini --kind desktop --label simulated >"$RUN/node-desktop.log" 2>&1 &
  echo $! >"$RUN/node-desktop.pid"
fi

if command -v docker >/dev/null && docker info >/dev/null 2>&1; then
  echo "› starting cloud node (container)"
  docker build -q -f "$ROOT/deploy/cloud-node/Dockerfile" -t gittem/node "$ROOT" >/dev/null
  docker run -d --rm --name gittem-cloud-1 gittem/node \
    --hub "http://host.docker.internal:$PORT" --token "$TOKEN" --name cloud-1 --label container >/dev/null
else
  echo "! docker not running; skipping cloud node"
fi

URL="http://127.0.0.1:$PORT/?token=$TOKEN"
echo
echo "  gittem demo is up:  $URL"
echo "  MCP for Claude Code: claude mcp add gittem -- $GM mcp --hub http://127.0.0.1:$PORT --token $TOKEN"
echo "  logs: $RUN/*.log      stop: scripts/demo.sh stop"
command -v open >/dev/null && open "$URL" || true
