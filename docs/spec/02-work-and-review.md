# gittem spec — Work model and review

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 6. Work model

### 6.1 Intents, not PRs (B1)

We are not bound to the pull request. The unit of work is an **Intent**: everything needed to take a goal to production, in one object agents and humans both work on.

```
Intent
├── goal            from Slack / Linear / a human / an agent / a playbook
├── spec            link to spec items (any spec system, [§6.2](#62-spec-driven-development-b2))
├── plan & tasks    claimed by agents; dependencies between tasks
├── changes         one or more stacks, possibly across multiple repos
├── variants        A / B / C alternatives, each with its own changes + preview ([§6.3](#63-variants-and-product-steering-b3))
├── evidence        checks, tests per tier, spec checks, screenshots, mobile recordings, perf
├── environments    ephemeral envs + previews attached to the intent or each variant
├── memory          decisions, findings, handoffs made while working on it
├── approvals       required by risk zone and policy, given in UI / Slack / Linear
└── delivery        releases, artifacts, deploys, rollbacks, post-deploy verification
```

- **Lifecycle:** `proposed → specced → building → in review → approved → shipping → shipped → verified`. It can also go to `rolled back` or `abandoned`.
- **Review is about the intent, not just the diff.** Reviewers check:
  - did it meet the spec?
  - what's the evidence?
  - what's the risk?

  The diff is one view of many. Low-stakes intents with full evidence can complete without a human.
- **Multi-repo by design.** One intent can span services and libraries and land them together.
- **Compatibility:**
  - each stack maps to stacked branches
  - in stages 1 and 2 of adoption, an intent is a layer over one or more GitHub PRs, plus the linked issue, previews and evidence; after switching to gittem cloud, changes can still be mirrored as PRs
  - plain `git push` to `refs/for/<intent>` attaches commits to an intent

### 6.2 Spec-driven development (B2)

Teams **choose their spec system**. gittem makes specs first class through a **spec adapter interface**:

