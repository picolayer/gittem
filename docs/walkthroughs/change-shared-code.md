# Change code that other code depends on

Renaming or changing a function that many files use is where an agent's change breaks things it never opened: a caller in another package, a name in a config file, a teammate's branch that started using it yesterday. This walkthrough renames a shared function in gittem's own code and shows how to find every use first, say what you're changing, make the change with the language server, and check what it reaches before pushing. It's for agents making such a change and the people reviewing it.

## Scenario

`same_test` in `crates/gm/src/cireport/flaky.rs` decides whether a local test id and a CI test id name the same test. Its name reads like it compares tests, so you ask an agent to rename it to `same_test_id`. The agent works in the worktree `~/src/gittem.worktrees/refactor-same-test-id` on the branch `refactor/same-test-id`. Another agent, in the worktree of `fix/flaky-match`, has an uncommitted edit that starts calling `same_test` from `crates/gm/src/hub/context/testing.rs`. Neither agent knows about the other.

## What you need first

- A hub with the repository added, agents connected over MCP and hooks: [quick start](../guide/getting-started.md), [an agent's workflow](../guide/agents.md#setup).
- For `edit` with `rename`: the language server for the code's language, installed where the hub runs (rust-analyzer, gopls, ty or tsserver). See [code intelligence](../guide/code-intelligence.md).

Agent calls are written `tool {arguments}`; tools other than the five listed by default go through the `gittem` tool ([which tools an agent sees](../reference/mcp.md#which-tools-an-agent-sees)). A person runs `gm tool NAME key=value` or the dedicated command. Outputs are from real runs on gittem's repository, shortened with `…`, except the rename preview in step 4, which follows the tool's format.

## Steps

### 1. Find every use, not just the calls

```text
find_references {"name": "same_test", "path": "flaky.rs", "all": true}
```

```sh
gm tool find_references name=same_test path=flaky.rs all=true
```

```text
function same_test — crates/gm/src/cireport/flaky.rs:217  pub fn same_test(local: &str, ci: &str) -> bool
8 uses shown in 5 files; matched by name, not checked by a language server: rust-analyzer stopped

crates/gm/src/cireport/flaky.rs
  in CiFlaky.known
    286	.filter_map(|t| self.tests.iter().find(|f| same_test(t, &f.test)).map(|f| (t.clone(), f.times)))
  in tests.test_keys_drop_vitest_lines_and_projects
    324	assert!(same_test("sklearn/callback/tests/test_c.py::test_a", "callback/tests/test_c.py::test_a"));
…
crates/gm/src/cireport.rs
  in (top level)
    22	pub use flaky::{FLAKY_DAYS, cached, flaky_cached, flaky_note, same_test, test_key};
crates/gm/src/ciescapes.rs
  in escapes
    463	if let Some(x) = tests.iter_mut().find(|x| crate::cireport::same_test(x, &t)) {
crates/gm/src/failures/ci.rs
  in BaseCi.failing
    64	.find(|r| r.failed() && r.tests.iter().any(|t| crate::cireport::same_test(test, t)))
crates/gm/src/quarantine.rs
  in Quarantine.find
    66	self.tests.iter().find(|e| crate::cireport::same_test(&e.test, test))
Not covered: other repositories, deployed clients, and names built at run time.

Also used where this checkout doesn't show it, on other branches and in open pull requests (a removal or rename breaks these too):
- worktree `fix/flaky-match`: crates/gm/src/hub/context/testing.rs:206
```

Uses are grouped by file and by the function they're in. The last section is the other agent's uncommitted edit: work no grep of your checkout would find. Without `all`, the answer showed 5 uses in 2 files and said that 3 more matches, in files that don't import `flaky.rs`, were left out. Those three call it through the `pub use` in `cireport.rs`, so for a rename, ask with `all: true`.

Other names reach further. The same call for `seconds` in `ready.rs` adds sections a rename has to cover by hand:

| Section | Example from `seconds` | What to do |
|---|---|---|
| Named in strings, not calls | `bench/run.py:1132  r["seconds"] = time.time() - t0` | A mock, a `getattr`, a list of names: change it if it means this function. Here they're JSON keys, not the function |
| Named outside code (templates, config, SQL) | `site/benchmarks/index.html (template)` | Same |
| Docs name it | `in 37 lines of 19 files … (git grep -lw seconds -- '*.md' …)` | Update the docs that mean it |
| Not covered | other repositories, deployed clients, names built at run time | Search or ask where those live |

### 2. Check what depends on it beyond this crate

Code in one deployable unit can be called by another over HTTP or GraphQL. `services` lists the units and how they connect:

```text
gittem {"tool": "services", "args": {}}
→ {"units": [{"name": "gittem-desktop", "kind": "desktop-app", "root": "desktop", "runtime": "node"},
             {"name": "web", "kind": "web-app", "root": "web", "runtime": "node"},
             {"name": "cloud-node", "kind": "service", "root": "deploy/cloud-node", "deploy": ["docker"]}],
   "links": [], …, "hint": "Pass unit for one unit's callers and callees."}
```

`same_test` is internal to the `gm` crate, so no unit is affected. When you change a route or a field a unit serves, `services {"unit": "…"}` lists who calls it under `called_by`; those are the units your change can break ([services](../guide/codebase.md#services)).

Then the architecture docs that describe this code:

```text
gittem {"tool": "architecture_docs", "args": {"path": "crates/gm/src/cireport"}}
→ []
```

gittem has none. In a repository that has them, the answer lists each doc that names the folder, with line numbers, so you can update what it says ([architecture docs](../guide/architecture-docs.md#agents)).

### 3. Say what you're about to change

```text
gittem {"tool": "lease_paths", "args": {"paths": ["crates/gm/src/cireport/**", "crates/gm/src/quarantine.rs"], "minutes": 90, "note": "renaming same_test to same_test_id"}}
```

```json
{"already_there": [], "lease": "2a52692e-1", "until": 1797806321776}
```

A lease warns teammates on other hubs: their agents see it in `conflicts`, `team` and their own `lease_paths`, and `already_there` lists theirs on your paths. It doesn't lock anything. Agents on your own hub see your work directly, from your worktree, as the next steps show. See [path leases](../guide/team.md#path-leases-say-what-youre-about-to-change).

### 4. Rename with the language server

```text
gittem {"tool": "edit", "args": {"action": "rename", "anchor": "crates/gm/src/cireport/flaky.rs#same_test", "new_name": "same_test_id"}}
```

```text
Renaming `same_test` to `same_test_id` (rust-analyzer, nothing written yet) changes 9 places in 5 files:
crates/gm/src/cireport/flaky.rs (5 changes):
    217  pub fn same_test_id(local: &str, ci: &str) -> bool {
    286  .filter_map(|t| self.tests.iter().find(|f| same_test_id(t, &f.test)).map(|f| (t.clone(), f.times)))
    324  assert!(same_test_id("sklearn/callback/tests/test_c.py::test_a", "callback/tests/test_c.py::test_a"));
    325  assert!(same_test_id("nu-command::commands::insert::x", "commands::insert::x"));
         … 1 more lines
crates/gm/src/cireport.rs (1 change):
     22  pub use flaky::{FLAKY_DAYS, cached, flaky_cached, flaky_note, same_test_id, test_key};
…
Apply it with action `apply` and preview `5c1e0a9b3d`. It's refused if any of these files changes first.
```

Nothing is written yet. Read the preview, then `edit {"action": "apply", "preview": "5c1e0a9b3d"}` writes it: `Applied the rename to 5 files.` The server finds every use, re-exports included, and changes nothing else; without a language server, a rename is refused rather than guessed. It changes your checkout only: the use in `fix/flaky-match` stays as it is.

### 5. See what the change reaches

Plan the affected tests:

```sh
gm test --affected --plan
```

```text
gm test: runs `cargo test -p gm`: 5 of its files changed, 244 use the change
cargo test -p gm
```

After the commit, `detect_changes` with `rev` gives an agent the whole picture without running anything:

```text
gittem {"tool": "detect_changes", "args": {"rev": "d81304c"}}
```

```json
{"summary": "5 changed file(s), 17 changed symbol(s); 244 file(s) use them (102 directly); 0 of 4 test files selected; 1 command(s)",
 "graph": "d81304cf27's own tree, read from git (the checkout is another commit or has changes)",
 "changed": [{"path": "crates/gm/src/cireport/flaky.rs", "status": "modified", "symbols": ["same_test_id", "flaky_note", "known", …]}, …],
 "directly_impacted": ["crates/gm/src/ast.rs (uses module-level code (line 22))", …],
 "impacted_by_depth": {"1": 102, "2": 142},
 "commands": [{"command": "cargo test -p gm", "why": "5 of its files changed, 244 use the change"}],
 "omitted": "Left out to stay within 8 KB: 92 more directly impacted files. Pass detail: true for more, or offset and limit to page the tests."}
```

`directly_impacted` is the blast radius, each file with what it uses. Here the `pub use` line counts as module-level code, so every file that imports `cireport` is listed. In a Python or TypeScript project, `tests` lists the test files to run, each with the path from the change to it. Without `rev`, `detect_changes` answers for the change in the agent's own worktree, committed or not.

### 6. Check other work before pushing

```text
gittem {"tool": "conflicts", "args": {}}
```

```json
{"breaks": [{"name": "same_test", "defined_in": "crates/gm/src/cireport/flaky.rs", "at": "crates/gm/src/hub/context/testing.rs:206",
             "removes": {"branch": "refactor/same-test-id", "kind": "worktree", …}, "used_by": {"branch": "fix/flaky-match", "kind": "worktree", …}}],
 "you": {"branch": "refactor/same-test-id", "behind": 0, "overlaps": [], "rebase_conflicts": [],
         "breaks": [{"at": "crates/gm/src/hub/context/testing.rs:206", "used_by": {"branch": "fix/flaky-match", …}, "you_remove": "same_test"}], …},
 …}
```

No lines overlap, so git would merge both branches cleanly, and whichever merges second wouldn't build. Read `you.breaks`, not only `you.advice`, which speaks about line conflicts. The other agent sees the same from its side, as `you_use: "same_test"` with `removed_by`. With hooks installed, both are told without asking. Right after the rename, the renaming agent's hook said the first line below; a session starting in the other worktree gets the second:

```text
- You removed `same_test` from `crates/gm/src/cireport/flaky.rs`, and work your checkout doesn't show uses it: worktree `fix/flaky-match` (`crates/gm/src/hub/context/testing.rs:206`). [it breaks when both merge: keep the name until they move off it, or tell their authors]
- Other work in flight breaks with yours at merge: refactor/same-test-id removes `same_test`, which you start using at `crates/gm/src/hub/context/testing.rs:206`. [whichever merges second won't build; agree who changes first, or keep the name until both are in]
```

Pick one:

- **Keep the old name for now.** `pub use flaky::same_test_id as same_test;` in `cireport.rs` keeps the other branch building, and a later change removes it.
- **Tell the other agent.** `gittem {"tool": "send_message", "args": {"to": "branch:fix/flaky-match", "text": "same_test is now same_test_id in refactor/same-test-id"}}`.
- **Land in order.** Let the smaller change merge first and rebase the other onto it.

### 7. The checks before pushing

```sh
gm check                     # the enforced rules (an agent calls check_changes)
gm changelog                 # what the change does to the public surface
gm docs check --base main    # doc references the change breaks
gm verify --plan             # what CI would run for this change
```

```text
$ gm changelog
working tree against origin/main (4445cafb0, the default branch of `origin`): 5 files changed
No change to the public surface: no new, removed or changed public declarations, routes or migrations.
Version bump it asks for: patch
```

A rename inside a crate needs no changelog entry; a rename of something callers outside use would show up here, and `gm changelog check` would ask for one. `gm docs check` reports `no architecture docs found` in gittem; in a repository that has them, it lists each reference to a renamed or deleted file, and `--fix` rewrites the renamed ones ([in a change](../guide/architecture-docs.md#in-a-change)). Then run `gm verify`, push, and release the lease:

```text
gittem {"tool": "lease_paths", "args": {"release": "2a52692e-1"}}
→ {"released": "2a52692e-1"}
```

From here the change follows [fix a bug](fix-a-bug.md#10-wait-for-ci-without-polling): wait for CI, read failures, wait until it's ready.

## In the GUI

- **Codebase → Code:** pick a symbol for its definition, its references, the files it impacts, and the other worktrees and open pull requests that start using it.
- **Codebase → Services:** each unit's **Calls** and **Called by**.
- **In flight → Conflicts:** the break between the two branches, with both sides.
- **In flight → Team:** the **Board** tab lists active leases.

## What you used

| Step | Agent | Person | Feature | Reference |
|---|---|---|---|---|
| Every use | `find_references` | `gm tool find_references` | [Code intelligence](../guide/code-intelligence.md) | [MCP](../reference/mcp.md#find_references) |
| Units | `services` | `gm index --services` | [Services](../guide/codebase.md#services) | [MCP](../reference/mcp.md#services) |
| Docs | `architecture_docs` | `gm docs for`, `gm docs check` | [Architecture docs](../guide/architecture-docs.md) | [MCP](../reference/mcp.md#architecture_docs), [CLI](../reference/cli.md#gm-docs) |
| Lease | `lease_paths` | `gm tool lease_paths` | [Team](../guide/team.md#path-leases-say-what-youre-about-to-change) | [MCP](../reference/mcp.md#lease_paths) |
| Rename | `edit` | | [Code intelligence](../guide/code-intelligence.md) | [MCP](../reference/mcp.md#edit) |
| Reach | `detect_changes` | `gm test --affected --plan` | [Tests](../guide/tests.md#for-agents-detect_changes) | [MCP](../reference/mcp.md#detect_changes), [CLI](../reference/cli.md#gm-test) |
| Other work | `conflicts` | `gm tool conflicts` | [Conflicts](../guide/in-flight.md#conflicts) | [MCP](../reference/mcp.md#conflicts) |
| Checks | `check_changes`, `verify` | `gm check`, `gm verify`, `gm changelog` | [Checks and verify](../guide/checks.md), [Changelog](../guide/changelog.md) | [CLI](../reference/cli.md#gm-check) |

## When things go differently

- **`edit` says `rust-analyzer won't rename …: rust-analyzer stopped`.** The language server didn't start. For Rust, run `rust-analyzer --version` in the checkout; with a pinned toolchain, `rustup component add rust-analyzer` adds it. The same applies to gopls, ty and tsserver for their languages.
- **`edit` says `` `…` changed since the preview: nothing was written``.** A file changed after the preview. Ask for the rename again.
- **`find_references` starts with `Not exact: <server> is still loading this project`.** The server is starting. Ask again in about 30 seconds for uses checked by the server.
- **`already_there` isn't empty.** A teammate is changing those paths or holds a lease on them. Message them before you start.
- **`conflicts` lists `overlaps` with `risk: "high"`.** Other work changes the same lines, not only the name: see [run agents in parallel](parallel-agents.md).
- **You're deleting, not renaming.** `edit {"action": "delete"}` is refused while the code is still used, and lists the uses.
- **The change crosses a unit**, such as an HTTP route. Keep the old route until every caller in `called_by` has moved, or change them in the same pull request.
