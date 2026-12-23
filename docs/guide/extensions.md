# Extensions

A team has tools of its own: a service dashboard, a deploy command, an internal API. An extension plugs one into gittem. It is a folder in the repository with a manifest and a program, in any language, that speaks [MCP](https://modelcontextprotocol.io) over stdio. An MCP server you already have works as it is.

| | |
|---|---|
| CLI | [`gm ext`](../reference/cli.md#gm-ext) |
| MCP | [`extensions`](../reference/mcp.md#tools-made-of-commands) |
| Files | [`.gittem/extensions/<id>/gittem-extension.yaml`](../reference/config.md#gittem-extensionyaml) |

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

A field gittem doesn't know is an error, not ignored: a misspelt permission or approval would otherwise look as if it applied.

## What is enforced

**There is no sandbox yet.** An extension runs as you, and can read, change and send what you can. Trust it as you would any program you run. The manifest says what it needs, and `gm ext validate` says which of it gittem holds it to:

| Permission | Enforced | |
|---|---|---|
| `network` | No | gittem doesn't limit which hosts it reaches |
| `repo` | No | gittem doesn't limit which files it reads or changes |
| `secrets` | Yes | gittem gives it the secrets listed and no others |
| `events` | Yes | gittem tells it about the events listed and no others |
