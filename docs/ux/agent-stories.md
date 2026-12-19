# Agent stories

What a coding agent needs from gittem over one working session in a large repository, from the moment it starts to the moment it leaves. Each story says how we know it holds. The [user stories](user-stories.md) cover the people who run agents; [change to merge](../spec/11-change-to-merge.md#172-user-stories) covers the path from push to merge.

The stories come from a field run in December 2026. A coding agent used every gittem command and MCP tool for a day on a large polyglot monorepo: Python, TypeScript and C# services, mobile apps and infrastructure code in one repository, hundreds of pull requests merged a week, dozens of agent worktrees from several tools and about seventy agent rules. It scored `gm explore` on 10 real issues and `gm test --affected` on 10 real fix commits, and wrote down each answer that misled it. Its requests are on the [roadmap](../spec/09-roadmap.md#requests-from-field-use-december-2026).

**How they're measured.** Each "done when" has a test on a small repository the test builds, so it runs in CI. The ones with numbers are also run before and after a change on a copy of a large private monorepo, with planning commands only (`--plan`, never the repository's own tests), and on public repositories where the story allows.

**Status:** *built* (holds today, with a test), *in progress*, *planned*.

## Orient

| # | Story | Done when | Status |
|---|---|---|---|
| AS1 | **What am I changing against?** As an agent starting in a checkout, I want the base my change is measured against, and why that one, so I don't chase thousands of files that aren't mine. | On a clean checkout of the default branch, whatever it is called and with a stale local `main` beside it, the session start, `gm check`, `gm test --affected --plan`, `gm changelog check` and `gm verify --plan` all report 0 changed files. Each names its base and why it picked it. A feature branch reports only its own files; a hotfix branch from `main` is measured against `main`. When gm has to assume a default branch, it says so. *Field run: 30,971 changed files on a clean `develop`; now 0.* | built |
| AS2 | **Don't follow yesterday's rules.** As an agent in a checkout far behind its base, I want to know which agent instructions changed there, so I don't follow a rule the team removed. | In a checkout 391 commits behind its base, the session start says how far behind it is and lists the instruction files that changed (`CLAUDE.md`, `AGENTS.md`, `.claude/rules`…), with whole-repository files, removals and additions first, and how to read the current ones. In a current checkout it says nothing. | built |
| AS3 | **The rules for this file.** As an agent about to read or edit a file, I want the repository's own rules that apply to it, and only those. | `.claude/rules/*.md` with `paths:` globs, nested `CLAUDE.md` and `AGENTS.md` are matched to the file. The context for an edit lists the rule whose glob matches it and no rule for other folders. `agent_rules` answers in under 8 KB. *Field run: the matching rule missed, and 235 KB of rules returned.* | built |
| AS4 | **My repository by default.** As an agent whose MCP server runs in one repository, I want answers about that repository when I don't name a project. | `code_summary` with no project, from a server started in repository A, answers about A even when the hub's default is B. When it has to fall back to the hub's default, the answer says so. | built |

## Find

| # | Story | Done when | Status |
|---|---|---|---|
| AS5 | **Find the code for an issue.** As an agent given an issue, I want the files to change at the top, and to be told when the search is guessing. | On 10 real issues scored against the files their fixes changed: a changed file in the top 10 for at least 8, and no worse than grep on any. A file thousands of lines long (a generated schema) is absent from the results of questions that don't point at it. A deployable named in the issue ("the orders function") resolves to its handler. A total miss is flagged as low confidence; a clear hit is not. Once rank 1 is a strong match, its app or package comes before other apps. *Now: 10 of 10 in the top 10, the schema file gone from unrelated questions, only the total miss flagged. Left: a deployable name six functions share ranks 9th.* | in progress |
| AS6 | **Every caller, or say it isn't.** As an agent changing a function, I want every use of it, or to be told the list may be incomplete. | In a Python package that re-exports an alias lazily (`__all__`, a `TYPE_CHECKING` import, a module `__getattr__`), references found through the package match the real uses grep finds. When the language server can't see some, name matches are added and marked unconfirmed. A partial answer is never labelled exact. *Field run: 10 files found of 62.* | built |
| AS7 | **Counts that say what they count.** As an agent sizing a change, I want counts I can act on. | Context answers say what each number counts (definitions, direct importers, everything that imports it in turn, text mentions) and agree with grep or the import graph on a fixture. | built |

## Change

| # | Story | Done when | Status |
|---|---|---|---|
| AS8 | **Hints only when they help.** As an agent mid-task, I want a hint only when it tells me something I'd otherwise miss. | Replaying a session's 24 inputs (typed prompts, background notifications, searches with regex alternations of English words, a commit-title search), only the search for a rare private helper yields a hint. No hint on a background-task notification or a system reminder; none repeated in a session; a cap per turn. *Field run: 1 hint of 24 helped.* | built |
| AS9 | **Messages I can trust and answer.** As an agent receiving a teammate's message, I want to know who sent it and from where, and to be able to reply. | A message says which hub it came from and whether it is demo data, this machine, or a teammate. Demo data never appears under a real project as a colleague's request. Reading the inbox twice shows an unread message unread both times; only an explicit acknowledgement marks it, and the acknowledgement is recorded. An agent without MCP replies with `gm send`. | built |

## Verify

