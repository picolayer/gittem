---
description: How to work in a repository served by a gittem hub - read code by symbol, check for other agents' work before editing, verify only what a change affects, and wait for CI without polling. Use when working on code in a repository gittem serves, before editing shared code, before saying a change is done, and after opening a pull request.
---

# Working with gittem

gittem's hub keeps an index of this repository: its symbols and who uses them, notes people and agents left on the code, other agents' work in progress, CI results and flaky tests. Its hooks already put what matters in front of you as you read, search and edit, with a reason on each item. Take those items seriously: a note on code you're about to change, or a refusal to edit a generated file, is there for a reason.

gittem's MCP server lists `explore`, `read_symbol`, `find_references`, `check_changes` and `notes` by default. Reach every other tool through the `gittem` tool, as in `gittem {"tool": "conflicts", "args": {"paths": "src/api"}}`.

## Orient

- Read code by symbol, not by file: `explore` for where something lives, `read_symbol` for one function's code, `find_references` for who calls it, grouped by caller.
- Before opening a large file, get its outline (`gittem` → `file_outline`). Use `ast_search` for code by its shape.
- Read `agent_rules` at the start of a task. Call `design_system` before writing UI and `dependencies` before adding a package.

## Before editing

- Call `conflicts` with the paths you plan to change. Other agents or people may be changing the same files.
- Need a worktree of your own? Make it with the `worktrees` tool (`new`) or `gm worktree new`, not `git worktree add`: gittem sets it up (dependencies, env files, local services) and cleans it up.
- Leave a note on code when you learn something the next agent should know: `notes` with the file, folder or symbol it's about.

## Before you say you're done

1. `check_changes`, and fix every `error` it reports.
2. Run only the tests your change reaches: `gm test --affected`.
3. `gm verify` runs what CI would run, narrowed to your change. `gm verify --record` keeps a signed result that CI can accept instead of running the same tests again.

## After opening a pull request

Don't poll CI. Run `gm wait --pr <number> --until ready` in the background. It returns when the pull request is ready to merge as the repository defines it (CI, the reviews the team waits for, every review thread answered), or earlier with what needs you: failed CI, changes requested, a conflict, review threads to answer. Don't call it ready before that. When CI fails, `ci_failure` gives the failing tests with their assertions, read from the logs.

Before you stop, undo what you started only for this task: containers, background servers, watches, jobs. gittem lists what your session left outside the repository with the command that undoes each (`gm effects`); tell the user what stays.

When a test fails that gittem says is flaky, run it again before changing code for it. When it says a test fails on the base too, or fails for this machine's setup, it isn't your change's: don't change code for it. When nothing has said, `gittem` → `failures` (or `gm failures --baseline`) runs the test on the base and tells you.

When gittem is wrong, unhelpful or lacks something, say so in a sentence: `gittem` → `feedback`, or `gm feedback`.

For a whole task done with gittem, or a tool you haven't used, read the docs as Markdown: https://gittem.com/llms.txt lists every page, and each tool is in https://gittem.com/docs/reference/mcp.md.
