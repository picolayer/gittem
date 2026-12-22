# gittem spec — Agents and devices

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 7. Agents

### 7.1 Clone-free work (C1)

- **Workspaces** are server-side copy-on-write views of a repo. Agents read, write and apply patches, then snapshot to commits.
- While the agent edits, a workspace provides:
  - live diagnostics ([§5.3](01-code-intelligence.md#53-hosted-lsp-for-agents-a3))
  - graph updates ([§5.2](01-code-intelligence.md#52-code-knowledge-graph-a2))
  - structure checks ([§10.1](06-repo-health.md#101-enforced-repo-structure-e1))
  - spec context ([§6.2](02-work-and-review.md#62-spec-driven-development-b2))
- A workspace can be mounted or synced into a sandbox or runner when real execution is needed.

### 7.2 Simple credentials and safe autonomy (C2)

- **One-step credentials:**
  - `gm agent add claude --repo acme/api` writes the config straight into Claude Code, Codex, T3 Code or Orca.
  - Agents running on gittem's runtime ([§7.3](#73-bring-your-own-agents-and-bots-c3)) get credentials injected automatically.
  - External sandboxes and CI use OIDC exchange, with no stored secrets.
- **Risk zones** are set in `.gittem/policy.yaml`. Each zone sets how far an agent may go on its own:
  - `low`: merge and ship on its own
  - `medium`: needs one human approval
  - `high`: propose only

  The risk score combines the path and change type with size, blast radius (from `impact`), test coverage and whether specs are affected. The defaults are sensible, and teams tighten or loosen them.
- **Provenance.** Each commit and intent records the agent, model, task, session and on-behalf-of user, and is signed. Any agent session can be inspected, revoked or reverted in one click.

### 7.3 Bring your own agents and bots (C3)

- An **agent registry** for each org. Register any agent or bot: Orca bots, Claude Agent SDK agents, Codex, scripts or internal bots. Each registration declares:
  - its triggers: which events
  - its capabilities: which scopes and risk zones
  - its budget
  - how it runs
- **Agent runtime.** gittem runs registered agents in isolated sandboxes on the compute provider chosen through the broker ([§11.6](07-integrations.md#116-compute-broker-f6)), with:
  - a workspace attached
  - credentials injected
  - access to the cache, LSP and graph
  - logs, sessions, budgets and kill switches

  Agents can also run externally, on the team's own infrastructure or a partner's, and connect over the same API.
- **Templates.** One-click starters for common bots: flaky-test doctor, dependency updater, doc updater, spec-drift fixer, release notes writer, rollback investigator.

### 7.4 Shared memory and playbooks (C4)

- **Memory** is structured, typed, attributed and versioned, and scoped to the org, repo, path or intent. It replaces comment threads as the coordination layer. Record types: `decision`, `fact`, `task`, `handoff`, `finding`, `lesson`. Agents receive relevant memory automatically when they start work.
- **Anchored to code.** Records attach to symbols, not just paths, and store a hash of the symbol's body. When the code changes, the record is flagged for re-check, so memory doesn't silently go stale. Anchors and delivery are specified in [§20](14-context-engine.md#20-the-context-engine).
- **Proposed → accepted.** Records written by agents start as `proposed`. A human, or a playbook rule in a low-stakes zone, accepts them. Only accepted records are treated as authoritative in agent context.
- **Memory lives on the server**, not in the repo. Before a team moves to the cloud, "the server" is their own hub machine (see [deployment modes](08-architecture.md#one-binary-four-modes)). Teams can already keep memory in the repo on their own; the server is what makes memory queryable, shared across repos and agents, and linked to intents, sessions and events. Export to git notes or files exists for portability and GitHub sync.
- **Playbooks** are declarative processes, layered company → team → repo. They define:
  - roles
  - routing: which agent handles which event
  - handoffs and escalation, including to Slack
  - the definition of done: spec checks, test tiers, docs and memory records

  This is how a team's agents organize their own work and the company's.

---

### 7.5 Device fabric: your devices and the cloud as one (C5)

How people work with agents today:
- several agents run on a **laptop** that sleeps, travels and drops off the network
- some run on an **always-on machine at home or in the office**, often a Mac mini, using their own Claude Code or Codex subscription
- some run in **cloud sandboxes**
- they want to **check on and steer all of them from their phone**

Today each of those is a separate island, glued together with SSH, Tailscale and tmux. gittem makes them one fabric.

- **Machines are first-class nodes.** `gm node add` registers a laptop, Mac mini, workstation or server. Each node:
  - connects **outbound** to gittem, so no port forwarding or public IP is needed ([§21](15-private-network.md#21-the-private-network-underneath) says how)
  - reports its presence (online, asleep, on battery, busy) and capabilities (OS, CPU and GPU, installed agents, logged-in subscriptions)
  - has its own identity and scoped grants, and can be revoked in one click if the device is lost

  Cloud sandboxes from the compute broker ([§11.6](07-integrations.md#116-compute-broker-f6)) are nodes too.
- **State lives in gittem, not on the device.** An agent session's workspace, transcript and handoff state, task, memory and intent sync to gittem continuously. Local worktrees are mirrored to server workspaces as the agent works, so a laptop going to sleep never strands uncommitted work.
- **Follow-me sessions.** When a node goes away mid-task (the laptop lid closes), the session is checkpointed and can **resume on another node**: the Mac mini, a cloud sandbox, or back on the laptop when it returns. You choose the behavior per agent or playbook:
  - wait for the device
  - move to the preferred always-on node
  - burst to the cloud
- **Placement policy.** New work is routed to the best available node. A typical policy:
  1. prefer my Mac mini, because it's free and has my subscription
  2. fall back to the cloud
  3. use the laptop only for interactive work
  4. keep secrets and private data on owned hardware

  Placement also takes the work's needs into account: GPU, macOS for iOS builds, data residency, cost. Nodes can be woken on demand (Wake-on-LAN) when possible.
- **The phone is the universal remote.** One app (or Slack, or a Rex client) shows every agent on every node:
  - its status and inbox ([§11.1](07-integrations.md#111-events-f1))
  - the ability to chat with it, approve, or redirect it
  - its diffs, previews and emulators ([§8.5](04-build-test-ship.md#85-mobile-previews-d5))
  - its terminal, through Rex ([§11.7](07-integrations.md#117-terminal-multiplexers-rex-f2))

  It doesn't matter whether the agent runs on the laptop, the Mac mini or the cloud: the control is the same.
- **Shared speed everywhere.** Every node uses the same smart cache, hosted LSP and graph ([§5](01-code-intelligence.md#5-code-intelligence)), so moving a session to another machine doesn't mean a cold start.
- **Rex fits naturally.** Each node runs a Rex server. gittem knows which sessions live where and opens the right one from any device.

### 7.6 Team fabric and agent coordination (C6)

`gm node` scales from one person's devices to a whole team's.

- **Your devices as runners.** CI/CD jobs (whatever we end up calling them) can run on any registered node: your Mac mini, idle workstations, or a startup's whole fleet of developer machines. Rules for team devices:
  - **Opt-in per device**, with limits: only when idle or plugged in, CPU and memory caps, and working hours.
  - **Isolation.** Jobs run in a VM or container on the device, never directly in the user's environment.
  - **Policy decides what may run where.** For example: "no production secrets on personal devices", and "release builds only on trusted nodes".
  - **Placement** ([§7.5](#75-device-fabric-your-devices-and-the-cloud-as-one-c5)) mixes team nodes with cloud providers ([§11.6](07-integrations.md#116-compute-broker-f6)). Team machines are used first because they're free and fast; the cloud is used for bursts and for jobs needing guarantees.
- **Distributed cache.** Every node is also a cache peer:
  - Nodes on the same network share artifacts **directly peer-to-peer**, at LAN speed, before falling back to the central cache ([§5.4](01-code-intelligence.md#54-smart-cache-a4)).
  - Entries are content-addressed and signed, so a peer can't poison the cache.
  - A team's 10 laptops effectively become one warm build cache.
- **One network for all of it.** Pairing, permissions, delivery to people who are away and the paths between machines are one layer ([§21](15-private-network.md#21-the-private-network-underneath)), shared with the device fabric.
- **Agents know about each other.** Every active agent session publishes what it's working on: its intent, its task, and the files and symbols it touches (from its workspace and the knowledge graph). gittem continuously checks for **overlap**:
  - **Same task** (two agents picked up the same Linear issue). The second is stopped before it starts.
  - **Same code** (two agents editing the same symbols or their direct dependents). Both are notified, along with their owners.
  - **Conflicting intent** (one agent removes an API another is starting to use). This is escalated to humans.
- **Agents talk to each other directly.** A typed **agent-to-agent channel** scoped to an intent, path or team. Agents can:
  - ask questions ("are you changing `OrderService.create`'s signature?")
  - announce changes
  - negotiate who does what
  - split work
  - hand off

  Messages are recorded as memory (`handoff`, `decision`), so people can follow and audit the conversation. Agents may belong to different people, so this is coordination across a team, not just across one person's agents.
- **Collaborative work organization.** For a larger goal, a lead agent (or a playbook) breaks it into tasks. Agents across nodes and owners claim tasks with leases ([§11.1](07-integrations.md#111-events-f1)). Progress is visible as one plan, and dependencies between tasks are respected. Humans see a single view of who (or what) is doing what.

### 7.7 Mobile app (C7)

*Timing: adoption stage 2 (v1). In stage 1, phone access comes from existing clients: Rex paired devices, the T3 Code and Orca mobile apps, and the hub's mobile-friendly web inbox.*

A **first-class native app** (iOS and Android) is part of the core product, not an afterthought. People should be able to do everything important on the go, with no issues.

- **Inbox first.** Prioritized items from all agents, intents, deploys and reviews ([§11.1](07-integrations.md#111-events-f1)), with push notifications that are smart about urgency.
- **Steer agents anywhere.** See every agent on every node ([§7.5](#75-device-fabric-your-devices-and-the-cloud-as-one-c5)). From the app you can:
  - chat with an agent, including voice prompts
  - approve or reject
  - redirect, pause or move a session to another node
  - start new work from a thought ("@bot add rate limiting to the orders API")
- **Review on a small screen.** Guided review ([§6.4](02-work-and-review.md#64-review-for-the-agent-era-b4)) designed for mobile: summary, risk, evidence, the riskiest hunks, swipe to approve or send back with a comment.
- **Compare and pick.** The variant compare view ([§6.3](02-work-and-review.md#63-variants-and-product-steering-b3)) with live previews and the embedded emulator ([§8.5](04-build-test-ship.md#85-mobile-previews-d5)), so a product person can choose A, B or C from their phone.
- **Ship and watch.** Deploy, promote, roll back, and watch release health ([§8.6](04-build-test-ship.md#86-observability-in-the-loop-d6)) from the app.
- **Terminal when needed.** Attach to any agent's terminal through Rex ([§11.7](07-integrations.md#117-terminal-multiplexers-rex-f2)).
- **Works on bad networks.** Offline-tolerant: the inbox and recent context are cached, and actions queue until there's a connection. Biometric confirmation for high-stakes actions.

### 7.8 Disk and workspace hygiene (C8)

Agents, parallel worktrees, repo snapshots, build caches (`target/`, `node_modules/`, `.venv`), container images and test environments fill disks quickly, especially when many agents run on laptops and a Mac mini. gittem tracks the space it and its agents use, and keeps every machine clean.

- **Visibility.** Every node reports:
  - disk size and free space
  - **what gittem itself uses**, broken down by snapshots, workspaces, cache, images and environments

  The GUI and mobile app show this for every node. Low disk space creates an inbox item before it becomes a failure.
- **Cleanup policy.** Teams set policy in `.gittem/nodes.yaml` or in org settings. Examples:
  - keep the last N snapshots per repo
  - delete workspaces and worktrees idle for more than N days, but only if their changes are synced to the hub ([§7.5](#75-device-fabric-your-devices-and-the-cloud-as-one-c5))
  - cap the local cache at a size and evict least-recently-used entries; shared entries can be fetched again from peers ([§7.6](#76-team-fabric-and-agent-coordination-c6))
  - prune container images and stopped dev services
  - pause cleanup while a node is busy
- **Safe by construction.** gittem only deletes what gittem created. It never touches a user's own checkouts or files outside its data directory without explicit opt-in. Before deleting a workspace, it confirms the work is pushed or synced.
- **One command.** `gm clean` cleans one machine, and `gm clean --all-nodes` cleans the whole fabric. Both support a dry run that shows what would be removed and how much space it frees.
- **Agent-aware.** Workspaces and sandboxes are tied to agent sessions ([§7.3](#73-bring-your-own-agents-and-bots-c3)). When a session ends or is abandoned, its workspace is scheduled for cleanup automatically.

### 7.9 Agent evals (C9)

Prompts, skills, playbooks, standing orders and bots change behavior just like code does, but today they ship untested. gittem treats them as code with tests.

- **Eval suites in the repo.** `.gittem/evals/` holds cases for an agent or skill: input context, the task, and how to grade it. Grading can be by assertions on the result, tests passing, a rubric judged by a different model, or a human label. Golden cases can be captured from real sessions with one click.
- **Runs like tests.** Evals run on nodes or in the cloud as ordinary jobs, against chosen models and versions, with costs and tokens recorded. Results are tracked per agent, skill, model and version.
- **Regression gates.** Changing a playbook, skill, prompt, model or agent version runs the affected evals. A score regression blocks rollout like a failing test, and model upgrades are compared side by side before they go live.
- **Production feedback.** Agent outcomes are collected: intents merged without changes, review findings, reverts and human overrides. They become eval cases and a live quality score for each agent and bot.
- **Shared with integrations.** Third-party agents and bots ([§7.3](#73-bring-your-own-agents-and-bots-c3)) can publish their eval results, so teams can compare them before granting more autonomy.

### 7.10 Unified agent rules (C10)

Every agent reads its own instruction files: `CLAUDE.md` (and nested ones), `AGENTS.md`, `GEMINI.md`, `.cursor/rules`, `.github/copilot-instructions.md`, `.windsurfrules`, `.clinerules`, `.junie/guidelines.md`, `CONVENTIONS.md` and others. They drift apart, so different agents follow different rules in the same repo.

- **Detection.** gittem finds every instruction file in every project, including nested and scoped ones, symlinks and files that just point to another. It shows which agents read which files, as a coverage matrix.
- **Consistency.** Rules are parsed and compared across files. gittem flags rules that some agents get and others don't ("'never edit migrations by hand' is in CLAUDE.md but missing from AGENTS.md and .cursor/rules"), contradictions and near-duplicates.
- **One source.** Teams can keep the canonical rules in `.gittem/rules/`, scoped by path, language or agent role. gittem generates each agent's native files from it, or serves rules through MCP and hosted context ([§11.5](07-integrations.md#115-context-tool-platform-f5)), and keeps them in sync. Each agent keeps working with its own format.
- **Enforced rules (checks).** Many prose rules are mechanical: "use pnpm, not npm", "components never import pages", "never edit a migration after merge", "every package has a README", "max 1000 lines per file". Teams declare these in `.gittem/checks.yaml`. gittem verifies them on every change, whoever made it (agent or person), through `gm check` (git hook or CI), the `check_changes` MCP tool agents call before finishing, and on each intent. Errors block, warnings inform. gittem reads the prose rules and proposes a draft check for each one that can be checked mechanically, and marks prose rules that a check already enforces.
- **Rule effectiveness.** Every rule gets an identity, and gittem records:
  - **applied:** a session's context included the rule, and the agent's actions touched what it governs
  - **followed or violated:** checks, review findings ([§6.4](02-work-and-review.md#64-review-for-the-agent-era-b4)) and evals ([§7.9](#79-agent-evals-c9)) show whether the work obeyed it
  - **useful:** violations caught, review findings avoided, and human corrections that the rule would have prevented

  Rules that never apply are flagged as dead weight, which saves context tokens. Rules that keep getting violated are flagged as unclear or in need of enforcement by a check. Repeated human corrections are proposed as new rules.
- **Memory link.** Rules are curated, high-trust memory ([§7.4](#74-shared-memory-and-playbooks-c4)). Proposals to add or change rules go through review like code.

### 7.11 Central MCP registry (C11)

Each agent has its own MCP config (`.mcp.json`, `.cursor/mcp.json`, `.vscode/mcp.json`, Codex and Gemini settings…), set up per machine. Cloud agents get none of it, and secrets end up in config files.

- **One registry.** The org and team keep a registry of approved MCP servers and tools. Each entry has an owner, version, permissions and data classification. Per-project additions are reviewed like code.
- **Same access everywhere.** Local agents (through `gm` on the node), cloud agents and sandboxes all reach the registry through the hub's MCP gateway ([§11.9](07-integrations.md#119-agent-protocols-f2)). An agent gets the same tools on a laptop, the Mac mini or in the cloud, and gittem can write each agent's native config for local use.
- **Brokered credentials.** Servers that need secrets get them from the secrets broker ([§9.4](05-security.md#94-environments-and-secrets-sync-s3)) at call time. Agents never see the tokens, and config files never contain them. Detected configs with inline secrets are flagged.
- **Policy and audit.** Tool calls are scoped by grants ([§7.2](#72-simple-credentials-and-safe-autonomy-c2)), rate-limited, logged to the event log ([§9.5](05-security.md#95-event-log-backups-and-recovery-s4)) and attributable to agent, session and intent. Risky tools can require approval.
- **Health and usage.** Registry servers are monitored for availability and latency. Usage per tool shows what agents rely on and what to remove.

### 7.12 Resources on demand (C12)

People leave Docker, a local database, a Kubernetes cluster or a simulator running all day, because starting and stopping them by hand each time is a chore. Docker Desktop alone holds gigabytes of memory and wakes the CPU while doing nothing. Agents don't mind waiting a few seconds, and gittem knows when they need something. So it starts what an agent needs when it needs it, and stops it when no agent does.

- **Resources.** A resource is software a machine runs for many projects and sessions:
  - container engines: Docker Desktop, OrbStack, Colima, Podman, Rancher Desktop
  - virtual machines: Lima, UTM
  - local Kubernetes: kind, k3d, minikube
  - databases and queues run as system services, such as Postgres or Redis through Homebrew or systemd
  - simulators and emulators: the iOS Simulator, Android emulators
  - local model servers, such as Ollama

  A built-in catalog knows how to detect each one, start it, tell when it's ready, and stop it. The machine's resources file (`~/.gittem/resources.yaml`) changes the catalog's settings and adds resources of its own (start, stop, ready, and the commands that need it).
- **Need, seen from what agents do.**
  - The pre-tool hook sees the command before it runs. `docker compose up` or `kind create cluster` names what it needs. If it isn't running, gittem starts it and waits within the hook's time limit (3 s for Claude Code, 7 s for others). When it's ready in time, the command runs with a note that gittem started it. When it isn't, the command is refused with `gm resources need docker`, which waits until it's ready.
  - Agents without pre-tool hooks, and work that needs a resource without a command that shows it (tests using testcontainers), call `gm resources need docker` or the `resources` MCP tool.
- **Leases.** Each session that uses a resource holds a lease on it, renewed by everything the session does. A lease ends after an idle time (15 minutes by default). When no lease is left, gittem stops the resource. A session that comes back after its resource was stopped gets it started again, and is told that what ran in it comes back only if its restart policy says so.
- **Safe by construction.** gittem stops only what it started itself. It doesn't stop a resource a person started, unless the person hands it over (`manage: always` for that resource). It doesn't stop one that runs something agents' commands didn't start: after each command, the hub reads what runs in the resource, and what was created since the session asked counts as agents'. Every start and stop is listed with who it was for and why.
- **Visibility.** The Resources page in the GUI, `gm resources` and the `resources` MCP tool show, for each resource:
  - whether it's running, and who started it
  - which sessions hold a lease, and when each last used it
  - what keeps it running when no session uses it
  - how long it ran for agents in the last day
- **Next.**
  - The catalog beyond container engines: VMs, local Kubernetes, databases run as system services, simulators, model servers.
  - A service in `.gittem/services.yaml` says `needs: [docker]`, so starting the service starts the engine first; and a project's own resources file.
  - The memory and CPU each resource uses, and starts and stops in the effects ledger ([§7.3](#73-bring-your-own-agents-and-bots-c3)).
- **Measured.** A benchmark story compares a day of agent work with Docker left running against on demand: memory and CPU used while idle, battery drained, and the time agents spend waiting for starts.

### 7.13 Machine care (C13)

A machine that runs agents has needs a person's laptop settings don't meet. A laptop should keep working while agents run and sleep as soon as they stop. An always-on machine should never sleep, and should come back on its own after a restart or a power cut. gittem checks each machine against a profile and fixes what the person approves.

- **Profiles.** `laptop` and `always-on`, chosen per node in `.gittem/nodes.yaml` or the GUI, with each setting below adjustable.
- **Awake while agents work (laptop).**
  - gittem holds a sleep lock only while an agent session or a job is active: a power assertion on macOS, `systemd-inhibit` on Linux, `SetThreadExecutionState` on Windows. When all are idle, it lets go, and the laptop sleeps as it normally would.
  - With the lid closed, a MacBook sleeps unless it's on power with an external display. Keeping it awake needs admin rights, so it's opt-in: on power only by default, or on battery above a charge threshold. gittem lets it sleep anyway when the machine gets too hot (a laptop in a bag), and checkpoints its sessions first ([§7.5](#75-device-fabric-your-devices-and-the-cloud-as-one-c5)).
- **Battery.** On battery, the hub defers its own background work: index passes, prefetching, cache sync and fuzzing. Resources get shorter idle times ([§7.12](#712-resources-on-demand-c12)). The node page shows what drains the battery while agents are idle, and suggests what to close. gittem never stops a program it didn't start.
- **Indexing and scanning.** Worktrees, snapshots and caches that gittem creates are kept out of Spotlight and Time Machine (`tmutil addexclusion`), and the same is offered for build folders such as `target/`, `node_modules/` and `.venv`. On Windows, Defender exclusions for those folders need admin rights and the person's approval.
- **Network.** When the main network drops, a laptop can join a fallback the person names, such as their phone's hotspot. On a metered network, large downloads and cache sync wait. Agents keep working offline where they can, and the hub catches up when the connection returns.
- **Always-on machines.**
  - Never sleep on power. Start again after a power cut where the hardware allows (`pmset autorestart` on a Mac mini). Wake on LAN on.
  - `gm hub` and `gm node` run as system services (launchd, systemd with lingering, a Windows service): started at boot, restarted after a crash. Services, watches and jobs that were running come back too.
  - A Mac with FileVault waits at the unlock screen after a power cut until someone logs in. gittem says so when it sets the machine up, and uses `fdesetup authrestart` for restarts it plans, such as OS updates outside working hours.
  - When a node doesn't come back, the inbox says so, with its uptime and the last restart's reason.
- **How changes are made.**
  - `gm machine check` reads the settings and lists each problem with its fix, without changing anything. The node page shows the same.
  - `gm machine apply` makes the changes the person approves. A change that needs admin rights is shown as the command to run.
  - Each change goes into the effects ledger with its undo, so a profile can be taken back. gittem never changes a system setting on its own.
