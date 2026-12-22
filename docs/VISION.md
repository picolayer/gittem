# gittem — Agentic Codebase

**Vision** · [gittem.com](https://gittem.com) · [github.com/picolayer/gittem](https://github.com/picolayer/gittem)

Status: **Draft v0.7** · Last updated: 2026-12-21 · License: MIT

This is the central document. It covers the thesis, pillars, goals and users. Each area has its own spec document, listed below.

## Spec documents

| Doc | Covers |
|---|---|
| [Code intelligence](spec/01-code-intelligence.md) | [§5](spec/01-code-intelligence.md#5-code-intelligence) Code intelligence |
| [Work model and review](spec/02-work-and-review.md) | [§6](spec/02-work-and-review.md#6-work-model) Work model |
| [Agents and devices](spec/03-agents-and-devices.md) | [§7](spec/03-agents-and-devices.md#7-agents) Agents |
| [Build, test, ship](spec/04-build-test-ship.md) | [§8](spec/04-build-test-ship.md#8-build-test-ship) Build, test, ship |
| [Security](spec/05-security.md) | [§9](spec/05-security.md#9-security-top-priority) Security (top priority) |
| [Repo health](spec/06-repo-health.md) | [§10](spec/06-repo-health.md#10-repo-hygiene) Repo hygiene |
| [Integrations](spec/07-integrations.md) | [§11](spec/07-integrations.md#11-integrations-the-core) Integrations (the core) |
| [Architecture and repo config](spec/08-architecture.md) | [§12](spec/08-architecture.md#12-architecture) Architecture, [§13](spec/08-architecture.md#13-repo-config-surface) Repo config surface |
| [Roadmap and targets](spec/09-roadmap.md) | [§14](spec/09-roadmap.md#14-roadmap) Roadmap, [§15](spec/09-roadmap.md#15-targets) Targets |
| [Open questions](spec/10-open-questions.md) | [§16](spec/10-open-questions.md#16-open-questions) Open questions |
| [From change to merge](spec/11-change-to-merge.md) | [§17](spec/11-change-to-merge.md#17-from-change-to-merge) From change to merge: CI waits, verification, benchmarks |
| [Generated code](spec/12-generated-code.md) | [§18](spec/12-generated-code.md#18-generated-code) Generated code: regenerating in order without a deploy, conflicts, parallel migrations |
| [Architecture docs](spec/13-architecture-docs.md) | [§19](spec/13-architecture-docs.md#19-architecture-docs-that-stay-true) Architecture docs that stay true: claims checked against code, infrastructure and what's deployed |
| [App structure](ux/app-structure.md) | How the app is organized: eight groups, one question each, and where the inbox and the intent page fit |
| [Context engine](spec/14-context-engine.md) | [§20](spec/14-context-engine.md#20-the-context-engine) The context engine: notes anchored anywhere in the tree, context pushed at the moment it's needed, and benchmarks against the other context tools |
| [Private network](spec/15-private-network.md) | [§21](spec/15-private-network.md#21-the-private-network-underneath) The private network underneath: identity, reach, permissions and delivery between people's machines |

---

## 1. Thesis

Git hosting was built for humans who clone a repo, edit locally, push a branch and click "Merge":

- The server only knows **text**.
- CI is a set of generic boxes.
- Specs, docs, artifacts, deployments, environments, previews and team knowledge each live in a separate tool.
- The unit of work, the pull request, is a diff plus a comment thread.

Code is now increasingly written by **agents and tools**. They need a platform that does five things:

- it **understands code**
- it **runs and caches exactly what changed**
- it **lets agents act safely on their own**
- it **ships and previews work end to end**
- it **plugs into every tool a team already uses**

These have to be **built in, not bolted on**. Code search, conflict prediction, health, security and a pool of machines are usually added to a git host later, through CI, and each one rebuilds its own picture of the code. In gittem they read one shared index, so a change already knows what it reaches, whose work it collides with and which tests to run.

**gittem is an open-source, agent- and tooling-first code platform.** The core of the platform is **integrations**, together with an easy way for a team's agents to organize their own process and the company's. gittem is the missing piece between **local tooling** (uv, ty, ruff, cargo, oxc, gopls) and **highly integrated cloud tooling**, and it stays 100% compatible with stock `git`.

**Security is a top priority, not an add-on.** A platform where autonomous agents write, review and ship code is a high-value target. gittem is secure by default, and it gives every team strong static and dynamic analysis out of the box ([§9](spec/05-security.md#9-security-top-priority)).

**gittem is the middle layer.** Three kinds of tools are multiplying around coding agents:

- **ADEs** (Agentic Development Environments) such as T3 Code, Orca, Conductor and Superset
- **context and memory tools** such as sgx, GitNexus and the thousands of similar tools people build for themselves
- **compute providers** such as boat, Blacksmith, Depot, E2B, Daytona and Modal

Each one rebuilds the same plumbing: worktrees, code indexes, memory, credentials, CI wiring. Several have already shut down or been acquired, and their users lost their setup when that happened. gittem holds the **durable state** (repos, intents, memory, indexes, cache, artifacts) and lets all of these tools plug in, so teams can switch ADEs, context tools or compute providers without losing anything, and startups building them get a platform instead of a pile of plumbing.

Initial ecosystems: **Rust, Python, TypeScript/JavaScript, Go.**

---

---

## 2. Pillars

**S. Security (top priority)**

| # | Pillar | One line |
|---|---|---|
| S1 | Secure platform by default | Least privilege, no long-lived secrets, isolated execution, signed everything, full audit. Agent-specific threats such as prompt injection are handled in the design. |
| S2 | Security analysis out of the box | Common static (SAST, dependency, secrets, IaC) and dynamic (DAST, API fuzzing, fuzzing) tools run with zero config. Results are unified, triaged and fixed by agents. |
| S3 | Environments and secrets sync | Variables and secrets for every environment, synced with AWS Secrets Manager, Vault, 1Password, Doppler and platform env stores. Values are brokered, never shown to agents. |
| S4 | Event log, backups and recovery | Everything that happens is an append-only, shared event log. Backups and point-in-time recovery cover code, intents, memory and config, and are tested routinely. |

**A. Code intelligence**

| # | Pillar | One line |
|---|---|---|
| A1 | Semantic code store | Canonical syntax trees from the best parsers in each ecosystem, stored per commit. An open schema that new cloud-native tools can build on. |
| A2 | Code knowledge graph | A native, always-current graph of symbols, calls, dependencies and execution flows, with impact and trace queries. |
| A3 | Hosted LSP for agents | Warm, pre-indexed language servers per commit, served over LSP, API and MCP. |
| A4 | Smart cache | A content-addressed cache shared by laptops, CI and agents. Headline target: "your Rust CI is 10x faster". |
| A5 | Tool adapters | Popular linters, type checkers and test runners plug into A1–A4 with zero config. |
| A6 | Search across repos and history | Code search over every repo, branch and commit, both exact and semantic, for people and agents. |
| A7 | Contracts and schemas | Database schemas, OpenAPI, protobuf, Zod, JSON Schema and GraphQL are first-class. They stay in sync across languages, and breaking changes are caught before merge. |

**B. Work model**

| # | Pillar | One line |
|---|---|---|
| B1 | Intents, not PRs | A flexible, agent-ready unit of work that holds goal, spec, changes, variants, evidence and deploys. |
| B2 | Spec-driven development | Bring your spec system (AEL, Spec Kit, OpenSpec, Kiro, or our default). Specs are checked, linked to code and enforced. |
| B3 | Variants and product steering | Agents build options A, B and C as live previews on real (masked) data, and product people pick one. |
| B4 | Review for the agent era | Humans review less, but checks are stricter: layered automated and agent review, codebase health ratchets, and clear awareness of what's changing. |
| B5 | Diffs people can read | Diffs that are semantic, aware of moves and renames, grouped by symbol, and rendered: UI, docs, schemas and data, not just lines. |

**C. Agents**

| # | Pillar | One line |
|---|---|---|
| C1 | Clone-free work | Agents read, edit and commit through API, CLI or MCP. |
| C2 | Simple credentials and safe autonomy | One-command credentials. Agents act freely only in low-stakes zones. |
| C3 | Bring your own agents and bots | Register and run any agent or bot (Orca bots, Agent SDK agents, Codex, custom) on gittem's agent runtime. |
| C4 | Shared memory and playbooks | Structured memory instead of comments. Declarative team and company processes for agents. |
| C5 | Device fabric | Laptop, home server (e.g., a Mac mini), cloud and phone act as one pool. Agents keep going when a device sleeps, and you control them all from anywhere. |
| C6 | Team fabric and agent coordination | Team devices act as a shared runner pool and distributed cache. Agents see each other's work, avoid overlap and coordinate directly. |
| C7 | Mobile app | A first-class native app, so people can do everything important on the go. Ships in adoption stage 2. |
| C8 | Disk and workspace hygiene | gittem tracks and cleans what it and agents leave behind on every machine: snapshots, workspaces, build caches, images. |
| C9 | Agent evals | Prompts, skills, playbooks and bots are tested like code: eval suites, scores per model and version, regressions block rollout. |
| C10 | Unified agent rules | CLAUDE.md, AGENTS.md, Cursor/Copilot/Gemini rules and the rest are detected, kept consistent from one source, and measured: how often each rule applies and whether it helped. |
| C11 | Central MCP registry | One managed set of MCP servers and tools for every agent, local or cloud, with brokered credentials, the same access everywhere, and an audit trail. |
| C12 | Resources on demand | Docker, VMs, local clusters, databases and simulators start when an agent needs them and stop when none does, instead of running all day. |
| C13 | Machine care | Laptops stay awake while agents work and save battery when they don't; always-on machines never sleep and come back after restarts. |
| C14 | Private network | Every person, machine and agent has its own key, and an encrypted path to the others wherever they are. The device and team fabrics, the shared cache and the phone all run over it. |

**D. Build, test, ship**

| # | Pillar | One line |
|---|---|---|
| D1 | Integrated, language-aware CI | Preconfigured per language, runs only affected tests, with unit, integration and e2e tiers built in. |
| D2 | Artifacts and registries | Images, packages, dependency mirrors, releases and build outputs live next to the code. |
| D3 | Deploy-aware branches | Branch state follows deploys, and a failed deploy rolls the branch back automatically. |
| D4 | Ephemeral environments | Each intent or variant gets a DB branch (Neon) plus compute (Cloudflare, Vercel, Fly, Lambda). |
| D5 | Mobile previews | Seamless phone emulators per change through partners. Builds are versioned and testable. |
| D6 | Observability in the loop | Errors, logs, traces and metrics from BetterStack, Sentry, Datadog, Firebase and others are linked to code, intents and deploys, and agents can see all of it. |
| D7 | Same environment everywhere | One definition of toolchains, containers and dev services gives identical runs on laptops, nodes, CI and agent sandboxes, with shared container and dependency caches. It replaces separate CI YAML, devcontainers and docker-compose setups. |
| D8 | Internal apps and artifacts | Host and share the dashboards, reports, internal tools and artifacts people and agents make, next to the code, with scoped data access. |
| D9 | Integrated benchmarking | Benchmarks run on consistent hardware for every change, track trends and block performance regressions like failing tests. |
| D10 | Feature flags | Flags are tied to intents and deploys: ship dark, roll out gradually, and remove stale flags automatically. Works with existing flag providers. |
| D11 | Branch per environment and promotion | First-class support for `develop → staging → main` style flows. Promote changes between environments in one step, and reset long-lived branches on a schedule. |
| D12 | API testing | Postman-style collections generated from OpenAPI, runnable by people and agents against any environment, and used as contract tests in CI. |
| D13 | Visual changes for web | Every change to a web app shows how pages actually look before and after, with visual diffs per route, so people review the product rather than the code. |
| D14 | CI/CD migration | Import Jenkins, GitHub Actions and GitLab CI pipelines, prove parity by running both, then cut over safely. |
| D15 | Releases and deploy to any target | Releases built from stored artifacts, deployed through integrations to clouds, clusters, edge devices and robot fleets, with staged rollouts and status reported back. |
| D16 | Device and service telemetry for agents | Agents can read logs and metrics from deployed services and devices through scoped, audited integrations. |
| D17 | UI behaviour and performance on every merge | Agents write Playwright tests from acceptance criteria; gittem runs them in real browsers on every change and reports how each interaction's speed changed, blocking regressions. |
| D18 | Workflow benchmarks | Realistic user stories timed end to end, standard git workflow vs gittem, run on every release to keep the core fast and the claims honest. |

**E. Repo hygiene**

| # | Pillar | One line |
|---|---|---|
| E1 | Enforced repo structure | A repo schema (file sizes, test locations, layout) is enforced on every write. |
| E2 | Docs native | Docs are indexed, linked to code, checked for drift and generated out of the box. |
| E3 | Code quality analysis | Duplicate code (across repos), complexity, dead code, architecture decay and hotspots are checked out of the box. Agents are told live when they re-implement something that already exists. |

**F. Integrations (the core)**

| # | Pillar | One line |
|---|---|---|
| F1 | Events | A typed, durable event stream that triggers agents, bots and integrations. |
| F2 | First-party integrations | Coding agents, messaging, trackers, hosting platforms, mobile and internal ADEs. |
| F3 | Integration SDK | Anything we integrate with, anyone else can integrate the same way. |
| F4 | ADE backend | T3 Code, Orca and company-built ADEs use gittem as their backend for worktrees, review, agents and state. |
| F5 | Context-tool platform | sgx-style memory and index tools run as plugins on shared server primitives instead of each rebuilding them. |
| F6 | Compute broker | Choose CI runners and agent sandboxes (boat, Blacksmith, Depot, E2B, Modal and others) with one setting. The cache and credentials follow the job. |

---

---

## 3. Goals and non-goals

### Goals

- **G1:** An agent goes from task to shipped change **without a local clone**.
- **G2:** Tools reuse server-side trees, indexes and cached results, so linting, type checking and builds are **much faster** than from a cold checkout. Headline target: **Rust CI 10x faster** on typical incremental changes.
- **G3:** Agents get **LSP-quality code intelligence** and **knowledge-graph queries** (impact, trace, references) instantly, for any commit.
- **G4:** A typical change runs **only affected tests** across unit, integration and e2e.
- **G5:** Teams can **choose their spec-driven development system**. Specs are checked and linked to code and work.
- **G6:** A product person can **ask for options, see them live on real data, and pick one**, including on phones.
- **G7:** **Any agent or bot** can be connected and run in minutes, with credentials in one step and autonomy limited to low-stakes zones.
- **G8:** Code, artifacts, releases, deploys and environments live **in one place**, linked to each other.
- **G9:** **Deep integrations** where teams work, including internal ADEs (Agentic Development Environments): Claude Code, Codex, T3 Code, Orca; Slack and similar; Linear and similar; Cloudflare, Vercel and Fly.
- **G10:** **Adopt without migrating.** gittem delivers value locally, and next to GitHub, from day one. Switching to gittem cloud is one command and reversible. It is 100% compatible with stock `git`.
- **G11:** An ADE can use gittem as its whole backend, and a team can **switch ADEs without losing work**.
- **G12:** A context or memory tool like sgx can be built as a gittem plugin in **a day**, using shared index, memory and context-delivery primitives.
- **G13:** Teams pick runners and sandboxes from any supported provider **with one setting**, and can switch or fail over without changing pipelines.
- **G14:** A developer sees and controls **every agent from their phone**, wherever it runs. When the laptop closes, its agents **continue on another machine without losing work**.
- **G15:** Most changes need **no human line-by-line review**, yet the codebase measurably stays healthy, and everyone can see what changed and why.
- **G16:** Two agents (or an agent and a person) **never unknowingly work on the same thing**. Overlap is detected and they coordinate.
- **G17:** An agent fixing a problem sees the **full production context**: errors, traces, logs, metrics, affected users, and how they evolved across deploys.
- **G18:** Everything important can be done **from the mobile app**, on the go, with no compromises.
- **G19:** **Secure by default.** Zero long-lived credentials, every execution isolated, every artifact signed, every action audited. Every repo gets **SAST, dependency, secret, IaC and DAST scanning with zero config**, and no agent can silently weaken security.
- **G20:** **Local and cloud runs are identical.** `gm run <job>` runs exactly the same job on a laptop, a team node, a CI runner or an agent sandbox. A failed CI job can be reproduced locally with one command. A new developer goes from clone to a running stack with tests passing in **under 10 minutes**.
- **G21:** Performance is **checked like correctness**. Benchmark regressions beyond a threshold block merge, using results from consistent hardware.
- **G22:** Internal tools and artifacts made by people or agents can be **published and shared in one step**, with access control and live data.
- **G23:** **No machine fills up because of gittem or its agents.** Cleanup is automatic and policy-driven.
- **G24:** Secrets and variables are **defined once and synced** with the systems teams already use. Drift is detected.
- **G25:** A schema or API contract change shows its impact on every language and service that uses it, **before merge**. Generated types never drift.
- **G26:** Every change to a web app shows **before and after screenshots** of the routes it touches. People can approve product changes without reading code.
- **G27:** Hub data can be restored to any point in the last 30 days. **Recovery is tested automatically** every week.
- **G28:** Promoting a change from one environment branch to the next is **one action**, with a clear view of what is in each environment.
- **G29:** Every agent on a team follows the **same rules and has the same MCP access**, local or cloud. Rule drift between agent files is detected within one change.
- **G30:** A team can move a Jenkins, GitHub Actions or GitLab CI pipeline to gittem with a **parity report proving identical results** before cutover.
- **G31:** Artifacts can be released to non-web targets (devices, robots, edge) with **staged rollouts and automatic pause on failure**, and agents can diagnose failures from device logs.
- **G32:** Every merge to a web or desktop app shows **interaction timings before and after**; a change that makes a measured interaction slower than its budget does not merge silently.
- **G33:** Every headline speed claim is backed by a **reproducible user-story benchmark** in `bench/`, run on every release.

### Non-goals (for now)

- **Languages beyond Rust, Python, TS/JS and Go.** Tree-sitter gives basic support for others. Deep support comes later.
- **Building our own coding agent.** We are the platform agents run on.
- **Building our own issue tracker or chat.** We integrate deeply instead.
- **Building our own phone emulator farm.** We use partners, but the experience must feel native.
- **Replacing git's object model.** Everything semantic is derived data keyed by git hashes.
- **Pricing.** The project is open source.
- **Replacing GitHub on day one.** People adopt gittem locally and next to GitHub first (see the adoption path below).

---

---

## 4. Users

| Persona | Needs |
|---|---|
| **Coding agent** | Instant code intelligence (LSP, graph), clone-free edits, spec context, memory, fast affected checks, structured feedback, a clear statement of what it may do alone. |
| **Bot or custom agent** (Orca bots, internal bots) | Easy registration, a place to run, event triggers, scoped credentials. |
| **Tool author** (linters, type checkers, new cloud-native tools) | Stable tree and graph schemas, a cache API, distribution through adapters. |
| **Human developer** | Normal `git`, fast local tools backed by the cloud cache and index, and great review of intents. |
| **Product person** | Ask for things in Slack or Linear, compare live variants (web and mobile), pick one, track it to production. |
| **Platform team** | Connect the internal ADE, define structure and risk rules, playbooks, artifact and deploy policy. |

**Who first:** people and teams who run several coding agents at once. They meet the gaps first: agents that collide, tokens spent on reading whole files, CI nobody can wait for. For them the two things to be best at are **predicting conflicts between work in progress** and **reading code by symbol**.

---

---

## Adoption path: local first, GitHub alongside, then the cloud

gittem has to be useful **on day one without migrating anything**. People start on their own machines, keep GitHub (or GitLab) as their git host, and move to gittem cloud only when the value is obvious. Each stage delivers value on its own.

| Stage | What people run | Git host | Value they get |
|---|---|---|---|
| **1. Local, across your machines** | The `gm` binary on laptops and home or office machines (e.g., a Mac mini). One machine can act as your personal **hub** | GitHub stays | Faster agents (code intelligence, LSP, graph, context), a shared cache and identical environments across your machines, security and quality checks, and your machines as fast GitHub Actions runners |
| **2. Team hub alongside GitHub** | A team hub, self-hosted or in gittem cloud, used as a **sidecar** to GitHub | GitHub stays | Shared memory, inboxes and agent coordination; a team runner pool and distributed cache; intents layered over GitHub PRs; layered review posted to GitHub; previews, deploy tracking, observability, Slack and Linear |
| **3. Switch to gittem cloud** | gittem cloud (or a full self-hosted install) | gittem, with GitHub as an optional mirror | Everything that needs to own the repo: server-side workspaces at scale, enforcement on push, native intents, deploy-aware branches, registries, merge queue, multi-repo intents |

Principles for the path:

- **Same binary, same data model at every stage.** Moving from local, to team hub, to cloud is replication, not a re-setup. Nothing is lost when switching.
- **GitHub is a first-class citizen until people choose otherwise.** gittem reads from and writes to GitHub: PRs, checks, review comments, issues and Actions runners.
- **Some things have to match GitHub before stage 3 is worth switching to:** hosting, pull requests, review, issues, permissions, single sign-on and webhooks; reliability people trust with their main repository; and a way to bring years of issues, workflows and integrations along. New features don't make up for a gap here.
- **Each stage ships a short list, well.** The pillars above are the direction. They aren't a checklist for any one stage.
- **Switching is one command, and reversible.** `gm migrate --to cloud` moves the repos and their links. GitHub can stay as a two-way mirror for as long as a team wants.

## Roadmap at a glance

The roadmap follows the adoption path:

- **Stage 1 (v0): local, across your machines, next to GitHub.**
  - The `gm` binary and the personal hub
  - Code intelligence for agents (semantic store, graph, LSP, MCP, context plugins)
  - Memory and inbox
  - Smart cache and `gm run`/`gm up`
  - Quality and security packs
  - Structure checks
  - Device fabric
  - Rex
  - GitHub integration, including your machines as Actions runners
- **Stage 2 (v1): the team hub as a sidecar to GitHub.**
  - Shared memory, inboxes and agent coordination
  - Team runner pool and distributed cache
  - Intents over PRs
  - Layered review
  - Ephemeral environments and previews
  - Deploy tracking and observability
  - Slack and Linear
  - Compute broker and agent runtime
  - Native mobile app
- **Stage 3 (v2): gittem cloud.**
  - One-command migration
  - Native hosting features (server workspaces, push enforcement, deploy-aware branches, registries, merge queue)
  - Variants and mobile previews
  - Playbooks
  - ADE embeds
  - Fuzzing and compliance

Details: [Roadmap and targets](spec/09-roadmap.md).
