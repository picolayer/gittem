# Worktree benchmark: gittem against clove, worktrunk, gtr, wtp and rift

How long it takes, from nothing, to get a new worktree an agent can work in: the branch is checked out, dependencies are installed and the build has run. The benchmark uses [clove's harness](https://github.com/pierre-borckmans/clove/tree/main/scripts/bench) (MIT), unchanged except for adding gittem as a contender. It uses the same repositories, commits and setup steps that clove publishes results for.

- **Machine:** MacBook Pro, M1 Pro, 10 cores, 32 GB, APFS, macOS. clove's published results come from a macOS VM on an M4 Max, so compare tools within one column, not across machines.
- **Runs:** 7 timed runs per tool plus 1 warm-up, round-robin, rotated each repetition. The harness lowers this to 5 runs for repositories where one repetition takes over 10 minutes (typescript, jellyfin). Every run of every tool succeeded.
- **Ready** is the time to create the worktree and run its setup. The tables give medians.
- **gittem** is `gm worktree new`, with a template checkout built once and copied with copy-on-write ([worktrees guide](../docs/guide/worktrees.md)). **gittem-spare** also keeps one copy made ahead of time. **clove-spare** is clove's equivalent.
- **Two designs.** The six-repository tables below are from gittem's first design, which copied the template folder file by file. gittem now keeps the template and each worktree on APFS disk images on macOS, as clove does. [Disk images](#disk-images-about-a-second-at-any-size) has its results.
- **Date:** December 2026. gittem at the commit of this file. clove's published results are from clove 8021076; the harness here is clove c088e9d.

## Ready

| Tool | poetry (1,024 files) | gitea (6,468 files) | cal.com (7,713 files) | next.js (35,535 files) | typescript (69,667 files) | jellyfin (2,702 files) |
|---|---|---|---|---|---|---|
| gittem-spare | **0.07 s** | **0.12 s** | **0.15 s** | **0.37 s** | 0.18 s | 66.5 s |
| clove-spare | 0.18 s | 0.23 s | 0.28 s | 0.39 s | **0.17 s** | **65.7 s** |
| gittem | 0.15 s | 1.03 s | 6.32 s | 15.0 s | 5.00 s | 66.3 s |
| clove | 0.70 s | 0.99 s | 1.57 s | 1.41 s | 0.77 s | 66.5 s |
| rift | 0.82 s | 3.07 s | 22.9 s | 16.5 s | 206.2 s | 66.1 s |
| worktrunk | 1.63 s | 30.4 s | 48.7 s | 59.0 s | 208.9 s | 67.6 s |
| wtp | 2.71 s | 25.7 s | 52.1 s | 22.2 s | 202.9 s | 67.5 s |
| git worktree | 2.56 s | 25.7 s | 51.0 s | 21.9 s | 202.7 s | 66.1 s |
| gtr | 3.66 s | 36.4 s | 78.1 s | 92.3 s | 213.9 s | 76.4 s |

- **With a spare**, gittem is as fast as clove or faster on every repository.
- **Without a spare**, this design is slower than clove on the larger repositories: 15.0 s against 1.41 s on next.js. It copies the template file by file, so its cost grows with the number of files. clove clones one disk image, whose cost stays flat. gittem now does too: see [disk images](#disk-images-about-a-second-at-any-size).
- **jellyfin** is a .NET solution. Every tool runs `dotnet restore` and `dotnet build` in each new worktree, so they all take the same time. clove's own published run shows the same thing: 40–43 s for every tool.

## Disk, first status and removal

Medians per worktree. Disk is the space a new worktree takes. First status is the first `git status` in it. Remove doesn't include making the next spare: neither tool's refill is timed.

The gittem and clove rows come from a second run, with gittem's final build: 5 runs of these four tools only. Their ready times in that run match the table above within 0.1 s, except gittem without a spare, which was faster: 14.3 s on next.js, 4.61 s on typescript and 5.32 s on cal.com. The git worktree rows come from the first run.

| Repository | Tool | Disk | First status | Remove |
|---|---|---|---|---|
| next.js | gittem-spare | 0 MB | 1.00 s | 1.89 s |
| | clove-spare | 11 MB | 0.93 s | 2.47 s |
| | gittem | 134 MB | 0.85 s | 0.90 s |
| | clove | 4 MB | 0.96 s | 2.81 s |
| | git worktree | 785 MB | 0.87 s | 26.2 s |
| typescript | gittem-spare | 0 MB | 0.18 s | 0.24 s |
| | clove-spare | 5 MB | 0.45 s | 1.09 s |
| | gittem | 44 MB | 0.17 s | 0.24 s |
| | clove | 5 MB | 0.47 s | 1.21 s |
| | git worktree | 6,741 MB | 0.18 s | 7.11 s |
| cal.com | gittem-spare | 0 MB | 0.13 s | 0.49 s |
| | clove-spare | 10 MB | 0.12 s | 1.98 s |
| | gittem | 111 MB | 0.12 s | 0.22 s |
| | clove | 10 MB | 0.12 s | 2.08 s |
| | git worktree | 5,496 MB | 0.64 s | 22.1 s |

gittem-spare makes its next spare 2 s after `new` returns. In this benchmark the worktree is removed about a second after its first `git status`, so on next.js the removal runs while the next spare is being copied: that's why it takes 1.89 s there, against 0.90 s without a spare.

One-time cost of the template (gittem) or the image (clove):

| Repository | gittem template | clove init |
|---|---|---|
| poetry | 2.6 s, 137 MB | 6.4 s, 155 MB |
| gitea | 16.5 s, 212 MB | 26.5 s, 1,189 MB |
| cal.com | 52.3 s, 5,498 MB | 62.8 s, 5,511 MB |
| next.js | 24.8 s, 775 MB | 86.4 s, 4,143 MB |
| typescript | 94.6 s, 3,397 MB | 105.7 s, 3,454 MB |
| jellyfin | 68.0 s, 85 MB | 79.6 s, 5,808 MB |

## Disk images: about a second at any size

On macOS, gittem now keeps the template of a repository with 10,000 files or more in an APFS disk image. A new worktree is a clone of that one file, mounted at the worktree's path. That's clove's design, with four differences:
- **Small repositories keep folders.** A mount costs about 0.6 s whatever the size, while copying a folder costs about 50 µs a file, so below 10,000 files a folder is quicker. clove uses an image for every repository.
- **Hooks don't force a checkout.** A new branch that starts at the template's commit only moves `HEAD`, even when the repository has a post-checkout hook: gittem runs the hook itself, with the arguments `git checkout` gives it. clove runs a full `git switch` whenever there's a hook, and husky 9 installs one in every repository that uses it.
- **The spare is warmed.** It runs `git status` once when it's made, so the first `git status` in the worktree that takes it finds the volume's metadata already read.
- **pnpm's store stays in the image**, so the files in `node_modules` share blocks with it. clove points pnpm at the store on the main disk.

Same machine and harness as above, on an idle machine: gittem and clove only, 7 timed runs each, round-robin. poetry and gitea come from a second run with the 10,000-file rule; the others had images either way. Medians:

| Ready | gittem | clove | gittem-spare | clove-spare | gittem, first design |
|---|---|---|---|---|---|
| poetry (folder) | **0.15 s** | 0.69 s | **0.07 s** | 0.18 s | 0.15 s |
| gitea | **0.82 s** | 0.94 s | **0.14 s** | 0.23 s | 1.03 s |
| cal.com | **0.83 s** | 1.02 s | **0.12 s** | 0.29 s | 6.32 s |
| next.js | 1.15 s | **1.10 s** | **0.19 s** | 0.40 s | 15.0 s |
| typescript | **0.67 s** | 0.80 s | **0.07 s** | 0.18 s | 5.00 s |
| jellyfin | 65.9 s | 66.3 s | 65.5 s | 66.5 s | 66.3 s |

- **Without a spare**, gittem is now as fast as clove or faster on every repository, and 7–13 times faster than its first design on the larger ones. On an image, the mount is most of it: 0.55–0.95 s. Cloning the image file takes under 2 ms, registering the worktree 1–3 ms, and moving `HEAD` 18–55 ms.
- **With a spare**, gittem is 1.6–2.6 times as fast as clove-spare.
- **jellyfin** builds a .NET solution in every new worktree, for every tool.

| Repository | Tool | Disk | First status | Remove |
|---|---|---|---|---|
| poetry | gittem | 2 MB | 0.03 s | 0.09 s |
| | clove | 4 MB | 0.04 s | 0.82 s |
| gitea | gittem | 6 MB | 0.07 s | 0.12 s |
| | clove | 8 MB | 0.09 s | 1.00 s |
| cal.com | gittem | 7 MB | 0.15 s | 0.19 s |
| | gittem-spare | 1 MB | 0.12 s | 0.19 s |
| | clove | 10 MB | 0.13 s | 1.90 s |
| | clove-spare | 10 MB | 0.13 s | 1.93 s |
| next.js | gittem | 6 MB | 0.92 s | 1.24 s |
| | gittem-spare | 1 MB | 0.71 s | 1.25 s |
| | clove | 15 MB | 0.83 s | 2.21 s |
| | clove-spare | 12 MB | 0.81 s | 2.15 s |
| typescript | gittem | 4 MB | 0.44 s | 0.21 s |
| | gittem-spare | 1 MB | 0.16 s | 0.22 s |
| | clove | 5 MB | 0.45 s | 0.94 s |
| | clove-spare | 5 MB | 0.46 s | 0.95 s |

- **First status without a spare on next.js** is 0.09 s slower for gittem because of where the cost lands. On a volume just mounted, the first command that reads every file's metadata pays to read it from the image. clove's `git switch` does that inside its ready time; gittem leaves it to the first `git status`.
- **Remove** detaches the image in the background; clove waits for it. On next.js most of gittem's removal is counting uncommitted changes, which reads the whole tree.

One-time cost of the template (gittem) or the image (clove):

| Repository | gittem template | clove init |
|---|---|---|
| poetry (folder) | 2.7 s, 137 MB | 6.6 s, 155 MB |
| gitea | 22.8 s, 1,191 MB | 32.5 s, 1,156 MB |
| cal.com | 62.3 s, 5,538 MB | 64.9 s, 5,512 MB |
| next.js | 208.2 s, 3,250 MB | 129.6 s, 3,102 MB |
| typescript | 21.6 s, 1,217 MB | 23.8 s, 1,228 MB |
| jellyfin | 81.5 s, 5,802 MB | 80.6 s, 5,815 MB |

next.js's template takes longer than clove's image because pnpm fills a store of its own inside the image the first time. Later templates start from a copy of the previous one, store included.

What a disk image costs:

- **Mounts don't survive a restart.** The hub mounts every worktree again when it starts, and `gm worktree mount` does it by hand. git's record of each worktree is locked, so `git worktree prune` doesn't drop one that's unmounted meanwhile.
- **Worktrees other tools make** (Orca, Conductor) are on the main disk, and files can't share blocks across volumes. So `gm worktree setup` runs the setup steps there instead of cloning the template's installed folders. `store: dir` keeps the template in a folder for teams that rely on those tools.
- **Reinstalls in a worktree** copy packages from caches on the main disk instead of cloning them, except pnpm's, whose store is in the image.
- **Older macOS:** ASIF images need macOS 26. Before that gittem uses sparse images, which haven't been timed.
- **Linux** keeps folder copies, so its cost still grows with the number of files there. Btrfs snapshots would make it flat.

## What the benchmark found

Running the benchmark found these problems in gittem. Each fix applies to all of gittem, not only to the benchmark.

| # | Problem | Status |
|---|---|---|
| 1 | On macOS, every git call went through Xcode's `git` shim, which adds tens of milliseconds | Fixed: gm calls the real git binary |
| 2 | More git calls than needed when creating a worktree | Fixed |
| 3 | Setup steps hashed the content of every file their input globs matched | Fixed: hashes git's blob ids |
| 4 | Finding a step's outputs walked the whole tree | Fixed |
| 5 | Copying ignored local files (such as `.env`) walked the whole tree | Fixed: done in parallel and cached |
| 6 | Purging old worktrees was synchronous | Fixed: deleted in the background |
| 7 | Without a spare, the copy is file by file, so its cost grows with the number of files (15 s on next.js) | Fixed on macOS: in repositories of 10,000 files or more, the template and each worktree are disk images, and a new worktree is ready in 0.7–1.2 s at any size. Linux still copies folders |
| 8 | Setup steps always run with `CI=true`, which changes some tools' behaviour | Open, not yet shown to cause a problem |
| 9 | No steps that run in every new worktree whatever their inputs, like clove's steps with an empty watch list | Fixed: `always: true` |
| 10 | A worktree's own files take more disk than clove's (21 MB against 8 MB on gitea) | Fixed: 2–7 MB against clove's 4–15 MB |
| 11 | Cloning the whole tree in one `clonefile` call stalled every other disk operation | Fixed: cloned in pieces of at most 2,000 entries on 8 threads |
| 12 | Refreshing the git index read file metadata on one thread | Fixed: in parallel |
| 13 | Taking the spare while it was still refilling didn't wait for the refill | Fixed |
| 14 | The old spare was deleted before `new` returned | Fixed: deleted in the background |
| 15 | Making the next spare right after `new` slowed the first `git status` in the new worktree (1.25 s against 0.81 s on next.js; 0.36 s against 0.19 s on typescript) | Fixed: the next spare starts 2 s later, or at once if a `new` is waiting for it. Running it at background priority instead made it 4× slower (47 s against 11 s on next.js) and didn't help on next.js |
| 16 | The template's index wasn't refreshed after its setup steps, so every copy's first `git status` hashed again the files the steps had touched (0.45 s against 0.13 s for clove on cal.com) | Fixed: refreshed before the template is sealed, as clove does |
| 17 | Putting the copy on its branch ran a full checkout, which looks at every file, though the copy was already at the branch's commit (0.25–0.4 s) | Fixed: only `HEAD` moves, and a post-checkout hook runs through `git hook run` |
| 18 | On a disk image, the first `git status` in a worktree made from the spare read every file's metadata from the image (0.56 s on typescript) | Fixed: the spare runs `git status` when it's made (0.16 s) |
| 19 | On a small repository, mounting an image is slower than copying the folder (0.72 s against 0.15 s on poetry) | Fixed: below 10,000 files the template stays a folder |

## Not covered

clove also publishes results for mastodon, monica, mockito, airflow, livebook and zed. They need toolchains this machine doesn't have (libidn; PHP; Java; Elixir), or are too large to run here (zed).

## Rerun it

[`clove-harness.patch`](clove-harness.patch) adds gittem to clove's harness (clove at c088e9d):
- It adds a `gittem` contender and a `gittem-spare` contender.
- It writes `.gittem/worktrees.yaml` from the same steps every contender runs, and commits it to `origin/main` in the benchmark's copy.
- It gives every contender the same environment: a private `GITTEM_HOME`, no hub, and no system git config.
- In a repository with an `.envrc` (gitea), it runs clove's steps without direnv, as the other contenders run theirs.
- Before gittem-spare's next run, it waits for the spare to be made again, outside the removal's time, as clove-spare's refill is.
- On macOS, it detaches gittem's mounted volumes before deleting its work folder, and finds the spare by its mount.

Steps that clove runs in every clone are timed with gittem's `new`.

```sh
git clone https://github.com/pierre-borckmans/clove && cd clove
git checkout c088e9d && git apply /path/to/gittem/bench/clove-harness.patch
cargo build --release -p gm --manifest-path /path/to/gittem/Cargo.toml   # then put its target/release on PATH
python3 scripts/bench/run bench --repos poetry,gitea,next.js,cal.com,typescript,jellyfin --machine <name>
```
