# Environment variables reference

This page lists the environment variables gittem reads, and the ones it sets for the commands it runs for you: wake commands, jobs, worktree setup steps, local services, `gm run` and `gm verify`. Use it to point `gm` at a hub, turn a background behaviour off, or write a command that knows which worktree, port or event it runs for. It helps people who script gittem, and agents that write those scripts.

## Variables gittem reads

### Hub and data folder

| Variable | Read by | Values | Default | Meaning |
|---|---|---|---|---|
| `GITTEM_HUB` | `gm init`, `onboard`, `up`, `node`, `tool`, `mcp`, `wait`, `ci`, `verify`, `verified`, `services`, `resources`, `team`, `inbox`, `feedback`, `send`, `effects`, `cache`, `context`; `gm worktree rm`, `teardown` and `clean` | a URL | `http://127.0.0.1:7420` | The hub to talk to. A `--hub` flag wins over it |
| `GITTEM_TOKEN` | the same commands, and `gm hub` | the hub's token | `$GITTEM_HOME/hub.token` | The token sent to the hub, or for `gm hub`, the token it accepts. A `--token` flag wins over it. `gm node` has no fallback: it needs `--token` or this variable |
| `GITTEM_HOME` | every command | a folder | `~/.gittem` | gittem's [data folder](config.md#in-gittems-data-folder): token, projects, watches, caches, secrets store, worktree templates. An empty value counts as unset |

When neither `--token` nor `GITTEM_TOKEN` is given, the commands above read `$GITTEM_HOME/hub.token`. `gm hub` and `gm up` create that file when it doesn't exist. `gm up` also writes `GITTEM_HUB` (when it isn't the default) and `GITTEM_HOME` (when set) into the `env` of the gittem server in `.mcp.json`, so the agent's MCP server reaches the same hub.

### Turning behaviours off or on

| Variable | Read by | Values | Default | Meaning |
|---|---|---|---|---|
| `GITTEM_FETCH` | the hub | `off`, `0`, `false` or `no` | fetch | Don't fetch the long-lived branches in the background. Same as `fetch = false` under `[branches]` in [`gittem.toml`](config.md#branches), for every project. `gm base --refresh` still fetches when asked |
| `GITTEM_DIAGNOSTICS` | the hub | `off` | on | Don't type-check and lint worktrees after each edit. `diagnostics` and `check_changes` still check when asked |
| `GITTEM_HELPERS_MEMORY_MB` | the hub | megabytes | an eighth of the memory, 1 to 8 GB | What the type checkers and language servers the hub keeps running may hold together |
| `GITTEM_OFFLINE` | gm, the hub | `1` or `true` | online | Don't look up packages on public registries (licenses, versions, vulnerabilities). For one run of `gm deps` or `gm sbom` there is `--offline` |
| `GITTEM_VERIFIED` | `gm ci verified` | `off` or `0` | on | Turn the verified-result check off: the job runs as usual |
| `GITTEM_SPARE` | `gm worktree`, the hub | `0` | on | Don't keep a ready copy of the worktree template. For a disk short of room |
| `GITTEM_PARSE_CACHE` | every command that indexes code | `0` | on | Don't use the on-disk parse cache (`$GITTEM_HOME/cache/parse/`). For troubleshooting |

### Tuning

