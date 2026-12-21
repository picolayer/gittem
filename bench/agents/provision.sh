#!/bin/bash
# Toolchains for bench/agents in a fresh Ubuntu VM (arm64): build tools, Rust (to build gm), Go,
# Node, Bun, uv and Claude Code, each from its project's own release server. Run it inside the VM,
# after blocking the host (bench/context/harness/vm-secure.sh), then build gm there and sign in
# with `claude auth login`.
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
sudo apt-get update -qq
sudo apt-get install -y -qq build-essential pkg-config git curl ca-certificates unzip xz-utils python3 jq >/dev/null
arch=arm64
if ! command -v go >/dev/null && [ ! -x /usr/local/go/bin/go ]; then
  v=$(curl -fsSL 'https://go.dev/VERSION?m=text' | head -1)
  curl -fsSL "https://go.dev/dl/${v}.linux-${arch}.tar.gz" | sudo tar -C /usr/local -xz
fi
if [ ! -x /usr/local/node/bin/node ]; then
  f=$(curl -fsSL https://nodejs.org/dist/latest-v24.x/SHASUMS256.txt | awk '/linux-arm64.tar.xz/{print $2}')
  sudo mkdir -p /usr/local/node && curl -fsSL "https://nodejs.org/dist/latest-v24.x/$f" | sudo tar -C /usr/local/node --strip-components=1 -xJ
fi
[ -x ~/.bun/bin/bun ] || curl -fsSL https://bun.sh/install | bash >/dev/null
[ -x ~/.local/bin/uv ] || curl -LsSf https://astral.sh/uv/install.sh | sh >/dev/null
[ -x ~/.cargo/bin/cargo ] || curl -fsSL https://sh.rustup.rs | sh -s -- -y -q --profile minimal >/dev/null
[ -x ~/.local/bin/claude ] || curl -fsSL https://claude.ai/install.sh | bash >/dev/null
# The agents commit their work: give git an author.
git config --global user.name >/dev/null || git config --global user.name "bench agent"
git config --global user.email >/dev/null || git config --global user.email bench@example.invalid
# Login shells (`bash -lc`, which the agents' commands run through) read ~/.profile.
for rc in ~/.profile ~/.bashrc; do
  grep -q 'gm-agents path' "$rc" || cat >> "$rc" <<'RC'
# gm-agents path
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.bun/bin:/usr/local/go/bin:/usr/local/node/bin:$HOME/go/bin:$PATH"
RC
done
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.bun/bin:/usr/local/go/bin:/usr/local/node/bin:$HOME/go/bin:$PATH"
echo "go $(go version | cut -d' ' -f3) | node $(node -v) | bun $(bun -v) | uv $(uv --version | cut -d' ' -f2) | cargo $(cargo -V | cut -d' ' -f2) | claude $(claude --version 2>/dev/null)"
