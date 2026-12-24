# Codebase map: understand what exists

These pages answer "what is in this repository, and how does it fit together?". They are where a new joiner starts, and what an agent queries instead of grepping.

![The Code page: the symbols the codebase uses most, with where each is defined](../images/code-light.webp)

| Page | URL | Question it answers |
|---|---|---|
| [Code](#code) | `/code` | Where is this defined, who uses it, and what breaks if it changes? |
| [Services](#services) | `/services` | What are the deployable units, and which calls which? |
| [Dependencies](#dependencies) | `/dependencies` | What third-party packages do we ship, under which licenses, and are any vulnerable? |
| [Changelog](#changelog) | `/changelog` | What will the next release say, and does this change have its entry? |
| [Design system](#design-system) | `/design` | Which components and tokens exist, and where does the UI drift from them? |

Code, Services, Dependencies and Design system are computed from the code index, with nothing to configure. The hub rebuilds the index when files change (once writes go quiet: 0.15 s after a save, 0.8 s after a larger burst, at most 5 s while one goes on) and re-parses only files whose size or modification time changed. Results are served from memory, so a page never waits for a scan.

## Code

**Question:** where is a symbol defined, who references it, and how far does a change to it reach?

**What you see:** three tabs.
- **Symbols:** fuzzy search over functions, methods, types, classes, interfaces, traits, modules and constants. Open one to see its definition, its references (with a snippet each) and its impacted files (the blast radius). Below them: other worktrees and open pull requests that start using it (removing or renaming it breaks them), and why it's like this: the notes on it, the commits that changed it with their pull requests, and the docs that name it.
- **Files:** every indexed file with its language, symbol count, lines, and fan-in / fan-out (how many files depend on it, and how many it depends on).
- **Graph:** the file-level dependency graph.

Languages: Rust, Python, TypeScript and TSX, JavaScript, Go, C#, Java, Kotlin, Ruby, PHP and C, parsed with tree-sitter. Symbol ids are stable across reindexes. For Java, Kotlin, Ruby, PHP and C, uses are matched by name (their imports aren't resolved yet) and tests aren't selected for a change.

**How to act:** before changing a widely used function, open it and look at the impacted files. To see what your current change affects and which tests cover it, use `gm test --affected --plan` or the MCP tool `detect_changes`.

**Agent and CLI:** MCP `explore`, `search_symbols`, `symbol_context`, `file_outline`, `code_summary`, `detect_changes`. CLI `gm explore "question"`, `gm index [path] [--find NAME]`, `gm test --affected`. API: `/api/code/*` ([reference](../reference/api.md#routes)).

**Limits:** references are matched by name, not by type. Every use of an identifier counts, including same-named symbols elsewhere; for names with many definitions, impact counts only files that already depend on the changed file. An agent's `find_references` asks the language's own server first when one is installed ([code intelligence](code-intelligence.md#how-the-index-works)).

Unused code has its own page: [Dead code](health.md#dead-code). The old `/code?tab=dead` link still works.

## Services

**Question:** what are the deployable units in this repo, and how do they connect?

**What you see:** a system map. Units are found from what ships or runs:

| Source | Unit |
|---|---|
| `Dockerfile` (+ `Dockerrun.aws.json`) | service, or job under `jobs/`, `workers/`, `cron/` |
| compose `services:` | built services map to their folder's unit; image-only ones become database, cache, queue or container |
| `package.json` with next, vite, expo, electron, express, ... | web app, mobile app, desktop app, service |
| `.csproj` (`Sdk.Web`, MAUI + `Exe`, `Exe`) | service, mobile app, tool |
| Lambda handlers (`def handler(event, context)`, `export const handler`, `ILambdaContext`, `lambda.Start`) | lambda, with its trigger |

Links between units:
- **api:** a unit's code (or a library it imports, up to 3 hops) calls a GraphQL field or HTTP route another unit provides. The link lists the contracts and the library files the calls go through.
- **depends_on** and **env:** compose `depends_on`, and other services named in a service's environment URLs.

Pick a unit to see what it **Calls** and what it is **Called by**.

**How to act:** before changing a service's API, open it and read "Called by": those are the units your change can break.

**Agent and CLI:** MCP `services {unit?}`. CLI `gm index --services`, and `gm index --contracts` for the API contracts behind the links. API: `GET /api/services` ([reference](../reference/api.md#services-apiservices)).

**Limits:** built once per index (about 1.5 s on a 22k-file monorepo). Calls through anything other than GraphQL and HTTP routes, such as queues, aren't traced as `api` links. A route's path includes the prefixes its router is mounted under, through any number of routers: in other files, axum's `.nest("/api", users::router())` and Express's `app.use("/api", usersRouter)` with `usersRouter` imported or required; in the same file, axum's `.nest` of a `let` binding, a `Router::new()…` written in place or a function of the file, Express's `app.use("/api", v1)` and Hono's `app.route("/api", v1)` with `v1` made there, and gin's and echo's `Group`. Go routes declared as data are read too: go-restful's `ws.Path("/run")` with `ws.Route(ws.POST("/{pod}").To(h))`, and route tables of `{Pattern: "/load", Handler: h}`, with paths written as literals or as string constants of the file. Spring controllers (`@GetMapping` under the class's `@RequestMapping`, in Java and Kotlin), ktor's `route("/v2") { get("/x") }`, Rails' `config/routes.rb` (verbs, `namespace` and `scope`, `resources` and `resource` with their standard actions, nested resources, `member` and `collection`), Sinatra's `get '/x' do`, and Laravel's `Route::get`, `Route::resource` and `apiResource` under `prefix` groups (and `/api` for `routes/api.php`) are read too. Routes in tests, fixtures (`testdata`, `testData`), examples, samples and benchmarks aren't, except that a JVM package path under `src/main/` (`org/acme/samples/shop`) names no project folder. Routes registered through a project's own helper (`addRoute("/id/", …)`) aren't.

## Dependencies

**Question:** which third-party packages do we pin, under which licenses, and are any vulnerable, outdated or deprecated?

**What you see:** one inventory of every package the lockfiles pin, with tabs: **Needs attention**, **Vulnerable**, **License**, **Outdated**, **Direct**, **Dev**, **All**, and a filter per ecosystem. Open a package to see every pinned version, who requires it, its license, its release history and its vulnerabilities with the fixed version.

Lockfiles read: `uv.lock`, pinned `requirements*.txt`, `Cargo.lock`, `pnpm-lock.yaml`, `package-lock.json`, NuGet `packages.lock.json`, `go.sum` (with `go.mod` for direct dependencies). `yarn.lock`, `poetry.lock` and others are listed as unsupported. Your own workspace, path and git packages are not listed.

### Licenses

Each package gets an SPDX license from the lockfile, the installed metadata (or the LICENSE file the package ships), the local Cargo, Go or NuGet caches, or else the registry, down to the package's own npm or PyPI manifest when the registry index can't name it. Licenses are classed as public domain, permissive, weak copyleft (LGPL, MPL, EPL), strong copyleft (GPL), network copyleft (AGPL), restricted (SSPL, BUSL, FSL, Elastic, PolyForm, CC-BY-NC) or unknown.

Each package is checked against the project's own license (from LICENSE, `Cargo.toml`, `pyproject.toml` or `package.json`) and an optional `[licenses]` section in `gittem.toml`:

```toml
# gittem.toml
[licenses]
project = "MIT" # if no LICENSE file says it
distribution = "distributed" # distributed (default) | saas | internal
allow = ["MIT", "Apache-2.0", "BSD-3-Clause", "ISC"] # optional: anything else is an error
deny = ["AGPL-3.0-only"]
ignore = ["some-package"] # reviewed exceptions (names or purls)
```

Errors include strong copyleft in a non-GPL project that ships, network copyleft outside an AGPL project, restricted terms, and denied or not-allowed licenses. Dev-only packages are one step softer. The full rules are in the [API reference](../reference/api.md#dependencies-apideps). This is guidance, not legal advice.

### Vulnerabilities and freshness

For public-registry packages only (never your private ones), the hub looks up release date, latest version, deprecation and source repo on [deps.dev](https://deps.dev), and known vulnerabilities on [OSV](https://osv.dev), matched to the exact version, with the version that fixes it. Each vulnerable package says which lockfiles pin it, who requires it, and what it exposes: `runtime` (it ships), `dev` (development only) or `prototype` (only pinned in prototype, example or demo folders, or in a pnpm workspace only for its packages there; set which folders those are with `prototypes` under `[deps]` in `gittem.toml`). Results are cached under `~/.gittem/cache/deps/` and refreshed after 12 hours. The inventory appears at once from the lockfiles; registry facts fill in in the background. `GITTEM_OFFLINE=1` turns lookups off. Until every public package was looked up, the page and Home say how many weren't, in place of a 0 that would read as "none are vulnerable".

### SBOM

`gm sbom --format cyclonedx|spdx [-o file]` writes a CycloneDX 1.6 or SPDX 2.3 JSON bill of materials. The hub serves the same file at `GET /api/deps/sbom`.

**How to act:** use **Needs attention** as the to-do list. In CI, run `gm deps --check --fail-on high` to fail on license errors and high or critical vulnerabilities.

**Agent and CLI:** MCP `dependencies {name?, filter?}`; agents should call it before adding or upgrading a package. CLI `gm deps`, `gm sbom`. API: `/api/deps`, `/api/deps/package`, `/api/deps/sbom`.

## Changelog

**Question:** what will the next release say, and does this change have its entry?

**What you see:** the entries waiting in `.gittem/changes/`, grouped by type, the version bump they add up to, and whether the checkout's change has the entry it needs, with the draft gittem would start from. How entries work: [changelog guide](changelog.md).

## Design system

**Question:** what UI components and tokens does this app already have, and where does the UI drift from them?

**What you see:** per UI app (a `package.json` with React, Vue, Svelte or Solid), four tabs:
- **Components:** shared components ranked by how many files import them, with their `cva` variants and linked Storybook stories. Primitives (the UI kit folder, such as shadcn's `components/ui`, or a `components/core` folder of wrappers around MUI) are separated from composites.
- **Tokens:** CSS custom properties from `:root`, `.dark` and `@theme` blocks (light and dark values), W3C `*.tokens.json` files, and the literal colors, radii and fonts of a theme kept in code (an MUI `createTheme` module and the other modules in its `theme/` folder; `mode === 'dark' ? a : b` gives the dark value). When a library keeps its theme in code and gittem finds no literal values, the app says "unsupported design system" instead of 0 tokens; name the theme modules in `gittem.toml` (`theme` under `[design]`).
- **Issues:** where components drift from the system, each with a recommendation: `duplicate` (the same component name in several files), `merge` (near-copies, with % similarity), `family` (many components with the same role, such as 18 kinds of Button), `bypass` (a shared wrapper exists but files import the library component directly), `hardcoded` (literal colors), `inline` (inline style objects), `unused`.
- **Agent guide:** a generated `DESIGN.md` for agents, and the checks that enforce it. **Write DESIGN.md** saves it at the project root (it never overwrites a hand-written one).

Detected libraries: shadcn/ui, MUI, Chakra UI, Mantine, Ant Design, Radix, Base UI, Headless UI, React Aria, Tailwind CSS, Emotion, styled-components. Existing `DESIGN.md` or `STYLEGUIDE.md` files are found too, and the generated guide tells agents to read the team's own guide first.

**Live previews** render the real components with the app's own Vite: every `cva` variant side by side, and common primitives (menus, selects, dialogs, tabs, tooltips, sheets, cards, tables) as small interactive compositions. gittem writes the gallery into `<app>/node_modules/.gittem/preview`, never into tracked files.

**How to act:** before building a new component, search Components for an existing one. To keep agents on-system, write `DESIGN.md` and add the suggested checks (no literal colors outside the UI kit and theme; `Button` instead of a raw `<button>`) to `gittem.toml`.

**Agent and CLI:** MCP `design_system {app?, component?, issues?}`; agents should call it before writing UI. CLI `gm design [--json]`, `gm design --write`, `gm design --preview <app> [--port 7430]`. API: `/api/design` ([reference](../reference/api.md#design-system-apidesign)).

**Limits:** previews need a Vite app with its dependencies installed; the page says why when they aren't available. For Next.js apps, use Storybook for now.
