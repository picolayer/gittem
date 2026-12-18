# gittem spec — Architecture docs that stay true

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 19. Architecture docs that stay true

Teams that run agents write architecture docs for them:
- what the services are and how they connect;
- where the data flows;
- which Lambdas, queues and tables exist;
- what is stable and what is legacy.

The docs work while they're true. Usually a rule tells agents to keep them true: verify what you read, fix what's wrong, document what's missing. Nothing checks that rule. The doc that's wrong is rarely in the change that made it wrong. The agent that finds the mistake is busy with something else.

Measured on a large production monorepo with 136 architecture docs, kept under exactly such a rule. 83 of the docs describe the system now. The rest are proposals, decisions and incident records.

- **26 of the 83 (31%)** name files, folders, commands or functions that don't exist anywhere in the repository: 62 references in all. Paths written relative to a package count as found.
- **14 of the 83** describe code that has changed 20 or more times since the doc was last edited, and 6 more than 100 times.
- **21 Lambdas** are named in no current doc, and 13 in no doc at all.

An agent that trusts a wrong doc acts on it. Worse, it never knows which docs it shouldn't trust.

**Most of what an architecture doc says can be checked.** Split what it says into claims:
- **References:** a path, a function, a command.
- **Inventories:** the list of Lambdas.
- **Topology:** this service calls that one.
- **Status:** stable, legacy, proposed.
- **Rationale:** why it's built this way.

The first four have a source of truth: the code, the infrastructure it declares, or what's actually running. gittem generates what can be generated and checks what can be checked. It sends the rest to whoever is making the change that affects it, while they're making it.

### 19.1 Claims and where they're checked

