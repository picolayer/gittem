# bench/mcp-clients: do the official MCP clients work with gittem?

Connects the official Python and TypeScript SDKs' clients to a hub, over HTTP (`/mcp`) and over stdio (`gm mcp`), with the 2025-11-25 handshake and with revision 2026-07-28. Each lists the tools, calls three tools and compares the answers: a tool has to say the same over both.

```sh
cargo build
python3 bench/mcp-clients/run.py --gm target/debug/gm
```

It starts a hub of its own in a temporary folder, with a small repository made for it, and removes both. It takes uv, and Node with npm; the SDK versions are pinned in `run.py`.
