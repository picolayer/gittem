# Worktrees

Parallel agents each work in their own git worktree. A plain `git worktree add` gives a bare checkout: no installed packages, no local env files, local services that fight over the same ports, and a first `git status` that rehashes every file. gittem makes worktrees that are ready to work in, in about a second. It removes them into a trash you can restore from, and cleans up the ones whose work has landed. Claude Code, T3 Code, Orca, Conductor, Codex and Grok Build (formerly Cursor) can hand their worktrees to gittem too.

![The Worktrees page: five checkouts, which agent made each, and which will conflict](../images/worktrees-light.webp)

| | |
|---|---|
| GUI | **Work → Worktrees**: **New worktree**, **Remove** and **Snapshots** on each row, the template line, and **Removed** with **Restore** |
| CLI | [`gm worktree`](../reference/cli.md#gm-worktree) (alias `gm wt`) |
| MCP | [`worktrees`](../reference/mcp.md#worktrees) |
| API | [`/api/worktrees`](../reference/api.md#worktree-lifecycle) |

## Day to day

```
$ gm worktree new feat/login
/src/app.worktrees/feat-login  (feat/login, copied from the template in 0.7s)
  configuration: working copy
  took the ready copy
  1 virtualenv(s) moved
  spare 0.0s, checkout 0.3s, relocate 0.1s, local files 0.1s, setup steps 0.1s
  local services run on their port + 10
$ cd /src/app.worktrees/feat-login      # packages installed, .env copied, `git status` fast
…
$ gm worktree rm feat/login -d
removed /src/app.worktrees/feat-login (gm worktree restore feat-login-1797452657308)
  branch deleted (restore recreates it)
```

- `new BRANCH` makes a new branch from the remote's default branch, or checks out an existing one (local, or tracking `origin/BRANCH`). Worktrees go next to the repository in `<repo>.worktrees/`.
- `-x CMD` then runs a command in it: `gm worktree new fix/retry -x claude`.
- `rm` takes a branch, a worktree's folder name or its path, or `.` for the one you're in. It stops the worktree's local services, runs the teardown commands, and moves the worktree to the trash. With uncommitted changes it refuses unless you pass `-f`; the changes go to the trash with it. `-d` also deletes the branch, but only when every commit on it is pushed or already in the default branch.
- `restore` lists the trash, and `restore ID` puts a worktree back, branch included. If the branch has moved since, a worktree without uncommitted changes comes back at the branch's new commit. One with changes comes back at the commit they were made on, without a branch, and gm prints the commands that take them to the branch. The trash keeps removed worktrees for 3 days.
- `clean` removes worktrees whose work has landed and that have nothing uncommitted. Landed means the pull request was merged, the remote branch was deleted, or the branch's commits are all in the default branch. A branch that never had commits of its own doesn't count as landed, also after a rebase or a fast-forward. `--dry-run` lists them first.

## Going back

An agent in trouble runs `git checkout -- .`, `git reset --hard` or `git clean -fd`, and hours of uncommitted work are gone, sometimes yours. With [gittem's hooks](context.md) installed, a snapshot of the checkout is taken first. This works in the main checkout as in any worktree, and without a hub running.

```
$ gm worktree snapshots
3f9a1c04  2 min ago   before `git reset --hard`  (Claude Code 288a09e3)
          going back: src/cart.py changes, src/tax.py returns
81d20b7e  26 min ago  end of a turn  (Claude Code 288a09e3)
          going back: src/cart.py changes
$ gm worktree back 3f9a1c04
back to 3f9a1c04: 2 files written
  undo: gm worktree back c5520e19
```

**When one is taken**
- Before an agent's shell command that throws away uncommitted work: `git reset --hard`, `git checkout` or `git restore` of paths, `git clean`, `git stash drop` and `clear`, `git rebase`, the `--abort` of a merge or rebase, `rm` and `find -delete` of files that aren't committed. Also inside a longer line, `bash -c '…'` or after a `cd`.
- At the end of a turn, when the session has edits that aren't committed. This one needs the hub.
- The same state is kept once.

A command gittem can't recognize gets none: a script that deletes files, or a file overwritten with `>`. What was there at the end of the last turn is still kept. Commands you type yourself in a terminal don't go through the hooks either.

**After such a command** the agent is told once what is gone and which snapshot has it, so it can put back what it didn't mean to lose. When nothing was lost, it hears nothing.

**Going back** puts back the files byte for byte, the index (what was staged, and a merge in progress), the branch's commit, and dropped stashes. How the checkout is at that moment becomes a snapshot first, so going back can be undone. `--file src/cart.py` brings back one file or folder and leaves the index and the branch alone. When the snapshot was taken on another branch, gm says which one to switch to first.

**What isn't in one:** files that git ignores, files over 10 MB, submodules and repositories inside the checkout, and whatever is past 100 MB or 10,000 files in one snapshot. The list names what was left out, and going back never touches it.

A snapshot is a commit on a hidden ref, `refs/gittem/snapshots/…`. `git log`, `git branch` and `git stash list` don't show it, and `git push`, `--all` and `--tags` don't send it. `git push --mirror` sends every ref, so it does send them, and `git log --all` lists them. They are kept for 3 days and up to 500 MB per repository: `snapshot_days` and `snapshot_mb` under [`[worktrees]`](../reference/config.md#worktrees) change that, and `snapshot_days = 0` turns them off.

## How a worktree is ready in a second

**The template.** gittem keeps one hidden checkout per repository at the remote's default branch, with the setup steps already run: packages installed, virtualenvs built. It lives in `~/.gittem/worktrees/`, outside `.git/worktrees`, so `git worktree list` and other tools don't show it. The hub checks every 5 minutes and rebuilds it in the background when the default branch has moved. A rebuild starts from a copy of the previous template, so only steps whose inputs changed run again.

**A copy, not a checkout.** A new worktree is a copy-on-write copy of the template. Files take no extra disk space until they change.

- **macOS, 10,000 files or more: a disk image.** The template lives in an APFS disk image (ASIF on macOS 26 and later, a sparse image before). A new worktree is a clone of that one file, mounted at the worktree's path. The clone takes a few milliseconds and the mount half a second to a second, whatever the number of files: 300,000 installed files cost the same as 300. Every file keeps its inode and times, so git's index from the template is right as it is.
- **Smaller repositories, and Linux: a folder.** The template is a folder, and a new worktree is a copy of it, cloned file by file on Btrfs and XFS and folder by folder on APFS, on several threads. The filesystem makes an entry for each file, about 50 µs each: below 10,000 files that's quicker than a mount, but it takes about 15 seconds for a JavaScript monorepo with 300,000 installed files. `store = "image"` or `store = "dir"` in `gittem.toml` picks one whatever the size. On APFS a big tree is cloned in pieces of up to 2,000 files: one clone of the whole tree would hold up every file creation and rename on the disk until it finished, stalling editors and `git` for seconds.

gittem also keeps one spare copy ready, so `new` only has to take it: a rename. On macOS the spare is a mounted copy of the image, in a hidden `.gm-spare-*` folder next to the worktrees, since a mounted volume can only be renamed within its folder. It runs `git status` once when it's made, so the first one in your worktree doesn't have to read every file's metadata from the image. The next spare is made in the background, starting two seconds after `new` returns so it doesn't slow the first commands in the new worktree. A `new` that comes while the spare is being made waits for it, and starts it at once if it hasn't started. `GITTEM_SPARE=0` turns the spare off. Then `new`:

1. registers the copy as a git worktree with the template's index: as it is on a disk image, or updated for the copy's new inode numbers in a folder, so the first `git status` doesn't rehash every file;
2. puts it on its branch. A new branch from the default branch only moves `HEAD`, since files and index are right already; an existing branch is checked out, which only touches files that differ. A post-checkout hook (husky's included) runs either way, with the arguments `git checkout` gives it;
3. moves Python virtualenvs to the new folder (their scripts and `pyvenv.cfg` hold absolute paths);
4. copies local files from the main checkout (see below);
5. runs only the setup steps whose inputs differ from the template's, or whose outputs are missing. A branch that changes `pnpm-lock.yaml` reruns `pnpm install`; one that doesn't runs nothing.

On a large Python and Node monorepo this takes about a second, against more than ten for `git worktree add` plus the installs. The first `git status` takes a fifth of a second instead of more than one.

Where the filesystem can't clone (a different disk, or ext4), `new` falls back to `git worktree add` and runs every step.

**After a restart.** Mounts don't survive a restart. The hub mounts every worktree again when it starts, and `gm worktree mount` does it by hand. Until then a worktree's folder is empty. git's record of each worktree on a disk image is locked, so `git worktree prune` keeps it meanwhile and `git worktree remove` refuses to empty it: remove it with `gm worktree rm`.

## Setup steps

Steps are detected from tracked lockfiles, one per folder:

| Lockfile | Step | Output | Warm (template only) |
|---|---|---|---|
| `pnpm-lock.yaml` | `pnpm install --frozen-lockfile --prefer-offline` | `node_modules` | |
| `bun.lock`, `bun.lockb` | `bun install --frozen-lockfile` | `node_modules` | |
| `yarn.lock` | `yarn install --frozen-lockfile` | `node_modules` | |
| `package-lock.json` | `npm install --prefer-offline --no-audit --no-fund` | `node_modules` | |
| `uv.lock` | `uv sync --frozen` | `.venv` | |
| `poetry.lock` | `poetry install --no-interaction` | `.venv` | |
| `Cargo.lock` | `cargo fetch --locked` | `target` | `cargo build --locked --all-targets` |
| `go.sum` | `go mod download` | | `go build ./...` and `go test -run '^$' ./...` |
| `Gemfile.lock` | `bundle install` (frozen) | | |
| `gradlew` | `./gradlew --quiet help` | `build` | `./gradlew --quiet assemble` |

For Cargo, Go, Bundler and Gradle, only the topmost lockfile of each tool down a branch of folders counts. Lockfiles in `vendor`, `third_party`, `testdata`, `fixtures` and `__tests__` folders never count: they're someone else's code or data for tests. For these four tools, ones in `examples` and `test(s)` folders don't either, since a nested Go module or a `fuzz/` workspace isn't what a worktree builds.

**Build caches.** A step's `warm` command runs only when the template is built, after the step itself. It fills the build cache that every copy inherits: a Rust worktree starts with the template's `target/`, so `cargo build` there should compile the workspace's own crates, not its dependencies. Go's caches are per user, so warming builds the dependencies once for every worktree. A worktree never runs `warm`, so `gm worktree new` stays as fast as a copy. When the template is first built for a `new`, warming is left for the hub to do in the background a few minutes later. A warm command that fails is noted, and copies get whatever it built. For worktrees that don't start from the template, a [compile cache](build-caches.md) shares the dependencies.

Steps run with the project's toolchain on `PATH` and `CI=true`, plus `GITTEM_WORKTREE` (its path), `GITTEM_WORKTREE_NAME` (its folder name), `GITTEM_WORKTREE_ID` (8 hex characters, stable for that path: handy for a database or container name), `GITTEM_MAIN_CHECKOUT` and `GITTEM_PORT_OFFSET`. Every key of `[worktrees]` is in the [configuration reference](../reference/config.md#worktrees). A failed step doesn't stop the worktree from being made. `new` prints the step's last lines, and the next `new` tries the step again.

To add steps, replace detected ones or change anything else, commit `[worktrees]` in `gittem.toml`:

```toml
# gittem.toml
# root: "{repo}.worktrees"        # where new worktrees go, next to the repository
# detect: false                   # no detected steps
# store: dir                      # macOS: `image` or `dir` whatever the size (default: by size)
[worktrees]
skip = ["dashboard"] # detected steps to leave out, by name or folder
copy = ["**/.env", "certs/*.pem"] # untracked files to copy from the main checkout
teardown = ["docker compose down"] # run in a worktree before it's removed
port_stride = 10 # ports shift by this much per worktree
trash_days = 3
setup_new = true # the hub sets up worktrees other tools make (default false)

# a step of your own
[[worktrees.steps]]
name = "codegen"
run = "make generate"
inputs = ["api/openapi.yaml"] # files whose content decides the result (globs allowed)
outputs = ["gen"] # folders it produces, copied into worktrees other tools made

[[worktrees.steps]]
name = "migrate"
run = "./manage.py migrate"
stage = "development" # run with this secrets stage (through gm run)

[[worktrees.steps]]
name = "restore"
run = "dotnet restore"
dir = "services/billing" # folder it runs in (default: the worktree root)
always = true # run in every worktree: its output holds the worktree's path

# replaces the detected step of that name
[[worktrees.steps]]
name = "cargo"
run = "cargo fetch --locked"
outputs = ["target"]
warm = "cargo build --locked --release" # template only: fills the cache copies inherit
```

Unknown keys are rejected, so a typo doesn't pass silently.

**Local files.** By default `.env`, `.env.local`, `.env.*.local`, `.envrc` and `.dev.vars` are copied from the main checkout. Finding them means searching folders git ignores; gittem remembers each folder's modification time, so later searches only list folders that changed. A repository that keeps its [secrets](secrets.md) in gittem copies nothing by default: commands get their secrets through `gm run`, so no `.env` file is handed to an agent's worktree.

**Agents get the committed configuration.** When an agent makes a worktree, gittem reads `gittem.toml` from the remote's default branch, not from the working copy, as it does for the [secrets policy](secrets.md#what-agents-can-and-cant-do). An agent can't add a step to its own setup by editing the file. People get the working copy, so you can try a change before you commit it.

## Ports

Each worktree gets a slot: the main checkout is 0, then 1, 2, and so on. Its [local services](local-services.md) run on their declared port plus slot × `port_stride`. With `api` on 8000 and the default stride of 10, the second worktree's `api` runs on 8020. In `gittem.toml`, `{port}` and `{port:NAME}` in `run` and `env` are filled with the shifted ports, so a web app finds its own worktree's API:

```toml
# gittem.toml
[services.api]
run = "uv run uvicorn app.main:app --port {port}"
port = 8000

[services.web]
run = "pnpm dev --port {port}"
port = 3000
env = { API_URL = "http://localhost:{port:api}" }
```

Services also get `GITTEM_PORT_OFFSET` and `GITTEM_PORT_<NAME>` for each service. A removed worktree gives its slot back. A restored one gets a slot again.

## Other tools' worktrees

`gm worktree integrate TOOL` makes a tool use gittem worktrees. Without a tool, it shows what's set up. `--remove` undoes it.

| Tool | What `integrate` changes | Result |
|---|---|---|
| `claude` | `WorktreeCreate` and `WorktreeRemove` hooks in `~/.claude/settings.json` | `claude --worktree` and subagent worktrees are made and removed by gittem. Claude Code no longer runs `git worktree` itself. Restart running sessions. |
| `t3` | `worktreeLayout` in the project's `t3.json` (T3 Code 0.1.16 or later) | Each thread's worktree is made by `gm worktree new`, and removed into the trash. Approve the commands once in T3 Code's project settings. Commit `t3.json` to share it. |
| `orca` | `scripts.setup` and `scripts.archive` in `orca.yaml` | Orca still makes the worktree. gittem then sets it up, and tears it down before Orca deletes it. |
| `conductor` | `scripts.setup` and `scripts.archive` in `conductor.json`; an existing setup script runs after gittem's | as for Orca |
| `codex` | `[setup]` and `[cleanup]` scripts in `.codex/environments/environment.toml` (the Codex app's local environment), and `[setup.macos]` or `[setup.linux]` when the file has them. gittem's line goes first. The rest of the file is kept as it was. | as for Orca, with `$CODEX_WORKTREE_PATH` |
| `cursor` | `setup-worktree` in `.cursor/worktrees.json`, and `setup-worktree-unix` when the file has it. gittem's command goes first. For Grok Build (formerly Cursor), which reads the same file. | Grok Build still makes the worktree, and gittem sets it up. It runs nothing before it deletes one, so the hub stops that worktree's services within 2 seconds of the folder going away. |

**Setting up a worktree another tool made.** `gm worktree setup` in a worktree made by Orca, Conductor, Codex, Cursor or anything else clones the template's installed folders (`node_modules`, `.venv`) into it in parallel. It then moves the virtualenvs, copies local files and runs the steps that still differ. That takes a few seconds instead of a full install. On macOS, where the template is a disk image, its folders can't be shared with a folder on another volume, so `setup` runs the steps instead. Tools that let gittem make the worktree (Claude Code, T3 Code) don't have this cost; for the others, `store = "dir"` keeps the template in a folder. `gm worktree teardown` runs the teardown commands and stops local services, for a tool that deletes the folder itself.

**Without a hook.** With `setup_new = true` committed in `gittem.toml`, the hub sets up worktrees that other tools make, such as `git worktree add`, an editor or an agent app, with no hook or setup script in the tool. It notices a new worktree within 2 seconds and waits until it has stood for 8 seconds with no checkout under way, so the tool has finished writing it. It then sets it up as `gm worktree setup` would, with about 10 seconds from `git worktree add` to set up in a small repository. It leaves alone worktrees gittem made, ones the tool's own script already set up or is setting up, and ones that were there before the hub started. Only the committed setting on the remote's default branch counts, as for agents, so a working copy can't turn it on. The Worktrees page shows these as made by "hub (a new worktree)".

Every worktree shows on the Worktrees page either way. Ones gittem made or set up also show who asked for them and their port offset.

## In the GUI

On **Work → Worktrees**:

- **New worktree** (top right) asks for a branch and, optionally, where to start it from. The new worktree opens in the list, with a toast that gives its path, how long it took, and its port offset.
- With a **task** in the same form, a coding agent starts on it in the new worktree: [below](#start-an-agent-on-a-task).
- Open a row and click **Remove**. The dialog says whether uncommitted changes go to the trash with it, and offers to delete the branch when nothing on it would be lost.
- The **Template** line shows the commit the template is at, the steps it has ready, any that failed, and when it was built. **Update** brings it up to date now.
- **Removed**, below the list, holds the trash. **Restore** puts a worktree back where it was.

### Start an agent on a task

In **New worktree**, write a task, pick the agent and what it may do, and click **Create and start**. In a worktree you already have, open its row and click **Start an agent**. The row then shows what the agent says, each command it runs and file it changes, and what it wasn't allowed to do. **Stop** ends it.

| What it may do | Claude Code | Codex | Gemini CLI |
|---|---|---|---|
| Only reads and plans | `--permission-mode plan` | `--sandbox read-only` | |
| May edit files | `--permission-mode acceptEdits` | | `--approval-mode auto_edit` |
| May edit and run commands | `--permission-mode auto` | `--sandbox workspace-write` | |

- The hub runs the agent's own command line, with your sign-in and settings, so it uses your plan or API key. Only agents installed on the hub's machine are offered. gittem never starts one with its checks turned off.
- Nobody is there to answer a question, so what the agent would ask about is refused, and listed at the end as "Not allowed".
- When a Claude Code run ends, **Tell it more** goes on with the same session, and **Take over in a terminal** gives the command that opens it (`claude --resume …`).
- One agent works in a worktree at a time, and never in the main checkout. Agents can't start other agents this way.
- The agent stops when its worktree is removed and when the hub stops. The session can still go on after a restart of the hub; the output shown is gone.
- Claude Code has been tried; the Codex and Gemini CLI commands follow their documentation and haven't been run yet.

In a terminal, `gm worktree new BRANCH -x claude` does the same with you at the keyboard.

## Agents

Agents use the `worktrees` MCP tool instead of `git worktree add`. `new` returns the path to work in. `remove` takes it away when the work has landed. The project's `AGENTS.md` from `gm onboard` says so. Agents can also run `gm worktree new BRANCH -q`, which prints only the path.

## Limits

- On Linux, and with `store = "dir"`, a copy without the spare takes time in proportion to the number of files, installed packages included. Btrfs snapshots would make it constant-time there; gittem doesn't use them yet.
- On a disk image, a reinstall inside a worktree (its lockfile changed) copies packages from caches on the main disk instead of cloning them. pnpm is the exception: it keeps its store inside the image.
- Bind mounts of a worktree into Docker Desktop containers haven't been tried on a disk image yet.
- Copy-on-write needs APFS, Btrfs or XFS with reflinks. On Linux the worktree must be on the same disk as the template. Elsewhere `new` falls back to a plain checkout plus every step, which is as slow as doing it by hand. The timings above are from macOS; [Linux's are below](#how-fast).
- Disk images and the template are kept out of Time Machine backups.
- Steps are detected for Node, Python, Cargo, Go, Bundler and Gradle. Others (Maven, sbt, Mix, Swift) need a step in `gittem.toml`. Warmed build caches haven't been timed on large public repositories yet.
- Grok Build cleans up worktrees on a timer, keeping the newest 25 on the machine by default. Its documentation says this doesn't look at git status and that worktrees it didn't make, such as `git worktree add`'s, can be removed too. If you use it on a project with gittem worktrees, raise `cursor.worktreeMaxCount` in its settings.
- The trash lives on the same disk as the worktrees. A worktree full of build output takes space there until it is purged.
- Bare repositories aren't supported: gittem needs a main checkout.

## How fast

On clove's benchmark of six public repositories, `gm worktree new` with a spare was ready in 0.07–0.19 s on five of them, 1.6–2.6 times as fast as clove's spare, and well ahead of plain `git worktree`, worktrunk, gtr, wtp and rift. Without a spare it took 0.15–1.15 s, as fast as clove or faster. On the sixth, a .NET solution, every tool took about 66 s, because each one runs the build in every new worktree. The full results and the problems the benchmark found are in [bench/worktrees.md](../../bench/worktrees.md).

On Linux (Fedora, Btrfs, 22 cores), against `git worktree add` plus `pnpm install` with a warm store:

| Repository | Files, packages included | By hand | `new`, no spare | `new` with the spare |
|---|---|---|---|---|
| Vite | 49,000 | 1.2–2.1 s | 0.63 s | 0.06–0.07 s |
| Hono | 33,000 | 0.6–1.0 s | 0.38–0.40 s | 0.08 s |

Where nothing can be cloned (Hono on a tmpfs, the template on another disk), `new` took 0.7 s: a plain checkout and every step. XFS hasn't been measured.

## Credits

The disk-image store, the venv relocation and parts of the copy-on-write approach follow [clove](https://github.com/pierre-borckmans/clove) (MIT).