| Variable | Read by | Values | Default | Meaning |
|---|---|---|---|---|
| `GITTEM_MCP_TOOLS` | `gm mcp` | `default`, `all`, or tool names separated by commas | `default` | Which tools the agent's tool list shows. Same as `gm mcp --tools`. See [which tools an agent sees](mcp.md#which-tools-an-agent-sees) |
| `GITTEM_VERIFY_SLOTS` | the hub | a whole number above 0 | a quarter of the cores, at least 1 | How many recorded verifications (`gm verify --record`, `verify`) the hub runs at once. The others wait their turn |
| `GITTEM_WORKTREE_STORE` | `gm worktree`, the hub | `image` or `dir` | `image` for a checkout of 10,000 files or more | macOS: keep worktrees on a disk image or in plain folders. Wins over `store` under `[worktrees]` in [`gittem.toml`](config.md#worktrees) |
| `GITTEM_IMAGE_SIZE` | `gm worktree`, the hub | a size such as `500G` | `500G` | macOS: how large a worktree disk image may grow |
| `GITTEM_SECRETS_KEYSTORE` | `gm secrets`, `gm run` | `file` | macOS: the Keychain; Linux: the Secret Service when one is running, else the file | Keep the key that encrypts the secrets store in a file (`$GITTEM_HOME/secrets/store.key`) instead. After changing it, run `gm secrets sync` again. Other systems always use the file |

### Who is running

| Variable | Read by | Values | Meaning |
|---|---|---|---|
| `GITTEM_AGENT` | commands that act differently for agents: `gm run`, `gm secrets`, `gm services`, `gm worktree`, `gm notes`, `gm mcp`, `gm up` | an agent's name; empty or `0` is ignored | The caller is this agent. gittem sets it for jobs and local services an agent starts. Without it, gittem looks for the variables agents set (below), then for an agent among the parent processes |
| `GITTEM_USER` | the hub, the first time it starts | a name | The name the hub shows teammates. Default: git's `user.name`, else `USER`, else `me`. It is kept in `hub-identity.json` after that |
| `GITTEM_PLUGIN` | the context hooks | any non-empty value | The gittem plugin runs `gm`, so the agent has gittem's MCP tools. The plugin's wrapper sets it |
| `GITTEM_CLOUD` | `gm node` | any value | Report this machine as a `cloud` node. A container (`/.dockerenv`) counts too |
| `GITTEM_DEMO` | the hub | any value but empty or `0` | This hub is a demo: it says so when it pairs, and teammates' hubs label its people and messages as made up |
| `GITTEM_SECRETS_REPO` | `gm run`, `gm secrets` | a repository id, such as `github.com/example/shop` | Which repository's secrets store to use. A node sets it for jobs it runs in a snapshot, which has no git remote to tell |

### Variables other tools own

gittem reads these and leaves them to their owners.

| Variable | Read by | Meaning to gittem |
|---|---|---|
| `GITHUB_TOKEN`, `GH_TOKEN` | the hub (pull requests, CI runs, and the status `gm verify --record --publish` posts), `gm failures` (the base branch's CI) | GitHub access. Without them, gittem asks the `gh` CLI for its token |
| `AWS_PROFILE` | `gm secrets sync` | Wins over `source.profile` in [`gittem.toml`](config.md#secrets). The other AWS SDK variables (credentials, and `AWS_REGION` when the policy sets no `region`) apply as usual |
| `CI`, `GITHUB_ACTIONS` | `gm secrets sync` | `CI=true` or `1`, or `GITHUB_ACTIONS` set, means CI: secrets with a `skip_tags` tag sync only there |
| `GITHUB_EVENT_PATH` | `gm ci verified`, `gm ci quarantined` | The event of a GitHub Actions job: the pull request and its base commit |
| `GITHUB_BASE_REF`, `GITHUB_WORKFLOW_REF` | `gm ci verified` | The pull request's base branch, and the workflow file |
| `GITHUB_OUTPUT` | `gm ci verified` | Where to write the step outputs `verified` and `reason` |
| `GITHUB_STEP_SUMMARY` | `gm ci verified`, `gm ci quarantined` | Where to write the job summary |
| `CLAUDECODE`, `CODEX_SANDBOX`, `CURSOR_AGENT`, `GEMINI_CLI`, `OPENCODE`, `AIDER_MODEL` | the same commands as `GITTEM_AGENT` | The caller is Claude Code, Codex, Cursor, Gemini CLI, opencode or Aider |
| `CLAUDE_CONFIG_DIR` | `gm context install`, `gm worktree integrate` | Where Claude Code's settings are (default `~/.claude`) |
| `CODEX_HOME` | `gm context install codex` | Where Codex's hooks are (default `~/.codex`) |
| `DOCKER_HOST` | the hub's resources | Where the Docker CLI connects |
| `VIRTUAL_ENV` | `gm verify` | An active virtualenv: steps keep `PATH` as it is instead of putting `.venv/bin` first |
| `PNPM_HOME` | every command that runs tools | Where pnpm links tools; added to the `PATH` of commands gittem runs |
| `CARGO_HOME`, `GOPATH` | `gm deps`, the hub's dependency views | Where the local Cargo and Go package caches are, to read packages' licenses |
| `GOBIN`, `GOPATH` | the hub | Where to find `gopls` for Go code |
| `DEVELOPER_DIR` | every command, on macOS | Which Xcode's `git` to run |
| `RUST_LOG` | every command | Filter for `gm`'s log lines on stderr, such as `warn` or `gm=debug`. Default: `info`, and `warn` for `gm notes`, `gm explore` and `gm context` |
| `HOME`, `USER`, `PATH` | every command | The default data folder, a fallback name, and where tools are found |

### Outside `gm`

| Variable | Read by | Default | Meaning |
|---|---|---|---|
| `GITTEM_VERSION` | `scripts/install.sh` | the latest release | The release to install, such as `0.2.0` |
| `GITTEM_INSTALL_DIR` | `scripts/install.sh` | `~/.local/bin` | Where to put the commands |
| `GITTEM_RELEASES` | `scripts/install.sh` | the GitHub releases page | Where releases are downloaded from |
| `GITTEM_GM` | the agent plugins' `gm` wrapper, the desktop app | the first `gm` found | The `gm` to run |
| `GITTEM_PORT` | the desktop app | `7420` | The port of the hub it starts and opens |
| `GITTEM_TOKEN` | the desktop app | `~/.gittem/hub.token` | The token it uses for that hub |
| `GITTEM_USER_DATA` | the desktop app | the app's own folder | Development only: where the app keeps its settings. The performance tests use it |

`GITTEM_REFILL_DELAY_MS` is internal: `gm` sets it for its own background process that refills the worktree spare.

## Variables gittem sets

gittem runs commands for you in several places. Each gets the variables below on top of the environment of the process that starts it (the hub, a node, or `gm`).

| Where | Variables |
|---|---|
| [Wake commands](#wake-commands) | `GITTEM_EVENT_KIND`, `GITTEM_PR`, `GITTEM_EVENT_SEQ`, `GITTEM_EVENT_B64`, and the job variables |
| [Jobs](#jobs) | `GITTEM_JOB_ID`, `GITTEM_SECRETS_REPO`, `GITTEM_AGENT` |
| [Worktree steps and teardown](#worktree-steps-and-teardown) | `GITTEM_WORKTREE`, `GITTEM_WORKTREE_NAME`, `GITTEM_WORKTREE_ID`, `GITTEM_MAIN_CHECKOUT`, `GITTEM_PORT_OFFSET`, `CI` |
| [Local services](#local-services) | `GITTEM_SERVICE`, `PORT`, `GITTEM_PORT_OFFSET`, `GITTEM_PORT_<NAME>`, `GITTEM_AGENT`, the service's `env` |
| [`gm run`](#gm-run-and-a-secrets-stage) and anything with a secrets stage | `GITTEM_SECRETS_STAGE` and the stage's secrets. For an agent, with [protected secrets](../guide/secrets.md#protected-secrets-use-an-api-key-without-having-it): also `HTTPS_PROXY`, `NO_PROXY`, `NODE_USE_ENV_PROXY`, `GITTEM_NEXT_PROXY` (the proxy it replaced), and `SSL_CERT_FILE`, `CURL_CA_BUNDLE`, `REQUESTS_CA_BUNDLE`, `PIP_CERT`, `GIT_SSL_CAINFO`, `CARGO_HTTP_CAINFO`, `AWS_CA_BUNDLE`, `DENO_CERT` and `NODE_EXTRA_CA_CERTS` |
| [`gm verify` steps](#gm-verify-steps) | `CI`, `RUNNER_OS`, `RUNNER_TEMP`, `GITHUB_WORKSPACE`, `GITHUB_EVENT_NAME`, `GITHUB_OUTPUT`, `GITHUB_ENV`, `GITHUB_PATH`, `GITHUB_STEP_SUMMARY`, `GITHUB_STATE` |
| [`gm failures --baseline`](#gm-failures---baseline) | `GITTEM_BASELINE` |

Every command gittem runs also gets a `PATH` with the usual tool folders added when they aren't on it yet: `~/.local/bin`, `~/.cargo/bin`, `~/.dotnet`, `~/.dotnet/tools`, and pnpm's folder (`$PNPM_HOME`, else `~/Library/pnpm` on macOS and `~/.local/share/pnpm` elsewhere). An agent app started from the Dock has a short `PATH`; this is how its commands still find `uv` or `pnpm`.

### Wake commands

A watch with a `wake` command (the `watch` tool, or `POST /api/watches`) runs it as a hub job when the watch fires. The event is passed in variables, never pasted into the command, so a pull request title can't inject shell.

| Variable | Holds |
|---|---|
| `GITTEM_EVENT_KIND` | The event kind: `merged`, `closed`, `reopened`, `ci_failed`, `ci_passed`, `approved`, `changes_requested`, `conflict`, `base_moved`, `job_failed`, `job_succeeded`, `message`, `board`, `diagnostics`, `ready` or `not_ready` |
| `GITTEM_PR` | The pull request number, or empty when the event has none |
| `GITTEM_EVENT_SEQ` | The event's sequence number on the hub |
| `GITTEM_EVENT_B64` | The whole event as JSON, base64-encoded |

The JSON has `seq`, `at` (milliseconds since 1970), `project`, `kind`, `title`, `detail`, `pr`, `branch`, `url`, `involves` (the worktrees and branches it concerns), `watches` (the watches it woke), `jobs`, and for `ci_failed`, `failure` (the failing tests and the log lines around them, when they could be read). For example:

```json
{"seq":1,"at":1797800689074,"project":"gittem","kind":"ci_passed","title":"Deploy site to GitHub Pages passed on main","detail":"Deploy site to GitHub Pages · 4445caf","pr":null,"branch":"main","url":"https://github.com/…/actions/runs/…","involves":["main"],"watches":[],"jobs":[]}
```

Wake jobs also get the [job variables](#jobs), with `GITTEM_AGENT` set to the agent that made the watch, when an agent made it. A wake job finishing doesn't fire watches itself.

A wake command that reads the event, kept in the repository as `scripts/on-ci.sh` and given as `wake: sh scripts/on-ci.sh`:

```sh
#!/bin/sh
# Runs as a gittem job when the watch fires.
event=$(printf '%s' "$GITTEM_EVENT_B64" | base64 -d)
title=$(printf '%s' "$event" | jq -r .title)
echo "event $GITTEM_EVENT_SEQ: $GITTEM_EVENT_KIND${GITTEM_PR:+ on #$GITTEM_PR}: $title"
if [ "$GITTEM_EVENT_KIND" = ci_failed ]; then
  printf '%s' "$event" | jq -r '.failure // "no failure details"'
fi
```

Write the variables inside double quotes in a `wake` command, or in a script it runs. In single quotes the shell doesn't expand them.

### Jobs

Commands the hub runs on a node: wake commands, `run_job`, `POST /api/jobs` and jobs started from the GUI.

| Variable | Set when | Holds |
|---|---|---|
| `GITTEM_JOB_ID` | always | The job's id, such as `job-3f9a1c2e` |
| `GITTEM_SECRETS_REPO` | the job belongs to a project | The repository id whose secrets store `gm run` uses, such as `github.com/example/shop` |
| `GITTEM_AGENT` | an agent started the job | The agent's name. The job's process is also marked as the agent's, so `gm run` below it applies the agent rules even if the command clears the variable |

A job with a secrets stage runs through `gm run --stage <stage>`, so it also gets [`GITTEM_SECRETS_STAGE`](#gm-run-and-a-secrets-stage) and the stage's secrets.

### Worktree steps and teardown

Setup steps, `teardown` commands and the template build ([`gittem.toml`](config.md#worktrees)) run with:

| Variable | Holds |
|---|---|
| `GITTEM_WORKTREE` | The worktree's absolute path |
| `GITTEM_WORKTREE_NAME` | Its folder name |
| `GITTEM_WORKTREE_ID` | A short id (8 hexadecimal characters) made from its path: the same worktree always gets the same id |
| `GITTEM_MAIN_CHECKOUT` | The main checkout's absolute path |
| `GITTEM_PORT_OFFSET` | What this worktree adds to service ports: 0 in the main checkout and the template, else its slot × `port_stride` (default 10) |
| `CI` | `true`, so tools don't stop to ask questions |

A step with a `stage` runs through `gm run --stage <stage>` and gets that stage's secrets as well.

A database per worktree, made on setup and dropped on removal:

```toml
# gittem.toml
[worktrees]
teardown = ['dropdb --if-exists "shop_$GITTEM_WORKTREE_ID"']

[[worktrees.steps]]
name = "database"
run = 'createdb "shop_$GITTEM_WORKTREE_ID" || true'
always = true
```

`always: true` runs the step in every new worktree. Without it, a step with no `inputs` matches the template's and is skipped.

### Local services

Each service in [`gittem.toml`](config.md#services) runs with:

| Variable | Set when | Holds |
|---|---|---|
| the service's `env` | always | Its plain variables, with `{port}` and `{port:<name>}` filled in |
| `GITTEM_SERVICE` | always | The service's name |
| `PORT` | it has a `port` | Its port, shifted by the worktree's offset |
| `GITTEM_PORT_OFFSET` | any service in the file has a `port` | The worktree's port offset |
| `GITTEM_PORT_<NAME>` | any service in the file has a `port` | Each service's shifted port. `<NAME>` is the service name in capitals, with `-`, `.` and spaces turned into `_`: `GITTEM_PORT_API`, `GITTEM_PORT_BILLING_WORKER` |
| `GITTEM_AGENT` | an agent started it | The agent's name. A service a person starts gets none of the agent variables (`GITTEM_AGENT`, `CLAUDECODE`, `CODEX_SANDBOX`, `CURSOR_AGENT`, `GEMINI_CLI`, `OPENCODE`, `AIDER_MODEL`), even when the hub was started from an agent's terminal |

A service with a `stage` runs through `gm run --redact --stage <stage>` and gets that stage's secrets too.

A web app that finds the API in any worktree:

```toml
# gittem.toml
[services.api]
run = "uv run uvicorn shop.api:app --port $PORT"
port = 8000

[services.web]
cwd = "web"
run = 'VITE_API_URL="http://localhost:$GITTEM_PORT_API" pnpm dev --port $PORT'
port = 3000
depends_on = ["api"]
```

In a worktree with offset 20, the API gets `PORT=8020`, and the web app gets `PORT=3020` and `GITTEM_PORT_API=8020`. `{port:api}` in `run` or `env` gives the same number without a variable.

### `gm run` and a secrets stage

[`gm run`](cli.md#gm-run) starts its command with:

| Variable | Holds |
|---|---|
| `GITTEM_SECRETS_STAGE` | The stage it runs with: `--stage`, else the policy's `default_stage` |
| the secrets | Each of the stage's variables, or an app's set when the command runs inside that app's folder. For an agent, only what the reviewed policy allows |

Jobs, worktree steps and local services with a `stage` run through `gm run`, so they get the same.

### Extensions

An [extension](../guide/extensions.md#running-it) gets these and a few of gm's own variables: `PATH`, `HOME`, `USER`, `SHELL`, `TMPDIR`, the locale and time zone, proxy and certificate settings, `GITTEM_HOME` and `GITTEM_SECRETS_KEYSTORE`.

| Variable | Meaning |
|---|---|
| `GITTEM_EXTENSION` | The extension's id |
| `GITTEM_EXTENSION_DATA` | A folder of its own that lasts across versions |
| `GITTEM_REPO` | The repository's main checkout. Not set with `repo: none` |
| `GITTEM_AGENT` | `extension <id>`: `gm` commands it runs are treated as an agent's |

### `gm verify` steps

[`gm verify`](cli.md#gm-verify) runs CI's steps on your machine with the variables GitHub Actions steps expect:

| Variable | Holds |
|---|---|
| `CI` | `true` |
| `RUNNER_OS` | `Linux`, `macOS` or `Windows` |
| `RUNNER_TEMP` | A temporary folder for the run |
| `GITHUB_WORKSPACE` | The checkout's root |
| `GITHUB_EVENT_NAME` | `pull_request` |
| `GITHUB_OUTPUT`, `GITHUB_ENV`, `GITHUB_PATH`, `GITHUB_STEP_SUMMARY`, `GITHUB_STATE` | Files in the run's temporary folder. What a step writes to `GITHUB_ENV` and `GITHUB_PATH` reaches the steps after it |
| the step's `env:` | As the workflow sets it |
| `PATH` | With the checkout's `.venv/bin` or `venv/bin` first, as if activated, unless `VIRTUAL_ENV` is set |

### `gm failures --baseline`

`gm failures --baseline` runs the failing tests again on the base commit, in a snapshot outside the checkout. That run gets `GITTEM_BASELINE=1`, so a test setup can tell it apart. For Python it also puts the snapshot's source folders on `PYTHONPATH`, and for Cargo it sets `CARGO_TARGET_DIR` to a folder of the snapshot's own.
