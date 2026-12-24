# gittem spec — Generated code

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 18. Generated code

Generated code sits where services and languages meet:

- GraphQL schemas, and the typed clients built from them;
- OpenAPI clients;
- ORM models generated from a database schema;
- protobuf stubs.

It's regenerated all the time, and it fails in the same few ways:

- **Stale.** Someone changed the source and forgot to regenerate. CI fails on "schema out of date" after a ten-minute wait. Or it passes, and the mismatch shows up at runtime.
- **Out of order.** Models come from migrations, the schema from the models, clients from the schema. Run out of order, they leave a half-updated tree.
- **Deploy first.** When a client is generated from a running service, that service has to be deployed before its consumers can be regenerated. A change across both takes two pull requests with a deploy in between. The generator also needs credentials for that environment.
- **Conflicts.** Every branch that touches an API rewrites the same generated files, so rebases conflict on lines nobody wrote. Resolving them by hand gives files no generator would write.
- **Parallel migrations.** Two branches each add a migration on the same parent, and both pass CI. When the second merges, the migrations have two heads and the deploy fails.
- **Hand edits.** An agent edits a generated file directly, because that's easier than finding the generator. The next regeneration silently undoes it.

**Generated code is a function of its inputs.** gittem knows each generator's inputs and outputs. It runs a generator when its inputs change, in dependency order, against the branch's own sources, and caches the result by its inputs. Whether a generated file is checked in or not, nobody edits it by hand and git never merges it as text.

