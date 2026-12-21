# Changelog

**Question:** what does this change do to the code's public surface, and what should the changelog say about it?

| | |
|---|---|
| GUI | **Codebase → Changelog** |
| CLI | [`gm changelog`](../reference/cli.md#gm-changelog) |
| MCP | [`changelog`](../reference/mcp.md#changelog) |
| API | `GET /api/changelog` ([HTTP API](../reference/api.md#routes)) |

gittem works out the first part from the code, not from commit messages. The second part is written by a person or an agent, and gittem checks it against the first.

## What a change does

`gm changelog` compares each changed file's declarations at the base with those in your working tree:

| It finds | How | Version bump |
|---|---|---|
| A public declaration removed, moved to another file, or with a new signature | Parsed declarations, by each language's rules for what's public | major |
| A public declaration added | the same | minor |
| A member of a public Rust trait, struct or enum, or of an exported TypeScript interface, object type or enum, removed or changed | the same | major |
| Such a member added | the same | major when code that worked stops compiling (a trait method without a default, a variant of an enum that isn't `#[non_exhaustive]`, a field of a struct whose fields are all public, a required interface member), otherwise minor |
| An HTTP route or GraphQL root field removed | Routes in FastAPI, ASP.NET, axum, actix-web, Rocket, Express, Fastify, Hono, Koa, NestJS, Next.js, net/http, gin, echo, chi, gorilla, fiber, go-restful, Spring, ktor, Rails, Sinatra and Laravel; Strawberry fields (as in [Services](codebase.md#services)) | major |
| A route or field added | the same | minor |
| A database migration added | Files under `migrations/`, `alembic/versions/`, `db/migrate/` | minor |
| A dependency manifest changed | `package.json`, `Cargo.toml`, `pyproject.toml`, `go.mod`, `*.csproj` and the like | patch |

Changes inside function bodies, to private code, to tests or to docs leave the public surface alone; they ask for a patch at most.

What counts as public:

| Language | Public |
|---|---|
| Rust | `pub` (not `pub(crate)`) |
| Python | a name without a leading `_` (dunder methods count), in a class without one |
| TypeScript, JavaScript | `export`ed, and the public members of an exported class |
| Go | a capitalized name |
| C# | `public` or `protected`, in a public type |

A declaration inside a function is local to it, whatever its name.

Public declarations count only in a library. In an application, `pub` and `export` only organise its own code. An application's surface is its routes, schema and migrations. gittem tells them apart by the nearest manifest of the file's language:

| Manifest | An application when |
|---|---|
| `Cargo.toml` | the crate has no `src/lib.rs` or `[lib]`; and always for `src/main.rs`, `src/bin/` and `build.rs` |
| `package.json` | it says `"private": true` |
| `go.mod` | the file is in `package main` or under an `internal/` folder |
| `*.csproj` | it builds an executable, a web app (`Microsoft.NET.Sdk.Web`) or tests |
| `pyproject.toml` | it isn't built as a package (`package = false`, `package-mode = false`), is marked `Private :: Do Not Upload`, or installs commands (`[project.scripts]`) |

A file with no manifest above it belongs to an application. Where the guess is wrong, say so in `.gittem/changelog.yaml`:

```yaml
libraries: [packages/sdk]        # count public declarations here as API
applications: [services, tools]  # don't
```

```
$ gm changelog
working tree against main (3e1a9c2f0): 6 files changed
  major changed api        crates/core/src/lib.rs  pub fn keep(a: u32)  ->  pub fn keep(a: u32, b: bool)
  major removed api        crates/core/src/lib.rs  pub fn gone()
  minor added   api        crates/core/src/lib.rs  pub fn fresh()
  minor added   route      api/items.py  http:POST /items
  minor added   migration  db/migrations/0002_add.sql  db/migrations/0002_add.sql
Version bump it asks for: major
```

`--base REF` compares with another branch; `--rev SHA` looks at one commit against its parent; `--json` for scripts.

## Entries

Each change gets its own entry file in `.gittem/changes/`, named after the branch. Two branches never edit the same lines of `CHANGELOG.md`, so it stops being a merge conflict [hotspot](in-flight.md#conflicts).

```
$ gm changelog add -t changed --breaking --scope core "`keep` takes a flag saying whether to keep history."
.gittem/changes/feat-keep-history.md
```

```markdown
---
type: changed
breaking: true
scope: core
---
`keep` takes a flag saying whether to keep history.
```

`--breaking` marks it as breaking callers, `--not-breaking` as changing a signature callers keep working with. The types are those of [Keep a Changelog](https://keepachangelog.com/en/1.1.0/): `added`, `changed`, `deprecated`, `removed`, `fixed` and `security`. Write what changed for the people who use the code, not how. Without text, `gm changelog add` writes a draft from what the change does, for you to edit.

## The check

`gm changelog check` exits with `1` when:

- the change adds to or changes the public surface (declarations, routes, migrations) and has no entry; or
- the change can break callers (a public declaration or route removed, moved or with a new signature) and no entry says whether it does. Mark the entry `breaking: true`, or `breaking: false` when you looked and callers keep working, such as a new optional parameter. An entry of type `removed` counts as saying so.

It prints the draft entry to start from. Internal changes need no entry. Run it in CI on pull requests:

```yaml
- run: gm changelog check --base origin/${{ github.base_ref }}
```

## Releases

`gm changelog pending` lists the entries waiting and the version they ask for. `gm changelog release` folds them into `CHANGELOG.md` under that version, newest first, below `## [Unreleased]`, and deletes them. Breaking entries come first in their section. The version follows [semantic versioning](https://semver.org): a breaking entry bumps the major version (the minor one before 1.0), `added`, `changed` and `deprecated` bump the minor version, `fixed` and `security` the patch. `--version` sets it yourself; `--dry-run` prints what it would do without writing anything.

A release also:

- sets the new version in the files listed under `release: files:` in `.gittem/project.yaml` (Cargo.toml, pyproject.toml, package.json, or any JSON file with a top-level `"version"`), and a Cargo package's entry in the workspace's Cargo.lock. Comments and formatting stay as they are. A file it can't set a version in stops the release before anything is written.
- keeps the compare links at the end of `CHANGELOG.md` current, when it has them: `[Unreleased]: …/compare/v0.1.0...HEAD` moves to the new tag, and the new version gets its own link.
- reads the commits since the last release tag as [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/), and says so when they ask for a bigger version than the entries: a `feat!:` commit with no breaking entry, or `feat:` commits when the entries ask only for a patch. The entries still decide the version; the note tells you an entry is missing.

```yaml
# .gittem/project.yaml
release:
  files: [crates/app/Cargo.toml, web/package.json]
  tag: v{version}        # the default
```

```
$ gm changelog release
## [0.2.0] - 2026-12-18
...
wrote 0.2.0 (52 entries, minor bump)
set the version in crates/gm/Cargo.toml: 0.1.0 -> 0.2.0
set the version in Cargo.lock: 0.1.0 -> 0.2.0

Next: git add CHANGELOG.md .gittem/changes crates/gm/Cargo.toml Cargo.lock && git commit -m "chore(release): v0.2.0" && git tag -a v0.2.0 -m "v0.2.0" && git push origin HEAD v0.2.0
```

Pushing the tag is what publishes the release, when the project has a release workflow (gittem's own builds and uploads gm for Linux and macOS: see [CONTRIBUTING.md](../../CONTRIBUTING.md#releases)).

## Commit messages

Entries say what a release means for users; commit messages say what each commit does. A project that wants its commits in the [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/) form adds a [`commit_message` check](../reference/checks.md#kinds) to `.gittem/checks.yaml`. `gm check` then checks a branch's commits, the `commit-msg` hook checks each message as it's written, and a release reads them for the cross-check above.

## Agents

The MCP tool [`changelog`](../reference/mcp.md#changelog) gives an agent the same answers: `diff`, `check`, `add`, `pending` and `release`. Before committing, an agent can check its message with `check_changes` and `message`. An agent that changes the public surface runs `check` before it finishes and writes the entry it asks for. The agent writes the words; gittem checks them against the code.

## Limits

- Any changed signature can break callers as far as gittem knows, so it asks. It doesn't yet tell a new optional parameter from a new required one.
- Rust methods are compared by name within their file, not by the type their `impl` is for.
- An application's commands and flags (a CLI's surface) aren't compared yet.
- Routes declared in tests, fixtures and `examples/` or `samples/` folders don't count: they're mock servers and samples. A route's path is as its own file writes it. A prefix added where another file mounts the router (axum's `nest`, Express's `app.use("/api", router)`) isn't known, so a route that moves between routers counts as removed and added. Other frameworks' routes show up as their handler functions.
- Dependency changes are listed by manifest, without the versions that changed. [Dependencies](codebase.md#dependencies) has those.
- One `CHANGELOG.md` per repository. In a monorepo, `scope` groups entries by package; a changelog per package isn't there yet.
