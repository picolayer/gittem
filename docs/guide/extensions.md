# Extensions

A team has tools of its own: a service dashboard, a deploy command, an internal API. An extension plugs one into gittem. It is a folder in the repository with a manifest and a program, in any language, that speaks [MCP](https://modelcontextprotocol.io) over stdio. An MCP server you already have works as it is.

| | |
|---|---|
| CLI | [`gm ext`](../reference/cli.md#gm-ext) |
| MCP | [`extensions`](../reference/mcp.md#tools-made-of-commands) |
| Files | [`.gittem/extensions/<id>/gittem-extension.yaml`](../reference/config.md#gittem-extensionyaml) |

## Start one

```
$ gm ext new bookshop.orders --description "Orders and stock of the bookshop"
✓ .gittem/extensions/bookshop.orders: a working extension with one tool, `greet`
  its tests:  cd .gittem/extensions/bookshop.orders && python3 -m unittest
  let it run: gm ext trust bookshop.orders
  call it:    gm ext run bookshop.orders greet --name Ada
  AGENTS.md in the folder says how to go on.
```

`--lang typescript` makes one that Node runs as it is (22.18 or newer). Neither installs anything. To have an agent write it, tell it what the tool should do and which API it is for: `AGENTS.md` in the folder has the steps and the rules, and ends with asking you to trust it.

There is a whole one in [examples/extensions/bookshop.orders](https://github.com/picolayer/gittem/tree/main/examples/extensions/bookshop.orders): a REST API's dashboard and orders, with a secret, a tool a person approves, and a stand-in for the API to try it against.

## The manifest

```yaml
# .gittem/extensions/bookshop.orders/gittem-extension.yaml
id: bookshop.orders                 # the folder's name
version: 0.1.0
description: Orders and stock of the bookshop
runtime:
  command: [python3, main.py]       # runs in the extension's folder
permissions:
  network: [api.bookshop.example]
  secrets: [BOOKSHOP_TOKEN]         # names only
  repo: read
```

`gm ext validate` checks it without running anything, and names the field that is wrong:

```
$ gm ext validate
bookshop.orders: 1 problem
  permissions.network[0]: `https://api.bookshop.example/` isn't a host: write `api.example.com`, `*.example.com` or `api.example.com:8443`
```

A field gittem doesn't know is an error, not ignored: a misspelt permission or approval would otherwise look as if it applied. So is a character that can't be seen, or that turns the direction of text around, in the manifest or in a file's name: what you are asked to trust has to be what you read.

## Trust: nothing runs until you say so

Code in a repository runs on your machine only after you looked at it. Until then an extension is listed and does nothing:

```
$ gm ext list
bookshop.orders 0.1.0  not trusted: a person runs `gm ext trust bookshop.orders`
    Orders and stock of the bookshop
```

`gm ext trust <id>` shows what it runs and what it asks for, asks you, and starts it once to read its tools. It is for people: an agent that runs it is refused.

- **Trust is for one exact content.** It covers every file in the extension's folder that git doesn't ignore. When one changes, the extension has to be trusted again, and you're shown what changed: first what it may do, then its files, every one by name.
- **What runs is gm's own copy** of what you trusted, in gittem's data folder. Editing the folder changes nothing until you trust the edit.
- **A checkout runs its own version** when that is the one you trusted last. Otherwise it gets the version merged on the default branch of `origin`, when you trusted that one. So an agent can't change what runs by editing the files, or by putting back an older version that asked for less approval.
- `gm ext untrust <id>` takes it back.

Trust covers the extension's folder and nothing else. A manifest can't point outside it with `..`, but a program can start others: what it downloads, or a script it finds elsewhere, isn't covered. And like all of gittem's own files, the record of what you trusted can be written by any program that runs as you. Trust keeps code from running unasked; it doesn't stop a program that is already running from forging the answer.

## Running it

```
$ gm ext run bookshop.orders                          # its tools and their flags
$ gm ext run bookshop.orders stock --title Dune       # flags come from the tool's JSON schema
```

`--max-age` sets `maxAge` or `max_age`. A flag for a list can be repeated. `--json` prints MCP's whole result.

The extension is a process gm starts on the first call, in the folder of its copy. It gets a small environment, not yours: `PATH`, `HOME` and the locale, proxy settings, and

| Variable | |
|---|---|
| `GITTEM_EXTENSION` | Its id |
| `GITTEM_EXTENSION_DATA` | A folder of its own that lasts across versions |
| `GITTEM_REPO` | The repository's main checkout, unless `repo` is `none` |
| the names in `permissions.secrets` | From the [secrets policy](secrets.md), as an agent gets them: a name the policy withholds, or one that needs approval, keeps the extension from starting, and it says so |

An extension with secrets starts through `gm run`, which also replaces their values in what it answers. When the policy has `agents.commands`, one of its patterns has to match the extension's command, like `"*ext guard*python3 main.py"`.

Each call also carries `_meta` with `gittem/caller` (`you`, `agent:<name>`) and, unless `repo` is `none`, `gittem/checkout`: the checkout it was made from.

- **Every call has a deadline**: `runtime.timeout`, 60 seconds unless the manifest says otherwise. An extension that then doesn't answer a ping either is stopped.
- **One that crashes** fails the calls it was answering, with the last lines it wrote to stderr. The next call starts it again, after a wait that grows from 1 second to 1 minute.
- **Nothing is left behind.** It runs in a process group of its own, which is stopped with gm, also when gm is killed.

### From an agent

An agent has the tools of the extensions you trusted among its own, as `bookshop.orders.stock`, through [`gm mcp`](../reference/mcp.md#tools-of-the-repositorys-extensions). There is nothing to add to the agent's settings. `gm tool bookshop.orders.stock title=Dune` makes the same call.

With a hub running, the hub runs the extension, and stops it when nobody has called it for 10 minutes. The **Extensions** page shows each one: whether you trust it, what it asks for, its tools, whether it runs, and the recent calls. You can trust one there too, after reading what it asks for and what changed. The page is about the project's main checkout: trust a version that is only in a worktree with `gm ext trust`, in that worktree.

### Calls a person approves

`agent.approval` names the tools an agent can't call on its own:

```yaml
agent:
  approval: { reorder: required }
```

When an agent calls `reorder`, the call waits and gittem's GUI shows it above every page: the agent, the tool and the arguments. **Allow** lets that one call through, and **Refuse** ends it. In a terminal, `gm secrets approve` lists what waits and answers it, the same as for [secrets](secrets.md). When nobody answers in 100 seconds the agent is told to ask you and to make the same call again. The request stays open for 15 minutes. You call the same tool without being asked.

Approval is checked when the extension starts: a manifest that asks for it on a tool the extension doesn't have is an error, so a renamed tool can't lose its guard unnoticed.

## Calling a tool when something happens

A hook calls a tool on an event: tell the team's board a pull request merged, or seed a database for a new worktree.

```yaml
permissions:
  events: [pr.merged, worktree.created]
surfaces:
  hooks:
    - { on: pr.merged, tool: announce }
    - { on: worktree.created, tool: seed }
```

The events: `worktree.created` and `worktree.removed`; `pr.opened`, `pr.merged`, `pr.closed`, `pr.reopened`, `pr.approved` and `pr.changes_requested`; `ci.passed`, `ci.failed` and `ci.finished` for either; `job.succeeded`, `job.failed` and `job.finished` for either.

The tool gets one argument, `event`:

```json
{"event": {"name": "pr.merged", "project": "bookshop", "at": 1767225600000, "title": "#7 merged: Sort by author", "detail": "into main", "pr": 7, "branch": "sort-by-author", "url": "https://github.com/…/pull/7"}}
```

A worktree event has `worktree`, its folder, and a job event has `job`, its id. `ci.failed` has `failure` with the failing tests and the log around them, when gittem could read it.

- The hub makes the calls, so hooks work while it runs. What happened while it was stopped isn't made up for, except a change to a pull request it already knew.
- Pull requests and CI are looked at every 30 seconds in a project with a hook on them. Workflows that end alike on one branch within a minute are one call.
- Hooks are the ones of the version you trust, in the project's main checkout. A tool that needs approval can't be a hook's.
- An extension gets at most 60 hook calls in 10 minutes, and the rest are skipped, so a hook that causes its own event ends.

## The log

`gm ext log` lists every call: who, which tool, how it ended and how long it took. It has the names of the arguments and never their values, which may be secret.

## What is enforced

**There is no sandbox yet.** An extension runs as you, and can read, change and send what you can. Trust it as you would any program you run. The manifest says what it needs, and `gm ext validate` says which of it gittem holds it to:

| Permission | Enforced | |
|---|---|---|
| `network` | No | gittem doesn't limit which hosts it reaches |
| `repo` | No | gittem doesn't limit which files it reads or changes |
| `secrets` | Yes | gittem gives it the secrets listed and no others |
| `events` | Yes | gittem tells it about the events listed and no others |

"Enforced" is about what gittem hands over. Without a sandbox, an extension could start `gm run` itself, and would get what the secrets policy lets any agent have.
