# Architecture docs

**Question:** are the architecture docs still true, and which ones does my change make wrong?

| | |
|---|---|
| GUI | **Agents → Agent context → Docs** |
| CLI | [`gm docs`](../reference/cli.md#gm-docs) |
| MCP | [`architecture_docs`](../reference/mcp.md#architecture_docs) |
| API | `GET /api/docs/check` ([HTTP API](../reference/api.md#routes)) |

Architecture docs say:
- which services exist;
- where the code for each one lives;
- how they connect;
- which commands run them.

Agents read the docs and act on them. A doc goes wrong quietly: a file is renamed, a service is removed, a command is dropped, and the doc that names it isn't part of that change.

`gm docs check` reads each doc's references and checks them against the repository. The [spec](../spec/13-architecture-docs.md) describes what comes next: docs bound to the code they describe, generated inventories, diagrams checked against the services map, and comparisons with deployed infrastructure.

## Which docs

By default the check covers:
- `ARCHITECTURE.md` in any folder;
- `architecture/` and `docs/architecture/`;
- ADR folders (`adr/`, `adrs/`, `decisions/`);
- `docs/design/`.

To choose them yourself, list them in `gittem.toml`. The list replaces the folders above, so name those too if you keep any:

```toml
# gittem.toml
[docs]
files = ["architecture/**/*.md", "services/*/README.md"]
records = ["architecture/history/**"]
```

Some docs record a plan or a moment instead of describing the system now:
- proposals and RFCs, which name code that doesn't exist yet;
- decision records (ADRs);
- incident reports and postmortems.

The code moving on doesn't make them wrong, so they aren't checked against it. gittem treats docs in `proposals/`, `rfcs/`, `adr/`, `decisions/`, `incidents/`, `postmortems/` and `archive/` folders this way, as well as any that match `records:`. `gm docs for` still lists them, so an agent finds the plan behind the code it's changing.

## What it checks

| Finding | What it is |
|---|---|
| Broken path | A file or folder the doc names that doesn't exist. It's found in a link (`[x](../src/app/x.py)`), in backticks, or as a bare path. A path written relative to a package (`services/x.py` for `src/app/services/x.py`) counts as found. Only text that reads as a path of this repository is checked: its first folder is one the repository has (in any case), or is written like code (`src`, `.github`); `Vercel/Next.js` or another repository's `Source/x.c` isn't. |
| Broken command | A `make` target, package script, `just` recipe or Python tool that isn't defined |
| Broken name | A function or type in backticks that no code defines or mentions. A library's API the doc explains isn't one: when the doc names a package installed in `.venv` or `node_modules` whose sources have the name, it's that package's. |
| Breaks | Against a base branch: a reference to a file or folder the change deletes or renames |
| Undocumented | A service, app, Lambda or job of the [services map](codebase.md#services) that no doc names by folder or by name |

These checks are the same as the ones for [agent instructions](health.md#findings).

```
$ gm docs check
1 architecture docs
architecture/ingest.md
     7  path    `../src/app/services/ingest.py` doesn't exist · | Handler | [ingest.py](../src/app/services/ingest.py) |
     8  path    `src/app/services/old.py` doesn't exist · | Legacy batcher | `src/app/services/old.py` |
2 broken reference(s) in 1 of 1 docs
```

After the list, it names the units of the services map that no doc mentions, largest first. On a large monorepo with 136 architecture docs, 83 of them describing the system now, it found:
- 62 broken references in 26 of those 83 docs;
- 29 of 224 units that no current doc names, 21 of them Lambdas.

The whole check took 7.1 s there, or 5.1 s once the parse cache was warm.

Without `--base`, it exits `1` when any reference is broken.

## In a change

```
$ gm docs check --base main
1 architecture docs
  breaks  architecture/ingest.md:7  `../src/app/services/ingest.py`  renamed to src/app/services/ingestion.py (--fix rewrites it)
  breaks  architecture/ingest.md:8  `src/app/services/old.py`  deleted
against main: 2 reference(s) the change breaks, 0 broken in the 0 doc(s) it edits; 0 broken elsewhere
```

On the same monorepo, a change that renamed one documented file and deleted another was checked in 0.6 s. It found 7 references the change breaks, in 3 docs.

Against a base, only two kinds of problem count against the change:
- references it breaks;
- broken references in docs it edits.

Older breakage elsewhere is listed but doesn't fail the check, so the check can run in CI from the first day.

A change check builds no code index unless the change edits a doc.

`--fix` rewrites references to renamed files in the doc's own style. A link stays relative to the doc. A path written relative to a package stays that way. A reference to a deleted file needs a person: point it somewhere else, or remove what it says.

## Agents

The MCP tool `architecture_docs` covers two moments:
- **Before changing code:** `for` with a path lists the docs that name that file or the folder holding it, with line numbers.
- **Before finishing:** `check` lists the references the change breaks. `fix: true` rewrites renamed ones.

A rule like "verify the docs and update them" becomes a check the agent runs, instead of something it has to remember.

## Limits

- Inventories, diagrams and status markers aren't checked yet. The [spec](../spec/13-architecture-docs.md#192-user-stories) covers those.
- Deployed infrastructure isn't compared yet.
- A renamed function is reported as a broken name, without its new name.
- A function from a library the code never calls directly (an SDK's internals, say) is reported as a broken name.
- A unit counts as documented when any doc names its folder or its name, however briefly.
