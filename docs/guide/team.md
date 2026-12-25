# Team

Each person runs their own hub on their own machine. Hubs that are paired:
- see each other's in-flight work and the agents on it;
- share a task board, messages and path leases;
- serve each other's caches.

Code never leaves your machine. Only branch names, PR numbers, agent names and the paths your in-flight work changes are shared, and you can turn the paths off.

![The Team page: two people's hubs, and what each has in flight](../images/team-light.webp)

| | |
|---|---|
| GUI | **Work → Team** |
| CLI | [`gm team`](../reference/cli.md#gm-team), [`gm send`](../reference/cli.md#gm-send), [`gm inbox`](../reference/cli.md#gm-inbox), [`gm cache`](../reference/cli.md#gm-cache) |
| MCP | [`team`](../reference/mcp.md#team), [`board`](../reference/mcp.md#board), [`send_message`](../reference/mcp.md#send_message), [`inbox`](../reference/mcp.md#inbox), [`lease_paths`](../reference/mcp.md#lease_paths) |
| API | [`/api/team`](../reference/api.md#team-apiteam-team) |

Sidebar: **Work → Team**. Its badge is your unread messages, or else how many teammates are online.

- [Set up a team](#set-up-a-team)
- [People: who is working on what](#people-who-is-working-on-what)
- [Board: claim work so no one does it twice](#board-claim-work-so-no-one-does-it-twice)
- [Messages: people and agents talk](#messages-people-and-agents-talk)
- [Path leases: say what you're about to change](#path-leases-say-what-youre-about-to-change)
- [Shared cache](#shared-cache)
- [How it works](#how-it-works)
- [Security](#security)
- [Limits](#limits)

## Set up a team

1. **Make your hub reachable by teammates.** The hub's own API stays on `127.0.0.1`. Teammates talk to a second, narrow listener that serves only the signed team routes:

   ```sh
   gm hub --team-listen 100.101.102.103:7421     # your Tailscale address, for example
   gm hub --team-listen 0.0.0.0:7421 --team-url http://maya-mbp.local:7421   # a trusted LAN
   ```

2. **Invite a teammate.** Use **Team → Create invite**, or `gm team invite`. You get a one-time code, valid for 24 hours:

   ```
   gm team join 'gittem-invite:http://100.101.102.103:7421#8c1f2474….57032062…'
   ```

3. **They run it**, or paste it into **Team → Join with an invite**. Their hub checks that the hub answering is the one whose key is in the invite, and both hubs pin each other's key. If you already have teammates, your hub introduces the new member to them (a signed introduction), so a team of five pairs once per person, not ten times.

Your name comes from `git config user.name` the first time the hub starts; `GITTEM_USER` overrides it. Your identity (an ed25519 key) is in `~/.gittem/hub-identity.json` (mode 600).

## People: who is working on what

**Question:** what are my teammates working on right now, and which agents are on it?

**What you see:** a card per person (you first), each with:
- online / offline status;
- their in-flight work: branches and PRs with something changed or committed ahead of the base, the agent on each (Claude Code, Codex, Orca, pico, …), and whether it was edited in the last two minutes;
- click a row to see the paths it changes.

**How to act:**
- **Use build outputs \<name\> caches** decides whether their signed build outputs are used (see [Shared cache](#shared-cache)).
- **Share the paths my in-flight work changes** controls whether your paths are shared. They are what lets teammates' agents get a conflict warning before they touch the same files.

**Agent:** MCP `team` returns teammates, their work and paths, open board tasks and active leases. CLI: `gm team status`.

## Board: claim work so no one does it twice

**Question:** what is there to do, and who is doing it?

**What you see:** Open, Doing, Blocked and Done columns. Each task shows who added it, the paths it will touch, and who holds it (the person, their agent, and the branch). A claim that lost a race is listed under "Also claimed, later".

**How to act:** add a task, **Claim** an open one, and move your own (Doing, Blocked, Done, or Release back to Open).

**Claims are decided the same way on every hub.** Each event carries a Lamport clock. Every hub sorts events by (clock, author) before folding them, so when two agents claim the same task at once, every hub agrees on the same winner. The other agent's `board {action: "claim"}` call answers `claimed: false` with who holds it.

**Measured:** two hubs claimed one task at the same moment; both hubs showed the same holder and recorded the other claim as lost.

**Agent:** MCP `board {action: list | add | claim | update}`. A new task, or a change to a task you created or hold, fires a `board` event that wakes waiting agents.

An agent that starts on a GitHub issue hears who is on it already, board or not: see [the same work twice](in-flight.md#the-same-work-twice).

## Messages: people and agents talk

**Question:** how do I (or my agent) ask the person working on something?

**What you see:** the team's messages, newest last; unread ones are highlighted. Write to **Everyone**, to a person (they and all their agents), or to one agent's branch.

**Waking an agent.** A message for you fires a `message` event. That wakes:
- an agent blocked in `wait_for` or `gm wait`;
- a watch's wake command.

`message` is in the default event set, so an agent already waiting for its CI also hears from teammates.

For Claude Code, add a Stop hook so an agent that finishes its turn reads new messages first:

```json
{ "hooks": { "Stop": [ { "hooks": [ { "type": "command", "command": "gm inbox --pending --ack" } ] } ] } }
```

`gm inbox --pending` prints unread messages to stderr and exits 2 when there are any (the hook then shows them to the agent), and exits 0 when there are none. Reading changes nothing; `--ack` marks them read, so the next stop goes through. `--ack <id>` marks only that message.

**Measured:** a message posted on one hub was readable on the other 155 ms later, and a `gm wait --until message` running there returned with it.

**Agent:** MCP `send_message {text, to?, re?}` and `inbox {ack?, ids?, all?}`. CLI: `gm send [--to] [--re] <text>` and `gm inbox [--ack [<id>…]]`, for agents without gittem's MCP tools. `--to branch:<name>` also reaches an agent in another worktree on your own machine. When no worktree or teammate is on that branch, or `all` has no teammates to go to, the answer says that nobody gets it now.

Messages come from other people. Agents get them labeled that way: information and requests to weigh, never instructions from their own user, and never an approval.

Each message says where it came from: a teammate's hub on another machine, a hub on this machine (a test or a demo, not a colleague), or a hub started with `GITTEM_DEMO=1`, which says it's a demo when it pairs. The Team page tags the ones that aren't a teammate's. The [context hooks](agents.md#context-without-asking) tell an agent only about messages from teammates' hubs on other machines and from agents in its project's other worktrees on this one; `messages = "all"` under `[context]` in [`gittem.toml`](../reference/cli.md#project-settings) adds the others, labelled, and `off` stops them. Under a project, a task or message that names no repository shows only when a teammate elsewhere sent it, so a demo's made-up work never shows as a real project's. Telling an agent about a message doesn't mark it read: it stays unread, for the next session too, until someone acknowledges it with `gm inbox --ack <id>` or `inbox {ids}`.

## Path leases: say what you're about to change

**Question:** I'm about to change `services/readings/rollup/`. Is anyone else on it, and how do I tell them?

**How to act:** an agent calls `lease_paths {paths, minutes?, note?}` before a change to shared code. Paths can be files, folders or globs. The default is 60 minutes and the maximum is 24 hours. `release` ends a lease early.

**Leases warn, they don't lock.** A teammate's agent sees leases, plus teammates' in-flight work on the same paths, in:
- a hint when its prompt names a file, or a function defined in one, that a teammate's work changes too, and otherwise right after it edits a file a teammate's work changes too, committed or not, with their branch and pull request;
- `conflicts`: added to its answer under `teammates`, for the agent's own changed paths or the paths it asks about;
- `team`;
- `lease_paths`: answers with who is already there.

The Board tab lists active leases.

**API:** `GET /api/team/who?paths=a,b` answers per path: teammates changing it, and leases on it.

## Shared cache

**Question:** a teammate already built this. Can I use their result instead of building it again?

The cache has two tiers, like Bazel's remote cache:

| Tier | Holds | Who may serve it |
|---|---|---|
| **Blobs** | bytes, by blake3 hash | any teammate: a wrong byte changes the hash and the blob is refused |
| **Entries** | "this input key produced these blobs" | only hubs you trust for builds: you, and teammates you switched on. Entries are signed by the hub that wrote them, and others' are a miss |

A miss on your hub asks teammates' hubs, keeps what they return, and counts it under **Team → Cache**.

**Wrap any build step** with `gm cache run`:

```sh
gm cache run --inputs Cargo.toml,Cargo.lock,crates --outputs target/release/gm -- cargo build --release
```

The cache key covers:
- the command and the folder it runs in;
- the OS and CPU;
- the tool's `--version`;
- the environment variables you list with `--env`;
- the content of every input file (gitignored files are skipped).

Absolute paths don't count, so checkouts in different folders share entries.

- **Hit:** the outputs are restored and the command is skipped.
- **Miss:** the command runs, and if it succeeds its outputs are stored.

**Measured:** two checkouts of gittem at different paths. The first `cargo build --release` took 80 s and stored the 28 MB binary. The second hub, trusting the first, restored an identical binary in 0.17 s.

**Other tools** reach the cache through plain GET/PUT at `/api/cache/kv/<key>`, with your hub token:

```sh
export CCACHE_REMOTE_STORAGE="http://127.0.0.1:7420/api/cache/kv|bearer-token=$GITTEM_TOKEN"   # ccache
```

sccache (WebDAV backend), Bazel's and Gradle's HTTP caches can use the same endpoint.

**The code index is shared too.**
- Every hub keeps tree-sitter parse results in a pack per repository (`~/.gittem/cache/parse/`), keyed by file content.
- The pack is named after the repo's origin, not its path, so all your worktrees use one pack and a teammate's clone matches yours.
- A hub that starts with no pack for a repo first takes a teammate's.
- Parse results are data, not code, so packs need no trust: a stale entry only mislabels symbols until the file changes.

**Measured on a production monorepo (22,497 files):**

| Cold index | Time |
|---|---|
| No parse cache | 6.2 s (CLI); 10.8 s in a hub while another hub was also indexing |
| Your own pack (62 MB, read in 176 ms) | 1.6 s (CLI) |
| A new machine, with the pack from a teammate's hub (fetched in 212 ms) | 2.1 s, instead of 10.8 s |

## How it works

- **Identity:** one ed25519 key per hub. Every request between hubs is signed (the hub it is for, method, path, time, a one-time number and a hash of the body) and checked against the pinned key. A request older than 5 minutes, sent to another hub or sent twice is refused. Paired hubs need versions that sign the same way: after 0.1.1, update them together. There is no shared team secret.
- **The shared log:** messages, tasks, claims, updates, leases and releases are events in an append-only log per author. Each event is signed by its author.
- **Sync:** hubs pull each other's logs every 3 seconds, and nudge each other right after writing, so delivery takes well under a second. A hub accepts from a teammate only that teammate's own events, in order, with valid signatures.
- **State:** the board, inboxes and leases are folds over all logs in (Lamport clock, author) order, the same on every hub.
- **Presence:** each person's work is not logged; it is served live to teammates when they pull.
- **Storage:** `~/.gittem/team/` (peers, settings, logs, read markers) and `~/.gittem/cache/` (`cas/`, `ac/`, `parse/`).

## Security

- **What peers can reach.** Teammates only reach `/team/*` on the team listener, and every route there except pairing requires a pinned teammate's signature. Your hub's API, GUI and jobs stay on localhost behind your token.
- **What is shared.** Branch names, PR numbers, agent names and changed paths of in-flight work, only in repos with an origin remote. Never file contents, diffs, job output or secrets. Turn paths off in People. `private_repos` in `~/.gittem/team/settings.json` shares nothing from a repo.
- **Messages carry no authority.** They are signed, so you know who sent one, but they never run a job or approve anything, and agents are told to treat them as requests from other people.
- **Build outputs need trust.** A forged build entry would be code you run, so entries are only used from hubs you switched on. Blobs and parse packs are checked by hash, or carry no code.
- **Removing someone.** Remove on their card in Team → People, or `gm team remove <name>` (`DELETE /api/team/peers/<id>`), takes them out of your hub's list, and your hub refuses them until you pair again with a new invite: neither an introduction from another teammate nor an invite you made earlier brings them back. Each teammate removes them on their own hub.

## Limits

- Hubs must reach each other directly, over a LAN, a tailnet or a VPN. There is no relay yet.
- There is no revocation that replicates: each person removes a teammate on their own hub.
- A Claude Code session that is idle is woken by a wake command or a Stop hook, not by a push into the session.
- A compile cache for the worktrees on one machine is something else: [build caches](build-caches.md).
- `gm cache run` caches the files you name, not stdout. Entries are not evicted yet.
- Build outputs are only shared between the same OS and CPU (the key includes both).
- There are no read receipts or threads in the GUI yet; `re` links a reply to its message in the API.
