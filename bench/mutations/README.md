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

## Results, 2026-12-24: nest

The same mutations, recorded again in a Linux VM without network. *Before* is the build of the table above, *after* follows a method to the code that gets the object from a function (`Test.createTestingModule(…).compile()`), and knows a workspace's packages by the names they are imported by (`@nestjs/common`).

| Repository | Mutations | Failing test files selected, before | after | Files selected (median), before | after |
|---|---|---|---|---|---|
| nest | 33 | 539 of 2,477 (0.218) | 903 of 2,477 (0.365) | 25 | 33 |

- **What gm says about a miss.** 21 mutations have one after the change. For 13 gm says that more tests are further away, and for 6 how many more test files load the changed code. The other 2 are an emptied fixture with one failing test that doesn't read it and passes when run again: nest's suite fails a test at random now and then, on unchanged code too, and the recording counts it.
- **Fewer selected for four mutations**, by 1 to 5 failing files each: more tests are in reach now, so the change is followed less far, and gm says how many are left out.
- **The others:** flask (0.977) and gin (1.000) are as before. For caddy, 29 mutations select the same tests with both builds; its suite wasn't run again. On 56 recent commits of hono, vite, vue-core, celery, preact, excalidraw and eShop, both builds select the same tests.

What is still missed:

- **nest: an import that doesn't load.** A swapped import in one exception class stops `@nestjs/common` from loading, and with it 426 test files: three such mutations are 1,107 of the 1,574 misses. gm selects the tests of what the file defines, which fail too, and says that there are more. Selecting them all would run most of the suite for every changed import.
- **nest: `websockets`.** Two mutations miss 158 failing test files each, of 179 and 176. gm says that more are further away.
- **caddy: modules that register themselves.** An `init` that panics fails every package that imports the module for its registration only (`import _`), and `caddytest` with nearly every mutation.
- **flask:** two methods that Jinja calls by itself, in 3 test files, and a settings file that a test opens by a path put together from parts. For the file, gm says that it can't tell.

So a selection is for a quick answer while working. The full suite still belongs in CI, above all for a framework's core.
