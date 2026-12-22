# gittem spec — Architecture and repo config

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 12. Architecture

```
          ┌───────────────────────────────── Control plane ─────────────────────────────────┐
          │ API gateway: gRPC / REST / MCP / LSP-over-WS   AuthN/Z, grants, policy & risk     │
          │ Metadata (Postgres)   Event bus (NATS JetStream + outbox)                         │
          │ Intent service (changes, stacks, variants, review, merge queue)                   │
          │ Spec service (adapters)   Memory & playbooks   Agent registry & scheduler         │
          │ ADE backend API   Context-plugin host   Compute broker (runner/sandbox adapters)  │
          │ Integration hub (SDK providers: Slack, Linear, Cloudflare, Vercel, Fly, Neon, …)  │
          │ Deploy & env orchestrator   Artifact/registry service   Docs service   Web UI     │
          └──────────────▲───────────────────────────────────────────────────┬───────────────┘
                         │ gRPC (mTLS)                                        │ events
          ┌──────────────┴─────────────────────────── Data plane ────────────▼───────────────┐
 git ────▶│ Git frontend (smart HTTP + SSH)    Repo service (replicated bare repos + obj store)│
 gm  ────▶│ Workspace service (CoW, live analysis)                                             │
          │ Semantic engine: canonical parsers (ruff/oxc/rust-analyzer) + tree-sitter + gopls │
          │ Knowledge graph (incremental, per commit)    Hosted LSP pool (warm, per commit)     │
          │ Smart cache (CAS, REAPI-compatible)          Registries (OCI, crates, PyPI, npm, Go)│
          │ Runner & agent runtime (Firecracker microVMs, language packs)                       │
          └────────────────────────────────────────────────────────────────────────────────────┘
```

- **Rust for the `gm` binary and all platform services.** The reasons, in order of importance:
  1. **Canonical parsers are Rust crates.** ruff and ty's parser, oxc and rust-analyzer's syntax tree link directly into the binary. This allows in-process, zero-copy tree access, with no worker boundary or serialization hop.
  2. **One small static binary** that runs well on laptops, Mac minis, servers and sandboxes. It has a low, predictable memory footprint, which matters for a daemon that's always running on people's machines.
  3. **No GC pauses** in the hot paths: the cache, the graph, LSP responses and pack serving. Latency stays predictable under load.
  4. **Ecosystem fit:**
     - gitoxide (`gix`) for git
     - tree-sitter bindings
     - tokio, tonic and axum for networking
     - BuildKit and OCI client crates
     - Firecracker, which is itself written in Rust
- **Git:**
  - gitoxide for reads and object access
  - shell out to the `git` binary for the heaviest pack operations (`upload-pack`, `receive-pack`, `repack`), at least until gitoxide covers them
- **Go code:**
  - **Parsing.** Go's canonical tree (`go/ast`) lives in Go itself. Go source is parsed with tree-sitter in-process, and precise data comes from gopls and a small Go helper that emits SCIP. Go developers already have the Go toolchain installed.
  - **Go-native tooling** such as `GOCACHEPROG` backends is implemented against its protocol, not linked in.
- **Plugins and extensions:**
  - **WASM** (wasmtime) for in-process plugins: context plugins, structure rules and custom checks. This gives sandboxing and language freedom.
  - **gRPC** for out-of-process integrations.
  - SDKs remain in Rust, TS, Python and Go.
- **TypeScript and React** for the web UI and embeddable components. **The mobile app** stack is undecided (see open questions).
- **Tradeoffs we accept:**
  - slower compile times and iteration than Go (mitigated with our own cache, dogfooding the Rust 10x claim)
  - a smaller hiring pool
  - no ready-made Go git-server code such as Gitaly to borrow
- **Storage:**
  - Postgres for metadata, memory and intents
  - an S3-compatible object store for packs, trees, cache and artifacts
  - NVMe for hot repos and hot cache
  - a graph store: start with Postgres tables plus adjacency indexes, and revisit if needed
- **Helm and Terraform** for large self-hosted installs.

### Projects

A hub hosts many **projects**. A project is a repository, or a directory in a monorepo, with its own index, rules, environments, jobs and settings. Projects can be added from a local path, by cloning from GitHub or GitLab, or by migrating (stage 3). Each project's index, memory and policies are separate, and cross-project features such as search ([§5.6](01-code-intelligence.md#56-search-across-repos-and-history-a6)), contracts ([§5.7](01-code-intelligence.md#57-contracts-and-schemas-a7)) and the code graph span every project the caller can read. Nodes run jobs in their own checkout of a project when they have one, and otherwise sync a snapshot of it.

### One binary, four modes

The same `gm` binary and the same data model run in every mode, so moving between modes is replication, not migration:

| Mode | Runs on | Storage | Used in adoption stage |
|---|---|---|---|
| **local** | A developer's laptop: daemon, CLI, MCP and LSP proxy | SQLite plus a local content-addressed store | 1+ |
| **node** | Any machine that runs jobs and agents: laptop, Mac mini, workstation, server | Local store, cache peer | 1+ |
| **hub** | One always-on machine for a person or a team (Mac mini, server, small VM): memory, inboxes, events, coordination, cache index, GitHub bridge | SQLite or Postgres, local object store | 1–2 |
| **cloud** | gittem cloud, or a full self-hosted install, with git hosting and all services | Postgres, object store, replicated repos | 3 |

- A hub can be promoted to the cloud with `gm migrate --to cloud`. Its memory, intents, inbox history and cache metadata replicate up.
- Every mode works with **GitHub as the git host** until the team switches.
- Hubs, nodes and phones reach each other over the **private network** ([§21](15-private-network.md#21-the-private-network-underneath)): a key for each machine, encrypted paths that don't need an open port, and grants for everything else.

---

## 13. Repo config surface

```
.gittem/
  policy.yaml       # risk zones, approvals, agent budgets
  structure.yaml    # repo schema
  tests.yaml        # test tiers (optional; conventions first)
  deploy.yaml       # environments, providers, health gates, rollback policy
  env.yaml          # toolchains, system deps, dev services, jobs: one definition for local, CI and agents
  envs.yaml         # ephemeral env templates (Neon branch + Cloudflare/Vercel/Fly/Lambda), reusing env.yaml services
  agents.yaml       # registered agents/bots for this repo, triggers, scopes
  playbooks/        # agent processes
  specs/            # default spec format (if no other spec system is used)
```

Zero config still gives:

- language detection
- CI with affected tests
- cache
- LSP and graph
- docs
- default risk zones

---
