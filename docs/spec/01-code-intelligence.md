# gittem spec — Code intelligence

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 5. Code intelligence

### 5.1 Semantic code store (A1)

**Principle:** it doesn't matter that today's tools each have their own internal tree. gittem defines **open, versioned tree and graph schemas** that a new generation of cloud- and agent-native tools can build on. We also make it easy for existing tools to adopt them.

- **Canonical parsers per ecosystem.** We adopt the structures of the best current tools instead of inventing new ones:

  | Ecosystem | Canonical tree | Why |
  |---|---|---|
  | Python | Ruff's parser and AST (shared by ruff and ty) | De-facto fast Python toolchain (Astral: uv, ruff, ty) |
  | TS/JS | oxc AST | Used by oxlint and Rolldown; fastest JS/TS parser |
  | Rust | rust-analyzer syntax tree (rowan) | What Rust IDE tooling already speaks |
  | Go | `go/ast` | The standard Go toolchain format |
  | Everything | tree-sitter CST | Universal fallback and cross-language queries |

- **Storage.** Trees are stored content-addressed by `(blob hash, parser, parser version)` in a **zero-copy serialized form**, with multiple parser versions served side by side. Tools pinned to a parser version get trees they can load directly, with no re-parse.
- **Open schema (the "gittem tree spec").** It is published and versioned, with SDKs in Rust, Go, TS and Python. Anyone can build a tool on it, and the tool then runs equally in the cloud, in CI, in an agent's workspace or locally.
- **The local ↔ cloud bridge.** The `gm` local daemon pulls precomputed trees, indexes and cached results for the commit you're on. Local tools (and editors through `gm lsp`) start warm. It works offline and falls back to local computation.

### 5.2 Code knowledge graph (A2)

A native, server-side, per-commit graph. It is the same idea as GitNexus and other indexes people now build themselves, but always current, shared and precise.

