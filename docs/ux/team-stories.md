# Team user stories

How several people and their agents use gittem together. Each story is walked through against what exists today (2026-12-15), with the friction it exposed. The single-developer stories are in [user-stories.md](user-stories.md).

## People

| Person | Role | Machines and agents |
|---|---|---|
| **Maya** | Senior engineer | MacBook plus a Mac mini always on; 3–6 Claude Code and Codex sessions in worktrees |
| **Dana** | Engineer, joined last month | One laptop; Codex and Cursor |
| **Theo** | Tech lead | Reviews more than he writes; wants to see the team's work at a glance |
| **Lee** | Contractor | Works on one repo; should see only that repo |
| **The agents** | Claude Code, Codex, Cursor, pico, Orca | Act through MCP and `gm`; can't see each other without gittem |

## Stories

Status key: **done** works today and was verified; **partial** works with friction; **gap** is not built.

### 1. Dana's first day: a warm machine in minutes (done)

Dana clones the monorepo, starts `gm hub`, and pastes Maya's invite.

1. Her hub pairs with Maya's and is introduced to the rest of the team.
2. Before its first index, it takes Maya's parse pack. The monorepo indexes in 2.1 s instead of 10.8 s.
3. She switches on "Use build outputs Maya caches".
4. Her first `gm cache run … cargo build --release` restores Maya's binary in 0.17 s instead of building for 80 s.

Friction found:
- **H. The invite needs a reachable address.** If Maya's hub wasn't started with `--team-listen`, Create invite explains why it can't make one, but she has to restart the hub. *Next:* let Settings start the team listener without a restart, and detect a Tailscale address to suggest.
- **M. Trust is per person and starts off.** That is right for security, but new joiners don't know to turn it on. *Next:* when a cached build is refused because of trust, say whose it was and how to trust them, in `gm cache run`'s output and on Team → Cache.
- **M. Package downloads aren't shared yet** (npm, PyPI, NuGet, crates). They are the safest and biggest win for a new machine, because they are content-addressed upstream. *Next:* a pull-through mirror per ecosystem on the hub, with blobs shared through the same cache.

### 2. Two agents, one task (done)

The team board has "Add retention to reading_rollup". Maya's Claude Code and Dana's Codex both pick it up within the same second.

1. Both call `board {action: "claim"}`.
2. Every hub folds the events in (Lamport, author) order, so every hub says Dana's Codex holds it.
3. Maya's agent is told `claimed: false, held_by: dana (Codex)` and picks another task.
4. The Board shows "Also claimed, later: Maya (Claude Code)".

Friction found:
- **M. A losing claim lands in Doing for a moment on the loser's own hub**, until the winner's event arrives (well under a second). *Next:* have `board claim` wait one sync round before answering.
- **L. No task dependencies.** Agents can't say "B after A". *Next:* `after: [task]` on tasks; claiming a blocked task is refused.

### 3. "Are you changing this?" (done)

Dana's agent is about to change `services/readings/rollup/`.

1. It calls `lease_paths` for the folder, then `conflicts`.
2. `conflicts` lists teammates changing those paths (from their shared in-flight paths) and any leases on them.
3. Maya's in-flight branch shows up, so the agent asks with `send_message {to: "user:Maya", …}`.
4. Maya's waiting agent wakes with a `message` event within a second. Maya answers in Team → Messages.
5. Dana's agent gets the answer on its next `inbox` call, or from its Stop hook.

Friction found:
- **H. Cross-person conflicts are path-level only.** In-hub conflict prediction compares line ranges of diffs. Between people we share paths, not diffs, so two edits to different functions in one file still warn. *Next:* share changed line ranges (still not contents) and reuse the same overlap check.
- **M. A conversation is a flat list.** `re` links a reply in the API, but the GUI doesn't group threads. *Next:* group by `re`, and show a "waiting for reply" state.
- **M. Idle Claude Code sessions** aren't pushed a message. They need a wake command or the Stop hook. *Next:* a Claude Code channel adapter once channels work on the current MCP revision.

### 4. Theo's morning: what is the team doing? (partial)

Theo opens Team → People. He sees each person's in-flight branches, PRs, agents, and what is active right now. The Board shows what is claimed and blocked.

Friction found:
- **H. No team-wide conflict view.** Conflicts covers only work on Theo's own hub (his worktrees and the PRs on GitHub). Teammates' local branches that have no PR yet are invisible there. *Next:* add peers' work to Conflicts as "teammate" work items, using their shared paths.
- **M. People shows every worktree with a change**, including stale ones (Maya has 15, most a week old). *Next:* sort by activity and fold anything idle for more than 2 days into "+N idle".
- **L. Home doesn't mention the team.** *Next:* a Team card on Home (unread, open tasks, teammates online).

### 5. Maya's Mac mini builds overnight; everyone starts warm (partial)

Maya's always-on Mac mini runs `gm cache run` for the main branch's build and tests after each merge (a watch with a wake command on `base_moved`). In the morning everyone's first build is a cache hit.

Friction found:
- **H. It needs a hand-written wake command.** *Next:* a "pre-warm" setting per project, with the commands to run when the base moves.
- **M. Test results aren't cached.** `gm test` runs the affected tests every time. *Next:* `gm test` keys each test target's result by its inputs (the files the code index says it depends on), and skips targets that passed with identical inputs, on any teammate's machine.
- **M. No eviction.** The cache grows without bound. *Next:* a size cap with least-recently-used eviction (a pinned base build is kept).

### 6. Lee, the contractor (gap)

Lee should see the one repo he works on, not the team's other repos.

Today a hub shares every repo with an origin, except the repos listed in `private_repos`. There is no per-teammate scoping.

*Next:* scope each teammate to repos, or to a group, when inviting ("invite to github.com/org/app only"). The repo set is checked on every feed and cache request.

### 7. Someone leaves (partial)

Each teammate removes them on their own hub (`DELETE /api/team/peers/<id>`). Their past messages and tasks stay in the log; their key stops working on that hub.

*Next:*
- a signed "removed" event that every hub honors, so one person can remove a member for the team;
- a Remove button in People.

## Cross-cutting decisions

- **Hubs own the state; agents only talk to their own `gm mcp`.** Agents don't need to know about the network, keys or peers.
- **Leases warn, they don't lock.** Locks between machines that go to sleep would block work. Warnings reach the agent in tools it already calls (`conflicts`, `team`).
- **Messages carry no authority.** Agents see them labeled as requests from other people. A message can wake an agent but cannot run a job, approve anything or change settings.
- **Blobs and parse packs need no trust; build entries do.** That is the line between data that is checked by hash and claims about what a command produced.
- **Code never leaves the machine.** Presence shares names and paths, and nothing else. Every new shared field has to justify itself against that.

## What was built for these stories

| Piece | Where |
|---|---|
| Hub identity, pairing, introductions, signed requests | `crates/gm/src/hub/team.rs`, `team_api.rs` |
| Board, messages, leases (signed per-author logs, folded the same on every hub) | `hub/team.rs` |
| `message` and `board` watch events | `hub/watches.rs` |
| MCP `team`, `send_message`, `inbox`, `board`, `lease_paths`; `conflicts` with teammates | `crates/gm/src/mcp.rs` |
| `gm team`, `gm inbox`, `gm cache run` | `crates/gm/src/team_cli.rs` |
| Shared cache: blobs, signed entries, peer read-through, `kv` for other tools | `hub/cache.rs` |
| Content-keyed parse cache, shared between worktrees and teammates | `crates/gm/src/parse_cache.rs` |
| Team page (People, Board, Messages, Cache), sidebar badge | `web/src/pages/team.tsx` |
