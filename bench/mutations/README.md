# bench/mutations: are the tests that fail among those selected?

`gm test --affected` runs a part of the suite, so what matters is whether a test that would fail is in that part. A commit's own test changes ([B4](../context/README.md)) say what its author had in mind; this check asks the suite. It breaks the code of a public repository in one place, runs every test, and compares the test files that fail with the ones gm selects for that change.

```sh
python3 bench/mutations/run.py setup --work ~/mutations --repo flask
python3 bench/mutations/run.py run --work ~/mutations --repo flask --gm new=target/release/gm
python3 bench/mutations/run.py report --work ~/mutations
# later, another build on the same mutations, without running the suites again:
python3 bench/mutations/run.py select --work ~/mutations --repo flask --gm newer=target/release/gm
```

- **Repositories**, at pinned commits: flask (22 test files), gin (40), caddy, and nest (576: the unit tests and the integration tests that need no broker or database). Dependencies come from each lockfile, without install scripts, into the work folder. It takes uv, Go, and Node with npm.
- **Mutations**, about 33 per repository that make a test fail, chosen by `--seed`: a function that raises (8), a change in one of the 25 files most others import (6), a method with a common name such as `get` or `open` (5), a wrong value (7), two imports swapped (4; not in Go), an emptied data file (3).
- **Go** is counted by package: `go test` runs a package's files together, so all of them count as failing.
- **Time:** flask and gin take a few minutes, caddy half an hour, nest about an hour. `--scale 0.2` makes a fifth of the mutations.

These are other people's test suites with the code broken on purpose. On macOS they run in a sandbox that denies writes outside the work folder, the network, Docker, and the usual ports of databases, brokers and gittem on this machine. Elsewhere the script only warns: use a container or a VM.

## Results, 2026-12-23

*Before* is the gm in use until then (`0.1.1-343-g5aa9c4d`, built with uncommitted changes), *after* the build that came with this benchmark. The mutations are the same for both.

| Repository | Mutations | Failing test files selected, before | after | Files selected (median), before | after |
|---|---|---|---|---|---|
| flask | 33 | 61 of 172 (0.355) | 168 of 172 (0.977) | 2 | 22 |
| gin | 29 | 712 of 712 (1.000) | 712 of 712 (1.000) | 37 | 38 |
| caddy | 26 | 795 of 931 (0.854) | 800 of 931 (0.859) | 115 | 139 |
| nest | 32 | 123 of 2,466 (0.050) | 540 of 2,466 (0.219) | 3.5 | 25.5 |

No failing test file was selected before and missed after. In flask most of the code reaches most of the tests, and *after* selects the whole suite for 21 of 33 mutations.

What is still missed:

- **nest: core code that every application runs.** A test starts an application with `Test.createTestingModule(...).compile()`, and the way from there to the broken code goes through objects that a factory returns and modules loaded by name, which names in the code don't show. For 6 of the 17 mutations with a miss gm says that more tests are further away, and for one that it can't tell; for the other 10 the answer doesn't say that anything is missing.
- **nest: an import that doesn't load.** A swapped import in one exception class stops `@nestjs/common` from loading, and with it 425 test files. gm selects the tests of what the file defines.
- **caddy: modules that register themselves.** An `init` that panics fails every package that imports the module for its registration only (`import _`), and `caddytest` with nearly every mutation.
- **flask:** two methods that Jinja calls by itself, in 3 test files, and a settings file that a test opens by a path put together from parts. For the file, gm says that it can't tell.

So a selection is for a quick answer while working. The full suite still belongs in CI, above all for a framework's core.
