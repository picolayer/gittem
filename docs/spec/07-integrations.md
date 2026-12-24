# gittem spec — Integrations

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 11. Integrations (the core)

### 11.1 Events (F1)

A typed, ordered, durable stream, delivered by webhooks, SSE, gRPC streams, MCP notifications and the SDK, with replay cursors. Event families:

- `intent.*`, `variant.*`, `change.*`, `review.*`
- `check.*`, `test.*`, `spec.*`, `structure.*`
- `artifact.*`, `release.*`, `deploy.*`, `env.*`
- `memory.*`, `agent.*`, `policy.escalation`

Any event can **start or resume an agent session** through the registry ([§7.3](03-agents-and-devices.md#73-bring-your-own-agents-and-bots-c3)) or a playbook ([§7.4](03-agents-and-devices.md#74-shared-memory-and-playbooks-c4)).

Events are what make **proactive, independent agents** possible. Agents don't only wait to be prompted; they watch, triage and act on their own. Event features:

- **Inboxes.** Every human and every agent has an inbox: a prioritized, deduplicated queue of events that need its attention. Examples:
  - "your intent's check failed"
  - "a spec you own drifted"
  - "you were mentioned"
  - "a deploy you shipped rolled back"
  - "a memory record needs acceptance"

  Agents work through their inbox the way a person works through email. Humans see theirs in the web UI, Slack or Rex. Items can be snoozed, delegated to another agent, or escalated.
- **Mention a bot anywhere (like @grok).** `@bot-name do X` works in every place work happens:
  - review comments and findings
  - Slack threads
  - Linear issues
  - commit messages
  - memory records
  - the CLI

  The mention becomes an inbox item for that bot. The bot replies in the same place, and its work is tracked as an intent or task. Any registered agent ([§7.3](03-agents-and-devices.md#73-bring-your-own-agents-and-bots-c3)) can be mentionable.
- **Standing orders.** Long-lived subscriptions, defined in playbooks or `agents.yaml`. Examples:
  - "whenever a `test.flaky_detected` fires in `services/payments`, investigate and quarantine"
  - "every Monday, propose dependency updates"
  - "watch error rates after every deploy for 1 hour"

  Each order sets a trigger (an event filter or a schedule), the agent, a scope and a budget.
- **Reliable delivery for autonomous work:**
  - at-least-once delivery, with idempotency keys
  - **leases**, so only one agent claims an item and it is released if that agent dies
  - debounce and batching (e.g., 20 failed checks become 1 inbox item)
  - priorities
  - rate limits per agent
  - a dead-letter queue that escalates to a human
- **Autonomy follows risk zones.** A proactive bot can act on its own only in low-stakes zones ([§7.2](03-agents-and-devices.md#72-simple-credentials-and-safe-autonomy-c2)). Anything else lands as a proposal in a human's inbox, so independent agents stay safe by construction.
- **Visibility.** Every proactive action links back to the event that triggered it, so "why did this bot do that?" is always answerable.

### 11.2 First-party integrations (F2)

| Category | Integrations | What "deep" means |
|---|---|---|
| **Coding agents** | Claude Code, Codex, T3 Code, Orca; any MCP client | One-step credentials; MCP server (workspaces, graph, LSP, memory, intents); hooks and plugins; events resume sessions |
| **Internal ADEs** | Any custom environment a company builds | Public API and SDKs; LSP over WebSocket; embeddable web components (intent view, review, variant compare, emulator); OAuth apps; event subscriptions |
| **Messaging** | Slack first, then Microsoft Teams and Discord | Each intent gets a mirrored thread. Users can request work ("@gittem build 3 variants of…"), approve or pick variants, and receive rollback alerts. Playbook escalations go to the right channel or person |
| **Trackers** | Linear first, then Jira and GitHub Issues | Two-way issue ↔ intent link; status sync through the lifecycle; spec and evidence links; triage agents |
| **Hosting** | Cloudflare, Vercel, Fly.io, AWS; Neon | One-click connect; previews per intent and variant; deploy tracking; health gates; rollback |
| **Mobile** | Appetize, BrowserStack, AWS Device Farm; TestFlight, Firebase, Expo | Embedded emulators; device distribution; e2e recordings |
| **Observability** | BetterStack, Sentry, Datadog, Firebase; Grafana, Honeycomb, PostHog through the SDK | Errors, logs, traces and metrics linked to code, intents and deploys; agent access; health gates; auto-triage ([§8.6](04-build-test-ship.md#86-observability-in-the-loop-d6)) |
| **Spec systems** | AEL, Spec Kit, OpenSpec, Kiro-style, default | Spec adapters ([§6.2](02-work-and-review.md#62-spec-driven-development-b2)) |
| **Terminal multiplexers** | Rex first, then tmux and zellij | An intent opens as a ready-made session, cloud workspaces show up as attachable hosts, and events flow both ways ([§11.7](#117-terminal-multiplexers-rex-f2)) |

**Next, in order.** GitHub is built ([§11.8.1](#1181-mirror-mode-built)). The first three after it help one person with several machines, before there is a team hub:

1. **Tailscale:** find your machines on the tailnet and join them as nodes, with no port open to anyone else. It works before gittem's own [network layer](15-private-network.md) does, and stays as one way to reach a machine after.
2. **GitLab and Forgejo** as origins, in the same mirror mode. Gitea and Bitbucket after them.
3. **What agents cost:** tokens and money per session, worktree and pull request, read from the logs agents keep on the machine. gittem doesn't sit between an agent and its model ([§11.4](#114-ades-what-people-like-and-what-gittem-should-do-about-it-f4)).

Candidates after that, for what the table doesn't name: phone alerts through ntfy or Pushover; PagerDuty, incident.io and OpenTelemetry; Buildkite and CircleCI runs in the mirror; Turborepo's remote cache; Figma; Notion. Each waits until someone needs it.

### 11.3 Integration SDK (F3)

- SDKs in Go, TS, Python and Rust.
- Every extension point uses the same interface as first-party integrations:
  - event subscriptions
  - providers: deploy, env, mobile, spec, check, notification and tracker
  - UI embeds
  - tool adapters
  - cache clients
- There will be a public integration catalog.

---

### 11.4 ADEs: what people like, and what gittem should do about it (F4)

How T3 Code, Orca and similar ADEs are used today, and why people like them:

| What users like | Seen in | What it means for gittem |
|---|---|---|
| **One worktree per task or thread**, so agents never trip over each other | T3 Code, Orca, Conductor, Superset | Workspaces ([§7.1](03-agents-and-devices.md#71-clone-free-work-c1)) are server-side worktrees. An ADE asks gittem for one instead of managing local worktrees. |
| **Bring your own subscription.** No token reselling, and code goes straight to the model provider | T3 Code, Orca | gittem never sits between the agent and its model. We provide context, tools and state, not inference. |
| **Many agents, one prompt, compare, keep the best** | Orca | This is variants ([§6.3](02-work-and-review.md#63-variants-and-product-steering-b3)) at the code level. "Send this intent to 5 agents" is a first-class operation, with an evidence-based comparison. |
| **Any agent**: Claude Code, Codex, OpenCode, Cursor, ACP-compatible agents | T3 Code, Orca | Speak MCP and ACP (Agent Client Protocol). Never assume a specific agent. |
| **Review the diff, comment on lines, send the comments back to the agent** | Orca, T3 Code | Comments are structured `finding` records ([§7.4](03-agents-and-devices.md#74-shared-memory-and-playbooks-c4)) that agents consume directly. The ADE shows them; gittem stores them. |
| **One click from worktree to PR** | T3 Code | One click from workspace to intent, with checks, previews and evidence starting automatically. |
| **Approve from your phone**, start at a desk and finish elsewhere | T3 Code, Orca | Every approval and decision is an API call and an event, so any mobile client, Slack or the ADE's own app can drive it. |
| **Remote machines and cloud VMs** | T3 Code, Orca | Workspaces and sandboxes come from the compute broker ([§11.6](#116-compute-broker-f6)), so the ADE doesn't need its own cloud. |
| **Bots that take work from Slack, Linear or GitHub** | Orca | The agent registry and playbooks ([§7.3](03-agents-and-devices.md#73-bring-your-own-agents-and-bots-c3), [§7.4](03-agents-and-devices.md#74-shared-memory-and-playbooks-c4)) make this a platform feature any ADE can use. |

What gittem must avoid:

- **Being "another operator surface".** A common criticism of ADEs is that each one adds yet another place to manage agents. gittem is **not an ADE**. It is the backend that ADEs share, plus a web UI for review, intents and admin.
- **Locking users in.** Several tools in this category have already shut down or been acquired, and users were stranded. With gittem, intents, memory, sessions and workspaces live on the server, so switching ADEs means opening the same intent in a different client.

The **ADE backend API** provides:

- workspace and worktree lifecycle
- agent session state and handoff between agents
- diffs, review and findings
- multi-agent fan-out and comparison
- approvals
- events

It also comes with embeddable UI components ([§11.2](#112-first-party-integrations-f2)), so a startup can build an ADE on gittem in weeks instead of building git plumbing for months.

### 11.5 Context-tool platform (F5)

Tools like sgx (project memory plus a code index, delivered through hooks and MCP) and GitNexus (code knowledge graph) are being rebuilt by thousands of people. Each one builds the same three things:

1. **An index**: tree-sitter parsing, a symbol and call graph, sometimes embeddings, stored locally in SQLite.
2. **A memory store**: notes, decisions and gotchas anchored to code.
3. **Context delivery**: hooks into each agent (prompt submit, file open, grep) plus an MCP server, wired up separately for Claude Code, Codex, OpenCode and others.

gittem provides all three as shared primitives, so a context tool becomes a **plugin** instead of a stack:

- **Index access.** Plugins query the semantic store and knowledge graph ([§5.1](01-code-intelligence.md#51-semantic-code-store-a1), [§5.2](01-code-intelligence.md#52-code-knowledge-graph-a2)) instead of building their own. Plugins can also add their own node and edge types, for example "this endpoint is owned by team X".
- **Memory access.** Plugins read and write typed memory records ([§7.4](03-agents-and-devices.md#74-shared-memory-and-playbooks-c4)), with anchoring, drift detection and the proposed → accepted flow included. Plugins can register their own record types.
- **Context delivery protocol.** gittem defines context injection points once:
  - `on_prompt`
  - `on_file_open`
  - `on_search`
  - `on_edit`
  - `on_review`

  gittem then delivers these through every supported agent's native mechanism: Claude Code hooks, Codex config, MCP, ACP. The moments, budgets and selection rules are in [§20](14-context-engine.md#202-context-at-the-moment-its-needed). A plugin returns ranked context within a token budget, and gittem merges the results from multiple plugins.
- **Local mode.** The `gm` daemon runs the same plugins locally against cached data, so tools that are local-first today (like sgx) keep working offline.
- **Distribution.** A plugin catalog: install a plugin per org or repo with one command, with scopes and permissions declared like any integration.
- **Import.** Importers for existing formats, such as `.sgx/notes/` and GitNexus-style MCP tool names, so teams can move without losing what they've built.

This makes gittem the obvious place to build the next sgx: you skip the index, storage and agent wiring, and get every gittem team as potential users.

### 11.6 Compute broker (F6)

gittem is the **middle layer for compute**. Teams and startups choose where jobs and agents run, and gittem handles the rest.

| Kind | Providers (examples) | How they plug in |
|---|---|---|
| **CI runners** | boat (`runs-on: boat`, snapshots, forkable VMs), Blacksmith, Depot, Namespace, Ubicloud, WarpBuild, RunsOn (in your own AWS) | A runner provider adapter: start a job, stream logs, collect results, tear down |
| **Agent sandboxes** | boat, E2B, Daytona, Modal (GPUs), Vercel Sandbox, Morph, Runloop | A sandbox provider adapter: create, snapshot, fork, exec, mount a workspace, destroy |
| **gittem native** | Our own Firecracker microVMs | The default when nothing else is configured |
| **Self-hosted** | Your own machines, Kubernetes, or your own cloud account | The same adapter interface |

- **One setting:**

  ```yaml
  # .gittem/compute.yaml
  ci:
    default: blacksmith
    e2e: boat            # snapshot/fork for fast e2e envs
  agents:
    default: e2b
    gpu: modal
  fallback: [gittem, depot]
  constraints:
    region: eu           # data residency
  ```

- **Selection policy.** Choose per test tier, agent or job by capability (GPU, macOS, Windows, ARM), region, speed and cost. Fail over automatically when a provider is down or shuts down. BuildJet and Cirrus CI both shut down in 2026, which shows why this abstraction is worth having.
- **Everything follows the job.** Whatever provider runs a job, gittem:
  - mounts the workspace
  - injects scoped credentials
  - points tools at the smart cache ([§5.4](01-code-intelligence.md#54-smart-cache-a4)) and the hosted LSP and graph
  - collects structured results and provenance
- **Bring your own account.** Teams connect their own provider accounts, and gittem never resells compute. This fits the open-source model and keeps provider relationships direct.
- **For compute startups:** implement one adapter and every gittem team can select you. This is a reason for runner and sandbox startups to support gittem first.

#### 11.6.1 Cloud computers for AI agents

There are now dozens of providers that rent agents a computer by the second. They fall into three shapes, and gittem should integrate all three through one adapter:

| Shape | What the agent gets | Providers (examples) |
|---|---|---|
| **Code sandboxes** | A Linux microVM or container with a shell, filesystem and network policy; snapshot, fork, pause | E2B, Daytona, Modal Sandboxes, Vercel Sandbox, Cloudflare Sandbox SDK, Morph Cloud, Runloop, Fly.io Machines, CodeSandbox SDK, Northflank, Blaxel, Beam, Freestyle |
| **Desktops for computer use** | A full VM with a screen, mouse and keyboard, for agents that drive GUIs | Scrapybara, Cua, E2B Desktop, AWS Bedrock AgentCore, Orgo |
| **Browsers** | A remote headless or headful browser session | Browserbase, Steel, Hyperbrowser, Anchor Browser, Cloudflare Browser Rendering |

- **They become nodes.** A sandbox from any provider boots `gm node` (or attaches over the provider's exec API). It shows up in the device fabric like a laptop or a cloud machine (kind `sandbox`, labelled with its provider), so placement, jobs, logs, worktree sync, the smart cache and the MCP tools work unchanged. When the job or agent session ends, the hub tears it down.
- **The adapter.** `create(spec) → sandbox`, `exec`, `upload/download` (or mount the workspace), `snapshot`, `fork`, `pause/resume`, `ports` (preview URLs), `screen` (desktops: screenshot and input), `destroy`, and `usage` for cost. Capabilities are declared, so the selection policy can ask for "GPU", "desktop", "fork in under 1 s" or "EU region".
- **Agent providers bring their own.** Coding-agent products (Claude Code on the web, Codex cloud, Devin, Cursor background agents, Jules, Factory) run in their own cloud computers. gittem integrates with those sessions rather than replacing them: their sandbox joins as a node for the duration of the task, and its changes, logs and checks land in gittem like any other job.
- **Snapshots are the product.** The expensive part is a warm environment (dependencies installed, index built, caches primed). gittem builds that snapshot once per commit through `env.yaml`, and each provider forks from it, so an agent starts in seconds on any of them.
- **Policy follows the work.** Credentials are scoped and injected per task; egress rules and secret scanning apply to every provider; cost and time are recorded per intent, so teams can compare providers on their own workload.
- **Order.** Docker on the hub's machine (exists today as the local "cloud" node), then E2B and Daytona (most used for coding agents), Modal (GPUs), Vercel Sandbox and Cloudflare (close to where previews deploy), then desktops (Scrapybara, Cua) and browsers (Browserbase, Steel) for UI testing agents.

### 11.7 Terminal multiplexers: Rex (F2)

Many developers run their agents inside a terminal multiplexer rather than an ADE. Rex is becoming popular for this. It is a multiplexer with:

- sessions, tabs and panes
- remote servers reached over SSH or Tailscale
- paired devices, including phones
- port forwarding and file copy
- a typed server API
- an event stream
- Lua actions
- pluggable block types that provide their own methods and events

This means Rex can be integrated much more deeply than tmux.

**Integration ideas, from simplest to deepest:**

1. **`gm open <intent>` builds the session.** One command creates a Rex session named after the intent, with:
   - a pane running the chosen agent
   - a shell in the mounted workspace
   - a test watcher
   - logs from the ephemeral environment
   - preview ports forwarded with `rex fwd`

   The layout is defined per repo in `.gittem/rex.lua` or a simple YAML layout, so every engineer and agent starts from the same setup.
2. **Cloud workspaces and sandboxes become Rex hosts.** Every gittem workspace or agent sandbox, on any provider from the compute broker ([§11.6](#116-compute-broker-f6)), runs a Rex server. Humans can then:
   - attach to a running agent from a laptop or phone
   - watch it
   - take over a pane
   - hand it back

   Nothing has to be cloned locally. This is the terminal version of the ADE's "remote machine" feature.
3. **Events in both directions:**
   - **gittem → Rex:** an agent is blocked, a check failed, a variant is ready, or an approval is needed. The Rex client gets a notification, a badge or a focus action that jumps straight to the right session and pane.
   - **Rex → gittem:** pane exit statuses, test runs and custom block events are attached to the agent session and intent as activity and evidence.
4. **gittem block types.** gittem ships native Rex blocks next to the terminals:
   - an intent status and checks panel
   - a structured review and findings view
   - a variant picker
   - a memory browser for the current path

   Each block exposes methods that agents can call through `rex block call`.
5. **Agent session recording.** An opt-in recording of agent panes is attached to the session's provenance, so a reviewer can replay what the agent did.

**To verify with the Rex team:**
- whether third-party block creators can be registered
- how to package a Rex server into sandbox images
- the best way to deliver notifications to paired phone clients

### 11.8 GitHub and GitLab coexistence (F2)

In adoption stages 1 and 2 (see the [vision](../VISION.md#adoption-path-local-first-github-alongside-then-the-cloud)), GitHub, and later GitLab, remains the git host. gittem must add value without asking anyone to move. Integration happens through a GitHub App, or a personal token in local mode:

- **Works on any clone.** `gm` works in an existing GitHub checkout with no repo changes. It indexes, caches and runs checks locally. An optional `.gittem/` folder adds config.
- **Your machines as Actions runners.** `gm node` can register machines as **GitHub Actions self-hosted runners** with the shared cache, toolchains and container layers already warm. This is immediate CI speedup with no workflow rewrite. `gm run` jobs can also be called from existing workflows.
- **Results land in GitHub.** Quality, security and structure findings, and the layered review, are posted as **check runs and PR review comments**. Teams can make them required checks through branch protection.
- **Intents over PRs.** In stage 2, an intent wraps one or more PRs (stacked PRs for stacks), plus the Linear or GitHub issue, previews, evidence and memory. Status syncs both ways.
- **Events from GitHub.** Webhooks (team hub) or polling (local) turn PR, review, check and issue activity into gittem events, inbox items and agent triggers.
- **Migration when ready.** `gm migrate --to cloud` moves the following:
  - repos with full history
  - open PRs, which become intents
  - review history, as findings and memory
  - branch protections and CODEOWNERS, which become policy and risk zones
  - Actions workflows, which become `env.yaml` jobs, with the fallback described in open question 20
  - webhooks and integrations

  A **two-way mirror** keeps GitHub in sync for as long as the team wants, so tools that still point at GitHub keep working.

#### 11.8.1 Mirror mode (built)

The first slice exists: a project whose `origin` is on GitHub shows, in gittem, its open and recently merged pull requests (checks state, review decision, size, branch), its CI/CD workflow runs (latest per workflow, pass rate), its open issues and its project boards (open items per status column). Agents get the same through the `github` MCP tool.

- **Auth stays local:** `GITHUB_TOKEN` / `GH_TOKEN`, or the signed-in `gh` CLI. The token is used only for requests to GitHub, never stored or returned. Or a GitHub App the organization makes for its hub from a manifest: read access, a request limit of its own, the key kept on the hub.
- **Cheap on rate limits:** every read goes through one client that asks whether an answer changed (`ETag`), keeps what can't change, paces itself, leaves a fifth of a person's limit to their other tools and waits when GitHub refuses. One GraphQL request per section, in parallel (about 2 s on a 280-PR monorepo), cached for a minute and refreshed in the background; the hub reads every project once at start, so the page opens instantly.
- **Provider-neutral model.** Change requests, pipeline runs, issues and boards are gittem types. GitLab (merge requests, pipelines, issues, issue boards), Bitbucket, Azure DevOps and Gitea/Forgejo are adapters that fill the same types. Linear and Jira fill issues and boards the same way.
- **Next:** GitHub's webhooks instead of polling (roadmap I14), write actions (comment, re-run a workflow, merge when green) with the user's grant, and linking PRs and runs to the code graph (which services and tests a PR touches, which failing job maps to which change).

### 11.9 Agent protocols (F2)

gittem speaks the protocols agents and ADEs use, at their current versions.

- **MCP (Model Context Protocol).** We target the **2026-07-28 revision**, the stateless core informally called "MCP v2", and stay compatible with 2025 clients. Concretely:
  - **Stateless requests.** Every request carries its protocol version in `_meta`, with no session handshake required. Older clients that still send `initialize` keep working.
  - **Streamable HTTP on the hub** at `/mcp`, so agents on any node, sandbox or ADE can connect without a local binary. Routing headers (`Mcp-Method`, `Mcp-Name`) let gateways enforce policy per tool. The stdio server `gm mcp` remains for local use.
  - **Authorization.** Grants ([§7.2](03-agents-and-devices.md#72-simple-credentials-and-safe-autonomy-c2)) are issued through the spec's OAuth-based authorization, so MCP access is scoped and revocable like every other credential.
  - **Extensions** for gittem-specific capabilities: events and inbox subscriptions, and context delivery ([§11.5](#115-context-tool-platform-f5)).
- **ACP (Agent Client Protocol)** for ADEs that drive agents ([§11.4](#114-ades-what-people-like-and-what-gittem-should-do-about-it-f4)).
- **Agent-to-agent.** We evaluate A2A for the agent channel ([§7.6](03-agents-and-devices.md#76-team-fabric-and-agent-coordination-c6)). This is open question 14.

`gm mcp` speaks the 2026-07-28 revision and the 2025 ones over stdio. The hub serves the tools that read code [over HTTP](../reference/mcp.md#over-http), with a key per machine; grants through the spec's OAuth-based authorization, and tools about an agent's own change, are left.
