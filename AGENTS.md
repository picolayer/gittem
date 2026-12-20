# Working on gittem

Instructions for coding agents in this repository. People follow the same rules; [CONTRIBUTING.md](CONTRIBUTING.md) has the details.

- **Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/en/v1.0.0/):** `type(scope): description`, e.g. `feat(context): tell agents when their branch is behind`. Types: feat, fix, perf, refactor, docs, test, build, ci, chore, style, revert. Mark a change that breaks callers with `!` (`feat(cli)!: ...`) or a `BREAKING CHANGE:` footer. Check a message before committing with `check_changes` and `message`, or `gm check --message-file -`.
- **One logical change per commit**, with its tests and docs.
- **A change users would notice needs a changelog entry** in `.gittem/changes/` (`gm changelog add`, or the `changelog` MCP tool). Write what changed for users, not how.
- **The GUI shows what agents and the CLI can see.** A new hub route gets a view in `web/`, or a line in `AGENT_ONLY` in `web/scripts/gui-coverage.ts` saying why only agents need it; `pnpm lint` checks.
- **Document what users can reach.** A new command, MCP tool or hub route goes in `docs/reference/`, and a new feature gets a page or a section in `docs/guide/` (the source of gittem.com/docs). `python3 scripts/site/build.py --check --gm target/debug/gm` checks links and coverage.
- **Try a new feature on other repositories:** add a check to `bench/features/` and run it on the pinned open-source repositories there (`python3 bench/features/run.py --feature <name>`).
- **Before you finish:** `cargo fmt`, `cargo test`, `cargo clippy --all-targets -- -D warnings`, and `gm check` (or `check_changes`). For the web GUI: `pnpm lint` and `npx tsc -b` in `web/`.
- **gm embeds the GUI:** build `web/` (`pnpm build`) before building gm in a fresh clone.
- **This repository is public.** Keep the names of customers, employers and teammates, private repositories and paths, and credentials out of code, docs, tests and commit messages.
- **Releases are cut by a person** (see [CONTRIBUTING.md](CONTRIBUTING.md#releases)). Don't create or push tags.
