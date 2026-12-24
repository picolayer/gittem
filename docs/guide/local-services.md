# Local services

The long-running processes a checkout needs while you work: an API, a web app, a worker. You declare them once in `gittem.toml`. Then you, or an agent, start them by name, and the hub runs them with their secrets and keeps their recent output. Nobody pastes values or keeps a terminal tab open per service.

| | |
|---|---|
| GUI | **Code → Services**, the **Local services** section at the top |
| CLI | [`gm services`](../reference/cli.md#gm-services) |
| MCP | [`local_services`](../reference/mcp.md#local_services) |
| API | [`/api/local-services`](../reference/api.md#local-services-apilocal-services) |

## Declaring them

```toml
# gittem.toml
[services.api]
description = "GraphQL API"
run = "uv run uvicorn app.main:app --reload --port $PORT"
stage = "development" # secrets it runs with (gm run --stage); leave out for none
port = 8000 # ready once this port answers; also set as $PORT

[services.dashboard]
cwd = "dashboard" # relative to the checkout
run = "pnpm dev"
stage = "development" # inside dashboard/, gm run gives the dashboard's own set
port = 3000
depends_on = ["api"] # started first, and waited for (up to a minute) when it has a port

[services.worker]
run = "uv run python -m worker"
stage = "development"
env = { LOG_LEVEL = "debug" } # plain settings, not secrets
```

| Key | |
|---|---|
| `run` | Shell command that stays in the foreground until stopped. Required. |
| `cwd` | Folder to run in, relative to the checkout. Default: its root. |
| `stage` | Secrets stage. The command runs through `gm run --redact --stage <stage>`, so it gets the stage's set (or an app's set inside that app's folder; see [secrets](secrets.md)). |
| `port` | The service is **ready** once this port accepts connections. Also passed as `$PORT`. |
| `env` | Plain environment variables. Secrets go in the secrets store, not here. |
| `depends_on` | Services to start first. |
| `description` | Shown in place of the command. |
| `restart` | When it ends on its own: `on-failure` (default) starts it again after a crash, `always` after any exit, `no` never. |

Unknown keys are errors, so a typo doesn't silently turn into a service without secrets.

## Running them

```sh
gm services                  # what's declared, and what's running
gm services start dashboard  # starts api first, then dashboard
gm services logs api -f      # follow its output
gm services restart api
gm services stop             # everything
```

In the GUI, each service has Start, Stop and Restart, a link to `localhost:<port>` once it is ready, and its output. With several worktrees, choose above the list whose services to show. Below it are the ones that run, or failed, in other worktrees: a click shows one with its output.

**How they run:**

- The hub runs each service. It keeps running when you close the terminal and stops when the hub stops.
- **A crash starts it again**, after 1 s, then 2, 4, 8 and 16 s (at most 30). After 5 crashes within 2 minutes it stays down, and its output says so. Once it has stayed up for a minute, the count starts over. A clean exit (code 0) isn't restarted unless `restart: always`. Stopping it while it waits keeps it stopped.
- **A deleted worktree's services stop** within 2 seconds of its folder going away, for tools that delete a worktree without running `gm worktree teardown` first.
- **The hub starts them again** when it starts: the services a person had running when it last stopped or crashed. Ones stopped by hand, ones agents started and ones with `restart: no` stay stopped. One that had failed stays down and is still shown as failed, with its exit code and last output.
- Each service runs in its own process group. Stopping it stops everything it started; whatever is still running after 5 s is killed.
- Services belong to a checkout, so each worktree can run its own `api`. In a worktree gittem made, ports are shifted so they don't collide: the n-th worktree's `api` on 8000 runs on 8000 + 10 × n. Write `{port}` or `{port:api}` in `run` and `env` to get the shifted ports ([details](worktrees.md#ports)). If a port is already taken when a service starts, its output says so.
- The last 3,000 lines of output are kept for each service.

## Agents

An agent starts what it needs with the `local_services` MCP tool (or `gm services`), and gets back the state and the first lines of output. It never handles the secrets:

- A service an agent starts runs under **agent rules**: the reviewed policy, `agents.stages` and `agents.deny` (see [secrets](secrets.md#what-agents-can-and-cant-do)). A stage agents may not use fails to start, and the reason is in its output.
- Output is **always redacted**, whoever started the service, because agents can read it. To see raw output, run the command yourself with `gm run`.
- The list shows who started each service. Agents are told to stop what they started.

## Not yet

- There is no health check beyond "the port answers".
- Containers (`docker compose`) aren't run for you. A service can run `docker compose up db` in the foreground.
