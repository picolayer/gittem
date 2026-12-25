# gittem spec — Roadmap and targets

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 14. Roadmap

The roadmap follows the [adoption path](../VISION.md#adoption-path-local-first-github-alongside-then-the-cloud). Each stage must be valuable on its own: people use gittem locally and next to GitHub first, then switch to gittem cloud.

Settings live in one file, `gittem.toml` ([reference](../reference/config.md)). Where this spec names a file of its own for something that isn't built yet (`env.yaml`, `policy.yaml`, `structure.yaml`, `compute.yaml` and the like), it will be a section of that file.

### Stage 1 (v0): local, across your machines, GitHub stays

**Promise:** install `gm`, keep using GitHub, and your agents, builds and checks get faster and safer across all your machines.

1. **`gm` binary in local, node and hub modes.** `gm node add` for laptops and a home or office machine; personal hub (memory, inbox, events, cache index).
2. **Code intelligence locally:**
   - Semantic store: canonical parsers for Rust, Python, TS and Go, plus tree-sitter
   - Knowledge graph (`context`, `impact`, `query`, `detect_changes`)
   - LSP for agents
   - MCP server
3. **Agent integrations.**
   - Claude Code (MCP, hooks, plugin)
   - Codex adapter
   - The context delivery protocol ([§11.5](07-integrations.md#115-context-tool-platform-f5)), with one reference plugin
   - The sgx notes importer
4. **Memory v1 and inbox v1** on the hub. Spec adapters: AEL and the gittem default.
5. **Same environment everywhere:**
   - `env.yaml`
   - `gm run`, `gm up`, `gm shell`
   - The smart cache, shared peer-to-peer across your machines
   - Container builds with a shared layer cache
   - Importers for devcontainer and docker-compose
6. **Quality, security and structure checks locally:**
   - Clone detection, complexity, dead code
   - SAST, dependency scanning with reachability, secret scanning
   - Structure rules

   They run in git hooks, as live feedback in agents' worktrees, and as findings.
7. **Device fabric v1.** Presence, continuous worktree sync to the hub, follow-me sessions between your machines, placement policy. No mobile app yet. On the go, people use what they already have: Rex paired devices ([§11.7](07-integrations.md#117-terminal-multiplexers-rex-f2)), the T3 Code and Orca mobile apps, and the hub's web inbox, which works in a phone browser.
8. **GitHub integration:**
   - Works on any clone
   - Your machines as Actions self-hosted runners with a warm cache
   - Findings posted as checks and PR comments
   - GitHub events in the inbox
9. **Rex integration:** `gm open`, machines as Rex hosts, events both ways.
10. **MCP 2026-07-28** (stateless): done, for `gm mcp` over stdio and for the code tools at `/mcp` on the hub ([over HTTP](../reference/mcp.md#over-http)).
11. **Disk and workspace hygiene v1:**
    - per-node disk and gittem usage
    - `gm clean` with dry run
    - cleanup policy
12. **Env and secrets v1:**
    - `env.yaml` secrets by name
    - pull from AWS Secrets Manager and 1Password
    - injection into local runs, jobs and agents without exposing values
13. **Projects:**
    - add local repos to a hub
    - per-project index and jobs
    - project switcher in the GUI and MCP
14. **Agent rules and MCP detection:**
    - find every agent instruction file and MCP config
    - coverage matrix and consistency findings
15. **Desktop app:**
    - native window for the hub GUI
    - menu bar presence that keeps this machine a node
    - starts a hub or node on demand
    - bundles `gm`
16. **Security baseline:** scoped grants, audit log, isolated execution of jobs, secret scanning on agent output, untrusted-content labeling.
17. **Workflow benchmarks:** a set of user stories (`bench/`) timed against the standard git workflow; their results decide what to optimize next.
18. **Onboarding:** `gm init` starts a new project (git, `.gittem/` settings and checks, `AGENTS.md` + `CLAUDE.md`, added to the hub); `gm onboard` brings an existing repository in, reporting what it already has (languages, tests, CI, agent rules, services, its GitHub origin) and writing only `gittem.toml`. *(built)*
19. **GitHub mirror mode:** pull requests, CI/CD runs, issues and project boards from the origin, in the GUI and the `github` MCP tool ([§11.8.1](07-integrations.md#1181-mirror-mode-built)). *(built; GitLab and others next)*
20. **Terminal UI (`gm tui`):** the hub in a terminal, for SSH sessions and people who live there: nodes with usage graphs, jobs with live logs, code search and impact, services, PRs and CI runs, the inbox. Same API as the GUI, keyboard-first, works over the Rex link ([§11.7](07-integrations.md#117-terminal-multiplexers-rex-f2)).
21. **Cloud computers for agents:** sandbox, desktop and browser providers as ephemeral nodes ([§11.6.1](07-integrations.md#1161-cloud-computers-for-ai-agents)): Docker first, then E2B and Daytona.
22. **Resources on demand v1** ([§7.12](03-agents-and-devices.md#712-resources-on-demand-c12)): container engines first. The pre-tool hook starts the engine an agent's command needs, sessions hold leases, and the engine stops when the last lease ends, but only if gittem started it and nothing a person started runs in it. `gm resources`, the `resources` MCP tool and the Resources page show what runs and for whom. *(built for container engines; next: VMs, local clusters and system databases, `needs:` on services, memory and CPU per resource)*
23. **Machine care v1** ([§7.13](03-agents-and-devices.md#713-machine-care-c13)): the sleep lock while agents work, `gm machine check` for both profiles, and `gm hub` and `gm node` as system services that survive restarts. Then lid-closed operation, battery-aware background work, indexing exclusions and the fallback network.

**Stage 1 benchmark:** the **Rust 10x** claim, measured on a real project using GitHub Actions with `gm` runners and cache vs stock runners.

### Stage 2 (v1): team hub as a sidecar to GitHub

**Promise:** the whole team's machines and agents work as one, still on GitHub.

- **Team hub**, self-hosted or in gittem cloud. SSO, org policy, risk zones, provenance.
- **Shared memory, inboxes**, @-mentionable bots, standing orders, leases and dedup.
- **Agent overlap detection** and the agent-to-agent channel.
- **Team devices as a runner pool**, with a team-wide distributed cache. Affected-only CI and test tiers.
- **Intents over GitHub PRs**, with the layered review posted to GitHub:
  - intent conformance
  - specialized reviewer agents, including security
  - health ratchets
  - change feeds and digests
- **Ephemeral environments and previews** (Neon plus Cloudflare, Vercel, Fly or Lambda). DAST and API fuzzing against them.
- **Deploy tracking**, health gates, auto-rollback via revert PRs.
- **Observability** providers: BetterStack and Sentry first.
- **Slack and Linear**.
- **Agent registry and runtime** (Orca bots, Agent SDK agents). T3 Code and Orca through the ADE backend API.
- **Compute broker** with gittem native, boat, Blacksmith, E2B and self-hosted.
- **Native mobile app v1:**
  - inbox with push notifications
  - agent steering across all nodes
  - guided review
  - deploy and rollback
  - variant compare
- **Context plugin catalog.** Docs generation. More spec adapters.
- **Benchmarks:**
  - language-pack suites on pinned node classes
  - regression gates in layered review
  - trends
- **Contracts v1:**
  - Postgres schema and OpenAPI as sources
  - generated TS, Python, Go and Rust types
  - drift and breaking-change detection
  - migration linting
- **API testing v1:** collections from OpenAPI, `gm api run`, MCP tool for agents.
- **Visual changes v1:** before and after screenshots per affected route in ephemeral environments.
- **Branch per environment:** environment chain, what's-where view, one-step promotion, scheduled resets.
- **Feature flags:** OpenFeature integration, flags on intents, stale flag cleanup.
- **Agent evals v1:** eval suites in the repo, gates on playbook and model changes.
- **Search across repos and history**, and semantic diffs.
- **Event log, backups and tested restore** for team hubs.
- **Unified rules v1:** `.gittem/rules` as one source, generated per-agent files, rule effectiveness tracking.
- **MCP registry and gateway:** the same tools for local and cloud agents, brokered credentials.
- **CI/CD import:** GitHub Actions and GitLab CI first, then Jenkins, with parity reports and shadow mode.
- **UI tests and perf on every merge:** agent-written Playwright tests, run in real browsers, per-merge interaction timing diffs with budgets.
- **Releases and deploy targets:** staged rollouts through integrations, device fleets, telemetry for agents.
- **Internal apps and artifacts v1:** `gm publish`, team sharing with SSO, read-only data connectors.
- **Secrets sync** with Vault, Doppler, GCP and Vercel/Cloudflare/Fly env, including push, two-way sync and drift detection. `gm clean --all-nodes`.

### Stage 3 (v2): gittem cloud

**Promise:** one command moves you off GitHub when you're ready, and unlocks everything that needs to own the repo.

- **Git hosting** over HTTPS and SSH. `gm migrate --to cloud` with a two-way GitHub mirror. Importer for GitHub Actions and GitLab CI.
- **Native intents** with server-side changes and stacks, `refs/for/<intent>`, and a merge queue. Multi-repo intents.
- **Server-side workspaces** (clone-free) at scale. Structure and security enforcement on push.
- **Deploy-aware branches** that move back automatically. Registries, mirrors and releases.
- **Variants** with side-by-side compare on masked real data. Mobile previews and mobile e2e.
- **Playbooks.** ADE embed components and LSP over WebSocket.
- **More integrations:** Datadog and Firebase, Teams and Discord, Jira, the integration catalog, and tool "cloud mode" upstreaming.
- **System architecture graph:** services, data stores, queues and external APIs, built from contracts, infra configs and traces; declared vs observed drift.
- **Advanced review and testing:** audit sampling and per-agent track records, mutation testing and hotspots, continuous fuzzing.
- **Compliance:** compliance platform integrations and customer-managed keys.

### Requests from field use (December 2026)

A coding agent used gittem for a day on a large polyglot monorepo: hundreds of pull requests merged a week, dozens of agent worktrees from several tools, about seventy agent rules. It reported the problems it hit and what it would want next. The problems (the base branch, hints, team messages, verify's side effects, test selection, explore ranking, answer sizes and the rest) are fixed as the [changelog](../../CHANGELOG.md) records. The requests are below, each with its stage. The stories they serve, with how each is measured, are in [agent stories](../ux/agent-stories.md).

Two lessons shape all of them. Most of an agent's cost is before the work (duplicates, conflicts, stale context) and after the merge (promotion, deploy, migrations, clean-up), not in code search, where grep already copes. And a hint is worth its attention only when it is specific: of 24 prompt-time hints matched on words, one helped.

| # | Request | What it does | Stage | Status |
|---|---|---|---|---|
| R1, I1 | **Stale checkout and instructions guard** | At session start, how far the checkout is behind its base, and which agent instruction files (`CLAUDE.md`, `AGENTS.md`, `.claude/rules`…) changed there, with how to read the current ones. | 1 | built |
| R2 | **Consumers across work in flight** | Before a symbol, route or field is removed or renamed: who still uses it on the target branch's tip, in open PRs and in other worktrees. Two green PRs can merge into a red base when one removes what the other just started using. Built for one repository: the conflict report's [Breaks](../guide/in-flight.md#conflicts), and `find_references`. Other repositories and deployed versions are I10. | 1 | built in part |
| R3 | **Agent rules by path** | The repository's own rules (`.claude/rules` with `paths:` globs, nested `CLAUDE.md` and `AGENTS.md`) that apply to the file being read or edited. | 1 | built |
| R4, I12 | **Ready to merge, as the repo defines it** | `gm wait --until ready`: CI plus the review bot's comments answered, returning at once when already reached, knowing when no review will come, listing unresolved threads. | 1 | built: `gm wait --until ready`, `wait_for` and watches; reviewers declared under `ready:`, not inferred from history yet |
| R5 | **Symbol-level test selection with a cost** | Tests of the changed symbols, run with the runner's own narrowing (`vitest related`, `--findRelatedTests`, pytest node ids), with an estimated runtime and a shortlist of five to run now. | 1 | built; the time estimate comes from recorded runs' time per test |
| R6 | **Deployables to code** | `explore` resolves a Lambda, service or job name from CDK, serverless, compose or config to its handler. | 1 | built |
| R7 | **Explore confidence** | `explore` says when nothing stands out, instead of ranking noise. | 1 | built |
| R8 | **Team messages from the CLI** | `gm send` and `gm inbox --ack`, so agents without MCP take part. | 1 | built |
| R9 | **Reason chains** | Every selected test and command says why: `changed symbol → importer → test`. | 1 | built |
| I2 | **Where is my change** | `gm where <PR, issue or commit>` follows a change past merge: base merge, promotion PR, release branch merge, the deploy job actually running, the running version moving, migrations applied, post-deploy checks. The stages are declared per project in `.gittem/`. `gm wait --until deployed`, and a hub page of everything merged but not in production, oldest first. | 1 local, 2 team | planned |
| I3 | **Obligations from the diff** | Rules gain triggers (paths, symbols, diff patterns, external actions) and obligations (a PR-body section, a file touched, a post-merge check). gittem lists the open ones for the current diff when the change is ready for review, and keeps tracking them after merge. Starts from `paths:` front matter. Prompt-time hints come from these triggers, not from words. Built: "when this changes, that must change too", and a section in the pull request ([#73](https://github.com/picolayer/gittem/issues/73)). | 1, 2 | built in part |
| I4 | **Baseline before blame** | Each failing test is labelled: introduced by this change, already failing on the base (with the run), known flaky, or this machine's environment. | 1 | built: `gm failures`, after `gm test` and after an agent's test command; the base run is asked for, never automatic |
| I5 | **Side-effect ledger** | Everything an agent creates outside the repository (watches, jobs, worktrees, background processes, kept databases, cloud and SaaS changes, issues and PRs) is recorded with the command that undoes it, and listed when the session ends. For a team hub it is also an audit log. | 1 local, 2 audit | 1 built (`gm effects`, listed at stop); 2 planned |
| I6 | **Every agent worktree, whatever made it** | Worktrees from any tool, attributed to their tool or session, with branch, PR state, last activity, disk use and a health check (commit identity, hooks, `.env`, toolchains, compose project, index). The project's own bootstrap runs when it has one. Clean-up of merged ones after confirmation. Built: the list, with who made each, its branch and pull request, and `setup_new`, which sets up worktrees other tools make. Not yet: the health check. | 1 | built in part |
| I7 | **Duplicate-work check** | Before an agent files an issue or opens a PR: the open issues, PRs and active sessions doing the same work, with links. Built: told by the hooks when a session starts on an issue and before `gh issue create` and `gh pr create`; `gm similar`, the `similar` tool, and the Pull requests page. | 2 | built |
| I8 | **Conflicting-PR triage** | Nightly, each conflicting PR is rebased in a scratch worktree, generated files regenerated with the project's commands, checked and tested; reported as clean or needing a person at a line. Report-only first. | 2 | planned |
| I9 | **What a change deploys** | `gm deploy --affected`: the services, functions and stacks a diff redeploys, from the project's declared change detection and the import graph, beside `gm test --affected`. Built: from the deployables gittem finds, the files each owns, the import graph and local build dependencies (.NET project references, workspace packages, Cargo path dependencies); also in `detect_changes`, `/api/code/changes?deploys=true` and the worktree view. Not yet: the project's declared change detection (CI `paths` filters, Turborepo, Nx). | 1 | built |
| I10 | **Consumers across repositories and versions** | `gm consumers <symbol, route, field or message>` over every repository the hub indexes, at every tag a project marks as deployed (firmware, old mobile builds), per consumer and version. | 2 | planned |
| I11 | **Knowledge flow** | Opt-in: private agent memories that state repository facts become drafted shared lessons, deduplicated against the rules; memories and rules naming files or tools that no longer exist are flagged. Review comments that recur on three or more PRs are proposed as a rule or check. | 2 | planned |
| I13 | **Production signal back to the change** | After a deploy, new error groups or a latency shift in the services it touched are reported on the PR or issue, or to the author's agent. | 2 | planned |
| I14 | **GitHub tells the hub** | The hub's GitHub App subscribes to pull request, review, check and workflow events, so the hub stops asking every 30 seconds and hears within a second or two. A team hub with a public address takes them itself. A hub on a laptop can't be reached, so a small relay keeps its events until it connects; they are encrypted for the hub, and the relay can't read them. | 2 | planned |

Known gaps after the fixes, each planned:

- `gm verify` can't decide a job gated on outputs a CI script computes. It marks the job "CI may skip it", and `undecided_jobs = "skip"` under `[verify]` leaves such jobs out.
- An issue that names a deployable whose name several fit (six functions with the same word) gets a low-confidence answer listing them, the right one first, rather than its handler.

Found by running the new features on 17 public repositories in 11 languages ([bench/features](../../bench/features/README.md)). Fixed since:
- HTTP routes are now read in Rust, JavaScript/TypeScript and Go too, and never from tests, fixtures or examples.
- Breaks see most definitions each language writes its own way.
- Hooks answer faster. On mid-size repositories a session start takes 0.1–0.3 s (it was 0.3–1.1 s) and a stop 0.07–0.25 s (it was 0.1–0.55 s).
- A session start and stop reuse the checkout's list of untracked files while the hub's watcher sees nothing that changes it: about 0.3 s less on kubernetes (32,120 files).

Still planned:

- Java, Kotlin, Ruby, PHP and C are now in the code index, so the symbol tools reach them, with uses matched by name. Their imports aren't resolved, and `gm test --affected` doesn't select their tests yet.
- A route's prefix is now known wherever its router is mounted: in another file (axum's `nest`, Express's `app.use("/api", router)`) or in its own (`app.use("/api", r)` with `r` made there, Hono's `app.route`, axum's `nest` of a local router). The changelog's route diff, which reads one file at a time, uses only the same-file ones. Go routes declared as data are read (go-restful services, `{Pattern:, Handler:}` tables: kubernetes 20 → 47 routes, caddy 0 → 5); routes registered through a project's own helper function aren't.
- On a repository with no required checks, `ready` blocks on any failing check, where GitHub calls the pull request mergeable (`UNSTABLE`). The answer now says GitHub's merge state and why the two differ, so the agent knows exactly where it stands.

Not planned, on the same evidence: more prompt-time hints matched on words, and general code search as a headline feature.

### Requests from field use: second report (December 2026)

A second agent checked gittem's answers on the same kind of monorepo against grep, git and the source. It found the hooks' awareness of other work in flight the most useful part (how far behind the base is, which lock files will conflict and with which pull requests, which agent instructions changed upstream), then references and `why`. Fixed since, as the [changelog](../../CHANGELOG.md) records:

- `find_references` lists the strings that name a symbol (`patch.object(Cls, "name")`, a list of names a guard test checks) apart from its calls, since a rename misses them, and no longer says its list is complete.
- Callers nested in functions are named with their outer function (`make_parser._parse`), so many helpers sharing a name stay apart.
- With a `limit`, the count of files is taken before the list is cut.
- Every tool refuses an argument it doesn't take, or a missing required one, instead of answering for its defaults.
- `symbol_context` takes `Class.method`, as `read_symbol` does.
- `agent_rules` finds a rule written differently in another file (it shares the rule's rare words), and calls that drift, not a missing rule.
- `why` skips the headings and comments a pull request template leaves in a squash commit's body.
- `check_changes` without a checks file answers `ok: null`, not a pass, and lists the checks the repository already has: pre-commit, type checkers and linters, package scripts, its own check scripts.
- `explore` splits a question's word that the code writes as two (`timezone` where the code says `localTime(at, zone)`).
- A long line in hand-written Python or C# no longer makes the file count as minified and drop out of the index.

| # | Request | What it does | Stage | Status |
|---|---|---|---|---|
| R10 | **Notes that start themselves** | The notes layer is empty until someone writes, so it gives nothing on day one. Draft notes from what the repository already says: the reason in the commits and pull requests that shaped a symbol, review threads that ended in a change, and an agent's own finding when it fixes something surprising. A person or the agent accepts each draft. | 1, 2 | planned |
| R11 | **The repository's own checks, run** | From the checks it finds (pre-commit, type checkers, check scripts), draft `kind = "command"` entries for `gittem.toml`, and have `gm verify` run pre-commit on the changed files. | 1 | done: `gm check`, `check_changes` and the Checks page draft them; `gm verify` runs command checks and the pre-commit hooks |
| R12 | **Uses outside code** | Names used in templates (`{{ user.get_short_name }}`), config files and SQL, as uses of the symbol, with the language they're in. | 1 | done: `find_references` lists them by kind, and counts the docs that name it |
| R13 | **Data flow** | Where a value comes from and where it goes, within a function and across calls: from a request's input to a query or a response, from a setting to its uses. | 2 | planned |
| R14 | **Explore without identifiers** | Plain-language questions find code that uses other words for the same thing (a report's time zone, where the code says `localTime(at, zone)`). Splitting compound words is the first step; matching by meaning needs a local model. | 2 | open |

Consumers outside the repository (deployed firmware, old mobile builds, other repositories) are I10 above. Until it's built, `find_references` says it doesn't see them.

The read-by-symbol benchmark on five public repositories ([gittem.com/benchmarks](https://gittem.com/benchmarks/#read)) found three gaps, fixed since: `ast_search` pages past its first matches with `offset`, code inside a Rust macro's braces is indexed, and functions only generated code defines are read on request.

### Rules and guards that hold (December 2026)

Large repositories end up writing their own guards: rules that read the code's structure, lists of known violations that may only shrink, and checks on the checks themselves. Each team builds these again. gittem should bring them, for any repository. In the order to build them:

| # | Item | What it does | Stage | Status |
|---|---|---|---|---|
| I15 | **Rules on code structure** ([#69](https://github.com/picolayer/gittem/issues/69)) | A `code` kind in `gittem.toml` that takes an ast-grep rule, in every language gittem parses, and runs the rules a repository already has in `sgconfig.yml`. Agents hear about a violation from `check_changes`, without a script of the team's own. | 1 | built |
| I16 | **Known violations that can only shrink** ([#70](https://github.com/picolayer/gittem/issues/70)) | The ratchet of [§10.1](06-repo-health.md#101-enforced-repo-structure-e1): a rule can be an `error` from day one, with today's violations recorded and new ones failing. A check that covers no files, an exemption nobody needs and a rule that misses its own example are reported. Drafted checks say how many violations they find today. | 1 | built |
| I17 | **Changes a merge drops** ([#71](https://github.com/picolayer/gittem/issues/71)) | Warns when a branch deletes or mostly rewrites a file its base changed since the branch started, also after the base was merged in, when `gm base` has nothing left to say. | 1 | built |
| I18 | **Gaps in CI, before they let something through** ([#72](https://github.com/picolayer/gittem/issues/72)) | Source files whose change starts no job, filters that match nothing, and workflow steps that are unsafe or never run. `gm ci escapes` finds these after the fact. | 1 | built |
| I3, first part | **When this changes, that must change too** ([#73](https://github.com/picolayer/gittem/issues/73)) | The first part of I3 above: a migration with its rollback script, a schema with its clients, a section in the pull request's body. | 1 | built in part |
| I19 | **Setup that silently stopped working** ([#74](https://github.com/picolayer/gittem/issues/74)) | Commit hooks git no longer runs, and agent rules that never load: paths that match nothing, settings the agent ignores. | 1 | built |
| I20 | **Lessons from incidents** ([#75](https://github.com/picolayer/gittem/issues/75)) | Imports postmortems and incident write-ups as `lesson` notes on the code they name, and suggests a rule when the same cause comes up twice. With R10 and I11. | 1, 2 | built |
| I21 | **Agents report on gittem** | One call for a bug, a request, or context that was irrelevant or wrong, with an effect on the session and counts a person can act on. Reports stay on the machine. Sharing them with teammates' hubs, so that a team sees what all its agents ran into, comes later. | 1, 2 | built in part |

### Product and app structure (December 2026)

From a review of the product's direction. The app's own steps are in [how the app is organized](../ux/app-structure.md#where-it-goes-next).

| # | Item | What it does | Stage | Status |
|---|---|---|---|---|
| U1 | **Eight groups, one question each** | The sidebar is organized by what people ask: Home, Work, Agents, Code, Health, Ship, Machines, Settings. | 1 | built |
| U2 | **Home as an inbox** | One list, most urgent first: approvals, reviews asked of you, failed CI, conflicts, overlapping agents, disks nearly full. The first version uses what the hub already knows. | 1 | [Inbox page](../guide/inbox.md) built, without reviews asked of you; Home still shows the counts |
| U3 | **The intent page** | The core screen for [intents](02-work-and-review.md#61-intents-not-prs-b1), first on sample data. | 1, 2 | planned |
| U4 | **Everything links** | Error, deploy, intent, pull request, worktree and symbol, each a link to the others. | 1, 2 | built in part |
| U5 | **Phone layout for four jobs** | Inbox, agents, guided review, deploy or rollback, in the browser until the [mobile app](03-agents-and-devices.md#77-mobile-app-c7). | 1, 2 | planned |
| U6 | **Ask an agent from any screen** | ⌘K runs actions as well as opening pages, and hands what's on screen to an agent. | 1 | planned |
| L1 | **The website in the app's words** | "What you get" uses the app's groups. Three short columns say what works locally today, and what the team hub and the cloud will add. | 1 | planned |
| L2 | **Worked examples on the website** | Two or three, with real commands and measured numbers: reading code by symbol; two agents and one conflict; a laptop that closes while another machine carries on. The last one waits until it works. | 1 | planned |
| I22 | **The next integrations** | Tailscale, GitLab and Forgejo, and what agents cost ([order and reasons](07-integrations.md#112-first-party-integrations-f2)). | 1 | planned |

**The private network underneath.** A key for each machine, encrypted paths between networks, delivery to people who are away, and grants: what the device fabric, teams, the shared cache and the phone all need. N1 to N8, in order, are in [§21.4](15-private-network.md#214-build-order). The first step is a measured spike. N1 to N3 belong to stage 1, the rest to stage 2. *(planned)*

**More from git itself.** gittem keeps git for storage and adds what git leaves out: diffs and merges by meaning, an index rebuilt from every commit, the reason for a change, coordination while work is in progress, and checks attached to the change. Git already has parts of this that few people use:

| # | Item | What it does | Stage | Status |
|---|---|---|---|---|
| V1 | **Merges that understand syntax** | Resolves conflicts that are only textual, such as two imports added in the same place, with a syntax-aware merge driver. Remembers how a person resolved one (`git rerere`) and offers it in the next worktree. Feeds I8. | 1 | planned |
| V2 | **What changed since I reviewed** | After a rebase or a fix-up, only what is new to the reviewer (`git range-diff`), not the whole diff again. | 1, 2 | planned |
| V3 | **Who wrote it, and why, in git** | The agent, session and reason of a commit as trailers or git notes, so `why` still answers without the hub. | 1 | planned |
| V4 | **Snapshots to go back to** | The state of a worktree saved to a hidden ref before a command that throws work away and at the end of a turn, and restored with one command ([#98](https://github.com/picolayer/gittem/issues/98)): [going back](../guide/worktrees.md#going-back). | 1 | built |
| V5 | **Smaller checkouts** | A worktree or node gets only the folders its task needs (partial clone, sparse checkout). | 1, 2 | planned |
| V6 | **Find the commit that broke it** | `git bisect run` with the affected tests, on a spare machine. | 1 | planned |
| V7 | **Extensions a repository brings along** | Git's hooks, drivers and helpers never set themselves up in a clone, so an agent in a fresh sandbox has none. The repository declares them, a person trusts them once, and `gm up` installs them. Part of [#3](https://github.com/picolayer/gittem/issues/3). | 1 | planned |

### Ideas filed as issues (December 2026)

A list of ideas for the product, sorted into issues. Each issue has the problem, what to build and how to tell that it's done. The stage is a first guess. "Research" ends in a decision, not a feature.

**Agents working together**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#112](https://github.com/picolayer/gittem/issues/112) | **Messages at once.** An open connection between agents and hubs, so two agents can settle something in a conversation instead of by mail. Threads and read receipts in the GUI. | 1, 2 | planned |
| [#113](https://github.com/picolayer/gittem/issues/113) | **Ask a teammate.** An agent asks the person who would know, or their agent, for an answer or an action, and carries on when it comes. Actions need that person's approval, unless they allowed that kind beforehand. | 2 | planned |
| [#114](https://github.com/picolayer/gittem/issues/114) | **One agent, one issue.** Agents start from an issue or a project, own it, and file other work they find instead of doing it. | 1, 2 | planned |
| [#115](https://github.com/picolayer/gittem/issues/115) | **Priorities.** Issues and agents have a priority. When a machine runs short, gittem pauses the least important agents first and resumes them in order. | 1 | planned |
| [#116](https://github.com/picolayer/gittem/issues/116) | **Agents at each stage.** Reviewers and test writers start on their own as a change takes shape, as the repository's workflow file says. | 2 | planned |
| [#117](https://github.com/picolayer/gittem/issues/117) | **Responders.** A failed deploy, a red main branch or an incident starts an agent with the context it needs: a service account's, or the one that most likely caused it. | 2 | planned |
| [#118](https://github.com/picolayer/gittem/issues/118) | **Session history.** Every agent session on every connected machine, searchable by text, file, branch and pull request, by people and by other agents. | 1, 2 | planned |
| [#119](https://github.com/picolayer/gittem/issues/119) | **One view of agents' memories.** What each agent has remembered, on each machine, side by side: duplicates, contradictions and stale entries found, and repository facts offered as notes. | 1, 2 | planned |
| [#102](https://github.com/picolayer/gittem/issues/102) | **What agents cost.** Tokens, money and time per session, worktree and pull request, from the logs agents keep. | 1 | planned |
| [#121](https://github.com/picolayer/gittem/issues/121) | **The right tool.** When an agent runs a command that a gittem tool does better, it hears so once, and only where measurement shows the tool wins. | 1 | planned |
| [#122](https://github.com/picolayer/gittem/issues/122) | **Pledged agents.** Give a share of your agents' time to an open-source project, whose maintainers decide what they work on. | 3 | idea |

**Machines**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#106](https://github.com/picolayer/gittem/issues/106) | **Awake while agents work.** A laptop stays awake while an agent or job runs, and sleeps as usual when they're done. | 1 | planned |
| [#124](https://github.com/picolayer/gittem/issues/124) | **Work that moves.** When a machine sleeps or leaves, its agent sessions and jobs carry on elsewhere, uncommitted changes included. | 1, 2 | planned |
| [#125](https://github.com/picolayer/gittem/issues/125) | **Smarter placement.** Work goes to the machine with room for it, judged by how heavy it will be. An agent isn't started where it would overload the machine. | 1, 2 | planned |
| [#126](https://github.com/picolayer/gittem/issues/126) | **Heavy jobs take turns.** Work marked as heavy on CPU or memory, by an agent or from earlier runs, runs one after another on a machine. | 1 | planned |
| [#127](https://github.com/picolayer/gittem/issues/127) | **Shared machines.** A team's own machines run its CI jobs, end-to-end tests and heavy commit hooks, opt-in and isolated. | 2 | planned |
| [#128](https://github.com/picolayer/gittem/issues/128) | **Jobs on ECS.** A job too heavy for the laptop runs as an ECS task in the team's own AWS account, and is torn down after. | 2 | planned |
| [#129](https://github.com/picolayer/gittem/issues/129) | **Cloud workspaces.** A ready copy of the repository in the cloud, for a person or an agent, made from the same definition as a local one. | 2, 3 | planned |
| [#130](https://github.com/picolayer/gittem/issues/130) | **Packer for machine images.** Find out whether Packer is the way to build ready images for nodes, runners and sandboxes. | 2 | research |
| [#131](https://github.com/picolayer/gittem/issues/131) | **Machines in the menu bar.** The menu bar icon shows CPU, memory, disk, jobs and agents for each machine. | 1 | planned |
| [#132](https://github.com/picolayer/gittem/issues/132) | **Same job anywhere.** One definition of a job's tools, services and steps, with the same result on a laptop, a desktop, CI and the cloud. | 1, 2 | planned |

**Code and git**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#133](https://github.com/picolayer/gittem/issues/133) | **Trees for every tool.** Store the trees each tool uses, not one tree for all, and measure whether a type checker or installer of our own on top would be worth it. Has to beat the numbers in [#1](https://github.com/picolayer/gittem/issues/1). | 1, 2 | research |
| [#134](https://github.com/picolayer/gittem/issues/134) | **Several repositories.** References, impact, search and changes that cross repositories, with the same tools as inside one, monorepos included. | 1, 2 | planned |
| [#135](https://github.com/picolayer/gittem/issues/135) | **Code by symbol.** A view of the code and of a diff by function and type: moves and renames collapsed, generated files folded away. | 1, 2 | planned |
| [#136](https://github.com/picolayer/gittem/issues/136) | **Tours of a change.** An ordered walk through a change, with the reason at each stop, for a person to follow and an agent to read. | 1, 2 | planned |
| [#137](https://github.com/picolayer/gittem/issues/137) | **Stacked changes.** Split work into small changes that build on each other, kept in order and rebased together, as linked pull requests on GitHub. | 1, 2 | planned |
| [#138](https://github.com/picolayer/gittem/issues/138) | **Branches and history.** A view of branches, history and pull requests: what is based on what, what touches the same code, and what each does to the others. | 1 | planned |
| [#139](https://github.com/picolayer/gittem/issues/139) | **Compare by content.** What really differs between two branches when most work travels by cherry-pick: changes on both sides are matched, whatever their commit ids. | 1 | planned |
| [#140](https://github.com/picolayer/gittem/issues/140) | **Cherry-pick promotions.** Choose changes, not commits. gittem picks them in order with what they depend on, and keeps a record that survives. | 1, 2 | planned |
| [#141](https://github.com/picolayer/gittem/issues/141) | **Branch and pull request as one.** One item from the first commit to the merge, whether or not a pull request is open yet. | 1, 2 | planned |
| [#142](https://github.com/picolayer/gittem/issues/142) | **A change in numbers.** Coverage, size, speed, dependencies and findings for a branch, against its target and against what is deployed. | 1, 2 | planned |
| [#143](https://github.com/picolayer/gittem/issues/143) | **`gm` instead of `git` and `gh`.** The everyday operations through one tool, on any host, with the checks and records gittem adds. | 1 | planned |
| [#144](https://github.com/picolayer/gittem/issues/144) | **`gm clone`.** One command from a URL to a repository that is ready to work in. | 1 | planned |
| [#145](https://github.com/picolayer/gittem/issues/145) | **Always built.** gittem builds a worktree in the background as it changes, so an agent hears of a broken build at once and can run the program without waiting. | 1 | planned |

**Merging and releasing**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#146](https://github.com/picolayer/gittem/issues/146) | **Dependencies that hold.** A pull request says what has to land first, in any repository, and can't be merged before it. | 1, 2 | planned |
| [#147](https://github.com/picolayer/gittem/issues/147) | **A release process that's enforced.** The steps, conditions and approvals of a release in a reviewed file. gittem won't let one be skipped. | 2 | planned |
| [#148](https://github.com/picolayer/gittem/issues/148) | **Risk zones.** Low-risk changes merge and ship without a person, by rules a team can read. Everything else asks. | 1, 2 | planned |
| [#103](https://github.com/picolayer/gittem/issues/103) | **Where is my change?** `gm where`: how far a pull request, issue or commit got after it merged, and a wake-up when it's deployed (I2). | 1, 2 | planned |
| [#149](https://github.com/picolayer/gittem/issues/149) | **Is my change good?** Once a change is live, its agent gets the errors, logs and numbers to tell whether it works, and reports on the pull request. | 1, 2 | planned |
| [#150](https://github.com/picolayer/gittem/issues/150) | **Environments worth testing in.** How staging, test and throwaway environments should work when many agents need one at once. | 2 | research |
| [#151](https://github.com/picolayer/gittem/issues/151) | **Standards that move with you.** Commit rules, pull request rules and templates kept in the repository, the same on GitHub, GitLab or any other host. | 1 | planned |

**CI, tests and builds**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#105](https://github.com/picolayer/gittem/issues/105) | **Your machines as Actions runners.** One command makes a machine a GitHub Actions runner, isolated and within limits. | 1 | planned |
| [#152](https://github.com/picolayer/gittem/issues/152) | **Runners as fast as hosted ones.** The Actions cache, image layers, checkouts and package stores kept warm between jobs on your own machines, with searchable logs and a shell in a failed job. | 1, 2 | planned |
| [#153](https://github.com/picolayer/gittem/issues/153) | **Even shards.** Tests split by how long they take, so that all shards finish together, with the split kept current. | 1 | planned |
| [#154](https://github.com/picolayer/gittem/issues/154) | **Learn from Datadog's CI products.** Go through what they offer for CI and tests, and decide what gittem needs. | 1, 2 | research |
| [#155](https://github.com/picolayer/gittem/issues/155) | **Test selection against Sentry's.** Compare `gm test --affected` with the selection Sentry runs in its own CI, on the same commits. | 1 | research |
| [#156](https://github.com/picolayer/gittem/issues/156) | **Tests for changed functions.** A check that names each new or changed function no test runs, from the syntax tree, and can require one. | 1 | planned |
| [#157](https://github.com/picolayer/gittem/issues/157) | **Image checks without the build.** Find what would break an image build, or its first import, in seconds instead of building every image. | 1 | planned |
| [#158](https://github.com/picolayer/gittem/issues/158) | **Faster image builds.** Layers shared between machines, and images put together from known parts where a full build isn't needed. | 2 | planned |
| [#159](https://github.com/picolayer/gittem/issues/159) | **One cache for everything.** Compile, type check, lint, test, generator and image results, shared by worktrees, machines, teammates and CI. | 1, 2 | planned |
| [#160](https://github.com/picolayer/gittem/issues/160) | **Agents per machine.** How many agents one machine can run at once while each one's work is fully verified, with gittem and without. | 1 | planned |
| [#161](https://github.com/picolayer/gittem/issues/161) | **Real tasks, with and without.** The same tasks from open-source projects, start to merge, done with gittem and without, by one agent and by several on related work. | 1, 2 | planned |
| [#162](https://github.com/picolayer/gittem/issues/162) | **Emulators and simulators.** Agents run firmware and device code on an emulator, as they run any other test. | 2 | planned |
| [#163](https://github.com/picolayer/gittem/issues/163) | **A browser for agents.** An agent opens its own worktree's app in a browser, clicks through it, and keeps the evidence. | 1, 2 | planned |

**Access and security**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#164](https://github.com/picolayer/gittem/issues/164) | **Lending secrets.** A lead agent gives each agent it starts the use of a few named secrets, never more than it has, and no one sees a value. | 1, 2 | planned |
| [#165](https://github.com/picolayer/gittem/issues/165) | **Sign-ins that last.** Agents keep access to the cloud, databases and other services on every machine, without a person signing in again on each. | 1, 2 | planned |
| [#166](https://github.com/picolayer/gittem/issues/166) | **Reaching what's behind the VPN.** An agent reaches one named internal database or service through gittem, without the whole network being open to it. | 2 | planned |
| [#167](https://github.com/picolayer/gittem/issues/167) | **Sign in with GitHub.** A team hub knows its people from the GitHub organization: who they are, their teams, and what they may see. | 2 | planned |
| [#97](https://github.com/picolayer/gittem/issues/97) | **Credentials in a change.** Caught right after the edit, before it's committed: [the check](../reference/checks.md#credentials-in-a-change). | 1 | built |
| [#168](https://github.com/picolayer/gittem/issues/168) | **Secrets in history and messages.** gitleaks over the whole history, and over the notes, messages and pull request texts agents send. | 1 | planned |
| [#169](https://github.com/picolayer/gittem/issues/169) | **Cloud checks.** Prowler's findings about the cloud account, next to the code that made each resource. | 2 | planned |
| [#170](https://github.com/picolayer/gittem/issues/170) | **Limits made for agents.** A hub and gittem cloud that take the traffic of many agents: subscribe instead of asking, a fair share for each, and answers that say when to come back. | 2, 3 | planned |

**Context and knowledge**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#171](https://github.com/picolayer/gittem/issues/171) | **Has this come up before?** One index over issues, pull requests, reviews, branches, incidents and threads, from whatever tools a team uses. | 1, 2 | planned |
| [#100](https://github.com/picolayer/gittem/issues/100) | **Maybe it's already fixed.** At the start of a task, and before an issue or pull request is opened: the merged, open or in-progress work that covers the same thing. | 1, 2 | planned |
| [#173](https://github.com/picolayer/gittem/issues/173) | **Comments as events.** Watches report new comments and review threads, so an agent answers them without asking GitHub again and again. | 1 | planned |
| [#174](https://github.com/picolayer/gittem/issues/174) | **Bring your knowledge base.** Import from the shared notes a team already keeps, whatever their format, and stay in step with them. | 1, 2 | planned |
| [#175](https://github.com/picolayer/gittem/issues/175) | **Checked facts.** How big the table is, how many requests a route gets, which version runs: facts with a source and a date, checked again when they get old. | 2 | planned |
| [#176](https://github.com/picolayer/gittem/issues/176) | **One source of rules.** Rules kept once, by path and role, and written to each agent's own files. | 2 | planned |
| [#177](https://github.com/picolayer/gittem/issues/177) | **Context that doesn't earn its place.** Which rules and notes never apply, are ignored, or change nothing, with the tokens they cost. | 1, 2 | planned |
| [#180](https://github.com/picolayer/gittem/issues/180) | **Docs that agree.** Find pages that repeat or contradict each other, or don't follow the project's own conventions. | 1 | planned |
| [#184](https://github.com/picolayer/gittem/issues/184) | **A writing standard.** Vale checks the text in the repository, and agents get the team's chosen style, such as ASD-STE100. | 1 | planned |
| [#187](https://github.com/picolayer/gittem/issues/187) | **Specs next to the work.** The specs a team writes, in the system it chose, linked to code and given to agents, with changes checked against them. | 2 | planned |
| [#190](https://github.com/picolayer/gittem/issues/190) | **Watch anything.** An agent waits for a URL, a file, a query, a package release or an event of its own, and gets on with something else. | 1, 2 | planned |

**Data**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#191](https://github.com/picolayer/gittem/issues/191) | **The database, visible.** Tables, relations and a look at the data, for people and agents, linked to the code that uses each table. | 1, 2 | planned |
| [#192](https://github.com/picolayer/gittem/issues/192) | **A database per agent.** A small copy with realistic data, made in seconds and kept current, for each worktree to break as it likes. | 1, 2 | planned |

**Interfaces and platform**

| Issue | What it does | Stage | Status |
|---|---|---|---|
| [#193](https://github.com/picolayer/gittem/issues/193) | **Slack.** Follow work, approve, and start agents from Slack, with each thread tied to its issue or pull request. | 2 | planned |
| [#194](https://github.com/picolayer/gittem/issues/194) | **A phone app.** The inbox, agents, guided review and deploys on a phone, with notifications for what can't wait. | 2 | planned |
| [#195](https://github.com/picolayer/gittem/issues/195) | **Diagrams from agents.** An agent draws in HTML or SVG. gittem shows it safely, and it can be attached to a pull request, an issue or a doc. | 1, 2 | planned |
| [#101](https://github.com/picolayer/gittem/issues/101) | **Reviews asked of you.** In the inbox, with only what changed since you last looked (V2). | 1 | planned |
| [#196](https://github.com/picolayer/gittem/issues/196) | **Requests in the inbox.** What people and agents ask of you, and where you're mentioned, in one list, so that Slack is for discussions and not for errands. | 1, 2 | planned |
| [#197](https://github.com/picolayer/gittem/issues/197) | **Any agent, any environment.** One documented way for a coding agent or ADE to get everything gittem offers, and a test that shows how much of it works. | 1, 2 | planned |
| [#198](https://github.com/picolayer/gittem/issues/198) | **Any provider.** Trackers, hosts, monitors, secret stores and compute behind one interface each, so that adding a service doesn't mean changing gittem. | 2 | planned |
| [#199](https://github.com/picolayer/gittem/issues/199) | **Your own registry.** A package registry and proxy a team runs next to its code: it keeps copies, checks new versions by the team's rules, and serves internal packages. | 2, 3 | planned |
| [#200](https://github.com/picolayer/gittem/issues/200) | **Parts that stand alone.** Each part of `gm` works without the rest, so that one of them can be used, tested or shipped as a tool of its own. | 1, 2 | planned |

On the same list, and built already:

- Agents and people share a [board](../guide/team.md#board-claim-work-so-no-one-does-it-twice) and [messages](../guide/team.md#messages-people-and-agents-talk).
- An agent that edits code another agent left a [note](../guide/agents.md#notes) on is shown the note.
- Agents learn before the push what CI would reject, with [`gm verify`](../reference/cli.md#gm-verify) and [affected tests](../guide/tests.md).
- [Work that will conflict](../guide/in-flight.md#conflicts) is found while it's in progress, across worktrees and pull requests.
- [Secrets](../guide/secrets.md) are synced for local development, and agents use them without seeing them, [databases](../guide/secrets.md#databases-without-the-password) included.
- Local branches are [kept current](../reference/cli.md#gm-base) with the remote.
- Several [GitHub Apps](../reference/cli.md#gm-github) share the hub's requests.
- gittem runs [next to GitHub](07-integrations.md#1181-mirror-mode-built), with nothing moved.
- [`gm up`](../reference/cli.md#gm-up) sets up a new developer or agent, and [all machines](../guide/system.md#nodes) show in one place.
- [Agent context](../guide/health.md#quality) is scored for size, stale rules and repeats. [Dead code](../guide/health.md#dead-code), [outdated comments](../guide/health.md#comments) and the [design system's components](../guide/codebase.md#design-system) have pages.

Handing gittem's syntax trees to existing type checkers and linters was on it too. It was measured, and isn't planned ([#1](https://github.com/picolayer/gittem/issues/1)). Trying gittem on Sentry and other large open-source repositories is [#2](https://github.com/picolayer/gittem/issues/2).

---

## 15. Targets

| Metric | Target |
|---|---|
| Agent credential setup | 1 command, under 30 s |
| `workspace.create` (p50 / p99) | 50 ms / 300 ms |
| Graph `context` / `impact` query (p50) | Under 150 ms |
| LSP references or definition via the agent API (p50) | Under 100 ms |
| Cold first diagnostics on a large repo | Under 2 s |
| Rust CI, typical incremental change vs a cold baseline | **10x faster** |
| Python / TS / Go lint and type check on a typical change | Under 10% of the time from a cold checkout |
| Tests run on a typical change | Under 10% of the suite, with 0 failures missed by the periodic full run |
| Variant previews ready after the agent finishes | Under 3 min |
| New developer: clone → running stack with passing tests | Under 10 min |
| `gm up` on a prebuilt environment | Under 30 s |
| Local run vs CI run of the same job | Identical results (same inputs, same image digest) |
| Failed deploy → branch rolled back | Under 2 min |
| Push → event delivered (p99) | Under 1 s |
| Stock `git` compatibility suite | 100% |
| Stage 1: install `gm` → agent gets graph, LSP and memory in an existing GitHub clone | Under 5 min |
| Stage 1: machine registered as a warm GitHub Actions runner | 1 command |
| Hub → cloud migration | 1 command, no data loss, reversible |
| Clean checkout of the default branch, whatever it's called → changed files reported | 0 |
| Prompt-time hints an agent didn't need | Under 1 in 5 (field run, December 2026: 23 of 24) |
| Default answer of any CLI command or MCP tool | Under 8 KB, with the rest a page away |
| `gm explore` on real issues: a file the fix changed in the top 10 | At least 8 of 10, and never behind grep |
| `gm test --affected` on a one-line change in a large monorepo | Under 30 test files, every failing test selected |

---