| Claim | Example | Checked against | How |
|---|---|---|---|
| Reference | `src/app/ingest/handler.py`, `IngestService.flush`, `make deploy-dev` | The code index, manifests, Makefiles | It exists ([stale rules](../guide/health.md#findings) do this for agent instructions today) |
| Inventory | a table of every Lambda, route, table, queue, schedule | The services map, contracts, migrations, infrastructure as code | Generated between markers, or compared as a set |
| Topology | a mermaid edge `api --> ingest`, a data-flow paragraph | Services-map links, event sources and subscriptions in infrastructure code, traces | Edges compared both ways |
| Status | `LEGACY`, `IN DEVELOPMENT`, a proposal's state | Deploy tracking, traffic, linked issues and PRs | Rules: legacy with traffic, "in development" in production for months |
| Rationale | "we batch here because the device sends bursts" | People | Reviewed when the code it covers changes in a way that matters |

A doc says what it covers in optional front matter. Otherwise its references define it:

```yaml
---
covers: [src/app/ingest/**, infra/ingest_stack.py]
units: [ingest-lambda, device-api]       # units of the services map
verified: 2026-12-01 a1b2c3d             # written by gm docs verify
---
```

There are three sources of truth, checked in this order (cheapest and most deterministic first):

1. **The code:** the index, contracts and the services map.
2. **Declared infrastructure:** CDK synthesized to CloudFormation, `terraform show -json`, rendered Kubernetes manifests, compose files, serverless configs.
3. **The real world:**
   - what is deployed in each environment, read through read-only cloud APIs with the user's own credentials;
   - deploy tracking;
   - traces and logs.

### 19.2 User stories

| # | Story | Done when | Builds on |
|---|---|---|---|
| K1 | **No broken references.** As an agent reading architecture docs, I want every file, folder, function and command a doc names to exist. | `gm docs check` lists references to paths, names and commands that don't exist, by doc and line. It runs in CI. The default branch holds none. | Stale-rule checks |
| K2 | **The change that breaks a doc fixes it.** As an agent deleting or renaming code, I want to know which docs name it. | In a change, docs that name a deleted or renamed path or symbol are listed. `--fix` rewrites references to renamed files. A deletion needs an edit before the check passes. | K1, git rename detection |
| K3 | **Docs bound to their code.** As a reviewer, I want to know when a change alters what a doc describes and the doc isn't in the change. | A doc's sources are what it covers. When the semantic diff ([changelog](../guide/changelog.md)) of those sources isn't empty and the doc is untouched, the change gets "may be out of date". The finding comes with the diff and the doc sections that name what changed. Changes inside function bodies don't count. | Semantic changelog |
| K4 | **Freshness you can see.** As a reader, I want to know how far the code has moved since a doc was last checked. | Each doc shows its last verification (an edit, or `gm docs verify`) and the surface changes since then. Agents see it when they load the doc. | K3 |
| K5 | **Inventories are generated.** As a maintainer, I want tables of Lambdas, routes, tables, queues, environment variables and schedules to keep themselves current. | Regions between `<!-- gittem:lambdas -->` markers are written by `gm docs sync` from the services map, contracts, migrations and infrastructure code. A stale region fails the check, as generated code does ([§18](12-generated-code.md#18-generated-code)). | Services map, generated code |
| K6 | **Diagrams match the system.** As a reader, I want a diagram's boxes and arrows to be real. | Mermaid nodes are matched to units by name or path, and edges to known links (HTTP or GraphQL calls, queues, tables, `depends_on`). Unknown edges are flagged, and so are missing links between units the diagram shows. `gm docs diagram <unit>` draws a current one to start from. | Services map, contracts |
| K7 | **Undocumented parts.** As an architect, I want to know which parts of the system no doc mentions. | Units of the services map and infrastructure resources that no architecture doc names, ranked by size and traffic. | Services map |
| K8 | **Docs match declared infrastructure.** As an operator, I want the resources docs describe to match what infrastructure code defines. | Synthesized templates (CDK, Terraform, Kubernetes, compose) are indexed as resources with their connections. K1, K5, K6 and K7 check against them. | Infrastructure indexing |
| K9 | **Docs match the real world.** As an operator, I want to know what is actually deployed in each environment, and where it differs from the code and the docs. | A read-only inventory per environment covers stacks, functions, queues, schedules and workloads. It runs as a `gm` job through the environment's secrets stage. Only names and metadata are stored, never credentials. Drift is listed three ways: deployed but not declared, declared but not deployed, and status that's wrong (legacy with traffic, "in development" in production). | Secrets, deploy-aware branches |
| K10 | **Traffic confirms topology.** As an engineer, I want the arrows confirmed by what really happens. | Edges carry call counts from traces or logs ("api → ingest: 12k calls a day"). Documented edges with no traffic in 30 days are flagged, and so is traffic no doc or map shows. | Observability ([§8.6](04-build-test-ship.md#86-observability-in-the-loop-d6)) |
| K11 | **Proposals close themselves.** As a team, I want a proposal's status to follow its implementation. | A proposal's steps link to issues and PRs. When they merge, it becomes implemented, with "what was actually built" drafted from their semantic diffs. A proposal still open after much matching code has landed is flagged. | Intents, changelog |
| K12 | **Agents get the right docs and keep them right.** As an agent, I want the docs that cover the files I'm about to change, and to be told which to update after. | The MCP tool `docs {paths}` returns the covering docs with their freshness. After a change, `gm docs check` names the sections to update and why. The rule "verify and update the docs" becomes a check. | K1–K4 |
| K13 | **Verified on a schedule.** As a team, I want the stalest docs checked without anyone remembering to. | A scheduled job takes the least fresh docs. It runs the deterministic checks first, then has an agent verify the prose against code and infrastructure. It opens a PR with fixes and a new `verified` stamp. | Watches, jobs |

### 19.3 Measuring it

The numbers at the top of §19 are the baseline: broken references, docs whose code moved on without them, and units no doc names. gittem reports them for any repository with `gm docs check --report`. Targets for a team using it:

- no broken references on the default branch;
- 8 in 10 docs flagged by K3 updated in the same change;
- no doc more than 20 surface changes behind its code.

The change-to-merge benchmark ([§17.4](11-change-to-merge.md#174-benchmarks-with-gittem-and-without-on-public-repositories)) adds two counts:
- docs the change made wrong;
- docs it updated.

A third measure is answer quality. Questions about the system are answered by an agent from the docs, once with stale docs and once with checked docs, and scored on accuracy and tokens.

### 19.4 Build order

1. **`gm docs check`:** K1, K2 and K7, reusing the stale-rule checks and the services map.
2. **K3 and K4**, on the semantic diff, then the MCP tool (K12).
3. **Generated inventories and diagram checks** (K5, K6), with the generator machinery of §18.
4. **Infrastructure indexing** (K8), CDK first.
5. **The real world** (K9, K10).
6. **Proposals and scheduled verification** (K11, K13).