- **Nodes:** files, modules, packages, symbols, endpoints, tests, spec items, docs, services.
- **Edges:** defines, references, calls, imports, depends-on, tested-by, documented-by, specified-by, deployed-as.
- **Built from:** canonical trees ([§5.1](#51-semantic-code-store-a1)), plus precise indexers (SCIP) and build files. Updated incrementally on push and live in workspaces.
- **Queries:**

  | Query | Example |
  |---|---|
  | `query` | Natural-language or structured search over the graph |
  | `context` | Everything relevant to a file or symbol: code, docs, specs, memory, owners |
  | `impact` | Upstream and downstream blast radius of a change |
  | `trace` | Execution flows: endpoint → handler → DB |
  | `detect_changes` | What a diff actually affects |
  | `rename` | Safe cross-repo rename plan |

  These are exposed over API, MCP and CLI, with token-budgeted responses for agents.
- **Optional embeddings** for semantic search, computed with a provider the org configures.
- Note: GitNexus is licensed PolyForm Noncommercial, so we build our own index rather than embed it. We can offer import and MCP-tool compatibility for teams already using it.

### 5.3 Hosted LSP for agents (A3)

- Warm language servers for each ecosystem: **rust-analyzer, ty or basedpyright, tsgo or typescript-language-server, gopls**. They are pre-indexed per commit and attached to workspaces.
- **Three interfaces:**
  - full **LSP over WebSocket**, for editors and ADEs
  - an **agent API and MCP** with simplified, batched calls: definitions, references, hover, diagnostics, rename, code actions
  - `gm lsp`, a local proxy so any editor gets cloud-indexed answers instantly
- **Live diagnostics** while an agent edits a workspace. Errors come back before commit.
- **Target:** a cold "first diagnostics" on a large repo in under 2 s, because the index is precomputed.

### 5.4 Smart cache (A4)

One **content-addressed cache** shared by developer laptops, CI runners, agent workspaces and the semantic engine:

| Ecosystem | What we cache | How |
|---|---|---|
| Rust | rustc outputs and dependency builds, incremental artifacts, clippy results | A sccache-compatible rustc wrapper, prebuilt deps per lockfile and toolchain, a remote target-dir layer |
| Python | Wheels, venvs per lockfile, ruff and ty results | A uv cache backend, result cache keyed by file plus dependency hashes |
| TS/JS | Package store, tsc build info, oxlint and test results | A pnpm/npm store mirror, tsc incremental outputs, result cache |
| Go | GOCACHE, module downloads, vet and lint results | A `GOCACHEPROG` backend, GOPROXY mirror |
| Generic | Any build action | Bazel Remote Execution API (REAPI) compatible |

- **Smart** means three things:
  - keys are derived from the dependency graph ([§5.2](#52-code-knowledge-graph-a2)), so dependents are invalidated precisely
  - the cache is **pre-warmed** when a lockfile or main changes
  - entries are **predictively prefetched** to runners and workspaces when an intent starts
- **Integrity:** cache entries are signed. Untrusted writers (forks, low-trust agents) write to isolated namespaces.

### 5.5 Tool adapters (A5)

Zero-config adapters for popular tools. Each one plugs into the result cache, the structured findings format and, where possible, pre-parsed trees:

- **Rust:** cargo, clippy, rustfmt, nextest
- **Python:** uv, ruff, ty, mypy, pyright, pytest
- **TS/JS:** tsc/tsgo, oxlint, eslint, biome, prettier, vitest, jest, playwright
- **Go:** go build/test/vet, golangci-lint, gofmt, gopls

We upstream "cloud mode" hooks where maintainers are open to them. That way, tools load gittem trees and cache results natively.

---

### 5.6 Search across repos and history (A6)

People and agents need to answer "where else do we do this?" and "when did this change, and why?" across the whole organization, not just one checkout.

- **Every repo, branch and commit.** Search runs on the semantic store ([§5.1](#51-semantic-code-store-a1)), so results know about symbols as well as text. It covers:
  - exact text and regex
  - symbol search ("all implementations of `PaymentProvider`")
  - structural patterns (ast-grep style)
  - semantic queries ("where do we retry HTTP calls?")
- **History-aware.** Search a symbol's whole life: when it was introduced, renamed, moved or deleted, with links to the intent, spec items and discussion behind each change. `git log -S` without the wait.
- **For agents first.** The same search is an MCP tool and a hosted LSP extension ([§5.3](#53-hosted-lsp-for-agents-a3)). Results come with context ranking, so agents get a few relevant hits rather than 500 grep lines.
- **Respects access.** Results only include repos and paths the caller can read. Secrets found in history are masked and flagged ([§9.3](05-security.md#93-security-analysis-out-of-the-box-s2)).

### 5.7 Contracts and schemas (A7)

Most breakages between services, and between frontend and backend, happen at contracts: database schemas, API definitions, message formats and shared types. Teams re-declare them by hand in each language. gittem treats contracts as first-class code.

- **Supported contract kinds:**
  - database schemas and migrations (Postgres, MySQL, SQLite), with tools like Prisma, Drizzle, Alembic/SQLAlchemy, Atlas, sqlx, golang-migrate and Diesel
  - OpenAPI and JSON Schema
  - protobuf/gRPC and Buf
  - GraphQL
  - Zod, Pydantic, serde types and Go structs, when they are marked as the source of truth
- **One source of truth, synced everywhere.** Each contract declares its source and its consumers in `.gittem/contracts.yaml`. Examples:
  - a Postgres schema generates Pydantic models, TS types and Rust structs
  - an OpenAPI spec generates clients for TS, Python and Go
  - a Zod schema generates JSON Schema for the Python service

  Generation runs as cached jobs ([§5.4](#54-smart-cache-a4)). Generated code is checked for drift on every change. How generators run, in order and against the branch's own schemas, without conflicts: [§18](12-generated-code.md#18-generated-code).
- **Breaking-change detection.** Every change to a contract is classified as compatible, breaking or dangerous. Examples: a dropped column, a narrowed type, a removed field, a renumbered protobuf tag. The knowledge graph ([§5.2](#52-code-knowledge-graph-a2)) lists every consumer it affects, across repos and languages. Breaking changes are high-stakes by default ([§7.2](03-agents-and-devices.md#72-simple-credentials-and-safe-autonomy-c2)).
- **Safe migrations.** Database migrations are linted for locking and data-loss risks before merge, and tested against a copy of real data in an ephemeral environment ([§8.4](04-build-test-ship.md#84-ephemeral-environments-d4)). Each migration is checked for reversibility and ordered correctly against deploys ([§8.3](04-build-test-ship.md#83-deploy-aware-branches-d3)), with expand/contract guidance.
- **Agents know the contracts.** Agents get the contract and its consumers as context. When they change one side, they are told, or they change the other side in the same intent.
- **System architecture graph (later).** The contracts feed a larger architecture map. Services, apps, jobs, databases, queues, buckets, third-party APIs and devices are drawn as nodes. The edges show how they connect: an HTTP or gRPC call, a topic one side publishes and the other consumes, a table one service writes and another reads, a webhook. Edges come from:
  - the code graph and contracts ([§5.2](#52-code-knowledge-graph-a2))
  - infrastructure definitions (Terraform, Kubernetes, Compose, serverless configs)
  - runtime traces ([§8.6](04-build-test-ship.md#86-observability-in-the-loop-d6))

  Where the declared and observed architecture differ, gittem shows it, for example "billing calls inventory directly, but no contract declares it". Every change gets a "systems touched" view. Agents use the map to answer "what breaks if this service is down?" before they change anything.