This builds on contracts and schemas ([§5.7](01-code-intelligence.md#57-contracts-and-schemas-a7)), which covers the contract kinds, breaking-change detection and safe migrations.

### 18.1 Generators

Generators are declared in `gittem.toml`, or detected. Detection covers:

- GraphQL Code Generator and StrawberryShake configs;
- Prisma schemas;
- `sqlc.yaml` and `buf.gen.yaml`;
- openapi-generator and NSwag configs.

Most repositories never write the file by hand.

```toml
# gittem.toml
[[generate.generators]]
name = "db-models"
run = "uv run app codegen"
inputs = ["migrations/**"]
outputs = ["src/app/db/models/"]
needs = ["database"] # a local service: this worktree's own database, migrated

[[generate.generators]]
name = "graphql-schema"
run = "uv run app graphql-schema"
inputs = ["src/app/graphql/**", "src/app/db/models/**"]
outputs = ["src/app/graphql/schema.graphql"]

[[generate.generators]]
name = "web-types"
dir = "web"
run = "pnpm codegen"
inputs = ["../src/app/graphql/schema.graphql", "src/graphql/**/*.graphql"]
outputs = ["src/graphql/generated/"]

[[generate.generators]]
name = "billing-client"
dir = "web"
run = "pnpm codegen:billing --input {schema}"
schema = { service = "billing", path = "/openapi.json" } # the branch's billing service, started locally
outputs = ["src/api/billing/"]
```

The order comes from the files: `graphql-schema` reads what `db-models` writes, so it runs after. `gm generate` runs the generators whose inputs changed, in that order, and reports which files changed. It uses the same machinery as worktree setup steps: input hashes and declared outputs ([worktrees](../guide/worktrees.md#setup-steps)).

### 18.2 User stories

The roles are those of [§17.2](11-change-to-merge.md#172-user-stories).

| # | Story | Done when | Builds on |
|---|---|---|---|
| G1 | **Regenerate what the change needs, in order.** As an agent, I want one command that brings every generated file up to date with my change. | `gm generate` runs only the generators whose inputs changed, in the order their inputs and outputs imply, and reports what changed. **Built, December 2026:** `gm generate`, for generators in `gittem.toml` and common ones it recognizes ([guide](../guide/checks.md#generated-code)). | Worktree steps (input hashes, outputs) |
| G2 | **No deploy to regenerate.** As an engineer changing a service and the app that calls it, I want the app's client generated from my branch's service, not from what's deployed. | A consumer generator gets the producer's schema from the branch. Either the producer's export command writes it, or gittem starts the producer in the worktree, with its own ports and secrets stage, and reads the schema from it. A change that adds an endpoint and uses it is one PR, regenerated and tested locally, with no deploy and no environment credentials. **Planned.** | Local services, worktree ports, secrets stages |
| G3 | **Stale generated code caught before push.** As an agent, I want to know before I push that a generated file doesn't match its inputs. | `gm generate --check`, also run by `gm verify` ([§17](11-change-to-merge.md#172-user-stories) L2) and in CI, names the stale generator and its command. CI failures for out-of-date generated code, counted by the CI wait report (L1), fall to near zero. **Built, December 2026:** `gm generate --check`, also run by `gm verify`. Not measured: the CI failures it saves. | Checks |
| G4 | **Generate once.** As a platform owner, I want generators whose inputs a teammate or CI already ran not to run again. | Outputs are cached by inputs hash in the shared cache. A worktree or CI run with the same inputs restores them in milliseconds instead of running a generator that can take minutes. **Planned.** | Shared build cache |
| G5 | **New worktrees start current.** As an agent, I want a new worktree's generated code to be up to date. | Generators run in the worktree template. A new worktree reruns only those whose inputs differ on its branch. **Built in part, December 2026:** generated files that git ignores come with a new worktree, and their generators run again only when their inputs differ. | Worktree template |
| G6 | **Generated files never conflict.** As an agent rebasing, I want conflicts in generated files to resolve themselves. | `.gitattributes` marks the outputs `merge=gittem-generated`. gittem's merge driver takes either side, and after the merge or rebase `gm generate` rebuilds them from the merged inputs. A rebase that conflicts only in generated files doesn't stop. Conflict prediction lists such files as "regenerated on merge", not as hotspots. **Built, December 2026:** `gm generate --merges on`, which a person turns on for a clone. The merge driver is set in the clone's git folder, not in a committed `.gitattributes`. | Conflict prediction |
| G7 | **Breaking contract changes caught before merge.** As a reviewer, I want a change that removes or narrows part of a contract flagged with the consumers it breaks. | A schema diff classifies each change as compatible, breaking or dangerous: a field removed, a type narrowed, an enum value removed, a required argument added, a column dropped. The contract graph lists the consumers that use what changed, in every language. `gm changelog check` fails unless an entry says it breaks callers. **Built in part, December 2026:** breaking changes in OpenAPI, AsyncAPI, JSON Schema, GraphQL and protobuf files and in routes, with the files of this repository that rely on what broke. Not yet: consumers in other repositories. | Contracts (GraphQL, HTTP), semantic changelog |
| G8 | **Rollout order.** As a release owner, I want to know what to deploy first for a change across a producer and its consumers. | An additive producer change deploys before its consumers. A breaking one is split into expand, migrate the consumers, then contract, with the follow-up PRs drafted. Deploy-aware branches ([§8.3](04-build-test-ship.md#83-deploy-aware-branches-d3)) hold back a consumer whose producer isn't deployed yet. **Planned.** | Contracts |
| G9 | **Parallel migrations.** As an operator, I want two branches that add migrations on the same parent caught while both are in flight, not after the second merge. | gittem watches in-flight branches for migrations with the same parent: an Alembic `down_revision`, Django dependencies, numbered SQL files, timestamp order. It warns both branches. When one merges, it moves the other's migration onto the new head and regenerates the models. "Multiple heads" never reaches the default branch. **Built in part, December 2026:** Alembic, Django and SQL migrations added in one place are caught while both branches are in flight, with the change to make ([guide](../guide/in-flight.md#parallel-migrations)). gittem doesn't move the migration itself. | Conflict prediction, watches, worktrees |
| G10 | **Agents don't hand-edit generated files.** As a reviewer, I want generated files changed only by their generators. | Outputs are immutable to agents through a `gm check` rule. The MCP tool `generate` regenerates them instead. When an output is edited by hand, the check names its generator and inputs. **Built, December 2026:** `gm check` names the generator of a file edited by hand, and the MCP tool `generate` runs it. | Checks (immutable paths), MCP |
| G11 | **Which schema is where.** As an engineer in another repository, I want to generate against a service's schema as deployed to an environment, or as on a branch, and know which I used. | Each producer's schema is stored by commit and by environment, from deploy tracking. Consumers in other repositories pick one explicitly. Drift between what's deployed and what consumers were generated from is shown. **Planned.** | Deploy-aware branches |
| G12 | **Generators that need an environment.** As an agent, I want to run a generator that must reach a real environment without handling its token. | It runs through `gm run` with its secrets stage. Its output is recorded as "generated against staging at 14:02", so nobody mistakes it for the branch's own schema. **Planned.** | Secrets |

### 18.3 Measuring it

The change-to-merge benchmark ([§17.4](11-change-to-merge.md#174-benchmarks-with-gittem-and-without-on-public-repositories)) gets a task set of its own: replayed PRs that changed a contract and its generated files. For those it also counts:

- CI runs that failed on stale generated code;
- conflicts in generated files while the base moves;
- generated files the agent edited by hand;
- tokens spent on those three;
- for G2 tasks, whether the change landed as one PR or needed a deploy in between.

### 18.4 Build order

1. **Generators, detection, `gm generate` and `--check`** (G1, G3, G5), reusing the worktree step code.
2. **Producer schemas from the branch** (G2), through local services.
3. **The merge driver** and regeneration after a rebase (G6).
4. **Parallel migrations** (G9), Alembic first.
5. **Schema diffs** for GraphQL and OpenAPI with breaking-change classification (G7), then rollout order (G8).
6. **The cache** (G4), then the schema registry (G11).