| # | Story | Done when | Status |
|---|---|---|---|
| AS10 | **The tests my change reaches, now.** As an agent with a change, I want the few tests that exercise it, with the reason for each, so I can run them before I push. | On 10 real fix commits: every test that changed with the fix is selected (8 of 8 scorable). A one-line change to a resolver selects that resolver's test and fewer than 30 test files. A full suite is chosen only when a changed symbol reaches a test hook or autouse fixture, and the plan names it. `--rev` on a commit that isn't checked out reads that commit's tree and agrees with a worktree of it. Each selected test has its chain (`changed symbol → importer → test`). TypeScript runs through the runner's own narrowing, Python with test files only. A shortlist of at most five, with an estimated time. *Now: 8 of 8, the false full suite gone, `--rev` agrees on 9 of 10. Left: a time estimate.* | in progress |
| AS11 | **Check like CI, without side effects.** As an agent, I want to run what CI would run for a pull request, and never anything that deploys, pulls secrets or kills processes. | For a two-file change, `gm verify --plan` lists only the jobs CI starts for a pull request: job `if:` conditions and path filters (including `dorny/paths-filter` outputs) are honoured, and scheduled-only jobs are left out. Steps that call cloud CLIs, deploy, pull secrets or kill processes are skipped with the reason unless allowed. Jobs that need a database run only when the project opts in. GNU-only tooling on macOS is reported as an environment mismatch, not a failure. *Now: 37 jobs to 32 for a two-file change; 13 depend on a CI script's outputs and are marked "CI may skip it".* | built |
| AS12 | **Is this failure mine?** As an agent whose test failed, I want to know whether it fails on the base too, before I open the test file. | Each failing test is labelled introduced by this change, failing on the base too (with the run), known flaky, or this machine's environment. A test that fails on a clean base is labelled before the agent reads it. | planned |
| AS13 | **Before I remove it.** As an agent removing or renaming a symbol, route or field, I want everyone who still uses it. | The answer covers the target branch's tip, open pull requests and other worktrees, and later other repositories at the versions still deployed. Two pull requests where one removes what the other starts using are flagged before either merges. | planned |
| AS14 | **What my change deploys.** As an agent, I want the services, functions and stacks my diff redeploys beside the tests it reaches. | `gm deploy --affected` from the project's declared change detection plus the import graph. An edit that redeploys every function says so. | planned |

## Wait and follow through

| # | Story | Done when | Status |
|---|---|---|---|
| AS15 | **Don't wait for what already happened.** As an agent waiting on a pull request, I want the wait to end at once when the event is already in the past, and to leave nothing behind. | `gm wait` and `wait_for` check the current state first: an already merged pull request returns at once. They have a default timeout, read the hub token like every other command, and remove their watch when they time out. | built |
| AS16 | **Ready to merge, as this repository defines it.** As an agent, I want to be told when my pull request is really ready: CI and the reviews the team requires. | `gm wait --until ready` returns when CI passed and every required review comment is answered, at once if that is already so, lists unresolved threads, and knows when no review will ever come. | planned |
| AS17 | **Where is my change?** As an agent asked whether a fix is live, I want the stage it has reached after merge, and what blocks the next one. | `gm where` on a merged pull request names its stage (base merge, promotion, deploy job ran, running version moved, migration applied, checked after deploy) from stages the project declares. | planned |
| AS18 | **Numbers that admit what they don't know.** As an agent reading a CI report, I want partial data called partial. | When the API limit cut the data short, the headline says how much was read ("91 of 716 runs"). Missing waits are unknown, not 0. | built |

## Throughout

| # | Story | Done when | Status |
|---|---|---|---|
| AS19 | **Answers that fit.** As an agent with a finite context, I want answers that lead with the summary and page the rest. | The default answer of every CLI command and MCP tool is under 8 KB. It says what it left out and how to get it (`offset`/`limit`, `detail`). *Field run: 235 KB, 236 KB, 86 KB and 42 KB answers.* *Now: `agent_rules` 7 KB, `changelog` 8 KB, `detect_changes` 7 KB. Left: `comments` (18 KB) and some human CLI output.* | in progress |
| AS20 | **Leave nothing behind.** As an agent ending a session, I want a list of what I created outside the repository, with how to undo each. | Watches, jobs, worktrees, background processes, kept databases, cloud and SaaS changes, issues and pull requests are recorded with their undo command. Ending a session that left three watches and a job lists all four. | planned |
| AS21 | **Every worktree healthy.** As an agent starting in a worktree another tool made, I want it set up like the main checkout. | Worktrees from any tool are listed with their tool or session, branch, pull request state and last activity. A health check covers commit identity, hooks, `.env`, toolchains, compose project and index, and runs the project's own bootstrap when it has one. | planned |
| AS22 | **Don't do the work twice.** As an agent about to file an issue or open a pull request, I want to know if someone is already on it. | Open issues, pull requests and active sessions doing the same work are listed, with links, before anything is created. | planned |
| AS23 | **What the rules ask of this diff.** As an agent ready for review, I want the duties the repository's rules attach to my change, that no CI checks. | Rules with triggers and obligations yield the open obligations for the current diff. A change that only adds docs has none. | planned |

## Keep working

The field run also listed what already worked, and these stay as they are: `gm ci` and `ci_failure` (right, fast, 1/300 of the log), `ci flaky`, `conflicts` (matched GitHub exactly), `why`, `dead_code`, `ast_search`, the rename preview, `search_symbols`, `read_symbol`, `repo_map`, TypeScript `find_references`, `diag` (the right base, and the project's own lint excludes), `docs check` on real stale paths, `deps` and `sbom`, `worktree list`, `run_job`, the `gittem` dispatcher with its small default tool list, explore's reason lines and signatures, `test --plan --json` with logs on stderr, contract links, and the prompt hook's silence on ordinary typed prompts.
