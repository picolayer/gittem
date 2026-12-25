# Enforced rules reference (`gittem.toml`)

Teams write rules in CLAUDE.md and AGENTS.md: "no `console.log` in src", "use pnpm, not npm", "never edit migrations". An agent can skip a sentence. It can't skip a check. Put the rules you want guaranteed in `gittem.toml`, and gittem verifies them on every change, whoever made it (an agent or a person):

- `gm check`: the CLI. Use it as a git hook or in CI.
- `GET /api/checks`: the hub. In the GUI, open **Agent context → Checks** (`/context`).
- `check_changes`: the MCP tool. Agents call it before they say they're done.

## File

```toml
# gittem.toml
[branches]
# optional: what "the change" is measured against (default: the base branch, see gm base; else HEAD)
checks_base = "main"

[[checks]]
id = "no-console-log" # unique; letters, digits, - _ .
description = "No console.log in web/src" # the rule in words, ideally the prose rule
kind = "forbid_pattern"
severity = "error" # error (default) fails `gm check`; warn reports only
paths = "web/src/**/*.{ts,tsx}" # string or list; default '**'
except = ["**/*.test.ts"] # optional
source = "AGENTS.md:12" # optional: links the check to the prose rule
message = "Use the logger instead" # optional: replaces the default violation message
enabled = true # optional
valid = ["logger.info(x)"] # optional: code the rule must accept
invalid = ["console.log(x)"] # optional: code the rule must report
pattern = 'console\.log' # kind-specific fields follow
```

Globs are relative to the project root. `*` stays inside one directory. `**` crosses directories. `{a,b}` gives alternatives. A pattern without a `/` matches at any depth, the way .gitignore does: `.env` is the same as `**/.env`. A pattern ending in `/` means everything under that directory. Files ignored by .gitignore or .ignore are never checked, nor are files over 2 MB, `node_modules`, `target`, `dist`, `build`, `vendor` and `.venv`, or `gittem.toml` itself.

## Kinds

