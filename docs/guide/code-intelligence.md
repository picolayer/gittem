# Code intelligence

An agent that greps and reads whole files spends most of its context on code it doesn't need. gittem keeps an index of every function, class and import in the repository, so an agent can ask for the code behind an issue, read one function, see who calls it and from where, and change it by name. People get the same answers on the Code page. It helps agents finish with fewer tokens and turns, and helps you see what a change reaches before you make it.

| | |
|---|---|
| GUI | **Code → Code**: symbol search, each symbol's definition, references, blast radius, the work in flight that uses it, and why it's like this |
| CLI | [`gm explore`](../reference/cli.md#gm-explore), [`gm index`](../reference/cli.md#gm-index), and every tool below as [`gm tool NAME`](../reference/cli.md#gm-tool) |
| MCP | [`explore`](../reference/mcp.md#explore), [`read_symbol`](../reference/mcp.md#read_symbol) and [`find_references`](../reference/mcp.md#find_references) are listed by default; the others through the `gittem` tool ([which tools an agent sees](../reference/mcp.md#which-tools-an-agent-sees)) |
| API | [`/api/code/*`](../reference/api.md#routes) and `POST /api/edit` |

## Which tool answers what

| Question | MCP tool | CLI | API |
|---|---|---|---|
| Where is the code for this issue or task? | `explore` | `gm explore "…"` | `POST /api/code/explore` |
| Where is this name defined? | `search_symbols` | `gm tool search_symbols query=…`, `gm index --find NAME` | `GET /api/code/symbols?q=` |
| Show me this function | `read_symbol` | `gm tool read_symbol name=…` | `GET /api/code/symbols?q=`, then the file in your checkout |
| Who calls it, and from which function? | `find_references` | `gm tool find_references name=…` | `GET /api/code/references/:id`, `/api/code/elsewhere` |
| How far does a change to it reach? | `symbol_context` | `gm tool symbol_context name=…` | `GET /api/code/symbols/:id` |
| Where is code shaped like this? | `ast_search` | `gm tool ast_search pattern=…` | `GET /api/code/ast` |
| What's in this folder? | `repo_map` | `gm tool repo_map path=…` | `GET /api/code/map` |
| What's in this file? | `file_outline` | `gm tool file_outline path=…` | `GET /api/code/file` |
| How big is the repository, in which languages? | `code_summary` | `gm index` | `GET /api/code/summary` |
| Replace, delete or rename this function | `edit` | `gm tool edit action=…` | `POST /api/edit` |

`gm tool` runs the same code as the MCP server and prints the answer an agent gets, so you can try anything here from a shell. `gm explore` and `gm index` index the repository in-process and need no hub.

## From an issue to its callers

A report says the worktree trash ignores its setting. Paste it into `explore`:

```text
$ gm tool explore query="The trash keeps removed worktrees for 3 days, but trash_days in worktrees.yaml is ignored when purging" limit=3 budget=700
1. crates/gm/src/worktree/remove.rs  (words: trash_days, trash, days, purging, worktrees, removed)
   232-241 purge_trash  pub fn purge_trash(repo: &Repo, days: u64) -> usize
   220-229 trash  pub fn trash(repo: &Repo) -> Vec<TrashEntry>
   270-330 restore  pub fn restore(repo: &Repo, id: &str) -> Result<PathBuf>
2. crates/gm/src/worktree/mod.rs  (words: trash_days, trash, days, purging, worktrees, ignored)
   408-423 TrashEntry  pub struct TrashEntry
   …
3. crates/gm/src/hub/lifecycle.rs  (words: trash_days, trash, days, purging, worktrees, yaml)
   …

The best matches' code:

crates/gm/src/worktree/remove.rs:232-241  function purge_trash
231	/// Delete trash entries older than `days`.
232	pub fn purge_trash(repo: &Repo, days: u64) -> usize {
233	    let cutoff = now_ms().saturating_sub(days * 86_400_000);
…
(5 more of the symbols above didn't fit the budget of 700 characters: read_symbol them by name.)
```

Each file says why it's there, and the code of the best symbols comes within the budget. The function takes `days` as an argument, so the question is who passes it. `read_symbol purge_trash` gives the whole function with its doc comment, and `find_references` gives its callers, each under the function it's in:

```text
$ gm tool find_references name=purge_trash
function purge_trash — crates/gm/src/worktree/remove.rs:232  pub fn purge_trash(repo: &Repo, days: u64) -> usize
2 uses shown in 2 files; 1 more same-name matches in files that don't import its file are left out (all: true shows them); matched by name, not checked by a language server: rust-analyzer stopped

crates/gm/src/worktree/remove.rs
  in remove
    216	purge_trash(repo, cfg.trash_days.unwrap_or(3));
crates/gm/src/worktree/mod.rs
  in (top level)
    44	pub use remove::{delete_in_background, landed, purge_trash, remove, resolve, restore, teardown, trash};
Not covered: other repositories, deployed clients, and names built at run time.

Also used where this checkout doesn't show it, on other branches and in open pull requests (a removal or rename breaks these too):
- worktree `fix/empty-trash`: crates/gm/src/worktree/cli.rs:472
```

Read the header before trusting the list. Here no language server checked it, and one same-name match was left out, in a file the index doesn't link to `remove.rs` through its imports. `all: true` shows it, and it is a real caller, the hub's own cleanup:

```text
$ gm tool find_references name=purge_trash all=true
…
crates/gm/src/hub/lifecycle.rs
  in spawn_upkeep
    353	wt::purge_trash(&repo, cfg.trash_days.unwrap_or(3));
```

To check for every place with the same default, search by shape instead of by name:

```text
$ gm tool ast_search pattern='$X.unwrap_or(3)' lang=rust
`$X.unwrap_or(3)` in rust: 3 matches in 3 files (parsed 3 files in 13 ms)
crates/gm/src/hub/lifecycle.rs:353	cfg.trash_days.unwrap_or(3)
crates/gm/src/mcp/views.rs:368	c["vulns"]
	        .as_array()
	        .into_iter()
	… (12 lines)
	[$X=c["vulns"] .as_array() .into_iter() .flatten() .map(|v| match v["severity"].as_str() { Some("critical") => 0, Some("hig…]
crates/gm/src/worktree/remove.rs:216	cfg.trash_days.unwrap_or(3)
```

Both callers pass the setting through, so the next place to look is where `cfg` is read. The agent read one function and a handful of call sites, not three whole files. The last line of `find_references` also says that another worktree starts calling `purge_trash`: rename it, and that branch breaks when both merge.

## The tools

**`explore`** takes a question, a task or a whole issue, tracebacks and links included, and returns the files to read, best first. Each file is scored on its path, the names it defines, its declarations and doc lines and its text; what the question names exactly (a path, `Class.method`, an identifier written as code, an HTTP route, a deployable such as "the billing worker") counts most; the dependency graph lifts the code the best matches use and are used by. Tests rank after code unless you pass `tests`. No model is involved, so the same tree and question give the same answer. The answer says how sure it is: `high` when the first file matches a name the question gives and leads the rest, `medium` when it leads on its words alone, `low` with what to try instead when nothing stands out (`gm explore --json` returns this as `confidence`). If explore misses your apps or test helpers, list them under `[explore]` in [`gittem.toml`](../reference/cli.md#project-settings). Ranking in detail: [`explore`](../reference/mcp.md#explore).

**`read_symbol`** returns one function, method, class or type with its doc comment, attributes and line numbers. `Class.method` and `Type::method` work; `path` picks among same-name definitions; up to three definitions sharing a name come back together (an interface and its implementation). A class longer than `max_lines` (300) comes back as its members' signatures. A function only generated code defines is read from the generated file, marked as such.

**`find_references`** groups uses by file and by the function each one is in. A use inside a nested function names the functions around it (`make_parser._parse`). After the code it lists what a rename or a removal would also miss:

| Section | What it holds |
|---|---|
| As `leafCount`, the name GraphQL or JSON gives it | uses of `leaf_count` in other languages, under the name they write it with |
| It handles the route | code that has the path of the handler's route in a string |
| Named in strings, not calls | string literals that are the name: `patch.object(Mailer, "send_digest")`, `getattr`, lists of names |
| Named outside code | templates, config (YAML, TOML, JSON, INI, XML) and SQL that name it as a word, each file labelled |
| In generated code | uses in files the index leaves out as generated, when no language server answered |
| Docs name it | one line: how many lines in which docs |
| Also used where this checkout doesn't show it | other worktrees and open pull requests that start using it, and what the target branch gained since you branched |
| Not covered | other repositories, deployed clients, names built at run time |

The extra sections match the name as a word, so a common name such as `add` brings many unrelated lines.

**`ast_search`** finds code by its shape with [ast-grep](https://ast-grep.github.io/) patterns: `$X` matches one node, `$$$` any number, and formatting and comments don't matter. `lang` and `path` narrow it. Matches come in file and line order, 50 a page (`limit` up to 500); when there are more, the answer says which `offset` to pass next:

```text
$ gm tool ast_search pattern='$X.lock().unwrap()' lang=rust path=crates/gm/src/hub limit=3
`$X.lock().unwrap()` in rust: 224 matches in 29 files (parsed 29 files in 15 ms); 3 shown (from 0): pass offset=3 for the next ones, or narrow it with `path` or `lang`
crates/gm/src/hub/api/verify.rs:135	VERIFYING.lock().unwrap()
crates/gm/src/hub/api/verify.rs:141	VERIFYING.lock().unwrap()
crates/gm/src/hub/api/verify.rs:263	hub.team.peers.lock().unwrap()
```

**`search_symbols`** is a fuzzy search over definitions by name; a query of several words that matches no name falls back to `explore`'s best symbols. **`symbol_context`** gives a symbol's definition, its references grouped by file and the files it impacts. It counts every use of the name across the index, so treat it as an upper bound; `find_references` is the narrower answer. When a name has several definitions, both return the candidates instead of guessing: call again with `id` or `path`.

**`repo_map`** lists a folder's most depended-on files first, each with its main signatures, within `budget` bytes (8,000 by default). **`file_outline`** gives one file's functions, classes and methods with line ranges, signatures and the first sentence of each doc comment, a page of about 8 KB at a time. **`code_summary`** (or `gm index`) gives file, symbol and language counts, the commit the index was built at, and the files it left out by reason.

**`edit`** changes code by its anchor instead of by matching text, so a line that moved or a snippet that occurs twice doesn't throw it off. The anchor is `path#function`, `path#Class.method`, a block such as `path#Class.method > for[0]`, or `path:LINE` for the innermost block or function at that line.

| Action | Does |
|---|---|
| `replace` | puts `code` in place of the function, class or block, indented to fit; its doc comment and attributes stay unless `code` brings its own |
| `insert_before`, `insert_after` | adds `code` next to it, with the blank lines its neighbours have |
| `delete` | removes it, refused while it is still used, with the uses listed |
| `rename` | asks the language server for every use and shows the change without writing it |
| `apply` | writes a rename's preview once, within 30 minutes; refused if any of its files changed since |

```text
$ gm tool edit action=delete anchor='crates/gm/src/worktree/remove.rs#trash'
Error: `trash` is still used in 11 places (by its name in files that import `crates/gm/src/worktree/remove.rs`; no language server answered, so some may be another `trash`): crates/gm/src/worktree/remove.rs:83, … Change or remove those first; `find_references` lists them. Nothing was deleted.
```

Every edit is refused when it would leave a file that parses now unparsable, or change a file whose header says it's generated. A rename without a language server is refused rather than guessed. Every action and its output: [`edit`](../reference/mcp.md#edit).

## How the index works

**What is parsed.** The hub parses each file with tree-sitter into its definitions (functions, methods, classes, structs, enums, traits, interfaces, types, constants, modules), each with its signature and first doc line, and the names it uses. Imports become a file-level dependency graph.

| Language | Files |
|---|---|
| Rust | `.rs` |
| Python | `.py` |
| TypeScript | `.ts`, `.mts`, `.cts`, `.tsx` |
| JavaScript | `.js`, `.jsx`, `.mjs`, `.cjs` |
| Go | `.go` |
| C# | `.cs` |

The index leaves out what `.gitignore` ignores, hidden files and folders, `node_modules`, `target`, `dist`, `build`, `vendor`, `.venv`, `venv` and `__pycache__`. It also leaves out generated files (by name, such as `*.pb.go`, `*_pb2.py`, `*.Designer.cs` and `generated/` folders, or by a `@generated`, `<auto-generated>` or `Code generated … DO NOT EDIT` header), files over 8 MB, minified JavaScript and TypeScript, and files that aren't UTF-8 or didn't parse. `code_summary` counts them under `unparsed`.

**Staying current.** The hub watches every project and its worktrees. When writes go quiet it reindexes: 0.15 s after a save, 0.8 s after a burst such as a checkout, and at most 5 s while writes go on. It parses again only the files whose size or modification time changed. A symbol keeps its id while its file, container, name and kind stay the same. A cold start reads earlier parses from a cache keyed by each file's content (`~/.gittem/cache/parse/`, one per repository, shared by its worktrees; `GITTEM_PARSE_CACHE=0` turns it off). The index is kept packed, with the files' text compressed: about 1.5 to 2 KB per symbol, text and all, so 150,000 symbols take about 300 MB. Pages and tools answer from memory and never wait for a scan ([daemon](../reference/api.md#daemon-watching-not-rescanning)).

**Your checkout and the index.** The index is of the project's checkout, the folder added to the hub. Code that an agent reads comes from its own checkout: `read_symbol`, `file_outline` and `explore`'s code are parsed from the agent's files, and `find_references` and `ast_search` read the files the agent changed. Search results and the rest of the references come from the index. An agent working in a worktree is told so once per session:

```text
gittem's index is of `~/src/gittem` (main at 4445cafb03), not of your checkout `~/src/gittem.worktrees/fix-empty-trash`: `read_symbol` and `file_outline` read your copy, but search results and references don't include changes made only here.
```

**What an answer can be missing.** Every answer from the index carries an [`x-gittem-index`](../reference/api.md#what-an-answer-may-be-missing-x-gittem-index) header: whether the index is `current`, `behind` (files changed after the last build, or a build is running) or `unwatched`, the files the answer cites that changed on disk since they were read, and the files it couldn't index where they matter to this answer. The MCP server turns it into a second text part under the answer, only when something may be missing:

```text
`billing/invoice.py` has changed on disk since gittem indexed it: lines here may be off, so read it before editing. 12 other files changed since the last index and aren't in this answer yet: `billing/tax.py` and 11 more. gittem is reindexing now. gittem couldn't index `data/rates.py` (over 8 MB), so anything in it is missing here.
```

`gm tool` prints the answer without this part; read the header from the API, or call the tool through `gm mcp`.

**When a language server checks references.** Names alone can't tell two `save` methods apart or follow an alias. For TypeScript and JavaScript, Python, Rust and Go, `find_references` first asks the language's own server: tsserver from the project's `node_modules/typescript`; `ty server`, rust-analyzer and gopls from the project's `.venv` or `node_modules/.bin`, else `PATH` (rust-analyzer also `~/.cargo/bin`, gopls also `GOBIN`, `GOPATH/bin` and `~/go/bin`). A server starts on the first question about a checkout, stays running, and stops after 20 minutes without questions; at most three run at a time. `edit` uses the same servers to find uses before `delete`, and needs one for `rename`. The header of `find_references` says which answer you got:

| Header | Means |
|---|---|
| `N uses in M files (exact, from gopls)` | the server listed the uses, and no file that imports the definition and uses the name is missing |
| `… confirmed by <server>, and N more … which <server> didn't confirm: not exact` | the server missed files that import it and use the name; they follow under `Unconfirmed` |
| `Not exact: <server> is still loading this project, so these are name matches.` | the first query in a checkout loads the project; ask again in about 30 s |
| `matched by name, not checked by a language server: <reason>` | no server answered (none installed, C#, Java, Kotlin, Ruby, PHP or C, or it failed); same-name matches in files that don't import the definition are left out, and `all: true` shows them |

## In the GUI

**Code → Code** has three tabs. **Symbols** searches definitions by name; open one to see its references, each with its line, its blast radius (the files that depend on it), **Used by work in flight** (other worktrees and open pull requests that start using it) and **Why it's like this** (its notes, the commits that changed it and the docs that name it, see [context and notes](context.md#why-code-is-like-it-is)). **Files** lists every indexed file with its language, symbols, lines and fan-in and fan-out. **Graph** draws the file dependency graph. `explore`, `ast_search`, `repo_map` and `edit` answer in text sized for an agent and have no page of their own. The other code pages (services, dependencies, design system) are in [Codebase](codebase.md).

## Limits

- Eleven languages are parsed (above); `gm index` and `gm onboard` say how many files are in others. Files in other languages have no symbols, and `explore` doesn't rank them; `find_references` still names them when they mention the name as a word in config, templates or SQL.
- Without a language server, and always for C#, Java, Kotlin, Ruby, PHP and C, references are matched by name: a same-name symbol elsewhere can be counted, and a real use in a file the index doesn't link through its imports is left out, as in the example above. Read the header, and pass `all: true` before you remove or rename something.
- `symbol_context` counts every use of the name, including same-named symbols elsewhere.
- In a worktree, search results and references come from the indexed checkout, plus the files you changed.
- `find_references` can't see other repositories, deployed clients or names built at run time, and says so.
- `explore` ranks by text, names and the graph. A vague question gets a vague answer, and says so.
- Rename needs a running language server for the file's language. `edit` doesn't work on whole files or folders.

## How much it saves

On five public repositories, reading one function, finding its callers and searching by shape took fewer tokens than ripgrep and reading files. The method and the numbers per repository are on [gittem.com/benchmarks](https://gittem.com/benchmarks/#read).

## See also

- [The agent's view](agents.md): where these tools sit in an agent's workflow.
- [Context engine, hooks and notes](context.md): what the agent is told about the code it reads and edits, without asking.
- [Change shared code](../walkthroughs/change-shared-code.md): rename or change code that other code depends on.
- [Fix a bug](../walkthroughs/fix-a-bug.md): from an issue to a merged pull request.
