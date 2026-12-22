# Resources on demand

Software a machine runs for many projects and sessions, such as a container engine. People leave Docker running all day because starting and stopping it by hand is a chore, and it holds gigabytes of memory while doing nothing. Agents don't mind waiting a few seconds, and gittem knows when they need it. So gittem starts it when an agent's command needs it, and stops it when no session has used it for a while.

| | |
|---|---|
| GUI | **Machines → Resources** |
| CLI | [`gm resources`](../reference/cli.md#gm-resources) |
| MCP | [`resources`](../reference/mcp.md#resources) |
| API | [`/api/resources`](../reference/api.md#resources-apiresources) |

## What it knows

Without any setup, gittem finds the container engine the `docker` command points at:

| Engine | Started with | Stopped with |
|---|---|---|
| Docker Desktop (macOS) | `open -g -a Docker` | `osascript -e 'quit app "Docker"'` |
| Docker Desktop (Linux) | `systemctl --user start docker-desktop` | `systemctl --user stop docker-desktop` |
| OrbStack | `orb start` | `orb stop` |
| Colima | `colima start` | `colima stop` |
| Rancher Desktop | `rdctl start` | `rdctl shutdown` |

It's ready once `docker version` reaches the engine. Commands that need it are `docker`, `docker-compose`, `kind`, `k3d`, `tilt`, `act`, `devcontainer`, `earthly`, `dagger` and `skaffold`, including inside `sh -c`, behind `sudo`, `env`, `timeout` or `xargs`, and after `cd … &&`. `docker --version`, `docker context` and `docker login` don't count. On a Mac with Podman, its machine is a resource too (`podman machine start`).

A Docker Engine that runs as a system service on Linux is listed, and gittem leaves it alone.

## How it works

1. **Before an agent's command runs**, its pre-tool hook asks the hub for what the command needs. Each session that asks holds a lease on the resource.
2. **If it isn't running**, gittem starts it and waits within the hook's time limit (3 s for Claude Code, 7 s for Codex and Gemini CLI). When it's ready in time, the command runs, and the agent is told that gittem started it. When it isn't, the command is refused with what to do instead: `gm resources need docker`, which waits until it is ready (up to 3 minutes), then the command again.
3. **After the command**, the hub reads what runs in the resource. Containers created since the session asked count as agents'.
4. **Leases** are renewed by everything the session does: every prompt, read, edit and command. A lease ends after the idle time (15 minutes by default).
5. **When no lease is left**, gittem stops the resource, but only:
   - if gittem started it. A resource that was running when gittem first saw it, or that you started, stays on.
   - if nothing runs in it that agents' commands didn't start. Your own containers keep it on, and the Resources page says so.
6. **When a session comes back** after its resource was stopped, gittem starts it again and tells the agent. What ran in it comes back only if its restart policy says so (`restart: unless-stopped` in compose).

Every start and stop is on the Resources page, with who it was for and why it stopped.

## Settings and resources of your own

`~/.gittem/resources.yaml` (or `$GITTEM_HOME/resources.yaml`) is per machine:

```yaml
idle_minutes: 15            # how long a session may go without using one
resources:
  docker:
    manage: auto            # auto (default) | always | never
    idle_minutes: 30
    engine: orbstack        # when several are installed and docker points at none
  postgres:                 # one of your own: start, stop and ready are required
    title: Postgres
    start: brew services start postgresql@17
    stop: brew services stop postgresql@17
    ready: pg_isready -q
    commands: [psql, pg_dump]
    start_timeout_s: 60
```

| `manage` | |
|---|---|
| `auto` | Start it when a command needs it; stop it only if gittem started it and nothing else runs in it |
| `always` | Also stop it when you started it, once no session has used it for the idle time |
| `never` | Don't start or stop it; it's still listed |

`list` (a command that prints one line per thing running in it, each with its id and creation time) lets gittem tell agents' containers from yours. Without it, everything counts as agents'.

## Starting and stopping by hand

`gm resources start docker` starts it, and gittem stops it again when no session uses it. `gm resources stop docker` stops it now, whoever started it; the GUI asks first. A session that needs it again starts it again.

Agents use `gm resources need docker` (or the `resources` MCP tool with `action: need`) before work that needs the engine without a command that shows it, such as tests that use testcontainers.
