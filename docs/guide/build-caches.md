# Build caches

Several worktrees of one repository compile the same dependencies again and again. A compile cache keeps each result once per machine and gives it to every worktree. gittem shows which caches your tools have and whether worktrees share them. It can turn on two that need setting up: [sccache](https://github.com/mozilla/sccache) for Rust, and [ccache](https://ccache.dev) for C and C++ built with CMake.

| | |
|---|---|
| GUI | **Machines → Resources**, under **Build caches** |
| CLI | [`gm cache builds`, `on`, `off`, `env`](../reference/cli.md#compile-caches) |
| MCP | `cache` with `action: builds` |
| API | [`/api/cache/builds`](../reference/api.md#shared-cache-apicache) |

This is one machine's cache. To reuse whole build outputs, or a teammate's, use [`gm cache run`](team.md#shared-cache).

## Do you need it?

A worktree made with `gm worktree new` starts with a [copy of the template's build output](worktrees.md#setup-steps), which is faster than any compile cache: there is nothing to compile or restore. sccache helps where there's no such copy:

- worktrees that other tools made (`git worktree add`, an editor, an agent app)
- a cleaned `target/`, or another target folder
- a branch that changes dependencies
- several repositories that use the same crates at the same versions, with the same features

It doesn't speed up editing your own code, and the first build with an empty cache is slower. [The measurements](#how-much-it-saves) show how much.

## Turn it on

Install the tool yourself, since gittem never does (`brew install sccache`, or `cargo install sccache --locked`). Then:

```
$ gm cache on sccache
sccache: on, at most 5G each, for worktree setup, local services, jobs and agents gittem starts, and `gm run` without secrets.
For this shell: eval "$(gm cache env)"
```

gittem sets environment variables on the commands it runs. It doesn't write to your Cargo, CMake or shell configuration. For builds you start yourself, put `eval "$(gm cache env)"` in the shell, or in a direnv `.envrc`.

`gm cache off` turns it off for you in every repository. A repository can ask for a cache, or refuse one that doesn't suit it, in `gittem.toml`:

```toml
# gittem.toml
[build_cache]
sccache = true
```

Someone without sccache notices nothing: gittem uses it only where it's installed. If either you or the repository says `false`, it stays off. The folder and the size are yours alone, in [`~/.config/gittem/gittem.toml`](../reference/config.md#your-build-cache).

If you already have a compiler wrapper (`RUSTC_WRAPPER`, or `rustc-wrapper` in a Cargo config file), gittem leaves it alone and says where it found it.

## What gets cached

**Rust: the packages Cargo downloads**, from a registry or from git, including procedural macros and the C code their build scripts compile. These always run without the cache:

- **Your workspace's own crates.** Cargo compiles them incrementally, which makes the next edit fast and which sccache can't cache. In a release build it could, but a macro that reads files Cargo doesn't know about would then get an old answer from the cache.
- **Linking**, and build scripts themselves.
- **Vendored dependencies** (`cargo vendor`), since they're in the repository.

sccache normally misses when a package includes code its build script generated, because the path differs per worktree, and then so does everything that depends on that package. `serde` is one. gittem tells sccache which folders are worktrees, so those are shared too. The restored file is the one another worktree compiled: a debugger may show that worktree's path for generated code.

**C and C++: every file of a CMake build** configured after the cache was turned on. CMake remembers the setting in its build folder. Debug builds (`-g`) go straight to the compiler: their objects hold the folder's path, so another worktree rarely gets one, and looking costs more than it saves.

**Checks in the background** (`gm diag`, the hub's diagnostics) don't use the caches: they keep a build folder of their own and check incrementally.

## Other languages

Most tools have a cache of their own, and a second one on top would only cost time. gittem reports whether it's on and shared, and says what to change when it isn't:

| Tool | Shared between worktrees |
|---|---|
| Go | Yes. The module's own packages only with `-trimpath`, since the folder is part of the key |
| Gradle | When `org.gradle.caching=true` is set |
| Maven | With the `maven-build-cache-extension` |
| .NET | NuGet packages, yes. MSBuild has no cache of compiled output |
| Bazel | When a disk or remote cache is set in `.bazelrc` |
| Turborepo | Yes from 2.8, unless `cacheDir` is a folder inside the checkout |
| Nx | Yes in recent versions, unless `cacheDirectory` is a folder inside the checkout |
| pnpm, npm, Yarn, Bun, uv | Yes (packages), unless a setting keeps them in the checkout |

gittem reads this from tracked files, your own config files and the environment. It doesn't run the tools.

## Disk, memory and time

- All worktrees share one folder, `~/.gittem/build-cache/`. Each cache is limited to 5 GB, and `gm cache on --size 10G` changes that. The longest unused entries go first.
- sccache runs a small server, about 20 MB of memory, which stops after 10 minutes without use.
- When the server is stopped or killed during a build, the build goes on without it.
- Hits, misses and the time saved are counted whenever gittem looks: after a setup step or a job, and when you open the page. What a server counted after the last look is lost when it stops. The time saved is an estimate, from the average compile that missed.

## Who can put what in it

**Any program you run can write to the cache**, agents included, and a build in another worktree uses what it finds there. sccache doesn't sign its entries. So an agent that is meant to do harm could plant a compiled crate that your next build links in. The same agent can already change `~/.cargo`, where the sources are. What to do about it:

- The folder can only be opened by your user, and the server listens on a socket inside it, not on a port others on the machine can reach. An sccache too old for that, or a cache folder with a very long path, gets a local port instead, which others on the machine can reach.
- Teammates never get anything from it. The [shared cache](team.md#shared-cache) signs its entries, and is separate.
- Build what you release without it, in CI or with `gm cache off`. If you don't trust what a session did, delete `sccache/` and `ccache/` in it: that costs only time.
- An agent in a sandbox that can't write to `~/.gittem` can't use the cache, and can't plant anything in it.

**Secrets.** A crate can compile an environment variable into its output (`env!`), and that output would stay in the cache. So `gm run` leaves gittem's cache out when the command gets secrets (a compiler wrapper you set yourself stays), and so do setup steps, services and jobs with a `stage`. A CMake folder configured with the cache compiles without it there. gittem starts sccache's server with an almost empty environment, so it doesn't hold a token from the command that happened to come first. After the server has stopped for lack of work, sccache itself may start the next one, and that one has the environment of the build that needed it.

## How much it saves

CPU seconds to build a fresh checkout (3 jobs, sccache 0.22, ccache on an Apple silicon Mac):

| Build | No cache | Filling the cache | Filled by another checkout | From the worktree template |
|---|---|---|---|---|
| gittem, `cargo build` | 310 | 369 (+19%) | 152 (−51%) | 90 (−71%) |
| ripgrep, `cargo build` | 32 | 38 (+17%) | 19 (−42%) | 11 (−67%) |
| axum, `cargo build` | 29 | 35 (+19%) | 16 (−44%) | 8 (−74%) |
| ripgrep, `cargo check` | 15 | 21 (+39%) | 12 (−17%) | 2 (−84%) |
| curl, CMake `Release` | 32 | 58 (+83%) | 16 (−48%) | not measured |

Where it doesn't help:

- **`cargo check`**: little to save, and more to pay first. That's why background diagnostics don't use it.
- **C debug builds**: with ccache alone, a second checkout found 108 of 360 files and used 44 CPU seconds instead of 26. So gittem sends debug builds straight to the compiler.
- **Editing one file**: the same with and without.
- **Disk**: every worktree still has its own `target/`, about as large as before, and the cache comes on top (316 MB for gittem). Copies from the template share their blocks until they change.

`python3 bench/build-cache.py /path/to/repo` measures your own repository. [bench/build-cache.md](https://github.com/picolayer/gittem/blob/main/bench/build-cache.md) has the rest.
