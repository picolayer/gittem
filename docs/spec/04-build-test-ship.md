# gittem spec — Build, test, ship

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 8. Build, test, ship

### 8.1 Integrated, language-aware CI (D1)

- **Zero-config language packs** for Rust, Python, TS/JS and Go. Each pack has a toolchain, the adapters ([§5.5](01-code-intelligence.md#55-tool-adapters-a5)), smart cache integration ([§5.4](01-code-intelligence.md#54-smart-cache-a4)) and a structured-results parser.
- **Affected-only runs.** The knowledge graph plus per-test coverage maps select the targets and tests to run. A periodic full run guards against graph mistakes.
- **Test tiers** (`unit`, `integration`, `e2e`) are first-class objects. Each tier declares:
  - its dependencies: DBs, services, or an ephemeral env
  - what it covers
  - when it runs: per change, in the merge queue, or post-deploy
  - its flake policy

  Flaky tests are quarantined automatically. E2E covers web (Playwright) and mobile (Maestro or Detox on emulators, [§8.5](#85-mobile-previews-d5)).
- **Runners:** any provider through the compute broker ([§11.6](07-integrations.md#116-compute-broker-f6)): gittem's own Firecracker microVMs, partners such as boat, Blacksmith, Depot, Namespace or Ubicloud, or self-hosted. The cache is prefetched wherever the job runs.

### 8.2 Artifacts and registries (D2)

Everything a team builds lives next to the code, linked commit → build → artifact → release → deploy → environment:

| Kind | Provided |
|---|---|
| Container images | OCI registry |
| Packages | crates (sparse registry), PyPI (simple API), npm, Go module proxy |
| Upstream dependencies | Pull-through mirrors for crates.io, PyPI, npm and Go. These add speed, availability and supply-chain policy (allow/deny lists, vulnerability gates) |
| Build outputs | Binaries, bundles, mobile builds (APK/IPA) |
| Releases | Versioning, changelogs generated from intents and checked against what the code changed ([guide](../guide/changelog.md)), signed artifacts, SBOM and provenance (SLSA-style) |

Retention and garbage collection are policy-driven. Promotion between environments re-uses the same signed artifact.

### 8.3 Deploy-aware branches (D3)

- Each branch, intent and release shows **what is deployed where** and its health.
- **Deploy providers** are integrations: Cloudflare, Vercel, Fly.io, AWS Lambda/ECS, Kubernetes and others. gittem triggers deploys and also watches health gates.
- **Auto-rollback:** when a deploy fails its health gates, gittem:
  1. redeploys the last good artifact
  2. moves the deploy branch back (a revert intent or a pin, depending on policy)
  3. notifies the owner in Slack and Linear
  4. opens an investigation task for the owning agent or playbook
  5. writes a memory record
- **Quality of life:** deploy locks and freezes, progressive rollouts, "what's in this deploy" views, promote and demote, stale-branch cleanup, auto-rebase of stacks.

### 8.4 Ephemeral environments (D4)

- **Data:** Neon branches (and other DB providers) with seed, migration and **masking** hooks, so previews use realistic but safe data.
- **Compute:** Cloudflare Workers and Pages, Vercel previews, Fly machines, Lambda, or containers.
- **Secrets** are scoped per environment.
- Environments are created on demand for an intent, variant or test tier, and torn down on completion or TTL. Templates live in `.gittem/envs.yaml`.

### 8.5 Mobile previews (D5)

- Mobile builds (iOS and Android, including React Native/Expo and Flutter) are produced per change and stored as artifacts ([§8.2](#82-artifacts-and-registries-d2)).
- A **browser-streamed emulator** is embedded in the intent and variant views, through partners such as Appetize, BrowserStack or AWS Device Farm. It is one click, with no separate account juggling for users.
- **Real-device install** via QR code: TestFlight, Firebase App Distribution, or Expo updates.
- **Versioned:** every preview is tied to a commit and variant, so you can compare builds side by side.
- **Mobile e2e** (Maestro, Detox) runs on the same emulators in CI, with recordings attached as evidence.

---

### 8.6 Observability in the loop (D6)

Agents fixing or building things need the **whole picture**: what's failing in production, since when, for whom, after which deploy, and what code is involved. gittem connects observability tools to the code, intents and deploys.

- **Integrations:** BetterStack, Sentry, Datadog, Firebase (Crashlytics, Performance, Analytics), and, through the SDK, Grafana, Honeycomb, PostHog and others. All of them connect through one **observability provider interface**:
  - issues and errors
  - logs
  - traces
  - metrics
  - uptime and incidents
  - releases
- **Everything linked through the graph:**
  - stack frames → symbols ([§5.2](01-code-intelligence.md#52-code-knowledge-graph-a2)) → the intents and changes that last touched them → their authors (human or agent)
  - errors → the deploy and release where they started ([§8.3](#83-deploy-aware-branches-d3))
  - endpoints and services → their traces and metrics
- **Full context for agents.** Agents get observability through the same `context` API and MCP tools as code:
  - "errors in this function over the last 7 days"
  - "what changed before this error started"
  - "which users and endpoints are affected"
  - "show the trace for this failing request"
  - "how did p95 latency evolve across the last 5 deploys"

  Queries are scoped by grants ([§7.2](03-agents-and-devices.md#72-simple-credentials-and-safe-autonomy-c2)) and redacted per policy (no PII by default).
- **How it evolves.** Every error and metric can be viewed across deploys and intents, as a timeline on the intent, the service and the symbol.
- **Impact analysis.** For a new error, gittem uses the knowledge graph to show **what is affected**: upstream callers, dependent services, user-facing endpoints and related specs.
- **Closing the loop:**
  - **Release health gates** use these signals for auto-rollback ([§8.3](#83-deploy-aware-branches-d3)).
  - **New or regressed errors** create inbox items ([§11.1](07-integrations.md#111-events-f1)). A standing order (e.g., "triage new Sentry issues in `services/orders`") can have an agent investigate with full context and propose a fix as an intent.
  - **Escapes** feed review accuracy tracking ([§6.4](02-work-and-review.md#64-review-for-the-agent-era-b4)).
  - **Fixes are verified in production.** An intent that fixes an error is only `verified` once the error stops occurring after deploy.

### 8.7 Same environment everywhere (D7)

**The problem.** Today, teams maintain several overlapping definitions of "how to run this code":

- GitHub Actions or GitLab CI YAML
- a devcontainer
- a docker-compose file for local services
- toolchain version files
- a README of manual setup steps

They drift apart. "Works on my machine, fails in CI" is normal, and debugging CI means pushing commits and waiting. Tools like `act` only approximate the real thing. gittem replaces all of this by **managing developer dependencies and dev infrastructure** from one definition, and running it the same way everywhere.

**One definition.** `.gittem/env.yaml` declares the full environment once:

```yaml
toolchains:                # pinned; resolved and cached by gittem
  rust: 1.92
  python: { version: "3.13", via: uv }
  node: { version: 24, via: pnpm }
  go: 1.25
system: [libpq, protobuf, ffmpeg]   # system packages, from a base image or Nix
base: gittem/base:ubuntu-24.04      # or your own Dockerfile
services:                           # dev/test infrastructure
  postgres: { image: postgres:17, seed: ./db/seed.sql }
  redis:    { image: redis:7 }
  s3:       { emulator: minio }
jobs:                               # CI = these jobs; same definition runs locally
  test:      { run: gm test --affected }
  e2e:       { needs: [postgres, redis, s3], run: gm test e2e }
  build-api: { container: ./services/api/Dockerfile }
```

- **Zero-config still works.** Language packs ([§8.1](#81-integrated-language-aware-ci-d1)) infer most of this. The file only states what differs.
- **Bring your existing setup.** gittem reads `devcontainer.json`, `docker-compose.yml`, `.tool-versions`/mise, `rust-toolchain.toml`, `.python-version` and Nix flakes. It can import GitHub Actions and `.gitlab-ci.yml` workflows into jobs, so migration is incremental.
- **Ephemeral environment templates reuse the same services.** A service can run locally as a container, or in the cloud as an ephemeral environment ([§8.4](#84-ephemeral-environments-d4)), for example a Neon branch instead of local Postgres. You choose per service: everything local, everything cloud, or **hybrid** (the app runs locally, with a cloud DB branch seeded from real masked data).

**One execution engine everywhere.**

- **Same job, anywhere.** `gm run <job>` runs the same steps, image, toolchains and caches on:
  - a laptop
  - a team node ([§7.5](03-agents-and-devices.md#75-device-fabric-your-devices-and-the-cloud-as-one-c5))
  - a CI runner from the compute broker ([§11.6](07-integrations.md#116-compute-broker-f6))
  - an agent sandbox

  CI *is* `gm run` on a runner. There is no separate CI dialect.
- **Bring up your dev environment.** `gm up` starts the dev services with their seeds, the toolchains and port forwarding. `gm down` tears them down. `gm shell` drops you into the exact environment.
- **Reproduce CI failures.**
  - `gm run --replay <failed-job>` reproduces a failed CI job locally, with the same inputs, image and cache state.
  - Or attach to the remote job's sandbox, kept alive after failure, through the CLI or Rex ([§11.7](07-integrations.md#117-terminal-multiplexers-rex-f2)).
- **The same environment for agents.** Agent sandboxes start from the same definition, so an agent's "tests pass" means the same thing as CI's.
- **Prebuilt and warm.** Environments for `main`, and for active intents, are prebuilt (images, toolchains, dependencies, services snapshotted), so `gm up` and new agent sandboxes start in seconds.

**Containers as a first-class citizen.**

- **Builds.** BuildKit-based builds work locally or on remote builders, with the **container layer cache in the smart cache** ([§5.4](01-code-intelligence.md#54-smart-cache-a4)), shared by laptops, nodes, CI and agents. Builds are reproducible: the same inputs give the same digest.
- **Storage.** Images go to the built-in OCI registry ([§8.2](#82-artifacts-and-registries-d2)), linked to commits, signed and scanned ([§9.3](05-security.md#93-security-analysis-out-of-the-box-s2)).
- **Runtimes.**
  - Linux: native containers.
  - macOS: a lightweight VM runtime, with first-class Apple silicon support. We pick the fastest available option, such as Apple's container framework.
  - Windows: WSL2.
- **Multi-arch.** amd64 and arm64 images built natively on matching nodes or runners, with no slow emulation where avoidable.

**One cache for local and cloud.** Toolchains, dependency downloads, container layers, build outputs and test results all go through the same content-addressed cache. Data moves peer-to-peer within the team ([§7.6](03-agents-and-devices.md#76-team-fabric-and-agent-coordination-c6)), so a dependency fetched once by anyone is warm for everyone, locally and in CI.

**Onboarding.** `gm clone acme/api && gm up` gets a new developer, or a new agent, to a running stack with passing tests. Nothing else to install beyond `gm` itself.

### 8.8 Internal apps and artifacts (D8)

People and agents increasingly make **small internal tools**: dashboards, reports, one-off analyses, admin tools, prototypes and generated artifacts. Today these end up in random hosting accounts, notebooks or screenshots in Slack. gittem hosts and shares them next to the code.

- **Publish in one step.** `gm publish ./dashboard` from a human or an agent, or a "Publish" action on any intent or job output. gittem:
  - builds the app
  - deploys it to a node, gittem cloud or a hosting integration ([§11.2](07-integrations.md#112-first-party-integrations-f2))
  - returns a link
- **Kinds:**
  - static artifacts: HTML reports, charts, docs
  - small web apps: dashboards, admin tools
  - scheduled reports, which refresh on a standing order ([§11.1](07-integrations.md#111-events-f1))
- **Sharing and access.** Each app has a visibility level: private, team, org, or a public link (needs approval). Access goes through gittem SSO, and viewers and versions are tracked.
- **Live data, safely.** Apps declare data connectors (Postgres read replicas, Sentry, Linear, observability providers, warehouses). They get **scoped, read-only credentials** through the secrets broker ([§9.4](05-security.md#94-environments-and-secrets-sync-s3)), never raw keys.
- **Linked and versioned.** Every app is tied to its source (repo, path, intent or agent session) and versioned like code. Stale apps whose data or owner is gone are flagged.
- **Same security bar.** Apps are scanned like any code ([§9.3](05-security.md#93-security-analysis-out-of-the-box-s2)), run isolated, and can't widen their own data access.

### 8.9 Integrated benchmarking (D9)

Benchmarks are becoming a core part of development, especially when agents make many changes quickly. gittem treats **performance like correctness**.

- **Zero-config suites** from the language packs:
  - Rust: `cargo bench` / criterion / divan
  - Python: pytest-benchmark
  - TS/JS: vitest bench
  - Go: `go test -bench`
  - CLI timing: hyperfine
  - Load tests: k6, against ephemeral environments ([§8.4](#84-ephemeral-environments-d4))

  Custom benchmarks are declared as `bench` jobs in `env.yaml` ([§8.7](#87-same-environment-everywhere-d7)).
- **Consistent hardware.** Benchmarks run on a pinned **node class**, for example the team's Mac mini or a dedicated bench node, never on a busy laptop. They run with warm-up, multiple samples and noise detection. Results record the machine, toolchain and load, so comparisons are fair.
- **Affected-only.** The knowledge graph ([§5.2](01-code-intelligence.md#52-code-knowledge-graph-a2)) selects benchmarks that cover changed code, and full suites run nightly.
- **Regression gates.** Each change is compared to `main` using statistical tests, not single runs. Thresholds are set per benchmark (e.g., "p95 +5% blocks merge, +2% warns"). Regressions become findings in layered review ([§6.4](02-work-and-review.md#64-review-for-the-agent-era-b4)).
- **Trends and attribution.** History per benchmark across commits, intents and releases. A regression links to the change that caused it, with an optional automatic bisect.
- **Variants and agents.** Variant intents ([§6.3](02-work-and-review.md#63-variants-and-product-steering-b3)) can be compared on benchmarks as well as UX. Agents receive structured regression findings and propose fixes. Benchmark standing orders ([§11.1](07-integrations.md#111-events-f1)) let a bench agent hunt for performance wins in hotspots.
- **Production link.** Benchmarks are compared against real latency from observability ([§8.6](#86-observability-in-the-loop-d6)), so lab numbers stay honest.

### 8.10 Feature flags (D10)

Flags are how teams ship safely, but they live apart from the code and pile up. gittem connects them to the work.

- **Flags belong to intents.** An intent can ship behind a flag. The flag's rollout (team only, then 1%, 10%, then everyone) is part of the intent's delivery, next to the deploy and observability signals ([§8.6](#86-observability-in-the-loop-d6)).
- **Bring your provider.** LaunchDarkly, Statsig, Unleash, Flagsmith, PostHog, Vercel Flags and OpenFeature are supported through the SDK ([§11.3](07-integrations.md#113-integration-sdk-f3)), and gittem has its own simple provider for teams without one.
- **Guarded rollout.** Rollouts advance or roll back automatically based on error rates and SLOs, with the same signals as deploy-aware branches ([§8.3](#83-deploy-aware-branches-d3)).
- **Flag hygiene.** Flags that are fully rolled out or dead are found in the code graph ([§5.2](01-code-intelligence.md#52-code-knowledge-graph-a2)). An agent opens a cleanup intent that removes the flag and its dead branch.
- **Agents know the flags.** Agents see which flags guard the code they change and test both paths.

### 8.11 Branch per environment and promotion (D11)

Many teams work with long-lived environment branches (`develop`, `staging`, `main`/`production`) and promote changes between them. GitHub's model fights this. gittem supports it as a first-class workflow.

- **Environments map to branches.** `.gittem/environments.yaml` declares the chain, for example `develop → staging → production`, and which deploy target and data each one uses ([§8.4](#84-ephemeral-environments-d4)).
- **What's where.** A clear view of which intents and commits are in each environment, and what is waiting to be promoted, with diffs between environments ([§6.5](02-work-and-review.md#65-diffs-people-can-read-b5)).
- **One-step promotion.** Promote a set of intents (not just "merge everything") from one environment to the next. gittem handles cherry-picks or merges and runs the target environment's checks. Promotions can be gated by approvals, soak time or SLOs.
- **Hotfixes flow back.** A fix made directly on a later environment is automatically proposed back to the earlier branches, so environments don't drift.
- **Scheduled resets.** Some teams recreate `develop` from `main` on a schedule, for example every two weeks, to drop abandoned work. gittem does this on a schedule. It lists the changes that would be lost first, and re-applies the ones still wanted.
- **Works with trunk-based teams too.** The same environment model works with a single branch plus flags ([§8.10](#810-feature-flags-d10)). Teams choose either style.

### 8.12 API testing (D12)

API tests are among the most useful checks for agents: they are fast, precise and easy to read. Today they live in tools like Postman that are separate from the code.

- **Collections in the repo.** `.gittem/api/` holds requests, environments and assertions in a plain, reviewable format. Postman, Insomnia, Bruno and `.http` files can be imported.
- **Generated from contracts.** Collections and example requests are generated from OpenAPI, GraphQL and protobuf definitions ([§5.7](01-code-intelligence.md#57-contracts-and-schemas-a7)), and kept in sync as the contract changes.
- **Run anywhere, by anyone.** `gm api run` works against a local server, an ephemeral environment ([§8.4](#84-ephemeral-environments-d4)) or staging, with secrets injected ([§9.4](05-security.md#94-environments-and-secrets-sync-s3)). Agents run requests through MCP to check their own work against a running service.
- **Contract and regression tests.** Collections run in CI as contract tests. Responses are compared against the schema and recorded snapshots, and the changes between versions are shown.
- **A GUI to explore.** A request builder in the GUI and mobile app for people who want to poke at an API, with history shared across the team.

### 8.13 Visual changes for web (D13)

For web apps, people care about what the product looks like, not just the code. Every change should show its effect.

- **Before and after per route.** For each intent, gittem starts the app in an ephemeral environment ([§8.4](#84-ephemeral-environments-d4)). It captures screenshots of the routes the change affects, chosen through the code graph ([§5.2](01-code-intelligence.md#52-code-knowledge-graph-a2)), at common viewports and in light and dark mode, and compares them with the base branch.
- **Visual diffs.** Side-by-side, overlay and slider views, with changed regions highlighted. Unexpected visual changes on untouched routes are flagged as regressions.
- **Live previews.** Each screenshot links to a live preview of that route, so people can click through the real change. Comments made on the page attach to the intent.
- **Choices, not just reviews.** Product people and designers compare variants A, B and C ([§6.3](02-work-and-review.md#63-variants-and-product-steering-b3)) side by side per route and viewport, pick one, pin comments on the screenshot, or request changes. The decision, who made it and why are recorded on the intent. Pending choices land in their inbox ([§11.1](07-integrations.md#111-events-f1)).
- **Mobile too.** The same views extend to mobile previews ([§8.5](#85-mobile-previews-d5)).

### 8.14 CI/CD migration (D14)

Most teams arrive with years of pipelines in Jenkins, GitHub Actions or GitLab CI. Moving must be safe and provably the same.

- **Import.** `gm ci import` reads the existing pipelines and translates them into `env.yaml` jobs ([§8.7](#87-same-environment-everywhere-d7)):
  - Jenkins: `Jenkinsfile`, declarative or scripted, shared libraries, agents and labels, credentials bindings, `stash`
  - GitHub Actions: workflows, reusable workflows, composite actions, matrices, `runs-on`, caches, secrets
  - GitLab CI: stages, `needs`, `include`, `rules`, services, artifacts, tags

  Each step is marked native, adapted, or needs attention, with an explanation. Common actions and plugins map to toolchains, caches, artifacts and dev services.
- **Parity check.** gittem runs the imported pipeline and the original side by side on the same commits. It compares steps, exit codes, test results, artifacts (by hash) and durations, and produces a parity report.
- **Safe cutover.** The cutover goes in stages:
  1. shadow mode: gittem runs the pipeline but doesn't report status
  2. dual run: both systems report
  3. switch: gittem becomes required
  4. decommission the old system

  Secrets move into the secrets broker ([§9.4](05-security.md#94-environments-and-secrets-sync-s3)) instead of being copied.
- **Keep running where needed.** gittem can also trigger and observe existing Jenkins or GitLab pipelines during migration, so teams don't have to move everything at once.

### 8.15 Releases and deploy to any target (D15)

Not every product is a website. Robotics, hardware, embedded, ML and desktop teams ship artifacts to devices and fleets.

- **Releases from stored artifacts.** A release bundles artifacts from the registry ([§8.2](#82-artifacts-and-registries-d2)): firmware images, containers, binaries, ML models and app bundles. It includes versions, a changelog generated from intents, signatures, an SBOM and provenance.
- **Deploy targets through integrations.** Targets include:
  - Kubernetes and the major clouds
  - edge and IoT platforms (Mender, Balena, AWS IoT, Azure IoT)
  - app stores
  - custom robot or device fleets

  Each target is an integration through the SDK ([§11.3](07-integrations.md#113-integration-sdk-f3)). It knows how to deliver, verify and roll back, and it **reports progress back** to gittem as events: per-device states, health checks and failures.
- **Staged rollouts.** Waves by percentage, site, hardware model or customer group, with health gates between waves and automatic pause or rollback on failure. Integrations can guide operators through manual steps, such as a maintenance window or physical access.
- **One view of what is where.** For every target and device: which release it runs, its rollout history, and drift from the intended state.
- **Agents in the loop.** Agents can prepare releases, watch rollouts, and diagnose failures using device telemetry ([§8.16](#816-device-and-service-telemetry-for-agents-d16)).

### 8.16 Device and service telemetry for agents (D16)

To fix real problems, agents need the evidence: logs and metrics from the services and devices that run the code.

- **Sources.** Observability providers ([§8.6](#86-observability-in-the-loop-d6)), deploy targets and device fleets ([§8.15](#815-releases-and-deploy-to-any-target-d15)), and any integration that exposes logs, metrics, traces or crash reports.
- **Scoped, audited access.** Agents query telemetry through MCP tools under grants ([§7.2](03-agents-and-devices.md#72-simple-credentials-and-safe-autonomy-c2)), for example "read logs of staging robots for release 2.4.0". Secrets and personal data are redacted before agents see anything. Every query is logged ([§9.5](05-security.md#95-event-log-backups-and-recovery-s4)).
- **Correlated with code.** Telemetry is linked to releases, intents and symbols. An agent asked "why did robot-17 fail the 2.4.0 update?" gets the relevant log lines, metrics around the failure, the change that shipped and the code involved, and cites them in its answer.
- **Humans see the same.** The same views exist in the GUI and the mobile app, so people and agents work from the same evidence.

### 8.17 UI behaviour and performance on every merge (D17)

Unit tests don't tell you whether the app still works or still feels fast. gittem checks both for every change to a web or desktop app.

- **Agents write the tests.** An agent turns an intent's acceptance criteria into Playwright tests ("when I press ⌘K, type *job* and press Enter, the Jobs page opens"). It records them through the running app ([§8.13](#813-visual-changes-for-web-d13)) and checks them into the repo like any other test. People can record a flow by clicking through it, and the agent turns that into a test.
- **gittem runs them.** Tests run in real browsers (Chromium, WebKit, Firefox) and in Electron, on nodes or in the cloud, against the change's preview environment ([§8.4](#84-ephemeral-environments-d4)). They use the same environment and cache as every other job ([§8.7](#87-same-environment-everywhere-d7)). Only tests affected by the change run first ([§8.1](#81-integrated-language-aware-ci-d1)), and benchmarks run alongside ([§8.9](#89-integrated-benchmarking-d9)), and the full suite runs before merge.
- **Evidence, not just pass/fail.** Each run keeps a trace: every step's action, a screenshot, network calls and console errors. Failures show the step where behaviour diverged. Flaky tests are detected by reruns and quarantined with an owner, not silently retried.
- **Interaction performance per merge.** Each test can measure interactions inside the page, from the input event to the frame that shows the result. Loads are measured too (first paint, layout shift, JavaScript size), and so is smoothness (long tasks, scroll frames), at normal speed and on a slowed-down CPU. gittem compares every merge with its base:
  - a table of each interaction's time before and after, with a trend over recent merges
  - budgets per interaction ("navigation under 100 ms"), where going over a budget blocks the merge unless someone accepts it with a reason
  - the slow interaction linked to the change and the code that caused it, for example a long task with its stack
- **Verified behaviour on the intent.** The intent ([§6.1](02-work-and-review.md#61-intents-not-prs-b1)) shows "behaviour verified: 6/6 tests, no performance regressions", with the visual changes ([§8.13](#813-visual-changes-for-web-d13)) beside it. Reviewers see what the change does, not only what the code says.
- **This is how gittem tests itself.** gittem's own GUI and desktop app have a perf suite with budgets in `perf/`, and it is the first user of this feature.

### 8.18 Workflow benchmarks: proving gittem is faster (D18)

gittem's claims ("ship a Rust change 10x faster", "agents need less context") must be measured. They are measured as **realistic user stories**, not microbenchmarks, and against the standard git workflow done well.

- **Stories.** Each story names a persona, a task, the baseline steps and the gittem steps. Examples:
  - a solo developer runs the full Rust test suite on their Mac mini after a small change
  - a team of five merges ten agent changes a day
  - a firmware team ships a release to a test fleet
  - an agent answers "who calls this?" before refactoring

  The baseline is the common process: branch, push, a CI system cloning fresh, restoring its dependency cache, building, and running all tests.
- **Metrics:**
  - wall time to a green result
  - CPU time
  - bytes transferred
  - context bytes or tokens an agent had to read
  - how many times a person had to wait or switch context
- **Honest by construction.** Baseline and gittem do equivalent work on the same repos and machines. Network effects that can't be measured locally are modelled and labelled as modelled. Stories where gittem doesn't help are kept in the set.
- **Run continuously.** The suite runs on gittem's own repo and on public reference repos (Rust, TypeScript, Python, Go monorepos) for every release, so regressions in the core tech show up like any benchmark regression ([§8.9](#89-integrated-benchmarking-d9)). The results set the optimization backlog: work goes to whatever costs the stories the most time.
- **Public results.** The stories, the harness and the numbers are open source (`bench/`), so anyone can reproduce or challenge them.

