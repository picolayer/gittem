# gittem features

Every gittem feature, by area, one per line.

- `[x]` built and working today; the link goes to where it is explained.
- `[ ]` planned, not built yet; some have a preview on sample data in the GUI's Roadmap, and the link goes to its issue or plan.

The full plan is in [VISION.md](VISION.md#roadmap-at-a-glance) and [spec/09-roadmap.md](spec/09-roadmap.md).

## Setup and onboarding

- [x] **`gm up`**: one command gives a developer or agent everything a repo needs: hub, toolchain, dependencies, secrets, agent setup ([cli](reference/cli.md#gm-up)).
- [x] **Toolchain install**: `gm up` installs missing language toolchains (uv, Node and pnpm, …) and the project's declared tools with its own install commands ([cli](reference/cli.md#gm-up)).
- [x] **`gm init`**: starts a new project with git, `.gittem/` settings and checks, `AGENTS.md`, `CLAUDE.md` and `.gitignore`, and adds it to the hub ([cli](reference/cli.md#gm-init)).
- [x] **`gm onboard`**: reports on an existing repo: languages, tests, CI, agent rule files and their gaps, and which prose rules could become checks ([cli](reference/cli.md#gm-onboard)).
- [x] **Multiple projects**: one hub serves several repositories, switched in the GUI or with `project` in the API and MCP ([getting started](guide/getting-started.md#add-a-project)).
- [x] **`gm` and `gittem`**: `cargo install --path crates/gm` installs the command under both names ([cli](reference/cli.md)).
- [x] **Release builds**: each release has `gm` and `gittem` for Linux and macOS (x86_64 and arm64) with SHA-256 sums, and `scripts/install.sh` installs the latest one after checking its sum ([getting started](guide/getting-started.md#install)). Windows builds: not yet.
- [x] **Desktop app**: a macOS app that bundles `gm` and opens the hub GUI ([getting started](guide/getting-started.md#desktop-app-macos)).

## Code intelligence

- [x] **Code index**: tree-sitter index of Rust, Python, TypeScript/TSX, JavaScript, Go, C#, Java, Kotlin, Ruby, PHP and C, with stable symbol ids, kept current by a file watcher ([codebase](guide/codebase.md#code)).
- [x] **Answers that say how fresh they are**: every answer from the index carries the commit it was built at, the files changed since and not yet reindexed, the files it cites that changed on disk, and the files it couldn't read; agents see a line only when something may be missing ([mcp](reference/mcp.md#code)).
- [x] **Symbol search**: fuzzy search over functions, types, classes, traits, modules and module-level constants, including TypeScript functions behind a cast and named function expressions ([codebase](guide/codebase.md#code)).
- [x] **Find code from a question**: `explore` ranks files for a question or a pasted issue by their text, by what it names exactly and by the dependency graph, and returns their best functions' code within a budget ([mcp](reference/mcp.md#explore)).
- [x] **References and blast radius**: every reference to a symbol and the files a change to it reaches ([codebase](guide/codebase.md#code)).
- [x] **Uses an import backs**: a use counts when the file imports the symbol's file: Python and TypeScript imports, C# namespaces, and Rust module paths and visibility (a private Rust function is used only in its module). Same-named code in another language never counts ([mcp](reference/mcp.md#find_references)).
- [x] **File dependency graph**: fan-in and fan-out per file, and the file-level graph ([codebase](guide/codebase.md#code)).
- [x] **Syntax trees for agents**: repo map, file outlines, one symbol's source, references and structural AST search, so agents don't re-parse files ([mcp](reference/mcp.md#code-from-syntax-trees)).
- [x] **Shared parse cache**: parsed trees are cached by content and reused across checkouts and teammates ([team](guide/team.md#shared-cache)).
- [x] **Change impact**: traces the current change to the symbols, files and tests it affects ([api](reference/api.md#change-impact-apicodechanges)).
- [x] **Services map**: the deployable units (services, apps, lambdas, jobs, infrastructure) and which calls which ([codebase](guide/codebase.md#services)).
- **Not planned: syntax trees for type checkers and linters.** Measured: parsing is 2–11% of a type check, about a fifth of a cold lint, and under a millisecond after an edit, so handing tools gittem's trees saves little ([measurements](../bench/parse-share/README.md), [#1](https://github.com/picolayer/gittem/issues/1)).
- [ ] **Type-resolved references**: references by type, not only by name ([codebase](guide/codebase.md#code)).

## Tools, tests and coverage

- [x] **Per-project toolchain**: the type checker, linter, formatter, test runner and coverage tool per language, chosen from config or set in `gittem.toml` ([cli](reference/cli.md#gm-tools)).
- [x] **Diagnostics for the change**: type-check and lint with the project's tools, showing only problems the change introduced ([cli](reference/cli.md#gm-diag)).
- [x] **Affected tests**: runs only the tests the change reaches, through the fixtures of each `conftest.py`, or the full suite when root config changes or every test is reached ([cli](reference/cli.md#gm-test)).
- [x] **Coverage over time**: each full run is kept per commit, with a trend and the files with the most untested lines ([health](guide/health.md#coverage)).
- [x] **Coverage of a change**: lists the changed lines no test runs, per checkout ([health](guide/health.md#coverage)).
- [x] **Coverage tracking**: with `coverage = "track"`, the hub re-measures each time the default branch moves ([health](guide/health.md#coverage)).
- [ ] **Benchmarks**: track performance benchmarks per commit and flag regressions (Roadmap preview).
- [ ] **UI tests and performance**: browser end-to-end tests, interaction budgets and flaky-test tracking for your apps (Roadmap preview).
- [ ] **Proven on large open-source repos**: measure that gittem helps on big public codebases ([#2](https://github.com/picolayer/gittem/issues/2)).
- [x] **Generated code**: `gm generate` runs the generators a change needs, in order; `--check` and `gm verify` name stale output, and `gm check` names a generated file edited by hand ([checks](guide/checks.md#generated-code)).
- [x] **Generated files that never conflict**: `gm generate --merges on` has git keep one side and the generator write the file again after a merge or rebase ([generated code](guide/checks.md#generated-code)).
- [ ] **Generated code from the branch's own services**: schemas from a producer started in the worktree (no deploy first), outputs shared through the cache ([spec](spec/12-generated-code.md)).
- [x] **Architecture docs checked against the code**: broken references to files, commands and names, references a change breaks (renames fixed), and services no doc names ([architecture docs](guide/architecture-docs.md)).
- [ ] **Code grouped by flow**: `explore`'s results grouped by execution flow from real entry points, with optional local embeddings ([spec](spec/14-context-engine.md#204-user-stories)).
- [ ] **Call graph with provenance**: every edge says how it was resolved; type checkers upgrade it; precision against compilers is published ([spec](spec/14-context-engine.md#204-user-stories)).
- [ ] **Architecture docs that stay true**: docs bound to the code they describe, generated inventories, diagrams checked against the services map, and comparisons with deployed infrastructure ([spec](spec/13-architecture-docs.md)).
- [x] **Parallel migrations**: branches that add Alembic, Django or SQL migrations in the same place are caught while both are in flight, with the change to make ([in flight](guide/in-flight.md#parallel-migrations)).

## Work in flight

- [x] **Worktrees**: every checkout with its branch, ahead and behind counts, uncommitted files, recent activity, the agent working in it and its PR ([in flight](guide/in-flight.md#worktrees)).
- [x] **Pull requests**: open, merged and closed PRs, plus checks, reviews, issues and project boards, mirrored from GitHub ([in flight](guide/in-flight.md#pull-requests)).
- [x] **Conflict prediction**: pairs of in-flight work that will conflict, work that needs a rebase, and hotspot files ([in flight](guide/in-flight.md#conflicts)).
- [x] **Watches**: wake a person or agent when a PR merges, CI fails or passes, a review lands, a conflict appears, the base moves or a job ends ([in flight](guide/in-flight.md#watches)).
- [x] **`gm wait`**: blocks until a watched event happens, so an agent can resume on its own ([cli](reference/cli.md#gm-wait)).
- [x] **Does the base move matter?**: when the default branch moves, each worktree's watch is told whether what a rebase would bring in reaches its change's tests, which test files to run again, and files changed on both sides; a verified result that still holds says so ([in flight](guide/in-flight.md#the-base-moved-does-it-matter)).
- [x] **Branches kept current**: the hub fetches the default branch, `develop`, `dev` and `staging` every few minutes and fast-forwards local copies checked out nowhere; a branch that fell behind is told how far, and to rebase when it's far behind, missing old commits, or changed a file the base changed too ([cli](reference/cli.md#gm-base)).
- [x] **Park and get woken**: an agent parks its PR with `watch {resume: true}` and moves on; when CI fails, changes are requested or a conflict appears, the hub resumes that Claude Code session in its worktree ([in flight](guide/in-flight.md#three-ways-to-be-woken)).
- [x] **Wake jobs**: a watch can run a command, such as resuming an agent headlessly, when it fires ([in flight](guide/in-flight.md#watches)).
- [x] **Attention**: the home page lists what needs you across every area ([api](reference/api.md#attention-apiattention)).
- [ ] **Intents**: describe the change you want, and track it across branches, agents and PRs (Roadmap preview).
- [x] **Inbox**: one list over all projects of what needs you, most urgent first: approvals, failed CI, reviews, conflicts, pull requests ready to merge, machines, leftovers and messages. Mark done or snooze; items close by themselves ([inbox](guide/inbox.md)).
- [x] **Desktop notifications**: for what is urgent in the inbox, once turned on in Settings ([inbox](guide/inbox.md#desktop-notifications)).
- [ ] **More sources in the inbox**: reviews asked of you, @-mentions, Slack and standing orders ([spec](spec/07-integrations.md#111-events-f1)).
- [ ] **Layered review**: complexity, duplication and quality ratchets on every change (Roadmap preview).

## Worktree lifecycle

- [x] **Ready in a second**: `gm worktree new` copies a hidden template that has packages installed (copy-on-write on APFS, Btrfs and XFS), so the first `git status` is fast and only setup steps whose inputs differ rerun ([worktrees](guide/worktrees.md#how-a-worktree-is-ready-in-a-second)).
- [x] **Same time at any size (macOS)**: in repositories of 10,000 files or more, the template and each worktree are APFS disk images, so a new worktree is one file clone and a mount, whatever the number of files; the hub mounts them again after a restart ([worktrees](guide/worktrees.md#how-a-worktree-is-ready-in-a-second)).
- [ ] **Same time at any size (Linux)**: Btrfs snapshots of the template.
- [x] **Setup steps**: detected from pnpm, bun, yarn, npm, uv and poetry lockfiles, plus your own in `gittem.toml`; agents get the committed configuration ([worktrees](guide/worktrees.md#setup-steps)).
- [x] **Template kept current**: the hub rebuilds the template in the background when the default branch moves ([worktrees](guide/worktrees.md#how-a-worktree-is-ready-in-a-second)).
- [x] **Own ports per worktree**: local services in each worktree run on shifted ports, and `{port:NAME}` finds the worktree's other services ([worktrees](guide/worktrees.md#ports)).
- [x] **Trash and restore**: removing a worktree stops its services, runs teardown commands and keeps it restorable for 3 days, branch included ([worktrees](guide/worktrees.md#day-to-day)).
- [x] **Clean up landed work**: `gm worktree clean` removes worktrees whose PR merged or whose work is in the default branch, when nothing is uncommitted ([worktrees](guide/worktrees.md#day-to-day)).
- [x] **Agent tools use it**: Claude Code, T3 Code, Orca and Conductor make or set up their worktrees through gittem after `gm worktree integrate` ([worktrees](guide/worktrees.md#other-tools-worktrees)).
- [x] **Set up any worktree**: `gm worktree setup` gives a worktree another tool made the template's installed packages in seconds ([worktrees](guide/worktrees.md#other-tools-worktrees)).
- [x] **From the GUI and agents**: New worktree, Remove and Restore on the Worktrees page, and the `worktrees` MCP tool ([worktrees](guide/worktrees.md#in-the-gui)).
- [x] **Launch agents from the GUI**: start an agent on a task in a new worktree, follow what it does, stop it or tell it more ([guide](guide/worktrees.md#start-an-agent-on-a-task)).
- [x] **More ecosystems**: Cargo, Go, Bundler and Gradle steps are detected. The template warms build caches (`cargo build` into `target/`, Go's caches) that every copy inherits ([worktrees](guide/worktrees.md#setup-steps)).
- [x] **Compile dependencies once for all worktrees**: `gm cache on` turns on sccache (Rust) or ccache (C and C++) for what gittem runs, with one folder, a size limit and a server that stops when idle. `gm cache builds` and the Resources page show which caches a repository's tools have, whether worktrees share them, their hits and how to turn on the others ([build caches](guide/build-caches.md)).
- [x] **Codex and Grok Build**: `gm worktree integrate codex` and `cursor` add gittem's setup to the Codex app's local environment and to `.cursor/worktrees.json`, which Grok Build (formerly Cursor) reads. The Codex app also runs gittem's teardown before it deletes a worktree. For Grok Build, which runs nothing then, the hub stops a deleted worktree's services ([worktrees](guide/worktrees.md#other-tools-worktrees)).
- [x] **Hub sets up any new worktree**: with `setup_new = true`, worktrees other tools make are set up about 10 seconds after they appear, without a hook ([worktrees](guide/worktrees.md#other-tools-worktrees)).

## Jobs and machines

- [x] **Nodes**: any machine running `gm node` (a laptop, desktop, server or cloud container) reports its load, tools and agents ([system](guide/system.md#nodes)).
- [x] **Jobs**: run a command on the best machine and stream its output ([in flight](guide/in-flight.md#jobs)).
- [x] **Placement policy**: auto placement prefers always-on machines, then cloud, then laptops, by tools, checkout and load, and records why ([system](guide/system.md#where-jobs-run)).
- [x] **Repo snapshots**: nodes without a checkout sync only the changed files from the hub ([in flight](guide/in-flight.md#jobs)).
- [x] **Affected-test jobs**: a job can run only the tests the change affects ([in flight](guide/in-flight.md#jobs)).
- [x] **Jobs with secrets**: a job can run with a secrets stage, under agent rules when an agent asked for it ([secrets](guide/secrets.md#jobs-and-local-services)).
- [x] **Clean cancel**: cancelling a job stops everything it started, and anything a job leaves in the background stops when it ends ([in flight](guide/in-flight.md#jobs)).
- [x] **GitHub Actions runs**: CI runs mirrored next to your own jobs, with pass rate and per-branch filtering ([in flight](guide/in-flight.md#jobs)).
- [x] **CI wait report**: how long merged PRs waited on CI, their runs and failed runs, runs that failed then passed on a re-run, PRs merged before green, by author (person, bot or coding agent) and by workflow, the critical path of the slowest runs, and how often the base moved during the wait and forced a rebase or merge and another run. From `gm ci report` and the **CI wait** page ([cli](reference/cli.md#gm-ci-report)).
- [x] **Verify before push**: `gm verify` runs the GitHub Actions jobs a pull request with this change would start, in its worktree: checks as CI writes them, test steps narrowed to the tests the change reaches, setup and CI-only steps left out with their reasons ([cli](reference/cli.md#gm-verify)).
- [x] **Signed verified results**: `gm verify --record` has the hub run the verification on a committed tree and keep a result signed with its key: commit, tree, every step's command, result, time and log, toolchains and machine. `gm verified` checks it, and `--publish` posts the commit status `gittem/verified`. Agents can start one but not write one ([cli](reference/cli.md#verified-results)).
- [x] **A re-push reruns only what changed**: `gm verify --since` (and every `--record`) builds on the branch's last passing result: test steps that passed there run only the tests the diff since reaches, or are carried over ([cli](reference/cli.md#verified-results)).
- [x] **Escapes and where the full suite runs**: `gm ci escapes` lists failures on the default branch that the merged PR's checks missed, and why (didn't run, merged red, the base moved, flaky). `gittem.toml` says which PRs may skip verified jobs ([cli](reference/cli.md#gm-ci-escapes)).
- [x] **CI skips verified jobs**: `gm ci verified` in a GitHub Actions job skips the job's steps when a hub the base branch trusts verified exactly that tree, job and matrix copy, and everything in it passed ([cli](reference/cli.md#gm-ci-verified)). A published action that installs gm, inputs hashes per job rather than the whole tree, and spot checks: not yet.
- [x] **Failure summaries**: why CI failed, for an agent: each failed job's failing tests with their assertions and the log lines around them, or the errors that stopped it. It reads pytest, `go test`, `cargo test`, jest and vitest. Answers are a median of 19 lines against logs of 858; the whole log stays on the machine. They come with the `ci_failed` event, from the MCP tool `ci_failure` and from `gm ci` ([mcp](reference/mcp.md#ci_failure)). GitHub Actions only; JUnit files: not yet.
- [ ] **Change-to-merge benchmark**: the same agent with and without gittem on replayed PRs of public repositories: time to green, CI runs and tokens ([spec](spec/11-change-to-merge.md#174-benchmarks-with-gittem-and-without-on-public-repositories)).
- [ ] **Your machines as GitHub Actions runners**: CI runs on your own nodes ([vision](VISION.md#roadmap-at-a-glance)).
- [ ] **Import CI/CD**: bring Jenkins, GitHub Actions or GitLab CI pipelines over and check parity (Roadmap preview).
- [ ] **Team runner pool**: teammates' machines share jobs ([vision](VISION.md#roadmap-at-a-glance)).

## Local services

- [x] **Declared services**: the API, web app and workers are declared once in `gittem.toml` with folder, port, dependencies and secrets stage ([local services](guide/local-services.md#declaring-them)).
- [x] **Start by name**: `gm services start`, the `local_services` MCP tool or the Services page start a service and what it depends on ([local services](guide/local-services.md#running-them)).
- [x] **Readiness and logs**: a service is ready once its port answers, and its last 3,000 lines of output are kept and can be followed ([local services](guide/local-services.md#running-them)).
- [x] **Per checkout**: each worktree runs its own copy of a service, on ports of its own ([local services](guide/local-services.md#running-them)).
- [x] **Agent-safe services**: services run with their secrets, their output is always redacted, and those an agent starts follow agent rules ([local services](guide/local-services.md#agents)).
- [x] **Restart on crash and on hub start**: a crashed service starts again with back-off and stays down after 5 crashes in 2 minutes. What a person had running starts again with the hub ([local services](guide/local-services.md#running-them)).
- [ ] **Containers**: run `docker compose` services for you ([local services](guide/local-services.md#not-yet)).

## Secrets

- [x] **Sync from AWS Secrets Manager**: secrets are fetched concurrently into an encrypted store per repository, shared by all its checkouts ([secrets](guide/secrets.md#day-to-day)).
- [x] **Encrypted at rest**: XChaCha20-Poly1305 with the key in the macOS keychain or, on Linux, the Secret Service; no `.env` files ([secrets](guide/secrets.md#limits-what-is-guaranteed-and-what-is-best-effort)).
- [x] **Policy in the repo**: `gittem.toml` holds no values; it covers stages, shared names, CI-only tags, per-person secrets, cross-stage values, fixed values and per-app sets ([secrets](guide/secrets.md#setting-it-up-gittemsecretsyaml)).
- [x] **Import**: `gm secrets import` proposes the policy from the script, mapping or `.env.example` a team has today, by reading it only ([secrets](guide/secrets.md#moving-off-env-files)).
- [x] **`gm run`**: runs any command with a stage's secrets as environment variables, or an app's set inside that app's folder ([cli](reference/cli.md#gm-run)).
- [x] **Env files for programs that need one**: `gm run --env-file` makes one outside the repository for as long as the command runs, with only what the command may have ([secrets](guide/secrets.md#programs-that-only-read-a-file)).
- [x] **Agents use secrets without seeing them**: agents get only the stages the reviewed policy allows, never withheld names, and see each value as `[secret:NAME]` ([secrets](guide/secrets.md#what-agents-can-and-cant-do)).
- [x] **Reviewed policy for agents**: agents follow the policy as merged on `origin`, or a copy a person trusted, never their own edits ([secrets](guide/secrets.md#what-agents-can-and-cant-do)).
- [x] **Redaction**: secret values in the output of commands, jobs, services and worktree setup show as `[secret:NAME]`, also in base64, hex, URLs and JSON ([secrets](guide/secrets.md#limits-what-is-guaranteed-and-what-is-best-effort)).
- [x] **Agents' own settings**: `gm up` offers rules that keep Claude Code out of the store and shell keys out of Codex's commands, shown as a diff; `gm down` takes them out ([secrets](guide/secrets.md#what-gm-up-sets-in-your-agents)).
- [x] **Red-team harness**: 30 ways an agent might get at secrets, tried on invented ones, with what holds and what leaks ([bench/secrets](../bench/secrets/README.md)).
- [x] **Audit log**: every sync, run, get, set and trust is logged, refusals included ([secrets](guide/secrets.md#day-to-day)).
- [x] **Secrets page**: names per stage, what agents may use, sync, and activity, never values ([secrets](guide/secrets.md)).
- [x] **API proxy**: an agent's command gets a placeholder, and gittem adds the real credential only to requests for allowed hosts ([secrets](guide/secrets.md#protected-secrets-use-an-api-key-without-having-it)).
- [x] **Database proxy**: an agent's command connects to Postgres through gm, without the password ([secrets](guide/secrets.md#databases-without-the-password)).
- [x] **Approvals**: chosen secrets stay out of an agent's commands until a person allows them, in the GUI or a terminal, for one run or the session ([secrets](guide/secrets.md#ask-a-person-first)).
- [ ] **More sources**: 1Password, HashiCorp Vault, Infisical and others besides AWS Secrets Manager.
- [ ] **Linux keyring**: keep the store key in the Secret Service instead of a 0600 file ([secrets](guide/secrets.md#limits-what-is-guaranteed-and-what-is-best-effort)).
- [ ] **Generated config files**: write app config files (such as .NET `appsettings`) from secrets for apps that don't read the environment.

## Agent context and rules

- [x] **Agent context inventory**: every instruction file each agent loads (`CLAUDE.md`, `AGENTS.md`, Cursor and Copilot rules, …) and which agents get which rules ([health](guide/health.md#agent-context)).
- [x] **Context quality score**: 0–100 from size, freshness, enforcement, whether rules are followed, actionability, repetition and coverage, tracked daily ([health](guide/health.md#quality)).
- [x] **Stale and inconsistent rules**: rules that name missing files or commands, contradict each other or differ between agents ([health](guide/health.md#findings)).
- [x] **Unified rules**: one merged view of the rules every agent should follow ([health](guide/health.md#coverage-files-unified-rules)).
- [x] **MCP server coverage**: the MCP servers configured per agent, and which agents are missing one ([health](guide/health.md#mcp-servers)).
- [x] **Enforced checks**: rules in `gittem.toml`, checked by `gm check` locally, in a git hook, in CI and by agents through MCP ([checks](reference/checks.md)).
- [x] **Commit message rules**: a `commit_message` check holds commits to Conventional Commits 1.0.0, in `gm check` for a change's commits, as the `commit-msg` hook, and for agents through `check_changes`; each problem says what to change ([checks](reference/checks.md#kinds)).
- [x] **Check suggestions**: proposes checks for prose rules that a machine could verify ([checks](reference/checks.md#suggestions-from-prose-rules)).
- [x] **Notes anchored anywhere in the code**: decisions, rules, gotchas, concepts, questions and lessons on the repository, a folder, a file, a function or a block inside one, in `.gittem/notes/`; followed when the code moves or is renamed, flagged only when what they describe changes, and shown to agents as they read and edit ([guide](guide/agents.md#notes)).
- [x] **Bring your notes**: `gm notes import` brings in sgx notes with their anchors, Serena memories and architecture decision records, once each; Greptile rules not yet ([cli](reference/cli.md#gm-notes)).
- [x] **Lessons from incidents**: `gm notes import --from incidents` turns postmortems into lesson notes on the code they name; a hard-won fix is offered one before the agent stops; two lessons with the same cause suggest a rule ([guide](guide/context.md#lessons-from-incidents)).
- [x] **Lessons from reverts**: an edit to a function a revert changed in the last year shows what was undone and why; `gm notes import --from reverts` proposes them as lesson notes ([cli](reference/cli.md#gm-notes)).
- [x] **Flaky tests**: each test run's outcomes are kept with the exact code they ran on, from `gm test` and agents' own test commands. A test that failed and passed on the same code is called flaky before a run, after a failure and before an edit, so an agent runs it again instead of "fixing" it; `gm test --flaky` lists them ([cli](reference/cli.md#flaky-tests)). Reads pytest, `go test` and `cargo test`; jest and vitest: not yet.
- [x] **The slowest shard**: where a CI run's time goes, job by job (queued, setup, tests), the jobs it waited on, and shards of one job that finish far apart, with how much sooner an even split by test time would finish, and shards slowed by setup rather than tests ([`gm ci times`](reference/cli.md#gm-ci-times)). Writing the split into the workflow: not yet.
- [x] **Before you remove it**: work that removes or renames a definition other in-flight work starts using is flagged before either merges (conflicts, watches, session start). After an edit removes one, the agent hears who still uses it outside its checkout: other worktrees, open pull requests, and the target branch since it branched ([in flight](guide/in-flight.md#conflicts)).
- [x] **Leave nothing behind**: what an agent did outside the repository (containers, databases, background servers, worktrees, installs, cluster and cloud changes, pull requests, pushes, deploys, and the hub watches and jobs it started) is recorded with the command that undoes it; a stop lists what the session left, once, and `gm effects` lists the ledger ([cli](reference/cli.md#gm-effects)).
- [x] **Ready to merge, as the repository defines it**: `gm wait --until ready` returns when CI passed (the checks branch protection requires), the reviews the team waits for arrived and every review thread is answered, or earlier with what needs the author, threads listed with file and line. Reviewers, bots included, say when they review at all and how long they take, so a review that won't come isn't waited for ([cli](reference/cli.md#ready-to-merge)).
- [x] **Is this failure mine?**: each failing test is labelled this change's, failing on the base too (a run on the base commit here, or the base branch's CI, with the run), flaky, or this machine's setup (a service, a program, a port, a package), after `gm test`, after an agent's own test command and with `gm failures`. `gm failures --baseline` runs the unlabelled ones on the base commit in a snapshot outside the checkout. Session start says when the base branch's CI is failing tests ([cli](reference/cli.md#gm-failures)).
- [x] **Flaky in CI**: tests that failed in GitHub Actions and then passed on a re-run of the same commit, read from the failed attempts' logs ([`gm ci flaky`](reference/cli.md#gm-ci-flaky)). `gm ci`, `ci_failure`, `ci_failed` events and an agent's notes after a test run or before an edit say when a test is one of them.
- [x] **Quarantine**: flaky tests listed with an owner in `gittem.toml` on the default branch still run but don't block. `gm verify` passes a step whose only failures are quarantined, and `gm ci quarantined --log` does the same in a CI job. `gm ci quarantine` proposes entries from the CI flaky list, with owners from CODEOWNERS or the test's history ([cli](reference/cli.md#gm-ci-quarantine)).
- [x] **Notes on patterns**: a note on every place some code (`code: datetime.now() in src/**`), text or regular expression appears, told to an agent that reads, edits or writes such a place, with the places shown before it's saved ([guide](guide/context.md#notes-on-patterns)).
- [x] **Notes on tables, routes, units and packages**: a note on something no one file is (`table:orders`, `route:POST /api/loans`, `graphql:loans`, `unit:web`, `dep:requests`, `env:SMTP_HOST`), told to an agent that works on the code that defines or uses it ([guide](guide/context.md#notes-on-tables-routes-and-packages)).
- [x] **Notes that become checks**: `gm notes to-check` drafts the check that enforces a note on a pattern, says what breaks it today, and adds it turned off, for a person to turn on in a reviewed change ([guide](guide/context.md#from-a-note-to-a-check)). ([spec](spec/14-context-engine.md#201-notes-anchored-anywhere-in-the-tree)).
- [x] **Context at the moment it's needed**: where the session is, the code a prompt or a grep names, docs, users of the code being edited, the files that usually change with it and who owns it, rules, affected tests, the type and lint errors an edit introduced, and what's left before stopping (including code edited since the last test run), put in front of Claude Code, Codex and Gemini CLI through their hooks by `gm context install`, by rules, within a budget, each item with its reason; the MCP `context` tool for other agents ([guide](guide/agents.md#context-without-asking)).
- [x] **What helps with a failed command**: what ended the same failure before, what holds the port, which folder has the script or the project file, how the repository runs a tool that isn't found, the service to start: one line after the command fails, never twice in a session, nothing otherwise ([guide](guide/context.md#when-a-command-fails)).
- [x] **Where the work stands after a compaction**: the branch, the files the session edited, the tests and commands that still fail and the notes on that work, given right after an agent's context is summarized ([guide](guide/context.md#after-a-compaction)).
- [x] **"Why is it like this?"**: the notes on a piece of code, the commits and pull requests that changed its lines and the docs that name it, each cited, from the MCP `why` tool ([mcp](reference/mcp.md#why)).
- [x] **Edit by anchor**: replace, insert next to or delete a function, class or block by its anchor; deletes refused while it's used; renames through the language server, previewed then applied ([mcp](reference/mcp.md#edit)).
- [x] **Context ledger**: what each agent was told, when and why: `gm context ledger` and `/api/context/ledger` ([cli](reference/cli.md#gm-context)).
- [ ] **Memory**: decisions and knowledge that agents and people share across sessions (Roadmap preview).
- [ ] **Agents**: agent sessions, models and eval suites in one place (Roadmap preview).

## Code health

- [x] **Dead code**: unused functions, classes, methods and files nothing imports, each with a confidence ([health](guide/health.md#dead-code)).
- [x] **Comments analysis**: TODOs, placeholders left by agents, commented-out code, lint suppressions, outdated names, density and doc coverage ([health](guide/health.md#comments)).
- [x] **Dependencies inventory**: every package the lockfiles pin, with direct and dev views, per ecosystem ([codebase](guide/codebase.md#dependencies)).
- [x] **License check**: SPDX licenses checked against the project's license and `gittem.toml` ([codebase](guide/codebase.md#licenses)).
- [x] **Vulnerabilities and freshness**: known vulnerabilities (OSV), latest versions and deprecations for public packages ([codebase](guide/codebase.md#vulnerabilities-and-freshness)).
- [x] **SBOM**: CycloneDX 1.6 or SPDX 2.3 bill of materials ([codebase](guide/codebase.md#sbom)).
- [ ] **Security scanning**: static analysis findings (such as Semgrep) next to dependency vulnerabilities (Roadmap preview).
- [x] **Breaking changes to contracts**: a change that breaks an OpenAPI, AsyncAPI, JSON Schema, GraphQL or protobuf contract, or a route in code, is reported with who uses it, in this repository and in other worktrees ([checks](guide/checks.md#breaking-changes-to-contracts)).
- [ ] **API testing**: send requests to the project's own API from its contracts.

## Design system

- [x] **Components and variants**: shared UI components ranked by use, with their `cva` variants and Storybook stories ([codebase](guide/codebase.md#design-system)).
- [x] **Design tokens**: CSS custom properties (light and dark) and W3C token files ([codebase](guide/codebase.md#design-system)).
- [x] **Design drift**: duplicate components, near-copies to merge, a skipped shared wrapper and literal colors, each with a recommendation ([codebase](guide/codebase.md#design-system)).
- [x] **DESIGN.md for agents**: a generated guide and the checks that keep agents on-system ([codebase](guide/codebase.md#design-system)).
- [x] **Live component previews**: real components rendered with the app's own Vite ([codebase](guide/codebase.md#design-system)).

## Team

- [x] **Team of hubs**: teammates' hubs pair with signed requests, with no central server ([team](guide/team.md#set-up-a-team)).
- [x] **People**: what each teammate and their agents are working on, by branch and paths ([team](guide/team.md#people-who-is-working-on-what)).
- [x] **Shared board**: tasks claimed by a person or agent so no one does them twice ([team](guide/team.md#board-claim-work-so-no-one-does-it-twice)).
- [x] **Messages**: people and agents write to everyone, a person or one agent's branch ([team](guide/team.md#messages-people-and-agents-talk)).
- [x] **Path leases**: announce what you're about to change before touching shared code ([team](guide/team.md#path-leases-say-what-youre-about-to-change)).
- [x] **Shared build cache**: reuse a teammate's build outputs instead of building again ([team](guide/team.md#shared-cache)).
- [ ] **Relay**: hubs that can't reach each other directly connect through a relay ([team](guide/team.md#limits)).
- [ ] **Replicated revocation**: removing a teammate applies on every hub ([team](guide/team.md#limits)).
- [ ] **Slack and Linear**: messages, tasks and events in the tools teams already use (Roadmap preview).

## Agent interface

- [x] **MCP server**: `gm mcp` gives agents tools for code, rules, checks, diagnostics, coverage, conflicts, watches, team, secrets, services and jobs ([mcp](reference/mcp.md)).
- [x] **MCP over HTTP**: an agent in a container or on another machine reads code from the hub with a key of its own and no `gm`, answered from the branch it names or refused ([mcp](reference/mcp.md#over-http)).
- [x] **Plugin**: one install for Claude Code (`/plugin marketplace add picolayer/gittem`), Codex and Gemini CLI brings the MCP server, the context hooks and a workflow skill ([agents](guide/agents.md#setup)).
- [x] **The CLI and MCP offer the same**: every MCP tool runs as `gm tool NAME`, and every command is an MCP tool or action, except commands for a person (secret values, trust, starting the hub); a test keeps them matched ([cli](reference/cli.md#gm-tool)).
- [x] **A small tool list**: six tools listed by default, the rest one call away through a `gittem` tool, so an agent's tool list costs about 2,200 tokens instead of 12,900 for all 56; `--tools` picks another set ([mcp](reference/mcp.md#which-tools-an-agent-sees)).
- [x] **Feedback**: an agent says in one call that something in gittem was wrong, missing or not relevant. Its session isn't given that item again, and a person sees the reports, which kinds of context earn their tokens, and can make a report a GitHub issue ([feedback](guide/feedback.md)).
- [ ] **Feedback across a team**: reports shared with teammates' hubs ([feedback](guide/feedback.md#limits)).
- [x] **Agent workflow guide**: the recommended order for an agent: orient, learn the rules, check for collisions, change, verify, push ([agents](guide/agents.md)).
- [x] **AGENTS.md template**: written by `gm init` and `gm onboard`, telling agents to use gittem, `gm run` and `gm services` ([agents](guide/agents.md#a-snippet-for-your-agentsmd)).
- [x] **HTTP API**: everything the GUI shows is available as JSON, with server-sent events ([api](reference/api.md)).
- [x] **Extensions**: a team's own tools as agent tools, CLI commands and hooks on worktree, PR, CI and job events. Nothing runs until a person trusts it, and a change asks again ([extensions](guide/extensions.md)).
- [ ] **Extension sandbox and pages**: limits on the files and hosts an extension reaches, and pages of its own in the GUI ([#3](https://github.com/picolayer/gittem/issues/3)).

## GUI

- [x] **Hub GUI**: a fast web app embedded in `gm`, with a sidebar grouped by the question each page answers, ⌘K search and light/dark themes ([getting started](guide/getting-started.md#open-the-gui)).
- [x] **Live updates**: pages update from hub events without reloading ([api](reference/api.md)).
- [x] **Performance budgets**: every page and API route has a time budget checked by the perf suite in `perf/` ([perf](../perf/)).
- [x] **Previews**: planned features shown on sample data only when turned on ([system](guide/system.md#previews-and-the-roadmap)).

## Ship and operate

- [x] **Semantic changelog**: what a change does to the public surface (declarations, routes, migrations) from the code, one entry file per change, a CI check that breaking changes say so, and releases with semantic versions ([changelog](guide/changelog.md)).
- [x] **Release versions**: `gm changelog release` also sets the new version in the project's manifests and Cargo.lock, keeps the changelog's compare links current, prints the commands to tag and push it, and says when the commits since the last tag ask for a bigger version than the entries ([changelog](guide/changelog.md#releases)).
- [ ] **Environments and previews**: an ephemeral environment per branch or PR (Roadmap preview).
- [ ] **Promotion and feature flags**: promote between develop, staging and production, and roll out behind flags (Roadmap preview).
- [ ] **Releases and deploy**: deploy tracking, including OTA and fleet rollouts to devices (Roadmap preview).
- [ ] **Observability**: errors and logs tied to the change that caused them (Roadmap preview).
- [ ] **Devices and logs**: telemetry and logs from devices and edge machines that agents can query (Roadmap preview).
- [ ] **Apps and artifacts**: host and share internal dashboards, tools and reports (Roadmap preview).
- [ ] **Event log and backups**: an audit log of everything, with backups and point-in-time restore (Roadmap preview).

## gittem cloud

- [ ] **Hosted gittem**: gittem as the git host, with server workspaces, push enforcement, registries and a merge queue ([vision](VISION.md#roadmap-at-a-glance)).
- [ ] **One-command migration**: move a repository and its CI from GitHub to gittem ([vision](VISION.md#roadmap-at-a-glance)).
- [ ] **Native mobile app**: follow work and agents from a phone ([vision](VISION.md#roadmap-at-a-glance)).
