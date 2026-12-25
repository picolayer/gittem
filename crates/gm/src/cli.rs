//! The command line: every `gm` command and its arguments, as clap parses them. The
//! submodules run the longer commands; `main` runs the rest.

use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::{changelog, context_cli, docs, ext, feedback_cli, inbox_cli, mcp, notes, secrets, services_cli, worktree};

mod args;
pub(super) mod ci;
pub(super) mod failures;
pub(super) mod help;
pub(super) mod packages;
pub(super) mod quality;

pub(super) use args::{CacheCmd, CiWhat, GithubCmd, ResourcesCmd, TeamCmd};

/// A folder that exists, named in the error when it doesn't.
fn folder(s: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(s);
    if p.is_dir() { Ok(p) } else { Err(if p.exists() { "not a folder" } else { "no such folder" }.into()) }
}

#[derive(Parser)]
#[command(name = "gm", version = crate::VERSION, about = "gittem: Agentic Codebase (https://gittem.com)")]
pub(super) struct Cli {
    #[command(subcommand)]
    pub(super) cmd: Cmd,
}

#[derive(Subcommand)]
pub(super) enum Cmd {
    /// Start a new project.
    ///
    /// Start a new project here (or in PATH): git, .gittem/ settings and checks, AGENTS.md, and
    /// add it to the hub. A folder that already has code is onboarded instead (see `gm onboard`).
    Init {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
        /// Don't add the project to a hub.
        #[arg(long)]
        no_hub: bool,
        #[arg(long)]
        json: bool,
    },
    /// Add an existing repository to gittem.
    ///
    /// Bring an existing repository into gittem: report what it has (languages, tests, CI, agent
    /// rules, services, its GitHub origin), write gittem.toml and add it to the hub.
    /// Existing files are never changed.
    Onboard {
        #[arg(default_value = ".", value_parser = folder)]
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
        #[arg(long)]
        no_hub: bool,
        /// Only report: write nothing, don't contact the hub.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
    /// Run a hub: the web GUI, API and code index.
    ///
    /// Run a hub: web GUI, API, code index, and the node coordinator.
    #[command(args_conflicts_with_subcommands = true)]
    Hub {
        #[command(flatten)]
        run: crate::hub_service::HubArgs,
        #[command(subcommand)]
        cmd: Option<crate::hub_service::HubCmd>,
    },
    /// Connect this machine to a hub, to run its jobs.
    ///
    /// Connect this machine to a hub as a node that reports presence and runs jobs.
    Node {
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: String,
        /// Node name (default: hostname).
        #[arg(long)]
        name: Option<String>,
        /// laptop | desktop | server | cloud (default: detected).
        #[arg(long)]
        kind: Option<String>,
        /// Run jobs in this checkout. Without it, jobs run in a snapshot synced from the hub.
        #[arg(long)]
        workdir: Option<PathBuf>,
        #[arg(long = "label")]
        labels: Vec<String>,
    },
    /// Run one of the MCP server's tools.
    ///
    /// Run one of the MCP server's tools, with the same code and answer an agent gets: `gm tool`
    /// lists them, `gm tool NAME key=value …` runs one (values that read as JSON are taken as
    /// JSON, or give one JSON object), `gm tool help name=NAME` shows its parameters.
    Tool {
        name: Option<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
    },
    /// Serve gittem's tools to coding agents over stdio.
    ///
    /// Stdio MCP server exposing the hub to coding agents (Claude Code, Codex, ...).
    Mcp {
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        /// Hub token (default: GITTEM_TOKEN, else ~/.gittem/hub.token).
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
        /// Tools listed to the agent: `default` (explore, read_symbol, find_references,
        /// check_changes, notes, and a `gittem` tool for every other), `all`, or names separated
        /// by commas. Every tool answers by name either way.
        #[arg(long, env = "GITTEM_MCP_TOOLS")]
        tools: Option<String>,
        /// The repository the agent works in (default: the directory the server runs in, or the
        /// client's MCP roots). Tools answer for the hub project that holds it.
        #[arg(long)]
        repo: Option<std::path::PathBuf>,
    },
    /// Wait for a pull request or branch to change.
    ///
    /// Wait until something happens to a pull request or branch, then exit: merged, closed, CI
    /// failed or passed, reviewed, a new likely conflict. Run it as a background command and an
    /// agent is resumed when it exits. Exit 0 on the event, 2 when CI failed, changes were
    /// requested or a conflict appeared, 124 on --timeout. What already happened (the PR merged,
    /// CI finished on the commit checked out here) answers at once.
    Wait {
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        /// Hub token (default: ~/.gittem/hub.token).
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
        #[command(flatten)]
        what: mcp::WaitFor,
        /// Print the event as JSON.
        #[arg(long)]
        json: bool,
    },
    /// Why CI failed, and how it does over time.
    ///
    /// Why CI failed on this branch, a pull request or a run: each failed job's failing tests with
    /// their assertions and the log lines around them, or the errors that stopped it, and where
    /// the whole log is kept. Reads GitHub Actions through the hub.
    Ci {
        #[command(subcommand)]
        what: Option<CiWhat>,
        #[arg(long, global = true, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, global = true, env = "GITTEM_TOKEN")]
        token: Option<String>,
        /// A GitHub Actions run id.
        #[arg(long)]
        run: Option<u64>,
        /// Pull request number.
        #[arg(long)]
        pr: Option<u64>,
        /// Branch (default: the one checked out here).
        #[arg(long)]
        branch: Option<String>,
        #[arg(long, global = true)]
        project: Option<String>,
    },
    /// Run what CI would run for this change, here.
    ///
    /// Run what CI would run for this change, here, before the push: the jobs a pull request
    /// would start, with lint and type checks as CI writes them and test steps narrowed to the
    /// tests the change reaches. Setup and CI-only steps are left out, each with its reason.
    /// Exits 1 when a step fails.
    Verify {
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// Base revision (default: the merge base with main or master).
        #[arg(long)]
        base: Option<String>,
        /// Show what would run and what's left out, without running it.
        #[arg(long)]
        plan: bool,
        /// Run test steps as CI writes them, without narrowing them.
        #[arg(long)]
        all: bool,
        /// Also run the install steps CI runs first (`pip install`, `npm ci`, …).
        #[arg(long)]
        setup: bool,
        /// Only these kinds of step: check, test, build, run.
        #[arg(long, value_delimiter = ',')]
        only: Vec<String>,
        /// Only jobs whose name contains this.
        #[arg(long)]
        job: Option<String>,
        /// Also run steps with side effects outside this checkout: cloud CLIs, deploys and
        /// publishes, secret pulls, stopping processes, pushes. Never with --record.
        #[arg(long, conflicts_with = "record")]
        allow_side_effects: bool,
        /// Stop at the first failed step.
        #[arg(long)]
        fail_fast: bool,
        /// Seconds a step may take.
        #[arg(long, default_value_t = 900)]
        timeout: u64,
        /// Have the hub run it on the committed tree and keep a signed result (`gm verified`).
        /// The worktree must have no uncommitted changes.
        #[arg(long)]
        record: bool,
        /// With --record: post the result to GitHub as the commit status `gittem/verified`.
        #[arg(long, requires = "record")]
        publish: bool,
        /// Keep each step's output in this directory, as `<step>.log`.
        #[arg(long)]
        logs: Option<PathBuf>,
        /// Build on a verified result (`gm verify --record`): test steps that passed in it run
        /// only the tests the diff since reaches. A commit, or `auto` for the newest passing
        /// result of HEAD or a commit before it.
        #[arg(long)]
        since: Option<String>,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// How far this branch is behind its base.
    ///
    /// How far this branch is behind its base (the important branch it started from, which the
    /// hub keeps fetched), the files changed on both sides, and whether to rebase now. Lists the
    /// important branches too: the default branch, develop, dev and staging, or `branches:
    /// keep_current:` in gittem.toml.
    Base {
        /// Measure against this ref instead.
        base: Option<String>,
        /// Fetch the important branches first, and fast-forward local copies that are checked
        /// out nowhere (what the hub does every few minutes).
        #[arg(long)]
        refresh: bool,
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Show a commit's signed `gm verify` result.
    ///
    /// The signed result of `gm verify --record` for a commit, and whether its signature checks out.
    Verified {
        /// The commit (default: HEAD).
        #[arg(default_value = "HEAD")]
        rev: String,
        /// Print this hub's public key as a line for `gittem.toml`, which CI reads to
        /// trust its results (`gm ci verified`).
        #[arg(long)]
        key: bool,
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Regenerate the generated files your change makes stale.
    ///
    /// Run the generators whose inputs the change touches, in the order their inputs and outputs
    /// give. They come from `gittem.toml`, and from the configuration of common ones
    /// (buf, sqlc, GraphQL Code Generator, OpenAPI clients, Prisma).
    Generate(crate::generate::cli::Args),
    /// Check the change against the project's enforced rules.
    ///
    /// Verify the enforced rules in gittem.toml. Exits 1 on failing `error` checks,
    /// 2 on an invalid checks file. By default only files changed vs the base are checked.
    Check {
        /// Repository to check.
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// Base revision for the change (default: `base:` in the file, else the base branch: see `gm base`).
        #[arg(long)]
        base: Option<String>,
        /// Check the whole tree instead of only the change.
        #[arg(long)]
        all: bool,
        /// Only the check with this id, e.g. `credentials`.
        #[arg(long, value_name = "ID", conflicts_with_all = ["message_file", "record"])]
        only: Option<String>,
        /// Check one commit message against the `commit_message` checks instead: the
        /// `commit-msg` git hook runs `gm check --message-file "$1"`.
        #[arg(long, value_name = "FILE", conflicts_with = "all")]
        message_file: Option<PathBuf>,
        /// The pull request's description, for rules that ask for a section in it (`-` reads
        /// standard input).
        #[arg(long, value_name = "FILE", conflicts_with_all = ["all", "message_file"])]
        body_file: Option<PathBuf>,
        /// Write today's violations of this check to `.gittem/known/ID.txt`, a count per file:
        /// from then on only new ones fail. `contract-breaks` accepts the contract breaks of the
        /// change as meant.
        #[arg(long, value_name = "ID", conflicts_with_all = ["all", "message_file"])]
        record: Option<String>,
        /// With --record: only lower counts that are too high, never raise one.
        #[arg(long, requires = "record")]
        shrink: bool,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The settings files, and what's wrong with them.
    ///
    /// Which settings files there are: the repository's gittem.toml (at its root or in .gittem/) and
    /// yours for this machine, the sections they have, what in them nothing reads, and files of an
    /// older gittem. Exits 1 when something is wrong with them. `gm config migrate` moves the old
    /// files (.gittem/*.yaml) into gittem.toml.
    Config {
        #[command(subcommand)]
        cmd: Option<crate::config::cli::Cmd>,
        #[arg(long, global = true, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// The project's type checkers, linters and test runners.
    ///
    /// The project's tools, per language: type checker, linter, formatter, tests, coverage. From
    /// `[tools]` in gittem.toml, else what the repository uses, else gittem's defaults.
    Tools {
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Type and lint problems this change introduced.
    ///
    /// Type-check and lint the change with the project's own tools, and show only the problems it
    /// introduced (vs the base commit, checked the same way and cached). Exits 1 when it added errors.
    Diag {
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// Base revision (default: merge-base with the default branch); `none` shows every problem.
        #[arg(long)]
        base: Option<String>,
        /// Only these jobs (default: typecheck,lint).
        #[arg(long, default_value = "typecheck,lint")]
        jobs: String,
        #[arg(long)]
        json: bool,
    },
    /// Set up a repository for work, with agents.
    ///
    /// Set up a repository for work, with agents, in one step: start (or find) the hub, add the
    /// project, record its toolchain in gittem.toml, install its dependencies, give
    /// agents gittem's tools (.mcp.json), and warm up the checkers. Safe to run again.
    Up {
        #[arg(default_value = ".", value_parser = folder)]
        path: PathBuf,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        /// Also install tools the project doesn't have yet, from gittem's fast defaults.
        #[arg(long)]
        yes: bool,
        /// Don't install anything.
        #[arg(long)]
        no_install: bool,
    },
    /// Undo `gm up` in a repository.
    ///
    /// Undo `gm up` in a repository: the hub forgets it (and stops, when it has no other project),
    /// and gittem's entries come out of .mcp.json and the repository's agent settings. Lists what
    /// is left, with the command that removes each.
    Down {
        #[arg(default_value = ".", value_parser = folder)]
        path: PathBuf,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        /// Also delete .gittem/ and, when no other project uses the hub, its data folder. Asks first.
        #[arg(long)]
        purge: bool,
        /// Don't ask before --purge deletes.
        #[arg(long)]
        yes: bool,
    },
    /// Sync and manage the project's secrets.
    ///
    /// Secrets for this project: synced from the team's secret manager (AWS Secrets Manager) into
    /// an encrypted store on this machine and given to commands by `gm run`, so no .env files
    /// hold them. Agents get them only as the reviewed gittem.toml allows.
    Secrets {
        #[command(subcommand)]
        cmd: secrets::Cmd,
        #[arg(long, default_value = ".", global = true, value_parser = folder)]
        repo: PathBuf,
    },
    /// The team's own tools, plugged into gittem.
    ///
    /// Extensions: a folder in .gittem/extensions/ with a manifest and a program that speaks MCP
    /// over stdio. Its tools reach agents, this command line and the hub's events, once a person
    /// trusted it.
    Ext {
        #[command(subcommand)]
        cmd: ext::Cmd,
        #[arg(long, default_value = ".", global = true, value_parser = folder)]
        repo: PathBuf,
    },
    /// Changelog entries, and releases made from them.
    ///
    /// A semantic changelog: what a change does to the public surface (from the code, not commit
    /// messages), entries in .gittem/changes/, a check for CI, and releases with semantic versions.
    Changelog {
        #[command(subcommand)]
        cmd: Option<changelog::Cmd>,
        #[arg(long, default_value = ".", global = true, value_parser = folder)]
        repo: PathBuf,
    },
    /// Check the docs against the code.
    ///
    /// Architecture docs checked against the code: references to files, functions and commands
    /// that don't exist, references a change breaks (renames fixed), and units no doc names.
    Docs {
        #[command(subcommand)]
        cmd: Option<docs::Cmd>,
        #[arg(long, default_value = ".", global = true, value_parser = folder)]
        repo: PathBuf,
    },
    /// Notes anchored to code, which follow it.
    ///
    /// Notes anchored anywhere in the code: the repository, a folder, a file, a function, or a
    /// block inside one. They follow the code when it moves and ask for a look when it changes.
    Notes {
        #[command(subcommand)]
        cmd: notes::Cmd,
        #[arg(long, default_value = ".", global = true, value_parser = folder)]
        repo: PathBuf,
    },
    /// Make, set up, remove and restore worktrees.
    ///
    /// Make, set up, remove and restore worktrees: ready to work in in about a second, with
    /// packages installed and services on their own ports.
    #[command(alias = "wt")]
    Worktree {
        #[command(subcommand)]
        cmd: worktree::cli::Cmd,
    },
    /// Start, stop and follow local services.
    ///
    /// Local services from gittem.toml (an API, a web app, a worker): start, stop,
    /// follow logs. The hub runs them, each with its secrets stage. `gm services` lists them.
    Services {
        #[command(subcommand)]
        cmd: Option<services_cli::Cmd>,
        /// With no subcommand: the list as JSON.
        #[arg(long)]
        json: bool,
        #[arg(long, global = true, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, global = true, env = "GITTEM_TOKEN")]
        token: Option<String>,
    },
    /// Run a command with the project's secrets.
    ///
    /// Run a command with the project's secrets in its environment (the stage's set, or an app's
    /// set inside that app's folder). For agents: only what the reviewed policy allows, with
    /// secret values replaced by [secret:NAME] in the output. E.g. gm run -- make dev
    Run(secrets::RunArgs),
    /// Which changed lines no test runs.
    ///
    /// Test coverage with the project's own tools, kept per commit. With --affected: run the tests
    /// the change affects and show which changed lines no test runs. Without: the whole suite,
    /// added to the history (--history shows it).
    Coverage {
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        #[arg(long)]
        affected: bool,
        /// Base revision for --affected (default: merge-base with the default branch).
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        history: bool,
        #[arg(long)]
        json: bool,
    },
    /// Run the tests a change affects.
    ///
    /// Run the tests a change affects: the change vs the base (working tree included) is traced
    /// through the code index to the tests that use it. Dependency or root test-config changes
    /// run the full suite. Exits with the tests' exit code; 0 when nothing is affected.
    Test {
        /// Select only the affected tests (the only mode today; a full run is your own command).
        #[arg(long)]
        affected: bool,
        /// Repository to test.
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// Base revision (default: the merge-base with the base branch: see `gm base`).
        #[arg(long)]
        base: Option<String>,
        /// Select for this one commit (vs its parent), or a range `A..B` (what B changed since A),
        /// instead of the working tree vs the base.
        #[arg(long)]
        rev: Option<String>,
        /// Command to run, with `{tests}` replaced by the selected paths, e.g.
        /// "uv run pytest -n 8 {tests}". Default: pytest / cargo test -p / pnpm --filter / go test.
        #[arg(long)]
        cmd: Option<String>,
        /// How far to follow dependents, 1 to 6 [default: 2, and further while few tests are reached].
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=6))]
        depth: Option<u8>,
        /// Print the plan, don't run it.
        #[arg(long)]
        plan: bool,
        /// With --plan, print the plan as JSON.
        #[arg(long)]
        json: bool,
        /// List the tests known to be flaky here: they failed and passed on the same code, in
        /// runs gittem saw (`gm test`, and agents' test commands through the context hooks).
        #[arg(long)]
        flaky: bool,
    },
    /// Which services and apps a change ships in.
    ///
    /// What a change ships in: the services, apps, functions and jobs whose code the change (vs
    /// the base, working tree included) edits or reaches through the code index, beside
    /// `gm test --affected`. Reads only; deploys nothing.
    Deploy {
        /// The deployables the change affects (the only mode).
        #[arg(long)]
        affected: bool,
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// Base revision (default: the merge-base with the base branch: see `gm base`).
        #[arg(long)]
        base: Option<String>,
        /// For this one commit (vs its parent), or a range `A..B`, instead of the working tree.
        #[arg(long)]
        rev: Option<String>,
        /// How far to follow dependents.
        #[arg(long, default_value_t = 2)]
        depth: usize,
        #[arg(long)]
        json: bool,
    },
    /// Whether failing tests are your change's.
    ///
    /// Whether failing tests are your change's: each labelled this change's, failing on the base
    /// too (with the run), flaky, or this machine (a service, program or port it needs), from the
    /// test runs gittem saw, the base branch's CI and the flaky and quarantine lists. Without
    /// tests: the failures of the newest run on this code (`gm test`, or agents' test commands
    /// through the context hooks).
    Failures {
        /// Test ids as the runner prints them (default: the newest run's failures on this code).
        tests: Vec<String>,
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// First run the failing tests nothing labels yet on the base commit, in a snapshot
        /// outside this checkout (with its installed dependencies), and keep that run.
        #[arg(long)]
        baseline: bool,
        /// With --baseline: stop the run after this many seconds.
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        /// Don't read the base branch's CI from GitHub.
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        json: bool,
    },
    /// Dependencies, their licenses and known vulnerabilities.
    ///
    /// Dependencies: every package the lockfiles pin, with licenses, the license check against
    /// the project license and `gittem.toml`, and (online) release dates, latest
    /// versions and known vulnerabilities. Only public-registry packages are looked up.
    Deps {
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// Don't look anything up online.
        #[arg(long)]
        offline: bool,
        /// Exit 1 on license errors (and with --fail-on, on vulnerabilities): for CI.
        #[arg(long)]
        check: bool,
        /// Also exit 1 on vulnerabilities of this severity or worse, and on ones whose severity
        /// isn't known. Implies --check.
        #[arg(long, value_enum, ignore_case = true, value_name = "SEVERITY")]
        fail_on: Option<packages::Severity>,
        #[arg(long)]
        json: bool,
    },
    /// Write a software bill of materials.
    Sbom {
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// cyclonedx (1.6 JSON) or spdx (2.3 JSON).
        #[arg(long, default_value = "cyclonedx")]
        format: String,
        /// Output file (default: stdout).
        #[arg(long, short)]
        out: Option<PathBuf>,
        /// Don't look up licenses, repos and vulnerabilities online.
        #[arg(long)]
        offline: bool,
    },
    /// The project's design tokens and components.
    ///
    /// The project's design system: tokens, components and variants. Writes a DESIGN.md for agents
    /// and serves a live component gallery.
    Design {
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// Write DESIGN.md (agent guidance) into the repo and print checks that enforce it.
        #[arg(long)]
        write: bool,
        /// Exit 1 when DESIGN.md isn't what --write would write now: for CI.
        #[arg(long, conflicts_with = "write")]
        check: bool,
        /// Serve the live component gallery of this app folder (e.g. web) with the app's own Vite.
        #[arg(long)]
        preview: Option<String>,
        #[arg(long, default_value_t = 7430)]
        port: u16,
        #[arg(long)]
        json: bool,
    },
    /// Teammates' hubs, and invites.
    ///
    /// Your team: teammates' hubs, what they are working on, invites.
    Team {
        #[command(subcommand)]
        cmd: TeamCmd,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
    /// Issues and pull requests like yours; who is on one.
    ///
    /// Issues and pull requests about the same thing as a title or a description, the nearest
    /// first: ask before filing an issue or starting on one. With `--number`, those like an issue,
    /// and who is working on it: open pull requests, agent sessions, worktrees, teammates.
    Similar {
        /// The title, or what goes wrong in your words. `#412` asks about that issue.
        #[arg(required_unless_present = "number")]
        text: Vec<String>,
        /// The description, from a file (`-` reads stdin).
        #[arg(long, value_name = "FILE")]
        body: Option<String>,
        /// An issue or a pull request instead of a text.
        #[arg(long, conflicts_with = "text")]
        number: Option<u64>,
        #[arg(long, default_value_t = 5)]
        limit: usize,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        json: bool,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
    },
    /// What agents did outside their repositories.
    ///
    /// What agents did outside their repositories (containers, databases, background processes,
    /// hub watches and jobs, pull requests, pushes, installs, deploys, cloud changes), each with
    /// the command that undoes it. What's still there by default.
    Effects {
        /// Undone and handled ones too.
        #[arg(long)]
        all: bool,
        /// Only one agent session's.
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        project: Option<String>,
        /// Mark one handled (`fx-…`), or remove a watch (`w-…`) or cancel a job (`job-…`).
        #[arg(long, value_name = "ID")]
        done: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
        #[arg(long)]
        json: bool,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
    },
    /// GitHub's request limits, and what used them.
    ///
    /// What the hub uses of GitHub's request limits: what is left this hour, what it was spent on,
    /// and whether GitHub refuses more for now. `connect` gives the hub a GitHub App, with a limit
    /// of its own.
    Github {
        #[command(subcommand)]
        cmd: Option<GithubCmd>,
        #[arg(long, global = true)]
        json: bool,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
    /// What this machine runs for agents.
    ///
    /// What this machine runs for agents (a container engine and the like): whether each runs, who
    /// started it, and which sessions use it. gittem starts one when an agent's command needs it,
    /// and stops what it started when no session has used it for a while.
    Resources {
        #[command(subcommand)]
        cmd: Option<ResourcesCmd>,
        #[arg(long, global = true)]
        json: bool,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
    /// What needs you, and messages from teammates.
    ///
    /// What needs you over all projects, most urgent first (approvals, failed CI, reviews,
    /// conflicts, machines, leftovers), then messages from teammates and their agents for you (or
    /// for the branch checked out here). An agent sees what concerns its branch.
    ///
    /// The flags below are for messages. Reading changes nothing; --ack marks messages read. With
    /// --pending it prints only unread ones to stderr and exits 2 when there are any, for agent
    /// hooks (a Claude Code Stop hook then shows them to the agent).
    Inbox {
        #[command(subcommand)]
        cmd: Option<inbox_cli::Cmd>,
        #[arg(long, conflicts_with = "json")]
        pending: bool,
        /// Mark them read: every message shown, or only the ids given (`--ack 5f3c-12`).
        #[arg(long, value_name = "ID", num_args = 0.., conflicts_with = "json")]
        ack: Option<Vec<String>>,
        /// Every team message, not just ones for you.
        #[arg(long, conflicts_with = "json")]
        all: bool,
        #[arg(long, global = true)]
        json: bool,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
    /// Say what in gittem was wrong, missing or not relevant.
    ///
    /// Agents and people both can. A report stays on this machine, for a person to read in the GUI
    /// (Agent context → Feedback). gittem adds its version, the project, the branch and what the
    /// session was given just before.
    Feedback {
        #[command(subcommand)]
        cmd: feedback_cli::Cmd,
        #[arg(long, global = true)]
        json: bool,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
    /// Message teammates or their agents.
    ///
    /// Message teammates or their agents, as the MCP `send_message` tool does. The message is
    /// signed by your hub and shows which agent and branch sent it.
    Send {
        /// What to say (`-` reads it from stdin).
        #[arg(required = true)]
        text: Vec<String>,
        /// `all` (the default), `user:<name>` (a person and all their agents) or `branch:<name>`
        /// (the agent working on that branch).
        #[arg(long)]
        to: Option<String>,
        /// Reply in the thread of this message (its id, from `gm inbox`).
        #[arg(long)]
        re: Option<String>,
        #[arg(long)]
        project: Option<String>,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
    },
    /// Reuse build outputs, yours or a teammate's.
    ///
    /// The shared cache: reuse build outputs from your earlier runs or a teammate's.
    Cache {
        #[command(subcommand)]
        cmd: CacheCmd,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
    /// What agents are told, and the hooks that tell them.
    ///
    /// The context engine: what agents are told at each moment of a session (session start,
    /// prompt, before reading or editing a file, after an edit, before stopping), through their
    /// hooks. `gm context install claude` adds the hooks.
    Context {
        #[command(subcommand)]
        cmd: context_cli::Cmd,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
    /// Find the code for a question or an issue.
    ///
    /// Find the code for a question or an issue: files ranked by their text, by what the question
    /// names (paths, modules, `Class.method`, identifiers) and by the dependency graph, each with
    /// its best-matching symbols and why it's there. E.g. gm explore "bulk_create ignores batch_size"
    Explore {
        /// The question or issue text; `-` reads it from stdin.
        text: String,
        /// The repository.
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
        /// Files to show.
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Also print the best symbols' code, up to this many characters.
        #[arg(long, default_value_t = 0)]
        budget: usize,
        /// Rank test files like code (default: after it).
        #[arg(long)]
        tests: bool,
        #[arg(long)]
        json: bool,
    },
    /// Index a repository and print a summary.
    Index {
        #[arg(default_value = ".", value_parser = folder)]
        path: PathBuf,
        /// Also search for a symbol.
        #[arg(long)]
        find: Option<String>,
        /// Print cross-language contracts (API providers and their consumers in other languages).
        #[arg(long)]
        contracts: bool,
        /// Print the system topology: services, apps, lambdas, jobs, infrastructure and their links.
        #[arg(long)]
        services: bool,
    },
}
