# Compile caches shared between worktrees

Does sccache pay off for a Rust repository with several checkouts, and where doesn't it? Measured with [`build-cache.py`](build-cache.py) on 2026-12-23: sccache 0.22, 3 jobs, an Apple silicon Mac that was busy with other work. So compare CPU time, hits and disk; the wall-clock times aren't reliable and are left out. CPU time includes sccache's server.

"Its own settings" is `RUSTC_WRAPPER=sccache` and nothing else. "gittem's" is what `gm cache on` sets: only downloaded packages, procedural macros too, and the checkouts' own paths left out of the key.

| Scenario | gittem | ripgrep | axum | ripgrep, `cargo check` |
|---|---|---|---|---|
| **CPU seconds** | | | | |
| no cache | 310.1 | 32.1 | 29.1 | 14.8 |
| `target/` copied from a built checkout | 89.9 | 10.7 | 7.6 | 2.3 |
| the same, then sccache turned on | 0.4 | 0.2 | 0.2 | 0.2 |
| sccache empty, its own settings | 392.4 | 34.0 | 33.0 | 20.0 |
| sccache empty, gittem's | 369.1 | 37.6 | 34.5 | 20.6 |
| filled by another checkout, its own settings | 202.5 | 20.2 | 18.0 | 12.0 |
| filled by another checkout, gittem's | 151.7 | 18.7 | 16.3 | 12.3 |
| one file edited, no cache | 8.5 | 1.0 | 0.7 | |
| one file edited, gittem's | 7.4 | 1.2 | 0.8 | |
| **Hits and misses in the second checkout** | | | | |
| its own settings | 745 / 47 | 31 / 3 | 45 / 4 | 32 / 3 |
| gittem's | 809 / 0 | 36 / 0 | 49 / 0 | 37 / 0 |
| **Disk, MB** | | | | |
| `target/`, no cache | 3128 | 339 | 262 | 75 |
| `target/`, filled cache | 2655 | 302 | 242 | 75 |
| the cache | 316 | 30 | 32 | 11 |

What it says:

- A copied `target/` beats the cache everywhere, so worktrees gittem makes don't need it. The cache is for the others.
- Filling the cache costs 17 to 19% more CPU for a build and 39% for a check. A build has it back with the second checkout, a check only after three more.
- Turning it on doesn't make an existing `target/` stale.
- sccache's server used 6 to 37 MB of memory.
- sccache's `SCCACHE_CLIENT_SIDE=1` used far more CPU (41 s for a filled `cargo check` of ripgrep), and `SCCACHE_BASEDIRS_GIT_ROOT` didn't make Rust packages with generated code match in another checkout. gittem uses neither.

## C with ccache

curl, 3 jobs, `cmake --build` in fresh checkouts, CPU seconds:

| Build | No cache | ccache empty | Filled by another checkout | Hits |
|---|---|---|---|---|
| `Release` | 31.6 | 48.9 | 12.0 | 360 of 360 |
| `Release`, gittem's settings | | 57.9 | 16.5 | 252 of 252 |
| `Debug` | 25.6 | 47.0 | 43.8 | 108 of 360 |
| `Debug`, `CCACHE_NOHASHDIR=1` | 29.1 | 46.7 | 12.5 | 360 of 360 |
| `Debug`, gittem's settings | | 31.2 | 28.3 | not asked |

The first runs count CMake's configure checks as well. `CCACHE_NOHASHDIR` makes debug builds match, but the objects then name the other checkout's folder, and a debugger opens its files. gittem sends debug builds straight to the compiler instead.
