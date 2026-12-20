# Run agents in parallel without stepping on each other

Several agents on one repository finish more work, until two of them change the same lines, one renames what another uses, or a branch falls so far behind that its tests mean little. This walkthrough runs two agents side by side on gittem's own code and shows how each gets its own checkout, learns about the other before anyone pushes, keeps up with the base branch, waits without blocking you, and cleans up after itself. It's for people who run several agents at once and for the agents themselves.

## Scenario

You start two Claude Code agents on gittem. One fixes `within: 1h 30m` in the `ready:` section (branch `fix/within-spaces`, the bug from [fix a bug](fix-a-bug.md)). The other lets `within:` take weeks, as in `1w` (branch `feat/ready-weeks`). Both will change `seconds` in `crates/gm/src/ready.rs`, and neither is told about the other. A third branch, `fix/effects-case`, was started weeks ago and is behind `main`. One hub serves the repository from `~/src/gittem`.

## What you need first

- A hub with the repository added, and the agents connected over MCP and hooks: [quick start](../guide/getting-started.md), [an agent's workflow](../guide/agents.md#setup). The hooks are what tell an agent about other work without being asked, and what let a parked agent be resumed.
- For waking an agent on CI or review events: `gh` signed in, or `GITHUB_TOKEN` set.

Agent calls are written `tool {arguments}`; tools other than the five listed by default go through the `gittem` tool ([which tools an agent sees](../reference/mcp.md#which-tools-an-agent-sees)). A person runs `gm tool NAME key=value` or the dedicated command. Outputs are from real runs on gittem's repository, shortened with `…`. The worktree output is from the [`gm worktree` reference](../reference/cli.md#gm-worktree), with this page's names.

## Steps

### 1. Give each agent its own worktree

```sh
gm worktree new fix/within-spaces -x claude
gm worktree new feat/ready-weeks -x claude
```

```text
~/src/gittem.worktrees/fix-within-spaces  (fix/within-spaces, copied from the template in 0.7s)
  configuration: working copy
  took the ready copy
  …
  local services run on their port + 10
```

Each worktree is ready in about a second, with packages installed, local files such as `.env` copied, and its own ports: local services run on their declared port plus 10 in the first worktree, plus 20 in the second, so two agents can run the same app at once ([ports](../guide/worktrees.md#ports)). An agent that makes its own worktree calls `worktrees`:

```text
gittem {"tool": "worktrees", "args": {"action": "new", "branch": "feat/ready-weeks"}}
→ {"path": "~/src/gittem.worktrees/feat-ready-weeks", "branch": "feat/ready-weeks", "how": "copy", "ms": 737, "port_offset": 20, …}
```

Start each agent inside its worktree. `conflicts`, `watch` and `wait_for` find the agent's branch from the folder it runs in.

### 2. Each agent hears about the other

Both agents edit `seconds`. Within a few seconds of the second edit, the hub sees both worktrees. The next session that starts in either worktree is told by its hooks, and the agent already at work finds the same in `conflicts`:

```text
gittem context (each item says why it's here):
- Project `gittem`, branch `fix/within-spaces`, in `~/src/gittem.worktrees/fix-within-spaces`. 2 files changed against `origin/main` (the default branch of `origin`): `crates/gm/src/ready.rs`, `crates/gm/src/ready/tests.rs`. [where this session works]
- Other work in flight changes 1 of your files: `crates/gm/src/ready.rs`: feat/ready-weeks [a conflict is cheaper to avoid now than to resolve later; the `conflicts` tool has the lines]
```

### 3. See exactly where the work collides

```text
gittem {"tool": "conflicts", "args": {}}
```

```sh
gm tool conflicts
```

```json
{"target": "origin/main",
 "likely_conflicts": [{"a": {"kind": "worktree", "label": "feat/ready-weeks", "active": true, "pr": null, …},
                       "b": {"kind": "worktree", "label": "fix/within-spaces", …},
                       "files": [{"path": "crates/gm/src/ready.rs", "kind": "lines", "ranges": [[250, 250, 250, 250]]}]}],
 "you": {"branch": "fix/within-spaces", "behind": 0, "rebase_conflicts": [], "breaks": [],
         "overlaps": [{"risk": "high", "with": {"label": "feat/ready-weeks", …}, "files": [{"path": "crates/gm/src/ready.rs", …}]}],
         "advice": "Other work changes the same lines. Coordinate: land the smaller change first, or keep your edits out of those ranges."},
 …}
```

Both branches change line 250, the doc comment of `seconds`. The prediction compares each worktree's uncommitted edits with its target, shifted to the target's current lines, so it works before anyone commits or pushes ([how prediction works](../guide/in-flight.md#how-prediction-works)). Here the fix is small: one agent leaves the doc comment alone, or the smaller change lands first and the other rebases onto it. Changes to different parts of one file show up as low risk; they merge cleanly.

To ask about a file before editing it, pass `paths`. It lists only the other work:

```text
gittem {"tool": "conflicts", "args": {"paths": "crates/gm/src/ready.rs"}}
→ {"paths": {"crates/gm/src/ready.rs": [{"kind": "worktree", "label": "feat/ready-weeks", "active": true, "pr": null, …}]}, "target": "origin/main"}
```

A rename or removal that the other branch still uses is a different collision: no lines overlap and the second merge doesn't build. `conflicts` lists it under `breaks`; [change shared code](change-shared-code.md#6-check-other-work-before-pushing) shows one.

### 4. Tell teammates on other hubs

Agents on your hub see each other's work directly from their worktrees. A teammate's agent runs on its own hub, so before a change to shared code, take a lease on the paths:

```text
gittem {"tool": "lease_paths", "args": {"paths": ["crates/gm/src/ready.rs"], "minutes": 60, "note": "within: accept spaces and weeks"}}
→ {"already_there": [], "lease": "2a52692e-1", "until": 1797806321776}
```

Their `conflicts`, `team` and `lease_paths` then show it, and `already_there` lists theirs on your paths. A lease warns; it doesn't lock. `lease_paths {}` lists the active leases, each with its branch and agent. See [team](../guide/team.md#path-leases-say-what-youre-about-to-change).

### 5. Keep up with the base

While the agents work, `main` moves. The branch `fix/effects-case` is far behind:

```sh
gm base
```

```text
Branch `fix/effects-case` is 35 commits behind `origin/main`. Changed on both sides, so a rebase may conflict: `crates/gm/src/effects.rs`. Rebase now, while it's small: `git rebase origin/main`, then run the affected tests again.
  main: current
```

An agent gets the same from `conflicts`:

```json
{"you": {"branch": "fix/effects-case", "behind": 35, "rebase_conflicts": ["crates/gm/src/effects.rs"],
         "advice": "Your target changed the same lines: rebase onto it now, while the conflict is small.", …},
 "base": "main moved (35 commits, 109 files): it changed 1 file you changed too. Both sides changed `crates/gm/src/effects.rs`. Rebase now, while the difference is small.",
 …}
```

The hub fetches the important branches every 5 minutes, so the answer is current without a fetch. A watch on a worktree with the `base_moved` event is told, each time the base moves, whether what came in reaches the change's tests ([the base moved](../guide/in-flight.md#the-base-moved-does-it-matter)).

### 6. Park an agent instead of having it wait

Once an agent has pushed and opened its pull request, it doesn't need to sit waiting on CI. It parks:

```text
gittem {"tool": "watch", "args": {"resume": true}}
```

```json
{"id": "w-…", "branch": "fix/within-spaces", "worktree": "~/src/gittem.worktrees/fix-within-spaces",
 "events": ["ci_failed", "changes_requested", "conflict"],
 "wake": "cd '…/gittem.worktrees/fix-within-spaces' && claude -p \"gittem woke you: $GITTEM_EVENT_KIND${GITTEM_PR:+ on PR #$GITTEM_PR}. …\" --resume '<session>'",
 "fired": 0, …}
```

When CI fails, a reviewer asks for changes or a new conflict appears, the hub resumes this session in its worktree, headless, with a prompt that names the event and asks it to find out what happened, fix it, verify, push and park again. Meanwhile you, or the agent, start the next task in another worktree. Other ways to wait: `wait_for` blocks in the tool call for up to 590 seconds, and `gm wait` exits when the event comes ([three ways to be woken](../guide/in-flight.md#three-ways-to-be-woken)).

### 7. See what the agents left behind

Watches, background servers, containers and jobs outlive the command that started them. The hub keeps a ledger:

```text
gittem {"tool": "effects", "args": {}}
```

```sh
gm effects
```

```text
Still there:
- [w-14d7344d] hub watch `w-14d7344d` on `fix/within-spaces` (ci_failed, ci_passed, merged): undo with `gm tool watch remove=w-14d7344d`
```

Each entry says who made it and how to undo it. Run the undo, or `gm effects --done w-14d7344d`, which removes the watch and prints ``removed watch `w-14d7344d` ``. With hooks installed, an agent is told at its stop what it left running. When nothing is left: `Nothing recorded outside the repository.`

### 8. Clean up the worktrees

```sh
gm worktree clean --dry-run    # worktrees whose work has landed and that have nothing uncommitted
gm worktree clean -d           # remove them, and their branches when every commit is pushed or merged
gm worktree rm feat/ready-weeks -d
```

```text
removed ~/src/gittem.worktrees/feat-ready-weeks (gm worktree restore feat-ready-weeks-1797452657308)
  branch deleted (restore recreates it)
```

A removed worktree goes to the trash, uncommitted changes included, and its local services stop. `gm worktree restore` lists the trash and `gm worktree restore ID` puts one back, branch included, for 3 days. An agent calls `worktrees {"action": "remove", "delete_branch": true}` from its worktree.

## In the GUI

- **In flight → Worktrees:** a row per worktree with its branch, agent, uncommitted files, pull request, a conflict badge (it opens Conflicts narrowed to that worktree), and a bell to watch it. An open row says whether the base moving matters to it. **New worktree**, **Remove**, and **Removed** with **Restore**.
- **In flight → Conflicts:** likely conflicts, rebases needed, hotspots and breaks; `/conflicts?work=<id>` narrows to one piece of work.
- **In flight → Watches:** parked agents' watches, with their wake commands, and recent events.
- **In flight → Left behind:** the effects ledger, with **Mark done**, **Remove watch** and **Cancel job**.
- **In flight → Team:** the **Board** tab lists active leases.

## What you used

| Step | Agent | Person | Feature | Reference |
|---|---|---|---|---|
| Worktrees | `worktrees` | `gm worktree new`, `rm`, `clean`, `restore` | [Worktrees](../guide/worktrees.md) | [MCP](../reference/mcp.md#worktrees), [CLI](../reference/cli.md#gm-worktree) |
| Other work | hooks, `conflicts` | `gm tool conflicts` | [Conflicts](../guide/in-flight.md#conflicts) | [MCP](../reference/mcp.md#conflicts) |
| Leases | `lease_paths` | `gm tool lease_paths` | [Team](../guide/team.md#path-leases-say-what-youre-about-to-change) | [MCP](../reference/mcp.md#lease_paths) |
| The base | `conflicts`, `base` | `gm base` | [The base moved](../guide/in-flight.md#the-base-moved-does-it-matter) | [CLI](../reference/cli.md#gm-base) |
| Park | `watch` with `resume` | | [Watches](../guide/in-flight.md#watches) | [MCP](../reference/mcp.md#watch) |
| Left behind | `effects` | `gm effects` | [Left behind](../guide/in-flight.md#left-behind) | [MCP](../reference/mcp.md#effects), [CLI](../reference/cli.md#gm-effects) |

## When things go differently

- **`conflicts` shows nothing yet.** The hub picks up a new worktree's edits within a few seconds; ask again. A pull request is compared only once its branch is fetched.
- **A collision disappears.** Work whose pull request merged or closed, with no new uncommitted changes, is finished and left out of conflicts.
- **Parking is refused** with `no agent session seen in … yet: gittem learns sessions from its hooks (gm context install claude)`. Install the hooks and start a session there. Other agents than Claude Code get `resume knows how to resume Claude Code sessions, not …: give wake`: pass a `wake` command of your own.
- **Three or more agents change one file.** Conflicts lists it under hotspots, with advice for the kind of file. A lockfile is regenerated after rebasing, not merged by hand.
- **A worktree won't go.** `gm worktree rm` refuses with uncommitted changes; `-f` moves them to the trash with it. `-d` keeps a branch that has commits not pushed or merged.
- **The agents started servers.** `gm worktree rm` stops the worktree's local services; `gm effects` lists the rest, with their undo commands.
