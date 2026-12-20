# Give agents the services and secrets they need

An agent that fixes a bug in a web app needs the app running: its API, its database, its worker, each with the right secrets. This walkthrough sets that up once, so agents start what they need by name, run with secrets they never see, get ports of their own in each worktree, and leave nothing running when they're done. It's for the person who sets up a repository for agents, and for agents that read it to learn the calls.

## Scenario

You work on a shop: a Python API for orders and billing, a storefront web app, a worker that sends receipts and retries failed charges, and Postgres in Docker. The secrets (a Stripe test key, the email provider's token, the database password) live in AWS Secrets Manager. Two agents work on it at once: one fixes refund rounding in the main checkout, the other a storefront page in a worktree. At the start, a hub serves the repository and the agents are connected with gittem's hooks, but the repository has no `.gittem/services.yaml` or `.gittem/secrets.yaml` and every developer keeps a `.env` file.

## What you need first

- A hub with the repository added and agents connected, with hooks: [Getting started](../guide/getting-started.md) and [Context engine, hooks and notes](../guide/context.md). Resources on demand and the side effects ledger come from the hooks.
- AWS credentials that can read the team's secrets, for the person who syncs them ([Secrets](../guide/secrets.md)).
- A container engine the `docker` command points at (Docker Desktop, OrbStack, Colima or Rancher Desktop).

## Steps

### 1. Declare the services once

A person commits what runs, where, with which secrets stage, and on which port. No values go in this file.

```yaml
# .gittem/services.yaml
services:
  db:
    description: Postgres for orders and billing
    run: docker compose up db
    port: 5432
    env:
      PG_PORT: "{port}"            # docker-compose.yml maps "${PG_PORT}:5432"
  api:
    description: Orders and billing API
    cwd: api
    run: uv run uvicorn shop.main:app --port {port}
    stage: development
    port: 8000
    depends_on: [db]
    env:
      DATABASE_URL: postgresql://shop@localhost:{port:db}/shop
  web:
    description: Storefront
    cwd: web
    run: pnpm dev --port {port}
    stage: development
    port: 3000
    depends_on: [api]
    env:
      API_URL: http://localhost:{port:api}
  worker:
    description: Sends receipts and retries failed charges
    cwd: worker
    run: uv run python -m shop.worker
    stage: development
    depends_on: [db]
    env:
      DATABASE_URL: postgresql://shop@localhost:{port:db}/shop
```

`{port}` is the service's own port and `{port:api}` another's. In a worktree both shift together (step 7), so the storefront always finds its own checkout's API. Check what the hub read:

```sh
gm services
```

```text
api              stopped   http://localhost:8000  development secrets
db               stopped   http://localhost:5432
web              stopped   http://localhost:3000  development secrets
worker           stopped    development secrets
```

Each key is in [Local services](../guide/local-services.md#declaring-them). Unknown keys are errors: `gm services` prints the error instead of the list, so a typo can't turn into a service without secrets.

### 2. Write the secrets policy and merge it

The policy says where secrets come from, how names map to variables, and what agents may use. It holds no values.

```yaml
# .gittem/secrets.yaml
source:
  kind: aws-secrets-manager
  region: us-east-1
stages: [development, test, production]
default_stage: development
naming:
  stage_prefix: true             # DEVELOPMENT_STRIPE_KEY is STRIPE_KEY in development
  shared: true
agents:
  stages: [development, test]    # never production
  deny: ['STRIPE_LIVE_*', '*_ADMIN_*']
```

Until the policy is merged on the default branch on `origin`, agents can't use it. That is what you see before the merge:

```text
$ gm secrets list
policy: working copy, not reviewed (agents can't use it)

development: not synced (gm secrets sync --stage development)
…
```

Open a pull request with both files and merge it. An agent that edits the policy to give itself more gets nothing until its change is reviewed and merged ([what agents can and can't do](../guide/secrets.md#what-agents-can-and-cant-do)).

### 3. Sync the secrets, as a person

The secrets are fetched with your AWS credentials and stored encrypted on this machine. Agents can't run this.

```sh
gm secrets sync --stage development --stage test
```

```text
✓ development: 41 secrets synced in 1.4s (skipped: 77 other stage)
✓ test: 38 secrets synced in 1.2s (skipped: 80 other stage)
Run commands with them: gm run -- <command>   (stored encrypted, key in the keychain)
```

Every checkout and worktree of the repository uses this one store. Run it again after someone rotates a secret. Delete the old `.env` files: services and commands now get their values through `gm run`.

### 4. The agent learns which secrets it may use

Agent (MCP [`secrets`](../reference/mcp.md#secrets), no parameters):

```json
{}
```

```text
Policy: reviewed, on origin/main. Use them with: gm run [--stage <stage>] -- <command> (values are never shown; output shows [secret:NAME]).

development (default): 40 names: API_URL, DATABASE_PASSWORD, POSTMARK_TOKEN, STRIPE_TEST_KEY, …
  withheld from agents: DB_ADMIN_PASSWORD

test: 38 names: DATABASE_PASSWORD, STRIPE_TEST_KEY, …

production: not for agents.
```

Names only, never values. The agent now knows to run commands through `gm run` and not to look for a `.env` file.

### 5. Make sure Docker is running

The `db` service runs `docker compose up db`, and the hub runs it, so no hook sees a `docker` command. The agent asks for the engine first.

Agent (MCP [`resources`](../reference/mcp.md#resources)):

```json
{"action": "need", "name": "docker"}
```

```json
{"name": "docker", "title": "Docker (Docker Desktop)", "known": true, "ready": true, "started": true, "starting": false, "waited_ms": 2412,
 "text": "Docker (Docker Desktop) wasn't running, so gittem started it (2.4 s). gittem stops it again when no session has used it for 15 min."}
```

A person runs `gm resources need docker`. When an agent runs `docker` itself (`docker compose up -d`, `docker ps`), its pre-tool hook does this before the command, so the agent rarely calls `need` for that ([how it works](../guide/resources.md#how-it-works)).

### 6. Start the storefront by name

Agent (MCP [`local_services`](../reference/mcp.md#local_services)):

```json
{"action": "start", "name": "web"}
```

```json
{"status": {"name": "web", "state": "ready", "port": 3000, "stage": "development", "agent": "claude-code", …},
 "output_tail": ["started for claude-code: pnpm dev --port 3000 (with development secrets)",
                 "gm: 40 development secrets (reviewed policy on origin/main), 1 withheld from agents; values in output are replaced with [secret:NAME]",
                 …,
                 "ready on http://localhost:3000"]}
```

The hub starts `db`, then `api`, waiting for each port to answer, then `web`. The call returns once `web` is ready or has failed, waiting up to 60 s for that. Each service with a stage runs through `gm run` under agent rules: the reviewed policy, `agents.stages` and `agents.deny`. Output is always redacted, since agents read it. A person runs `gm services start web`.

To see what the API printed, the agent asks for `{"action": "logs", "name": "api", "lines": 40}`. It gets `{lines: [{seq, at, stream, text}], seq, status}`, with any secret value written as `[secret:NAME]`, as in `charge failed: invalid key [secret:STRIPE_TEST_KEY]`. A person runs `gm services logs api -f`.

### 7. Run one-off commands with secrets

Tests, migrations and scripts get their secrets the same way. The agent runs:

```sh
gm run --stage test -- uv run pytest tests/billing -q
```

```text
gm: 38 test secrets (reviewed policy on origin/main); values in output are replaced with [secret:NAME]
…
```

The exit code is the command's. Every use is logged: `gm secrets log` shows who used which stage, when, and what was refused.

### 8. A second agent in a worktree gets its own ports

The second agent makes its worktree through gittem (MCP [`worktrees`](../reference/mcp.md#worktrees) `{"action": "new", "branch": "feat/gift-cards"}`, or `gm worktree new feat/gift-cards`). The answer includes `"port_offset": 10`. In that worktree:

```text
$ gm services
api              stopped   http://localhost:8010  development secrets
db               stopped   http://localhost:5442
web              stopped   http://localhost:3010  development secrets
worker           stopped    development secrets
```

Everything moved up by 10, the `{port:…}` references with it: this worktree's `api` gets `DATABASE_URL` on 5442 and `web` gets `API_URL` on 8010. Both agents run the whole shop at once. The stride is `port_stride` in `.gittem/worktrees.yaml` ([ports](../guide/worktrees.md#ports)).

### 9. Clean up

An agent stops the services it started when it no longer needs them:

```json
{"action": "stop", "name": "web"}
```

Stopping a service stops its whole process group, everything its command started; the services it depends on keep running. A person's `gm services stop` with no names stops them all.

What an agent started in its own shell is in the side effects ledger, read from its commands by the hooks. Before it stops, an agent that left something is held once with the list:

```text
gittem: before you stop, this session leaves these outside the repository. Undo what was only for the session; tell the user what stays and how to remove it (`gm effects` lists them all):
- created database `shop_refunds_test`: undo with `dropdb shop_refunds_test` [still there]
- left running in the background: `uv run python scripts/fake_stripe.py`: undo with `pkill -f 'uv run python scripts/fake_stripe\.py'` [still there]
- opened pull request #214 (https://github.com/acme/shop/pull/214): undo with `gh pr close https://github.com/acme/shop/pull/214` [made by this session]
```

The agent runs the two undo commands, which closes those entries, and tells you the pull request stays. You can check at any time (MCP [`effects`](../reference/mcp.md#effects) `{}`):

```text
$ gm effects
Still there:
- [fx-c27d5e88] opened pull request #214 (https://github.com/acme/shop/pull/214): undo with `gh pr close https://github.com/acme/shop/pull/214`
$ gm effects --done fx-c27d5e88
marked done: opened pull request #214
```

Docker needs nothing from you. When no session has used it for 15 minutes, gittem stops it, but only if gittem started it and nothing runs in it that agents' commands didn't start.

## In the GUI

| Page | Shows |
|---|---|
| **Codebase → Services**, Local services | Each service's state, port link, secrets stage and who started it, with Restart, Stop and its output |
| **System → Secrets** | Names per stage on this machine, what agents may use, and who used what |
| **System → Resources** | Docker's state, who started it, the sessions holding it, and every start and stop with its reason |
| **In flight → Worktrees** | Each worktree with its port offset |
| **In flight → Left behind** | The side effects ledger, with each undo command and a button to close an entry |

## What you used

| Tool or command | For | Feature | Reference |
|---|---|---|---|
| `.gittem/services.yaml`, `gm services`, `local_services` | Declare, start, stop and read services | [Local services](../guide/local-services.md) | [CLI](../reference/cli.md#gm-services), [MCP](../reference/mcp.md#local_services), [API](../reference/api.md#local-services-apilocal-services) |
| `.gittem/secrets.yaml`, `gm secrets sync`, `gm secrets list`, `gm secrets log` | The policy, syncing, names and the audit log | [Secrets](../guide/secrets.md) | [CLI](../reference/cli.md#gm-secrets), [API](../reference/api.md#secrets-apisecrets) |
| `secrets` | The names an agent may use | [Secrets](../guide/secrets.md#what-agents-can-and-cant-do) | [MCP](../reference/mcp.md#secrets) |
| `gm run` | A command with a stage's secrets | [Secrets](../guide/secrets.md) | [CLI](../reference/cli.md#gm-run) |
| `resources`, `gm resources` | Docker started on demand | [Resources on demand](../guide/resources.md) | [CLI](../reference/cli.md#gm-resources), [MCP](../reference/mcp.md#resources), [API](../reference/api.md#resources-apiresources) |
| `worktrees`, `gm worktree new` | A worktree with its own ports | [Worktrees](../guide/worktrees.md#ports) | [CLI](../reference/cli.md#gm-worktree), [MCP](../reference/mcp.md#worktrees) |
| `effects`, `gm effects` | What agents left outside the repository | [Left behind](../guide/in-flight.md#left-behind) | [CLI](../reference/cli.md#gm-effects), [MCP](../reference/mcp.md#effects), [API](../reference/api.md#side-effects-apieffects) |

## When things go differently

- **`secrets` answers "No secrets for agents here: agents use secrets only under a reviewed policy: merge .gittem/secrets.yaml into the default branch on origin, or ask a person to run `gm secrets trust`".** The policy isn't merged yet. Merge it, or have a person run `gm secrets trust` in that checkout to let agents use the working copy until it changes.
- **A stage says "not synced on this machine; a person runs gm secrets sync --stage test (or gm up)".** Nobody has synced that stage here. A person runs the command it gives.
- **`gm run` refuses: "agents may not use production secrets here (.gittem/secrets.yaml, agents.stages: development, test)".** The policy keeps that stage from agents. That's the point: ask a person, and change `agents.stages` only through review.
- **A service ends right after it starts.** Its state is `failed` or `exited` and its output says why. A crash is retried after 1, 2, 4, 8 and 16 s; after 5 crashes in 2 minutes the output says "ended 5 times in 2 minutes: not starting it again (gm services start api)". Fix the cause, then start it again.
- **`db` can't reach the Docker daemon.** The engine wasn't running when the hub started `db`. Call `resources` with `need`, then `local_services` with `restart` for `db`.
- **An agent's own `docker` command is refused: "Docker (Docker Desktop) wasn't running, so gittem is starting it, and it isn't ready yet. Run `gm resources need docker`, which waits until it is, then run the command again."** The engine took longer than the hook's time limit (3 s for Claude Code). Do what it says.
- **The output says "port 8000 is already in use (another checkout's api?): this one may fail to bind".** Another process holds the port, such as an API someone started by hand in a terminal. Stop it, and start the service through the hub so it gets its checkout's port.
- **Docker stays on after everyone stopped.** `gm resources` says why: it was "started outside gittem: gittem doesn't stop it", or your own containers run in it. Stop it yourself with `gm resources stop docker`. To have gittem stop it even when you started it, set `manage: always` for it in `~/.gittem/resources.yaml` ([settings](../guide/resources.md#settings-and-resources-of-your-own)).
- **A service an agent started keeps running after the session.** Services aren't in the side effects ledger. The service list shows who started each one; stop it with `gm services stop NAME` or **Stop** on the Services page. When the hub restarts, it doesn't start agents' services again.