| Adapter | Detects | Notes |
|---|---|---|
| **AEL** ([ael.sh](https://ael.sh)) | `.ael/` | Typed KCL specs, machine-checked against real ASTs (`ael check`). Fits naturally with our semantic store |
| Spec Kit | `.specify/` | |
| OpenSpec | `openspec/` | |
| Kiro-style specs | `.kiro/specs/` | |
| gittem default | `.gittem/specs/` | Lightweight Markdown + YAML front matter for teams that have no preference |

An adapter implements these operations:

- `detect`: is this spec system present?
- `parse`: map spec content to a common model of requirements, components, contracts and tasks
- `check`: verify code against the spec, run in our runners and cached like any tool
- `link`: connect spec items to code, the graph, tests and intents
- `diff`: describe what a change does to the spec

What gittem does with specs:

- **Spec context for agents.** Spec items covering the code being edited are included automatically in workspace and graph `context`.
- **Spec gates.** Policy can require that spec checks pass, or that an intent that changes behavior updates the spec first. Specs live under high-stakes paths by default.
- **Spec drift events.** Code diverging from the spec raises an event, which playbooks can route to an agent.
- **Spec → intent.** Spec tasks can create intents and tasks directly.

### 6.3 Variants and product steering (B3)

The goal is to give product people far more control over direction:

1. A product person asks for options in Slack, Linear or the UI, for example "three onboarding flows".
2. Agents build **variants A, B and C** under one intent.
3. Each variant is deployed automatically to a preview (**Cloudflare, Vercel, Fly** or Lambda) against a **branch of real data**: a Neon branch with masking and anonymization rules.
4. Variants appear in a **side-by-side compare view** (web and mobile, [§7.5](03-agents-and-devices.md#75-device-fabric-your-devices-and-the-cloud-as-one-c5)), with metrics, screenshots and a short agent-written summary of the tradeoffs.
5. The product person picks one, comments, or asks for a mix ("A's layout with C's copy"). The decision is recorded in memory. The losing variants are archived, not deleted.

---

### 6.4 Review for the agent era (B4)

Code review is changing. As agents write more of the code, people review less of it line by line. They still want **strict guarantees** that agents did what was asked, that the codebase stays healthy, and that they **know what is changing**. gittem shifts review from "read every diff" to "trust layered verification, and audit by exception".

**Layered review.** Every intent passes through these layers in order. Each layer is cheaper and stricter than the human review it replaces:

1. **Deterministic gates:**
   - structure rules ([§10.1](06-repo-health.md#101-enforced-repo-structure-e1))
   - spec checks ([§6.2](#62-spec-driven-development-b2))
   - type checking, linting and affected tests ([§8.1](04-build-test-ship.md#81-integrated-language-aware-ci-d1))
   - dependency and license policy ([§8.2](04-build-test-ship.md#82-artifacts-and-registries-d2))
   - secret scanning

   These are never skipped.
2. **Intent conformance.** Did the change do what was asked, and nothing else? An agent compares the diff and evidence against the goal, the spec items and the plan. It flags unrequested changes ("also refactored auth"), missing parts and weakened tests.
3. **Specialized agent reviewers.** Separate reviewers, each with a narrow role:
   - security
   - performance
   - API compatibility
   - data migrations
   - test quality
   - consistency with memory and decisions ([§7.4](03-agents-and-devices.md#74-shared-memory-and-playbooks-c4))

   Reviewers use a **different model or provider than the author** where possible. Their findings are structured and must be resolved or explicitly waived.
4. **Human review by exception.** People are pulled in only when one of these applies:
   - the risk zone requires it ([§7.2](03-agents-and-devices.md#72-simple-credentials-and-safe-autonomy-c2))
   - reviewers disagree
   - confidence is low
   - the change is sampled for audit

   When a human is needed, they get a **guided review**: an agent-written walkthrough, the riskiest hunks first, the evidence, and what was already verified, instead of a raw diff.

**Codebase health ratchets.** Health is measured continuously, and changes may not make it worse. The metrics:

- complexity and file and function size
- duplication and dead code
- dependency rules and cycles
- test coverage and flakiness
- documentation coverage
- open findings, and structure and spec debt

Each repo and path has a **health score** with ratchets: auto-merge requires no regression. Health trends show where agent work is degrading the code before it becomes a problem.

**Trust but verify:**

- **Audit sampling.** A configurable share of auto-merged changes is routed to humans after the fact. The results tune the system: if audits find problems in a zone or with an agent, that zone's autonomy tightens automatically.
- **Escape tracking.** When a bug reaches production ([§8.6](04-build-test-ship.md#86-observability-in-the-loop-d6)), gittem traces it back to the change and records which review layers missed it. Every reviewer agent has an accuracy record.
- **Per-agent track record.** Each agent has a record of merged, reverted, audited and escaped changes, which feeds its autonomy level.

**Knowing what's changing:**

- **Change feeds.** Subscribe to paths, services, symbols or spec items and get a running feed of what changed, by whom (human or agent) and why, linked to intents.
- **Digests.** Daily or weekly summaries per team, area or person: what shipped, what's in flight, what was auto-merged, health trend, and notable decisions. They are delivered to the app, Slack or email.
- **"Explain this change"** on any commit, intent or deploy: a plain-language summary with its goal, spec and evidence.
- **Architecture diff.** How the dependency graph and module boundaries changed this week, rendered visually.

### 6.5 Diffs people can read (B5)

Line diffs were designed for humans reading small patches. Agent-sized changes need better views.

- **Semantic diffs.** Changes grouped by symbol, not by file and hunk ("`OrderService.refund`: new parameter, two new branches"). Moves, renames and reformatting are detected and collapsed, so a moved function with one changed line shows one line.
- **Noise control.** Generated files, lockfiles, snapshots and vendored code are collapsed and summarized by default, and checked for drift against their sources ([§5.7](01-code-intelligence.md#57-contracts-and-schemas-a7)).
- **Rendered views.** Each kind of content has a view that fits it:
  - docs and markdown: rendered, with prose diffs
  - images and design assets: side by side, or as an overlay
  - UI: before and after screenshots ([§8.13](04-build-test-ship.md#813-visual-changes-for-web-d13))
  - schemas and APIs: contract diffs with breaking changes highlighted ([§5.7](01-code-intelligence.md#57-contracts-and-schemas-a7))
  - data and config: structural diffs
  - notebooks: cell diffs
- **Stacked and incremental.** Compare across revisions (interdiff), so reviewers see what changed since they last looked, per change in a stack ([§6.1](#61-intents-not-prs-b1)).
- **Explained.** An agent-written walkthrough sits next to the diff, ordered by risk ([§6.4](#64-review-for-the-agent-era-b4)). It links to the evidence that covers each part.
- **Everywhere.** The same diff engine serves the GUI, the CLI (`gm diff`), the mobile app and agents through MCP.