| kind | fields | fails when |
|---|---|---|
| `forbid_pattern` | `pattern` (regex), `ignore_case`, `code_only` | a line of a file in `paths` matches. Each matching line is reported with its excerpt. With `code_only = true`, comments are ignored (`//`, `/* */`, `#`, `<!-- -->` by file type); strings still count. |
| `require_pattern` | `pattern`, `within_lines` | a file in `paths` doesn't match, or doesn't match within its first N lines (license headers, module docs) |
| `forbid_import` | `modules` (list), `aliases` (map) | a file in `paths` imports a module in `modules` (details below) |
| `require_file` | `dirs` (glob), `file` (name or list of alternatives; globs allowed) | a directory matching `dirs` has none of the `file` names. `dirs: .` is the project root. |
| `forbid_file` (alias `forbid_path`) | `paths` | a file matching `paths` exists. Use it for `package-lock.json` in a pnpm repo, or a committed `.env`. |
| `max_lines` | `max` | a file in `paths` has more than `max` lines |
| `immutable` | `paths` | a file that exists in the base commit was modified or deleted since then. Adding new files is fine, so `migrations/**` stays append-only. Needs git. |
| `command` | `run` | runs in [`gm verify`](cli.md#gm-verify), after CI's steps, when the change touches `paths`. `gm check` and `check_changes` don't run commands: they list it as `planned`. |
| `commit_message` | `convention` (`conventional`, the default), `types` (list), `max_header` (default 100) | a commit of the change has a message that doesn't follow [Conventional Commits 1.0.0](https://www.conventionalcommits.org/en/v1.0.0/): `type(scope)!: description`, a blank line before the body, `BREAKING CHANGE:` in capitals. `types` lists the types allowed (default: feat, fix, perf, refactor, docs, test, build, ci, chore, style, revert; an empty list allows any word). `paths` doesn't apply. Each bad commit is reported with its first line and what to change. Merge commits and `git revert`'s own messages aren't checked; `fixup!` commits fail, to be squashed before merging. |
| `code` | `language`, `rule`, `constraints`, `utils`, `transform` | code in a file of `paths` has the shape of an [ast-grep rule](https://ast-grep.github.io/reference/rule.html): see [below](#rules-about-the-shape-of-code). |
| `change_together` | `when`, `require`, `require_section` | a change touches one thing and leaves out what must come with it: see [below](#what-a-change-brings-along). Needs git, and a change to look at. |
| `credentials` | none | a change adds a token, a key or a password: see [below](#credentials-in-a-change). It runs without an entry; one sets its severity, `paths` and `except`, or switches it off. |
| `contract_breaks` | none | a change breaks an API, a schema or an event: see [below](#breaking-changes-to-contracts). It runs without an entry; one sets its severity, `paths` and `except`, or switches it off. |

How `forbid_import` reads imports (line-based, no build needed):
- Rust: `use`, each path of a group (`use crate::{hub::state, util}`) on its own, and `extern crate`, plus `include!`, `include_str!` and `include_bytes!`, and `#[path]`.
- TS/JS: `import ... from`, bare `import "x"`, `export ... from`, `require()` and `import()`.
- Python: `import` and `from ... import`, relative imports included; `from app import db` counts as `app` and as `app.db`.
- Go: `import` lines and blocks.

Each entry in `modules` matches whole segments: `lodash` matches `lodash/fp` but not `lodash-es`, and `crate::hub` matches `crate::hub::state`. Entries can also be globs. Relative imports are resolved to a repo path before matching, so `../pages/x` from `web/src/components` matches `web/src/pages`. `aliases: { '@/': 'web/src/' }` does the same for path aliases.

To allow one line on purpose, put `gittem-allow: <check id>` in a comment on that line or the line above. `gittem-allow: all` covers every check. The check ids come first, and a reason may follow: `gittem-allow: no-console-log, printed before the logger starts`.

## Rules about the shape of code

A regular expression reads lines; some rules are about the code itself. `kind = "code"` takes a rule in [ast-grep's format](https://ast-grep.github.io/reference/rule.html), so its documentation, playground and existing rules all apply:

```toml
# gittem.toml
[[checks]]
id = "requests-need-a-timeout"
description = "Every requests call sets a timeout"
kind = "code"
language = "python"
paths = "src/**/*.py"
message = "`$METHOD` waits for ever without a timeout"
valid = "requests.get(url, timeout=5)"
invalid = "requests.get(url)"

[checks.rule]
pattern = "requests.$METHOD($$$ARGS)"

[checks.rule.not.has]
kind = "argument_list"
has = { kind = "keyword_argument", regex = "^timeout" }

[[checks]]
id = "own-dialog"
description = "Dialogs go through our own wrapper"
kind = "code"
language = "typescript"
except = "src/ui/dialog.tsx"
rule = { any = [{ pattern = "<Dialog $$$P>$$$C</Dialog>" }, { pattern = "<Dialog $$$P />" }] }

[[checks]]
id = "roles-in-auth"
description = "Nothing outside auth/ compares a user's role"
kind = "code"
language = ["python", "typescript"]
except = "auth/**"
rule = { any = [{ pattern = "$U.role == $R" }, { pattern = "$U.role === $R" }] }

[[checks]]
id = "orders-are-audited"
description = "A function that writes to orders also calls audit()"
kind = "code"
language = "python"

[checks.rule]
kind = "function_definition"
has = { pattern = "orders.insert($$$A)", stopBy = "end" }

[checks.rule.not]
has = { pattern = "audit($$$A)", stopBy = "end" }
```

- **`language`** is one or a list of `rust`, `python`, `typescript`, `tsx`, `javascript`, `go`, `csharp`, `java`, `kotlin`, `ruby`, `php` and `c`. `typescript` covers `.tsx` files too. The scripts of an HTML page are read as JavaScript, or as their `lang` says.
- **`rule`** and its companions `constraints`, `utils` and `transform` are ast-grep's. `message` can name what the pattern caught (`$METHOD`). `fix` isn't read: a check reports, it doesn't edit.
- A match is reported at its first line, and `gittem-allow: <check id>` works there as for the other kinds. So does `# ast-grep-ignore: <check id>`.
- Each file is parsed once for all the rules, and only when it has the words they need.
- A rule sees one file at a time. "This name is imported elsewhere" stays a `command` check.

**An `sgconfig.yml` at the root** is read too. Each of its rules becomes a check with its own `severity` (`error` is an `error`; `warning`, `info` and `hint` are a `warn`; `off` is off), `files` and `ignores`, next to those in `gittem.toml` or without any. They run in `gm check`, `check_changes` and the hub, and can have [known violations](#known-violations). The findings are those of `ast-grep scan`, except in the folders and large files gittem never checks (above). A rule in another language (CSS, Swift, …), one that isn't valid in the grammars gittem has, and `customLanguages`, `languageGlobs` and `languageInjections` are left out, and the report's notes say so.

## What a change brings along

Some rules are about the change, not the code: a new migration comes with its rollback, an edited schema with regenerated clients, a price change with a word in the pull request.

```toml
# gittem.toml
[[checks]]
id = "migration-has-rollback"
description = "Every new migration has a rollback script"
kind = "change_together"
when = { added = "migrations/*.sql" }
require = "migrations/rollback/{name}"

[[checks]]
id = "schema-has-client"
description = "An edited schema comes with regenerated clients"
kind = "change_together"
when = { any = "schema.graphql" }
require = "clients/**"

[[checks]]
id = "billing-impact"
description = "Changes to pricing say what customers will see"
kind = "change_together"
when = { any = "src/pricing/**" }
require_section = "Billing impact"
severity = "warn"

[[checks]]
id = "command-has-page"
description = "A new command has a page, and a removed one loses it"
kind = "change_together"
when = { added = "commands/*.py", deleted = "commands/*.py" }
require = "docs/reference/{stem}.md"
```

- **`when`** says what happened to which files: `added`, `modified`, `deleted` or `any`, each with a glob or a list. A file renamed within the glob is `modified`; moved into it from elsewhere it's `added`, and moved out it's `deleted`. `except` leaves files out.
- **`require`** is a path or glob, or a list where one is enough. With `{name}` (`003.sql`), `{stem}` (`003`) or `{dir}` (`migrations`) in it, each triggering file needs its own. Without, one changed file that matches is enough for the whole change. A deleted file counts only when the trigger was deleted too.
- **`require_section`** is a heading in the pull request's description, of any level, with text under it. Until there is a description to read, the check is `open`: it doesn't fail, and says what to write. Give `gm check` the description with `--body-file FILE` (`-` for standard input); in CI: `printf '%s' "$BODY" | gm check --body-file -`.

An exception is `gittem-allow: <check id> <reason>` in a comment in the triggering file. Without a reason it doesn't count.

What is missing shows in `gm check` and `check_changes`; before an agent stops ("Still open for this change: …"), for files it edited; and in the [ready to merge](cli.md#ready-to-merge) answer, read from the base branch's rules: an `error` holds the pull request up, a `warn` is something to look at.

## Examples

`valid:` and `invalid:` hold code as a string or a list. gittem runs the rule on them every time it runs the rule, and the check fails at its own severity when it accepts an `invalid` example or reports a `valid` one, so a pattern with a mistake in it is noticed. An example is read as a file of the type the first of the `paths` names (`**/*.py` is Python). For `forbid_file`, an example is a path. They work for `forbid_pattern`, `require_pattern`, `forbid_import`, `max_lines`, `forbid_file` and `code`.

## Known violations

A rule switched on in an old repository meets code that already breaks it. Record that code, and the rule can be an `error` for new code from the first day:

```sh
gm check --record no-console-log            # write today's violations to .gittem/known/no-console-log.txt
gm check --record no-console-log --shrink   # after fixing some: lower the counts, never raise one
```

The file has one line per file, `count path`, and is committed with the rule. From then on:
- a file with more violations than its count fails, with all of them listed (a count can't tell which one is new);
- a file with fewer fails too, and says to run `--shrink`, so the list only gets shorter;
- a file that is gone but still listed fails the same way.

Reports say how many known violations are left, and **Agent context → Checks** shows each list with its history. Kinds that look at files one by one can be recorded: `forbid_pattern`, `require_pattern`, `forbid_import`, `max_lines`, `forbid_file` and `code`.

## Rules that do nothing

A report also names, without failing, the parts of a rule that have no effect:
- a check whose `paths` match no file (a typo such as `srcs/**` passes for ever), or a single path among them that matches none;
- an `except` that covers no file of the rule;
- a `gittem-allow: <check id>` where nothing breaks the rule (`all` isn't reported);
- a file in `.gittem/known/` for a check that doesn't exist.

A check of the change names only the `gittem-allow:` comments in changed files, and the rest when `gittem.toml` itself changed.

An `immutable` check whose base can't be found fails once, at its severity, with the reason. Without git, or before the first commit, it is skipped.

## Tree vs change

- **Whole tree** (`gm check --all`, `mode=tree`) checks every file.
- **Change** (`gm check`, `mode=change`, the default for the CLI and MCP) checks only the files changed against the base. That covers files committed since the merge-base of `--base` (or `base:`, else [the base branch](cli.md#the-base-branch)) and HEAD, plus staged, unstaged and untracked (not ignored) files. `require_file` checks only directories that contain a changed file. In a repo with no commits yet, every file counts as changed. Outside git, the change mode falls back to the whole tree and says so in `base_note`.

`immutable` always compares to the base, in both modes. `forbid_pattern` in change mode reports every matching line of a changed file, not only the lines that changed. `commit_message` checks the commits from the merge-base to HEAD, so only in change mode; the whole tree has no commits of its own, and the check is skipped there.

## CLI, hooks and CI

```sh
gm check                      # the change vs main (or `base:`); human-readable
gm check --base origin/main   # CI on a branch
gm check --all --json         # whole tree, JSON (same shape as GET /api/checks)
gm check --repo path/to/repo
gm check --record ID          # record today's violations of a check (see Known violations)
```

Exit codes: `0` means OK (warnings allowed, or there is no checks file), `1` means an `error` check failed, `2` means the checks file is invalid.

Git hook (`.git/hooks/pre-commit`, then `chmod +x`):

```sh
#!/bin/sh
exec gm check --base HEAD
```

For a pre-push hook, use `gm check --base origin/main`.

Commit message hook (`.git/hooks/commit-msg`, then `chmod +x`), for `commit_message` checks:

```sh
#!/bin/sh
exec gm check --message-file "$1"
```

`gm check --message-file FILE` (or `-` for standard input) checks one message against the `commit_message` checks, leaving out the editor's `#` comment lines and the diff `git commit --verbose` adds, and exits `1` when an `error` check fails. In CI, check a pull request's title the same way, since a squash merge makes it the commit message: `printf '%s\n' "$TITLE" | gm check --message-file -`. Agents can do the same before committing with the `check_changes` MCP tool's `message` argument.

## Suggestions from prose rules

`GET /api/rules` drafts a check for each prose rule that can be checked by machine, under `suggested_checks`. It recognizes these kinds of rule:
- package managers ("use pnpm, not npm")
- file length ("keep files under 400 lines")
- immutable paths ("never edit migrations")
- import boundaries ("`crates/` must not import from `web/`")
- required files ("every package has a README")
- files that must not be committed ("never commit .env files")
- forbidden code ("no `console.log` in `src/`")
- license headers
- things that change together ("when you change `schema.graphql`, regenerate `clients/`"); in a rule file limited to `paths:`, "update `docs/api.md`" is drafted with those paths as its `when:`

The hub runs each draft on the whole repository and gives what it found as `today`: `{ violations, files, advice }`. None: `severity: error` is safe. Up to 10: fix them with the rule. More: record them.

Each draft is a YAML item to review and paste. A prose rule counts as enforced (`enforced_by` on each rule) when a check's `source` names its file and line, or when the check's `description` says the same thing.

This repository has its own `gittem.toml` as a working example.

## Generated files

`generated-files` is a check of gittem's own, with nothing to write in the file. When a change edits an output of a [generator](config.md#generate) and none of what the generator reads, the edit was made by hand, and the next run undoes it. The check names the generator, its inputs and the command:

```
FAIL  generated-files  Generated files are changed by their generators, not by hand  (1 violation)
      web/src/api.ts  written by the generator `api-client` from `api/openapi.json`, none of which changed: change those, then run `gm generate api-client`
```

It fails for declared generators, and warns for recognized ones, where only files that say they're generated count. What a generator wrote in this worktree is never reported, nor is a change that also touches a lockfile: a new version of a generator writes something new. It runs on changes, not on the whole tree.

## Credentials in a change

`credentials` is a check gittem adds itself, with or without a checks file. It reads the lines a change adds, in the checkout and in the branch's own commits, and never shows a value: only the file, the line, what it is and its first four characters (none for a value shorter than 16).

```
FAIL  credentials  A change adds no credentials  (1 violation)
      shop/mail.py:12  a SendGrid key, starting `SG.x`
```

| Found | How sure |
|---|---|
| Tokens and keys with a format of their own: AWS, GitHub, GitLab, Slack, live Stripe, Google OAuth, Anthropic, OpenAI, npm, PyPI, crates.io, SendGrid, Telegram, DigitalOcean, Hugging Face, Linear, Shopify, Vault, Databricks, Grafana, Sentry, Azure storage, age | fails |
| A private key with its content, unless it's encrypted | fails |
| A value of the project's [secrets](../guide/secrets.md), also in base64, hex or a URL. Only `gm check` and `gm verify` compare with them: the hub doesn't open the secrets store by itself | fails |
| An address with its password (`postgres://shop:…@db.shop.io`), when the host isn't this machine, a private network or an example | fails when the password looks random, else warns |
| Google API keys, which are public in many apps, and signed tokens (JWT) | warns |
| Random-looking text given to a name such as `token`, `password` or `api_key` | warns |

Not reported: example keys from documentation, placeholders, UUIDs, hashes, names that are public (`publicKey`), what lockfiles hold, and a line that only moved. In tests, examples and documents, guesses and private keys are left out too, since those are made up nearly always.

**What to do.** Take the value out of the file. A person stores it with `gm secrets set NAME`, and `gm run -- <command>` gives it to the program that needs it.

- A commit has it, and it isn't pushed: take it out of that commit, too. A later commit that deletes the line leaves it in the history, so the check still fails.
- It is pushed: revoke it where it was made. Once it's gone from the files the check passes and says so in its note, and the inbox keeps an item for the branch.

**A made-up value**: `gittem-allow: credentials made up for the docs`, on the line or above it. `gm check --only credentials` runs this check alone.

**With gitleaks.** gittem reads the repository's `.gitleaks.toml` and `.gitleaksignore`, and `gitleaks:allow` in a line, so what you decided there holds here. Rules in that file are used in place of the formats above, or next to them with `useDefault = true`. gittem doesn't run gitleaks. It doesn't read a file that one extends, allowlists for single built-in rules (`targetRules`), or expressions Rust's `regex` can't.

An entry sets the severity, or leaves files out:

```toml
# gittem.toml
[[checks]]
id = "credentials"
description = "No credentials in the code"
kind = "credentials"
severity = "error"
except = ["fixtures/**"]
```

**How often is it right?** Read as if one change had added them whole, 41 public repositories (143,540 files) gave 10 findings: 3 real keys, two of them public on purpose, and 7 that are examples, test keys or meant to be public. Two of the 7 failed the check, the others only warned. Its rules were adjusted on these repositories. What it misses there wasn't counted.

**Limits.** It runs on changes, not on the whole tree (`--all`). It reads the newest 200 commits of a branch, not the content of merge commits, and no untracked file over 2 MB. It can't tell a revoked credential from a live one.

## Breaking changes to contracts

`contract-breaks` is a check of gittem's own too. When a change touches a contract, it compares both versions by the rules of the format and reports what breaks someone:

```
FAIL  contract-breaks  A change keeps the contracts others rely on  (1 violation)
      graph/schema.graphql:2  `Author.name` removed: used by web/author.graphql:3. Instead: keep the field, marked `@deprecated`, until no query selects it
```

It fails when something is sure to use what broke, and warns when no user was found: one outside the repository may still break. It runs on changes, not on the whole tree, and reads only contract files and files that serve routes.

| Contract | Breaking | Not breaking |
|---|---|---|
| OpenAPI 2, 3.0 and 3.1 | an operation removed; a parameter or request field newly required, or accepting less (a type, an enum value, a tighter limit, a first limit or list of values); a response that loses its body; a response field removed or no longer always there, or a value readers don't know | an optional request field, a new response field, a new operation, a reordered or moved schema |
| AsyncAPI 2 and 3, JSON Schema | a channel or message removed; for events and schemas, what breaks their readers or their writers as above | an optional field added |
| GraphQL | a type, field, argument, enum value or union member removed; an argument or input field newly required, also by losing its default; a field that can now be null; a type changed | a field, type or optional argument added; a nullable field made non-null |
| protobuf | a field's number or type changed to one that reads differently; a number used again for something else, as when a field is put in the middle and the rest are renumbered; an enum value, service or call removed; a call's messages or streaming changed | a new field; a type changed to one with the same encoding |
| Routes read from code | a route or GraphQL field removed, or its method changed, and nothing else serves it | a route moved to another file or behind another mount |

A change the rules can't settle is listed as unclear in the check's note and never fails it: an enum value added to a response, a protobuf field removed with its number reserved, or renamed, a schema gittem can't follow, a contract that says it's unstable (`v1beta1`, `alpha`, `internal`, `x-stability-level: beta`, `x-…-state: Alpha`, a file named `_private…`).

**Who uses it.** Files of this repository, and lines that other worktrees of the clone add and haven't merged. A query that selects a removed GraphQL field, a call of a removed protobuf method and a call of a removed route are "used by", and make the check fail. For a field of a request or a response, files that have the operation's path and name the field are "may be used by"; so are calls that don't send a field that is now required. Those only warn.

**When the break is meant**, either is enough, and it doesn't come back:

- a commit that says it's breaking: `feat(api)!: …` or a `BREAKING CHANGE:` footer. It accepts what that commit breaks, not what others on the branch do.
- `gm check --record contract-breaks`, which writes the breaks of the change to `.gittem/known/contract-breaks.txt`, one per line, to commit and review.

To make it always fail, or to leave files out, add it to the checks file:

```toml
# gittem.toml
[[checks]]
id = "contract-breaks"
description = "The public API stays compatible"
kind = "contract_breaks"
severity = "error"
except = ["internal/**"]
```

`enabled = false` switches it off. `gm check --json` has every change under `contracts`, with its users and what accepted it.

A file that writes down its limits for the first time, on more than eight request fields at once, is one break and not one per field.

**Limits.** A `$ref` to another file isn't followed, so a specification split over several files is compared only in the files that hold whole contracts. Only successful responses are compared; security schemes and callbacks aren't. Schemas a tool builds from code (zod, Pydantic) are seen only through the file it writes. A change of more than 400 contract files, or 6 MB of them, is compared in part, and the note says so.
