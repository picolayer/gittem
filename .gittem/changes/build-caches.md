---
type: added
scope: worktrees
---
Compile dependencies once for all worktrees. `gm cache on` uses sccache (Rust) or ccache (C and C++ with CMake) for what gittem runs: worktree setup, local services, jobs, agents it starts, and `gm run` without secrets. The worktrees on a machine share one folder with a size limit, the packages Cargo downloads are compiled once, and your own crates stay incremental. `eval "$(gm cache env)"` turns it on in a shell. `gm cache builds`, the `cache` tool and the Resources page also show the caches Go, Gradle, Maven, Bazel, Turborepo, Nx, pnpm, uv and others have, whether worktrees share them, and what to change when they don't. gittem installs nothing and leaves your Cargo and CMake configuration alone.
