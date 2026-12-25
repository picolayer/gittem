# gittem spec — The context engine

Part of the [gittem spec](../VISION.md) · Draft v0.4

## 20. The context engine

An agent gets context in two ways:
- **It asks for it:** it searches, reads files and calls MCP tools. That costs turns and tokens, and it only works when the agent knows what to ask.
- **A tool gives it:** an instruction file, or a hook that adds notes. That only works when the tool knows what matters at that moment.

Most agents get the first, plus a few static files.

gittem already knows most of what matters at any moment:
- the code graph and the services map;
- the notes and architecture docs that describe the code;
- the rules and checks that apply;
- the change in progress and its blast radius;
- what teammates and their agents have in flight;
- what failed last time.

The context engine decides what each moment needs, using rules rather than a model. It delivers that through the agent's own hook points, within a budget, says why each item is there, and records what it delivered. The same repository state and the same moment always produce the same context.

This builds on:
- memory ([§7.4](03-agents-and-devices.md#74-shared-memory-and-playbooks-c4));
- the context-tool platform and its injection points ([§11.5](07-integrations.md#115-context-tool-platform-f5));
- architecture docs ([§19](13-architecture-docs.md#19-architecture-docs-that-stay-true)).

### 20.1 Notes anchored anywhere in the tree

A note is a decision, rule, gotcha, concept, question or lesson about the code. The tools that have notes today anchor them to a file or a named symbol. gittem anchors them to any node of one tree. The tree runs from the repository down through folders, files, classes and functions to a block inside a function. Two kinds of anchor sit outside the tree: patterns, and entities of the system.

| Anchor | Written as | Example note | What it watches |
|---|---|---|---|
| Repository | `.` | "The web app never calls the payments API directly." | nothing; it's reviewed on a schedule |
| Folder | `src/app/ingest/` | "Everything here runs in Lambda: no local disk." | the folder's public surface |
| File | `src/app/ingest/handler.py` | "Imported by the device simulator; keep it free of AWS imports." | the file's public surface |
| Symbol, at any depth | `src/app/ingest/handler.py#Batcher.flush` | "Must stay idempotent: SQS retries it." | its body |
| Node inside a symbol | `…#Batcher.flush > for[0]`, or `…#Batcher.flush { for $_ in range($N): $$$ }` | "3 retries to match the device firmware's backoff." | the node's text |
| Pattern | `datetime.now() in src/app/**` | "Use `utc_now()`: local time breaks the rollups." | each place it matches |
| Entity | `table:orders`, `route:POST /api/otp`, `graphql:things`, `unit:ingest-lambda`, `env:STRIPE_KEY`, `dep:requests` | "Only billing writes `orders.status`." | its definition: a migration, a contract, a manifest |

**Addressing a node inside a symbol.** A selector names the path of syntax-node kinds from the symbol down, such as `> for[0] > if[1]`. It can also be a structural pattern, which survives edits around the node. Both are stored with a **fingerprint** of the node's text, with comments and whitespace removed.

**When the code changes**, gittem resolves each anchor in this order:
1. **Unchanged:** the selector resolves, and the fingerprint matches.
2. **Moved:** the fingerprint is found elsewhere, through git's rename detection and a close match of fingerprints. The anchor is updated in the same change.
3. **Needs a look:** the selector resolves, but the text changed. The note is shown with the diff to whoever changes that code.
4. **Orphaned:** nothing resolves. The note appears in the review of the change that removed its code.

**What a note watches** depends on what it's attached to:
- A note on a function watches the function's body.
- A note on a folder, file or class watches its public surface, the same one the [changelog](../guide/changelog.md) compares. Otherwise every edit inside it would make the note stale.
- A note can choose what it watches instead: `watch: body`, `watch: surface` or `watch: none`.

**Notes apply downward and to what code uses.** A note applies to its node and everything inside it. An agent at a node gets three groups of notes, most specific first:
- the notes on the path from the root down to that node;
- the notes on nodes inside what it's editing;
- the notes on what that code uses: the functions it calls, the tables it reads, the routes it calls, the packages it imports.

The last group is the gotcha about an API reaching every caller of that API, which a note tied to one file can't do.

**Built, December 2026:** notes on the repository, folders, files, symbols and blocks (`gm notes`, the MCP `notes` tool, `/api/notes`), with fingerprints that ignore comments, docstrings, whitespace and the symbol's own name, and the four states above. A symbol is followed through git's renames, a rename in place with the same code, and a move to another file under the same name: a method only into a class of the same name, never from code into tests, and not when two candidates tie. A function's decorators count as part of it. Pattern anchors came next (`code: datetime.now() in src/app/**`, `text:` and `regex:`): the hook looks in the one file being read or edited, and the whole checkout is read only to show where a note applies. Then entities (`table:`, `route:`, `graphql:`, `unit:`, `dep:`, `env:`), found by name and through the service map, in the background after each index; only a table's definition is watched for changes. A note on a pattern becomes a draft check (`gm notes to-check`), added turned off.

**Notes can become checks.** A pattern note that a machine can check, such as "no `datetime.now()` in ingest", can become a rule in `gittem.toml`. It's then enforced, not just said.

**Where notes live.** Notes about code live with the code, in `.gittem/notes/` as Markdown with the anchor and fingerprint in front matter. A note written on a branch applies on that branch and merges with it. Notes go through review like code. Notes written by agents start as `proposed` ([§7.4](03-agents-and-devices.md#74-shared-memory-and-playbooks-c4)). The hub indexes them, and adds the memory that isn't about code: people, sessions, incidents and decisions across repositories. `.sgx/notes/` can be imported.

### 20.2 Context at the moment it's needed

| Moment | What the agent gets | Can it block? |
|---|---|---|
| Session start | The rules that apply where it's working, the task, teammates' work on the same files, red CI on the branch, and the change so far | no |
| Prompt | The code, notes and docs for what the prompt names: symbols, files, routes, tables, pasted errors | no |
| Before reading a file | The notes on its path and its nodes, the architecture docs that name it, and its owner; "generated by X" if it's generated | no |
| Before an edit | The notes on the nodes the edit touches, how many callers depend on them, and the rules and checks for that path | yes: a generated or immutable file is refused, with the command to run instead |
| After an edit | The type errors and check violations the edit introduced, the tests it affects, and the docs and notes that name what it changed | no |
| Before a command | For `git push`: whether the change is verified. For a test run: the affected tests | yes, by rule |
| After a failed command | A summary of the failure, the test's flaky history, and the notes on the failing test | no |
| Before stopping | What's left for the change to be done: checks, docs, changelog, notes that need a look | yes, with the reasons |
| Before compaction | What the agent was given and what's still open, so it survives the compaction | no |

**Deterministic.** Selection is rules and graph ranking. No model decides what goes in. Every item carries its reason, such as "a note on `Batcher.flush`, which you're editing", or "this doc names `handler.py`".

**Budgeted.** Each moment and each session has a token budget. An item is delivered once per session unless it changes. Whatever is cut for budget is listed by name, so the agent can ask for it with the MCP `context` tool.

**Recorded.** A ledger keeps every delivery: the moment, the items, their reasons, tokens and latency. Teams can see what agents were told, and benchmarks measure from it.

**Fast.** Hooks run on every tool call. The hub answers from a warm index over a local socket. Targets at the 95th percentile: 30 ms for a file or edit hook, and 100 ms for a prompt.

**One engine, every agent.** Each agent's native hook points carry the context. An agent without hooks gets the same selection through the MCP `context` tool and through `gm context <moment>`: pulled instead of pushed, but chosen the same way.

What the agents' hooks allow, as documented in December 2026:

| Agent | Before a tool call | After a tool call | Prompt and session start | Before stopping | Size cap per message |
|---|---|---|---|---|---|
| Claude Code | Add context; allow, deny or ask; rewrite the call's input | Add context | Add context | Block with a reason, at most 8 times in a row | about 10,000 characters; longer output goes to a file with a preview |
| Codex | Add context; deny; rewrite the input | Add context | Add context | Block; the reason becomes the next prompt | about 2,500 tokens by default, configurable |
| Gemini CLI | Deny; rewrite the input | Append context to the tool's result | Add context at session and agent start | not documented | not documented |
| Cursor | unverified | unverified | unverified | A follow-up message after stopping, reported unreliable | unverified |

Claude Code also signals:
- worktree creation and removal, which lets gittem set up worktrees other tools make ([#5](https://github.com/picolayer/gittem/issues/5));
- file changes;
- compaction, which lets the summary carry what the agent was told.

An MCP server can push messages into a Claude Code session through channels. That covers events, such as CI finishing, but not context at a moment.

The engine budgets each message under the smallest cap of the agent it's talking to. It sends the rest by reference.

**Built, December 2026:** the engine in the hub (`POST /api/context`), the Claude Code hooks (`gm context install claude`), `gm context show` and `ledger`, and the MCP `context` tool. Each moment gives, so far:
- session start: the checkout, the change so far, overlapping work, the PR's CI, unread messages;
- prompt: named files and symbols, then the top files by text;
- read: docs naming the file or a folder of at most 40 files that holds it; generated files;
- edit: users of the touched symbols (found in the agent's own copy of the file), or of the file; rules for the path; refusal for generated files;
- after an edit: the tests using what changed;
- stop: failing rules, changelog, broken doc references, messages; one block.

Notes (X1, X2) are delivered in the read, edit, after-edit and stop moments ([§20.1](#201-notes-anchored-anywhere-in-the-tree)). Type and lint errors after an edit, and the moments before and after a test run, came later ([guide](../guide/agents.md#context-without-asking)). After a compaction or a clear, a session's record of what it was told starts over, so it is told again as each moment comes; after a compaction it first gets the task's state in a few lines ([guide](../guide/context.md#after-a-compaction)). The one thing that helps with any other command that failed came after them ([guide](../guide/context.md#when-a-command-fails)); Claude Code sends failures through an event of its own, `PostToolUseFailure`. **Codex and Gemini CLI hooks, built later in December 2026:** `gm context install codex|gemini` writes each agent's hooks, and `gm context hook --agent` reads each one's events and tools. Codex reads files through its shell and edits by patch. Gemini CLI takes context only after a tool has run, so what it would be told before is held until then. 9 of 9 checks held with the payloads each agent's documentation describes: context, notes on a read file, a refused edit to a generated file, and the ledger under each agent's name. Neither has been run with the real agent yet. On a 30,000-file repository, the hub answers a read or edit hook in 3 ms at the median and 34 ms at the 95th percentile, and a prompt in 65 and 93 ms. The whole hook, process start included, takes 15–17 ms at the median.

### 20.3 What other tools solve, and where gittem stands

The tools in this table, as of December 2026:
- sgx;
- codegraph;
- codebase-memory-mcp (CBM);
- Graphify;
- GitNexus;
- repowise;
- gortex;
- Serena;
- Greptile.

Serena works through language servers. Greptile reviews code as a hosted service.

Each one builds an index, finds code and delivers it to agents. Their benchmarks have a pattern. When a benchmark grades the answers, the tools tie or lose:
- CBM's own paper scores its graph 0.83 against 0.92 for plain grep and read.
- GitNexus measured 22–46% higher cost for the same accuracy.
- Greptile's own review benchmark scores recall but not precision. An independent rerun puts its recall at 53%.

The benchmarks that report large savings don't grade the answers at all, or every arm passes. No tool publishes answer quality across tools at the scale of a real repository. That's the opening gittem should take ([§20.5](#205-benchmarks)).

| Problem | The best approach today | gittem today | Target |
|---|---|---|---|
| **Find the code for a question** | codegraph seeds with full-text search, ranks by personalized PageRank over the graph, and returns verbatim source within a budget. sgx fuses keywords, synonyms and small local embeddings. GitNexus groups results by execution flow. | `explore`: BM25F over paths, names, declarations and text, exact boosts for what the question names, the best symbol and a walk over the dependency graph; the code within a budget. Recall@10 0.83 on the B3 tasks | Grouped by flow, optional local embeddings, ambiguous names refused rather than guessed |
| **Who calls this, and what breaks** | Every tool now records where each edge came from: repowise uses 40 origins, each with a confidence; gortex promotes edges with a language server. GitNexus leaves edges guessed from a name out of impact, says "unknown" rather than "safe" when it finds no callers, and checks its resolver against compilers. | References from tsserver, ty, rust-analyzer and gopls when they are running, by name otherwise and saying so; tests selected by symbol and through conftest fixtures | A resolved call graph with an origin on every edge, upgraded by the type checkers gm already runs; impact that names its lower bound; precision measured against compilers |
| **Context at the right moment** | codegraph's prompt hook gated by confidence; GitNexus and CBM add graph hits to grep before it runs; repowise adds facts after reads and edits and points to the right path after a wrong one; sgx adds notes when a file opens | The hooks of [§20.2](#202-context-at-the-moment-its-needed): session start, prompt, read, edit, command, failure and stop | Every moment in [§20.2](#202-context-at-the-moment-its-needed), with a budget, reasons and a ledger |
| **Notes and decisions** | sgx: notes on a symbol, file, folder or glob with a raw text hash and manual re-anchoring. repowise: decisions on a folder with a lifecycle. gortex: memories on a symbol or file. Graphify: lessons scored by outcome. | `gm notes`: notes on the repository, folders, files, symbols and blocks, followed by fingerprint ([guide](../guide/context.md)) | Anchors at any node, followed by fingerprint ([§20.1](#201-notes-anchored-anywhere-in-the-tree)) |
| **Fresh and complete answers** | codegraph flags stale files by name and re-checks hashes before it answers. GitNexus marks each read current, behind or diverged, and impact as a lower bound. CBM reports which files weren't parsed. | Every answer carries the commit, the pending files, the cited files that changed on disk and what the index couldn't read; agents see a line only when something may be missing (X9, built) | Impact that states its lower bound |
| **Flows and areas** | GitNexus traces flows from scored entry points. Several tools cluster code into communities; sgx's areas are folders. | Repo map by fan-in; services-map units | Flows from real entry points (routes, handlers, jobs, CLI commands) taken from the services map; areas are units, then folders |
| **Beyond code** | CBM links Docker, Kubernetes, Terraform, CI and environment variables to code. GitNexus and gortex match HTTP, gRPC, GraphQL and topic contracts across repos. Graphify reads a live Postgres schema. | Services map, route contracts, dependencies, secrets | Entities as anchors and graph nodes: tables, routes, schemas, units, variables. Contracts across repos ([§18](12-generated-code.md#18-generated-code), [§19](13-architecture-docs.md#19-architecture-docs-that-stay-true)) |
| **History** | repowise: owners by blame, co-change, hotspots, and "why" from ADRs, commits and PRs. CBM: co-change edges. sgx: searches history. | — | Co-change and owners delivered before an edit; "why" answered from notes, commits and PRs |
| **Review of a change** | sgx marks each test passed, failed or not run, from the transcripts. GitNexus and repowise map a diff to its risk. | detect_changes, check_changes, affected tests | The before-stopping moment, plus a PR packet whose test results come from gm's own runs, not transcripts |
| **Teammates and sessions** | sgx relays session summaries between clones | Board, inbox, path leases, conflicts on the hub | Already ahead. Add sessions read from transcripts for agents that don't report |
| **Token-efficient output** | codegraph offers one tool by default, loaded up front; gortex has 21 tools that each take an operation; Graphify answers in `file:line` like rg; CBM pages with cursors | 6 tools listed by default (about 2,000 tokens, against 11,400 for all 52), the rest through one `gittem` tool; `--tools` profiles (X15) | Budgets and cursors on every list; the default set measured against the other tools' |
| **Edit by symbol** | Serena replaces a symbol's body, inserts before or after it, renames through the language server, and deletes only when nothing references it. GitNexus previews a rename, then applies it from a plan token. | `read_symbol` reads by symbol, but edits are by text | Edits addressed with the same anchors as notes; rename and safe delete through the type checkers; a preview, then apply |
| **Review that learns** | Greptile keeps `.greptile/` rules in any folder: they cascade down, add up, and a child folder can turn one off. It learns which comments a team ignores, and checks whether a comment was addressed by comparing the PR's first and last commits. Rules it learned are visible, with their evidence. It gives a merge confidence from 0 to 5. | Enforced checks; rules health | Notes and rules cascade the same way through the tree; rules learned from reactions and reverts, shown with their evidence; a merge confidence derived from checks and test evidence, not a model's opinion |
| **Docs that drift** | repowise checks paths, links, commands and names; sgx treats `covers:` docs as always current | `gm docs` ([§19](13-architecture-docs.md#19-architecture-docs-that-stay-true)) | Already ahead; K3–K8 |

Ideas worth taking, with their source:
- Answers refused rather than guessed when a name is ambiguous (Graphify).
- Graph context added to grep and glob (GitNexus, CBM).
- The right path suggested after a failed one (repowise).
- Code already served this session not served again (codegraph, sgx).
- Search through the shell watched as well as the Grep tool (sgx).
- Lessons scored by outcome, with decay (Graphify).
- Rename previewed, then applied from a plan token (GitNexus).
- A path's confidence is its weakest hop (Graphify).
- Lessons drawn from reverted PRs and incidents (Greptile).
- Context modes, such as planning without edit tools (Serena).

Ideas not to take:
- Teaching a model the code by adjusting its weights, such as a LoRA per repository. Weights hold the general picture and lose exact details, go stale at every commit, and belong to one model. An index rebuilt at each commit gives exact answers to any model.
- Shrinking the code itself for the model, by minifying or renaming. Names carry the meaning. Signatures, references and tests are the smaller view that keeps it.
- Blocking Read and Grep by default (gortex), or after a few reads in a row (Serena).
- Hooks that only say a tool exists (Graphify).
- Search over generated wiki pages (repowise).
- A catalog of tools so large it costs more than it saves (GitNexus measured this).

### 20.4 User stories

| # | Story | Done when | Builds on |
|---|---|---|---|
| X1 | **Notes anywhere in the tree.** As an agent or a person, I want to attach a decision, rule or gotcha to a folder, file, symbol, block, pattern or entity. | `gm note <kind> "<title>" --on <anchor>` and the MCP `note` tool write `.gittem/notes/*.md`. Every anchor form in [§20.1](#201-notes-anchored-anywhere-in-the-tree) resolves. Agents' notes are `proposed`. | Code index, services map |
| X2 | **Notes follow the code.** As a maintainer, I want notes to survive renames, moves and reformatting, and to be flagged only when what they describe changes. | Fingerprints ignore whitespace and comments. Moves and renames are followed in the same change. On replayed history ([B5](#205-benchmarks)) notes are followed correctly more often than sgx's raw hash, and flagged falsely less often. | X1 |
| X3 | **Notes reach whoever needs them.** As an agent, I want the notes on what I'm reading or editing, and on what that code uses, without asking. | Before a read or edit, the notes on the path, the nodes inside, and what the code calls or reads are delivered, most specific first, within the budget. An accepted note outranks a proposed one. | X1, X6 |
| X4 | **Context with the prompt.** As an agent, I want the code, notes and docs my prompt names, and nothing when the prompt is vague. | The prompt hook adds code only when a name in the prompt is verified in the index, or the match is strong. Otherwise it adds nothing. Every item gives its reason. **Built, December 2026:** files and symbols the prompt names, verified in the index, with their notes; files that match the prompt only when the best match is exact. Tuned on round 2's 99 B3 dev issues and 30 vague prompts written for the purpose, in each of the 7 dev repositories. Before, every prompt of six words or more got matching files, the 210 vague ones included. After, no vague prompt got any, and 75 issues still did. For 54 of those, a gold file is among the files shown; before, that was 66. Docs aren't delivered with the prompt yet. | X7 |
| X5 | **Search that knows the graph.** As an agent searching with grep, I want the symbols, callers and notes for what I'm looking for. | A grep that guesses words gets the top graph matches. A grep for a known symbol gets its callers. The same happens for search through the shell. **Built in part, December 2026:** a grep for a name the index defines, through the Grep tool or `grep`, `rg` or `git grep` in the shell, gets the definition, the files that use it and its notes, in 9–11 ms through the hook. A grep that guesses words gets nothing yet: on the prompt dev set, word matches pointed to a gold file too rarely to show unasked (X4). | X7 |
| X6 | **One engine, every agent.** As a team, I want Claude Code, Codex, Gemini CLI and others to get the same context. | `gm agents install` wires the hooks each agent supports. Agents without hooks get the same selection through MCP `context` and `gm context`. A ledger records every delivery. | Agent rules |
| X7 | **Find the right code.** As an agent, I want the code that answers a question, in one call, within a budget. | `explore` returns verbatim code grouped by flow and file, ranked by text and graph. It beats the other tools on recall and precision of files for an issue ([B3](#205-benchmarks)). | Code index |
| X8 | **A call graph you can trust.** As an agent changing code, I want callers I can rely on, and to know which ones are guesses. | Every edge has an origin. Edges a type checker resolved are marked so. Precision and recall against the compiler are published per language ([B2](#205-benchmarks)). Impact leaves guessed edges out and states its lower bound. | Type checkers, X7 |
| X9 | **Answers that say how fresh they are.** As an agent, I want to know when an answer may miss my latest edits. | Every answer carries the indexed commit, the files still pending and the files the index couldn't parse. The index updates within a second of a save. **Built, December 2026** ([`x-gittem-index`](../reference/api.md#what-an-answer-may-be-missing-x-gittem-index)): on a settled hub an edit is in the index 0.19–0.29 s after the save, and answers say `behind` from 25 ms after it. Started with 9 projects, a 22,000-file one among them, an edit made a second after the first project was ready was in the index within 0.93 s, in 6 of 6 runs. | Watcher |
| X10 | **Before I edit.** As an agent about to edit, I want what could bite me. | The pre-edit context lists the notes, callers, files that usually change with this one, owners and rules for the touched nodes. Generated files are refused, with the command to run instead ([§18](12-generated-code.md#18-generated-code)). **Built, December 2026,** except owners per symbol (owners are per file). History is the last 4,000 commits without merges. Commits of more than 30 files are left out. A file's partners need 3 commits together and a 40% share of its commits. Owners are counted over the year up to the last commit, without bots. The thresholds were set by replaying django's, pytest's and sympy's history: learned from 4,000 commits and scored on the next 400. 43–48% of the partners named changed in the same later commit, and 30–57% of files got at least one. History is read in the background and read again when HEAD moves. | X3, X8, history |
| X11 | **After I edit.** As an agent, I want to learn right away what my edit broke. | The post-edit context lists new type errors and check violations, affected tests, and notes and docs that need a look. **Built in part, December 2026:** the type and lint errors the change introduced, compared with its base. They come from the hub's check of the worktree, which starts when edits have been quiet for 0.4 s, and arrive with the session's next moment. Errors in other files come too: a signature change surfaces its broken callers. Measured on a two-file Rust crate: the error reached the next moment 1.0–2.6 s after the edit. Check violations come only before stopping, not after each edit. | Diagnostics, checks, X2 |
| X12 | **Before I stop.** As a reviewer, I want an agent to stop only when the change is done. | The Stop hook blocks with a list: failing checks, tests not run since the last edit, notes and docs that need a look, a missing changelog entry. It respects the agent's cap on blocks in a row. **Built, December 2026:** failing checks, new type and lint errors (waiting up to 6 s for a check that's due), notes and docs that need a look, a missing changelog entry, and code edited after the session's last test command, with the tests that use it. The hook recognizes test commands in the shell (`pytest`, `uv run pytest`, `cargo test`, `pnpm test`, `go test`, `gm test`…). The agent is held back once for each list. | §17, changelog, X11 |
| X13 | **Lessons from failures.** As an agent, I want to know what went wrong the last times someone touched this. | A failed run, a reverted change or a flaky test proposes a lesson anchored to the code involved. Lessons that keep helping rank higher; stale ones decay. **Built in part, December 2026: reverts.** A revert in the last year is shown when an edit touches a function it changed, on either side of its diff: 0.4% of django's commits, 4.3% of sympy's and 6.1% of pytest's in a replay of their history (by file it would be 3–28%). `gm notes import --from reverts` proposes them as lesson notes on those functions. **Flaky tests, built:** gittem keeps each test run's outcomes, from `gm test` and from agents' own test commands through the after-the-run hook, keyed by the exact code they ran on. A test that failed and passed on the same code is flaky. The hooks say so before a run that selects it, after a run in which it failed, and before an edit to it. Not yet: other failed runs (a failure fixed by a later change) as lessons, and ranking lessons by how often they helped. | X1 |
| X14 | **"Why is it like this?"** As a newcomer, I want the reason behind code. | `why` answers from notes, the commits and PRs that touched the node, and the docs that name it, each cited. **Built, December 2026:** the MCP `why` tool and `/api/why`. A pull request is found by the number its commit subject names, not through the forge's API. Docs are matched by the file's path or by the name in backticks. | X1, history |
| X15 | **Fewer, better tools.** As an agent, I want a small tool set that's loaded up front. | A default MCP profile of at most 6 tools, loaded up front, with the rest one call away. Tool schemas cost fewer tokens than any other tool's default set. **Built, December 2026:** `explore`, `read_symbol`, `find_references`, `check_changes`, `notes` and a `gittem` tool for the other 35, in 7.2 KB (about 1,800 tokens) against 33.2 KB for all. Not yet measured against the other tools' default sets. | X7 |
| X16 | **Bring your notes.** As a team using another tool, I want to keep what we wrote. | Notes import from `.sgx/notes/`, `.serena/memories/`, `.greptile/` rules and ADR folders. **Built, December 2026, except Greptile:** `gm notes import`. On sgx's own repository, its 19 live notes imported with their anchors and all check as current. Serena's memories and decision records become notes on the repository, pointing to their files. Greptile's rules aren't read yet. | X1 |
| X17 | **Edit by symbol.** As an agent, I want to replace, insert, rename or delete a symbol or a node, without matching text. | MCP `edit` takes an anchor. Renames and deletes go through the type checker or language server. A delete is refused while there are references, which are listed. A multi-file edit is previewed first and applied from the preview. **Built, December 2026:** the `edit` tool, with replace, insert before or after, delete, rename and apply. Renames go through the language server; deletes check with it when one answers, else by name in importing files, and the answer says which. On a Go module, gopls's rename found every use, including one added outside gittem a moment before, and the module built afterwards. Edits take 1–3 ms; edits that would leave a file unparsable, or touch a generated file, are refused. | X1, X8 |
| X18 | **Review that learns.** As a reviewer, I want fewer comments my team ignores, and never fewer for real bugs. | Comments that a team dismisses, or that the PR's last commit doesn't address, propose a rule that's shown with its evidence. Correctness and security findings are never suppressed. Precision and recall are measured ([B11](#205-benchmarks)). | Checks, X13 |

### 20.5 Benchmarks

Every tool is an arm, and so is plain. Each arm:
- gets its own home folder, so no tool touches another's or the user's agent config;
- proves it was wired before a run counts;
- runs on public repositories at pinned commits.

Agent runs repeat at least 5 times. Tasks are written and sealed before any tuning. Results are published as JSONL with the harness.

**Without an agent.** These are cheap, deterministic and repeatable. They run first.

| # | What | How it's scored |
|---|---|---|
| B1 | **Index** | Full index time, size and peak memory. Time from saving a file to the answer reflecting it. |
| B2 | **Edges** | Precision and recall of calls and references, against compilers and language servers (tsc, pyright, gopls, rust-analyzer), per language |
| B3 | **Code for an issue** | Recall and precision of files, given an issue's text, against the files its fix changed (SWE-bench Verified, ContextBench) |
| B4 | **Impact** | Over real commits: the tests and files predicted to be affected, against those that changed or failed |
| B5 | **Notes survive** | Notes seeded on symbols and blocks; real history replayed. The rate of anchors followed correctly, flagged falsely and orphaned. |
| B6 | **Hook latency** | Time per moment at the 50th and 95th percentile, on large repositories |

**With an agent.** Each task runs in Claude Code and Codex.

| # | What | How it's scored |
|---|---|---|
| B7 | **Questions about the code** | Answers checked against key facts known in advance; tokens, tool calls, time, and the context still resident at the end of a session of several turns |
| B8 | **Decisions followed** | Notes seeded that the obvious solution would break. A pass is decided by a test or a structural rule, not by wording. |
| B9 | **Fixes** | A SWE-bench Verified subset: resolve rate, tokens, time |
| B10 | **Change to merge** | The stories in [§17](11-change-to-merge.md#17-from-change-to-merge) |
| B11 | **Review** | Martian's Code Review Bench: 50 PRs that reintroduce real bugs, with 173 golden comments. Precision, recall and F1, compared with the published results of Greptile, CodeRabbit, Copilot and others. |

**Round 1** (December 2026) ran B1–B6 against all eight tools on pytest, caddy and django. The harness, data and results are in [bench/context](../../bench/context/README.md). Where gittem stands:
- **Ahead:** indexing (django in 0.84 s, against about 13 s for the next fastest), memory, disk, and catching up after a checkout (0.5 s against 10–220 s).
- **Behind:**
  - finding the files for an issue's text (0.00 recall@10, against 0.62 for codegraph);
  - Go references (precision 0.24, against 0.94 through gopls);
  - test selection through a `conftest.py` (the whole suite on 14 of 20 commits);
  - context hooks (Stop only).
- **Not built yet:** notes, so B5 measured sgx alone. It followed 17 of 20 anchors; comment-only edits and a deleted symbol's namesake fooled it.

Those findings argue for building ranked full-text search (X7) and hub-backed hooks (X6) first, and for adding gopls to the hub's language servers.

**Round 2** (December 2026) ran gittem alone again on the same tasks, after X7, gopls, test selection by symbol and through conftest fixtures, and a shorter quiet period after a save:
- finding the files for an issue's text: recall@10 0.83 and MRR 0.74, against 0.62 and 0.41 for codegraph. The ranking was tuned on 99 other SWE-bench Verified tasks;
- Go references: precision 0.92 and recall 1.00, against 0.94 and 0.84 for Serena;
- test selection: all changed tests found, a median of 28 test files per commit against 77 for codegraph, and the whole suite on 5 of 20 commits, each saying so (19 files and 4 commits when [measured again](../../bench/context/README.md#b4-again-25-december-2026));
- a saved file reflected in answers in 0.36–0.50 s, against 1.05 s.

Context hooks and notes were built after round 2 ([§20.2](#202-context-at-the-moment-its-needed), [§20.1](#201-notes-anchored-anywhere-in-the-tree)).

**B5 for gittem** (December 2026) ran on round 1's 20 django anchors and truth, once, after tuning on two other windows: django December 2025 to June 2026 (48 anchors) and pytest January to June 2024 (58). The tuning set a 60% likeness for a move to another file, a method following only into a class of the same name, and a function's decorators counting as part of it.

| Truth | sgx | gittem | gittem, `--watch body` |
|---|---|---|---|
| Unchanged (5) | 5 current | 5 current | 5 current |
| Only comments or formatting changed (2) | 2 flagged | 2 current | 2 current |
| Body changed (5) | 5 flagged | 2 flagged; 3 classes current, since a class note watches its public surface | 5 flagged |
| Moved (4) | 4 flagged, none followed | 2 followed, 2 flagged | 2 followed, 2 flagged |
| Deleted (4) | 3 orphaned, 1 followed to a namesake | 3 orphaned, 1 followed | 3 orphaned, 1 followed |

- **Followed and judged right, by the truth's labels:** 14 of 20 with the default watch, 17 of 20 watching bodies.
- **The two unfollowed moves** are methods whose classes were renamed while moving to new files, in django's switch from Selenium to Playwright. The rule that a method follows only into a class of the same name, set on the dev windows, stops them.
- **The deleted function gittem followed** moved to `tests/playwright_tests/base.py` in that same switch, 97% alike. The truth calls it deleted because its code changed on the way.
- **The same holds on the dev windows:** all four "deleted" symbols gittem followed had really moved and been edited.

### 20.6 Build order

1. **The engine and notes:** X1 and X2, then X6 with the moments that need nothing new, which are read, edit and session start. Measure B5 and B6.
2. **Retrieval:** X7, X9, X15 and X4. Measure B1, B3 and B7 against every arm.
3. **The graph:** X8 and X10, then B2 and B4.
4. **Closing the loop:** X11 and X12, then X5, X13, X14 and X16. Measure B8 and B9.
5. **Editing and review:** X17 and X18. Measure B11.
