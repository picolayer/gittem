# How much of a checker's time is parsing

gittem keeps a syntax tree of every file. [#1](https://github.com/picolayer/gittem/issues/1) asks whether linters and type checkers should take their trees from gittem instead of parsing again. This measures what that could save.

**Answer: not worth it.** Parsing is 2–11% of a type check and about a fifth of a lint. After an edit, a warm tool parses one file, which takes well under a millisecond. Keeping the tools warm, which [`gm diag`](../../docs/guide/checks.md) does, saves seconds.

## Cold, whole repository

CPU time on one thread, except ty (its CPU time over all threads). MacBook Pro, M1 Pro, macOS, 22 December 2026, best of two or more runs.

| Tool | Code | Parsing | The whole run | Share | Wall time as people run it |
|---|---|---|---|---|---|
| ruff check, default rules | Home Assistant, 21,295 Python files | 0.84 s | 4.3–4.7 s | 18–20% | not measured |
| ruff format | the same | 0.84 s | 3.1 s | 27% | not measured |
| ty | Home Assistant without its tests, 11,340 files | 0.39 s | 19.7 s | 2% | 3.2 s |
| oxlint, correctness rules | VS Code, 15,934 files | 0.77 s | 2.7 s | 28% | 1.4 s |
| tsc 7 | VS Code, 12,021 files, 4.8 M lines | 8.2 s | 73–81 s | 10–11% | 33 s |

- For ruff, ty and oxlint, parsing is each tool's own parser called as a library over the same files, already read. ty's parsing is ruff's parser, which it uses.
- oxlint's whole run is the sum of parsing, resolving names (1.0 s) and rules (0.9 s), without reading files. tsc reports its own times, single-threaded; its parsing includes reading files.
- VS Code was checked without its dependencies installed, so tsc also spent time on errors about them.
- ruff was also given trees parsed beforehand, through its own `ParseSource::Precomputed`. Findings were the same in every file. The time saved ranged from 2% to 28% of the lint, depending on which of the two ran first, around the 18–20% parsing takes.

## After an edit

A warm tool parses only what changed: 0.04 ms for an average file with ruff's parser, 0.05 ms with oxc's. The rest of the wait is type checking and rules, and a shared tree doesn't change that.

## Decision per tool

| Tool | Decision | Why |
|---|---|---|
| ruff, oxlint | not now | Both could be linked as libraries, and ruff takes a tree as it is. It would save about a fifth of runs that take a second or so, in exchange for gittem holding a second tree per file and pinning the version: a project's own ruff and oxlint would no longer decide the findings. |
| ruff format, oxfmt | not now | They run on the files that changed. |
| ty | no | 2%, and it keeps its own trees between checks. |
| tsc 7 | no | At most 11% of a cold check and nothing noticeable of a warm one, for a fork or an API that takes foreign trees. |
| rustc, rust-analyzer | no, not measured | rustc has no way to take a tree. |

Converting tree-sitter trees to a tool's own would have to beat parsers that read 190–340 MB a second on one thread.

What would change this: a project whose lint runs cold on every file many times a day, or a tool that takes a tree and spends most of its time parsing.

## Run it again

The two programs need the tools' sources next to this repository, since neither linter is published as a library:

```sh
git clone --depth 1 https://github.com/astral-sh/ruff ../ruff      # measured at 3c69e56
git clone --depth 1 https://github.com/oxc-project/oxc ../oxc      # measured at 3a37c6d4
git -C REPO ls-files '*.py' | cargo run --release --manifest-path bench/parse-share/ruff/Cargo.toml -- REPO
git -C REPO ls-files '*.ts' '*.tsx' '*.js' | grep -v '\.d\.ts$' | cargo run --release --manifest-path bench/parse-share/oxc/Cargo.toml -- REPO
tsc -p PROJECT --noEmit --extendedDiagnostics --singleThreaded
```
