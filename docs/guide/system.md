# Machines, settings and previews

| Page | URL | Question it answers |
|---|---|---|
| [Nodes](#nodes) | `/nodes` | Which machines can run work, and are they healthy? |
| [Settings](#settings) | `/settings` | Hub details, appearance, previews, sign out |
| [Roadmap](#previews-and-the-roadmap) | `/roadmap` | What is planned, and what do the previews show? |

## Nodes

**Question:** which machines are connected, how loaded are they, and what can they run?

A node is any machine running `gm node`: your laptop, an always-on desktop such as a Mac mini, a server, or a cloud container. Nodes connect to the hub over a WebSocket and report every few seconds.

The machine the hub runs on shows up by itself, marked **hub**. It takes jobs only once `gm node` runs on it.

**What you see:** one card per node with:
- status (online or offline, live: stop a node or close a laptop lid and it goes offline);
- kind (`laptop`, `desktop`, `server`, `cloud`), OS and architecture;
- live CPU and memory, with recent history, and load;
- how much of the CPU and memory gittem itself uses: its hub, nodes, MCP servers and hooks, and the checkers and language servers the hub keeps running. Your builds, jobs and services don't count. A node with an older gm doesn't report it;
- disk, and the size of gittem's own folder (caches, snapshots, coverage, logs);
- detected tools (`git`, `cargo`, `node`, `pnpm`, `python3`, `uv`, `go`, `docker`, ...) and coding agents (`claude`, `codex`, `opencode`, `gemini`);
- its working directory, or "snapshot" if jobs sync a copy of the project from the hub;
- running jobs.

**Add a node** shows the commands to copy, with your hub URL and token filled in:

- **This machine:** install `gm` (`cargo install --path crates/gm` from the gittem repo) and run `gm node --hub <url> --token <token>`.
- **Cloud (Docker):** build `deploy/cloud-node/Dockerfile` and run it anywhere Docker runs. Cloud nodes don't need a checkout: they pull a snapshot of the project from the hub for each job.

**Remove** on an offline node takes it off the page. It comes back if its `gm node` connects again.

To let other machines join, start the hub with `--listen 0.0.0.0:7420`. Anyone with the token can run commands on your nodes, so only share it on networks you trust.

### Where jobs run

[Jobs](in-flight.md#jobs) with node **Auto** follow the placement policy:

1. Only online nodes that have the command's tool (the first word of the command: `cargo`, `pnpm`, `uv`, `python`/`pytest` → `python3`, `go`, `docker`, `git`, ...).
2. `git` commands need a node whose `--workdir` is the project's checkout, because snapshots carry no `.git`.
3. Always-on machines you own (`desktop`, `server`) first, then `cloud`, then `laptop`.
4. Among equals: a node with a checkout of the project, then fewer running jobs, then lower CPU.

The reason is stored on the job and shown in the GUI, for example "auto: mac-mini is always-on machine you own (preferred), idle, has `cargo`".

A node runs a job in its `--workdir` if that is the project's checkout. Otherwise it syncs the project into `~/.gittem/node/<name>/snapshots/<project>`: only changed files move, and files deleted on the hub are deleted on the node.

**Agent and CLI:** MCP `list_nodes`, `run_job`. CLI `gm node`. API: `GET /api/nodes`, `DELETE /api/nodes/{id}`.

**Limits:** no wake-on-LAN or remote shutdown; a node that is asleep is offline. Jobs are single shell commands.

## Settings

**What you see:**
- **Hub:** name, version, the project folder, and a hint of the token (its first characters, never the whole token).
- **Appearance:** light, dark or system theme, and **Show previews**, which turns preview pages and preview-only controls on or off (below).
- **Desktop notifications:** off until you turn them on; only for what is [urgent in the inbox](inbox.md#desktop-notifications).
- **Memory:** how much the hub may use on its machine, what it uses, and how each project's index is kept ([below](#memory)).
- **Connect a coding agent:** the `claude mcp add gittem …` command for this hub, ready to copy. It includes this browser's token, so don't paste it anywhere public.
- **Sign out:** forgets the token stored in this browser. You will need the hub URL with `?token=` again, or paste the token.

## Memory

**Question:** how much of this machine's memory may gittem use, and what does it do with it?

Most of what the hub holds is the code index of each project. You say how much memory the hub may use, on **Settings → Memory**, with `gm resources memory 2GB`, or in [your own `gittem.toml`](../reference/config.md#hub-and-resources). gittem then chooses how to store the indexes:

| | What gittem does | What you notice |
|---|---|---|
| Within the amount | Keeps every index in memory, with the files' text compressed | |
| Over the amount | Moves the files' text to a file, for the project unused the longest first | |
| Still over | Unloads the index of projects nobody used for 30 minutes | The first question about such a project waits while its index loads |

More memory than the projects need makes nothing faster; it only saves loading unused projects again. Answers are the same in every case. A project in use is never unloaded, so with very little memory the hub can go over the amount: Settings then says so.

- **`auto`**, the default, is an eighth of the machine's memory, 512 MB at least and 1 GB at most.
- Each machine that runs a hub has its own setting.
- It covers the hub's own process. Nodes and MCP servers take little. Checkers and language servers have a [limit of their own](../reference/environment.md), an eighth of the machine's memory by default. Builds and services have none.
- While an index is being built the hub can go over for a moment.

### What took the memory

The same page shows the hub together with everything it started, now and when it took the most on each of the last 14 days:

| Column | What it counts |
|---|---|
| **Hub** | The hub's own process, which the setting above is about |
| **Checkers** | Type checkers, linters and language servers |
| **Commands** | Everything else the hub started: git, builds, tests, jobs |
| **Cache** | Files the system keeps in memory for them, and gives up when other programs need the room. Shown for a hub that runs as a service of its own on Linux |

Under each row are the time of the peak and the largest programs then, never their arguments. The hub looks every 10 seconds while a checker runs and every 30 seconds otherwise, so a shorter peak can be missed. On Linux, `systemctl status` shows a higher figure than **Total**: it includes the file cache.

**Agent and CLI:** MCP `resources` with action `memory` (to read). CLI `gm resources memory`. API: `GET` and `PUT /api/memory`.

## Previews and the roadmap

gittem's GUI includes previews of planned features. They run on **sample data** (repos such as `acme/api`), not on your code. To keep it clear what works:

- By default, only working pages and controls are shown.
- Turn on **Settings → Show previews** to add the preview pages to the sidebar, each in the group its finished page will belong to, and the roadmap-only buttons to real pages.
- **Roadmap** (`/roadmap`) lists every preview page, grouped as in the sidebar, and has the same toggle. It is always the last item in the sidebar, with the number of planned areas.

Preview pages today: Intents, Agents, Memory, Agent evals, Contracts & APIs, Review & Health, Security, Benchmarks, UI tests & perf, Environments, Promotion & Flags, Releases & Deploy, Observability, Devices & Logs, Apps & Artifacts, Import CI/CD, Integrations, Event log & Backups.

What these are meant to become is described in [VISION.md](../VISION.md) and the area specs in [`docs/spec/`](../spec/).

## Data on disk

Everything the hub keeps lives in `~/.gittem` (or `$GITTEM_HOME`). The main files:

| File | Holds |
|---|---|
| `hub.token` | The hub token (mode 600) |
| `hub-projects.json` | The projects the hub serves |
| `hub-watches.json` | Watches |
| `hub-context-history.json` | Daily agent-context quality snapshots |
| `cache/similar/` | Issues and pull requests read from GitHub, to [find those alike](in-flight.md#the-same-work-twice) |
| `cache/deps/` | Registry lookups for dependencies (refreshed after 12 h) |
| `node/<name>/snapshots/` | Project snapshots on a node |

Once a day the hub removes what it can make again and nobody used:

| Folder | Kept at most | Removed when unread for |
|---|---|---|
| `cache/diag/`: diagnostics of base commits | 256 MB | 14 days |
| `cache/cas/`: the shared build cache | 1 GB | 14 days |
| `cache/parse/`: parsed code | 1 GB | 30 days |
| `cache/github/`: GitHub's answers | 256 MB | no limit |
| `base/`: snapshots of base commits, with their build output | no limit | 14 days |

The [configuration reference](../reference/config.md#in-gittems-data-folder) lists every file and folder there, and which are safe to delete.
