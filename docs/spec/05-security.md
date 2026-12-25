# gittem spec — Security

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 9. Security (top priority)

### 9.1 Principles

1. **Secure by default.** The defaults are the safe settings. Weakening them is an explicit, high-stakes change, and it is audited.
2. **Least privilege everywhere.** Humans, agents, bots, plugins, runners and nodes all get short-lived, narrowly scoped grants ([§7.2](03-agents-and-devices.md#72-simple-credentials-and-safe-autonomy-c2)).
3. **No long-lived secrets.** We use OIDC federation, short-lived tokens and brokered secret access. Secrets never need to enter an agent's context.
4. **Isolate all execution.** CI jobs, agent sandboxes, context plugins and jobs on team devices all run in isolated VMs or containers, with network egress denied by default.
5. **Sign and verify everything.** Commits, provenance, cache entries, artifacts, releases and SBOMs are all signed and can be verified.
6. **Audit everything.** An append-only audit log records every action by every principal and can be exported.
7. **Agents can't lower the bar.** These are all high-stakes zones:
   - security config
   - CI config
   - policy
   - security-sensitive paths

   No agent can disable a check, weaken a rule or merge past a security finding on its own.

### 9.2 Platform security (S1)

| Area | What we do |
|---|---|
| **Identity** | SSO (OIDC/SAML), SCIM, MFA and passkeys. Agent and node identities are tied to owners. One click revokes a session, an agent or a device |
| **Secrets** | A built-in secret store, plus integrations with Vault, AWS/GCP secret managers, 1Password and Doppler. Secrets are scoped per environment and job, and injected at runtime. Agents get **brokered access**: the tool call is made with the secret, but the agent never sees its value. Secret values are redacted from logs, transcripts and memory |
| **Agent threats** | Prompt injection is a first-class threat. Content from issues, comments, docs, dependencies, web pages and other agents is labeled as **untrusted data**, and can never expand an agent's permissions. High-risk tool calls need policy approval, whatever the prompt says. Agent egress is allow-listed. Plugin output is sandboxed and budgeted |
| **Execution** | Firecracker or equivalent isolation. Egress is denied by default, with allow lists per job. No state is shared between tenants. Runners are ephemeral. Untrusted writers get isolated cache namespaces |
| **Supply chain** | Dependency mirrors with policy: allow and deny lists, a minimum package age, and blocking of known malicious packages. SLSA-style provenance, signed artifacts, an SBOM for every release, and verification before deploy |
| **Data** | Encryption at rest and in transit, customer-managed keys, and data residency. BYOC and self-hosting give full control. PII is redacted from observability context ([§8.6](04-build-test-ship.md#86-observability-in-the-loop-d6)) |
| **Devices** | A key per machine, and nothing granted for being on the network ([§21](15-private-network.md#21-the-private-network-underneath)). Node attestation where available, scoped node grants, policy for what can run on personal devices ([§7.6](03-agents-and-devices.md#76-team-fabric-and-agent-coordination-c6)), and remote revocation |
| **Compliance** | Audit and evidence exports, and integrations with compliance platforms such as Oneleet, Vanta and Drata. Controls like code review, change approval and vulnerability management are then proven automatically from gittem data |

gittem itself is developed to these standards:
- regular third-party pentests
- a public security policy
- a bug bounty
- signed releases of gittem

### 9.3 Security analysis out of the box (S2)

Every repo gets a **security pack** with zero config. Language detection picks the tools. The pack runs through the CI language packs ([§8.1](04-build-test-ship.md#81-integrated-language-aware-ci-d1)), with the same caching and affected-only execution.

| Kind | Default tools (open source) | When it runs |
|---|---|---|
| **SAST** | Semgrep (OSS rules); Ruff `S` rules / Bandit (Python); gosec (Go); clippy security lints (Rust); eslint security plugins / oxlint (TS/JS) | Every change, affected files only |
| **Dependency / SCA** | OSV-Scanner; govulncheck; cargo-audit and cargo-deny; pip-audit; npm/pnpm audit | Every change that touches lockfiles, and continuously against new advisories |
| **Secrets** | gitleaks or TruffleHog on **push, workspace writes, agent output and memory records** | Always, blocking. Built for changes: gittem's own [`credentials` check](../reference/checks.md#credentials-in-a-change), which follows a repository's gitleaks settings |
| **IaC and containers** | Trivy, Checkov, hadolint; Syft and Grype for SBOMs and image scanning | Changes to infra, Dockerfiles and images; every release |
| **Licenses** | cargo-deny, license scanners over the SBOM | Dependency changes |
| **DAST** | OWASP ZAP baseline and API scans, Nuclei templates | Before merge, against each intent's **ephemeral environment** ([§8.4](04-build-test-ship.md#84-ephemeral-environments-d4)), for web and API services |
| **API fuzzing** | Schemathesis, from OpenAPI or GraphQL schemas | Changed endpoints, against ephemeral environments |
| **Fuzzing** | cargo-fuzz, Go native fuzzing, Atheris (Python), Jazzer.js | Continuously on idle team nodes and cloud runners ([§7.6](03-agents-and-devices.md#76-team-fabric-and-agent-coordination-c6)). Corpora are stored as artifacts |

Teams can add commercial or other tools (CodeQL where licensed, Snyk and others) through adapters. Anything that emits **SARIF** plugs in directly.

**What gittem adds on top of the tools:**

- **Unified findings.** All tool results are normalized into structured `finding` records ([§7.4](03-agents-and-devices.md#74-shared-memory-and-playbooks-c4)). Findings are:
  - deduplicated across tools
  - tracked across commits
  - linked to symbols, intents and owners
- **Reachability.** The knowledge graph ([§5.2](01-code-intelligence.md#52-code-knowledge-graph-a2)) checks whether a vulnerable dependency function or a tainted path is **actually reachable** from your code or endpoints. Real risks rank above noise, which greatly reduces dependency alert fatigue.
- **Security reviewer agent.** A dedicated review layer ([§6.4](02-work-and-review.md#64-review-for-the-agent-era-b4)) checks:
  - auth and permission logic
  - injection risks
  - secrets handling
  - unsafe deserialization
  - SSRF

  It automatically marks changes that touch auth, crypto, payments, input parsing or data access as high-stakes.
- **Agents fix, humans approve.** Triage agents confirm, dedupe and explain findings, then propose fixes as intents: dependency bumps, patches or config changes.
  - Low-risk fixes can auto-merge in low-stakes zones. An example is a patch-level bump with passing tests.
  - Everything else goes to an owner's inbox ([§11.1](07-integrations.md#111-events-f1)).
- **Policies and SLAs.** Teams set the rules. For example:
  - no new critical or high findings can merge
  - known vulnerabilities must be fixed within N days, by severity
  - every exception needs an owner, a reason and an expiry, and is audited
- **Security health ratchet.** Open findings, exceptions and their age count toward the codebase health score ([§6.4](02-work-and-review.md#64-review-for-the-agent-era-b4)), so security debt can't quietly grow.
- **New advisory → instant impact.** Within minutes of a new CVE being published, gittem knows which repos, services, deploys and environments are affected and reachable, and it opens fix intents automatically.

### 9.4 Environments and secrets sync (S3)

Teams already keep secrets in AWS Secrets Manager, Vault, 1Password, Doppler, GCP Secret Manager, and Vercel, Cloudflare or Fly env settings. gittem doesn't ask them to move. It manages environments and **syncs** with those systems.

- **One model for environments.** `dev`, `preview`, `staging`, `production` and custom environments. Each one holds **variables** (plain config) and **secrets** (sensitive), declared in `.gittem/env.yaml` ([§8.7](04-build-test-ship.md#87-same-environment-everywhere-d7)) by name only. **Values never live in the repo.**
- **Sync providers.** Each environment or secret maps to an external source:

  | Direction | Behavior |
  |---|---|
  | pull | gittem reads from the provider, which is the source of truth |
  | push | gittem writes to the provider, for example to populate Vercel env from AWS Secrets Manager |
  | two-way | changes in either system propagate, with conflict detection |

  Providers are integrations through the SDK ([§11.3](07-integrations.md#113-integration-sdk-f3)): AWS Secrets Manager and SSM Parameter Store, HashiCorp Vault, 1Password, Doppler, GCP Secret Manager, Azure Key Vault, and Vercel, Cloudflare and Fly env settings.
- **Drift detection.** gittem flags when the same secret differs between systems ("`STRIPE_KEY` in Vercel differs from AWS"). It also flags missing or extra secrets per environment, and secrets past their rotation date. Drift creates inbox items.
- **Local development.** `gm up` and `gm shell` ([§8.7](04-build-test-ship.md#87-same-environment-everywhere-d7)) inject the right environment's values into local runs, short-lived and never written to disk. There are no more `.env` files shared over chat. `gm env pull --dev` exists for tools that need a file, with a warning and git-ignore enforcement.
- **Brokered use by agents and jobs.** Jobs, nodes and apps get only the secrets their policy allows, injected at runtime. Agents call tools that use secrets but **never see the values** ([§9.2](#92-platform-security-s1)). Values are redacted from logs, transcripts and memory.
- **Rotation and audit.** Rotation reminders and provider-driven rotation, and audit of every read by principal, node and job. Policy can require high-stakes approval for production secrets.

### 9.5 Event log, backups and recovery (S4)

A platform that agents act on must be able to explain what happened and recover from any mistake.

- **A shared event log.** Everything is an append-only, ordered event: pushes, intents, reviews, agent actions, job runs, deploys, flag changes, memory writes, policy changes and promotions. The log is:
  - the source for the event bus ([§11.1](07-integrations.md#111-events-f1)) and the audit log
  - **readable by teams and agents**, with filters by repo, intent, agent or time
  - replayable, so integrations can catch up after downtime
  - signed and hash-chained, so tampering is detectable
- **Backups of everything.** Code, intents, memory, config, the event log and artifacts metadata are covered. Self-hosted hubs get scheduled, encrypted backups to S3-compatible storage, and gittem cloud does this by default.
- **Point-in-time recovery.** Restore a repo, a branch, an intent or the whole hub to any point in the retention window. Agent mistakes (a deleted branch, a force push, bad memory writes) can be undone from the event log.
- **Tested recovery.** Restores are tested automatically on a schedule into a scratch hub, and the result is reported. A backup that has never been restored doesn't count.
- **Disaster recovery.** For cloud and team hubs: documented RPO and RTO, replicas in another region, and an exit path. A full export can be restored into a self-hosted hub, matching `gm migrate`'s reversibility.
