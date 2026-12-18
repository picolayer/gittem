//! gm: the gittem binary. One binary, several modes (see docs/spec/08-architecture.md).
#![recursion_limit = "256"]

mod ast;
mod basemove;
mod branches;
mod changelog;
mod checks;
mod ciescapes;
mod cifail;
mod cireport;
mod citimes;
mod comments;
mod commits;
mod context_cli;
mod context_health;
mod contracts;
mod coverage;
mod deadcode;
mod deps;
mod design;
mod design_issues;
mod diagnostics;
mod docs;
mod forge;
mod history;
mod hub;
mod impact;
mod imports;
mod index;
mod licenses;
mod mcp;
mod mcp_cli;
mod node;
mod notes;
mod onboard;
mod parse_cache;
mod protocol;
mod quarantine;
mod release;
mod rules;
mod secrets;
mod services_cli;
mod sync;
mod sysdetect;
mod team_cli;
mod testruns;
mod toolchain;
mod topology;
mod up;
mod verified;
mod verify;
mod worktree;

use std::net::SocketAddr;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "gm", version, about = "gittem: Agentic Codebase (https://gittem.com)")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Subcommand)]
enum TeamCmd {
    /// Teammates, whether they're online, and their in-flight work.
    Status,
    /// Make a one-time invite (valid 24 h) for a teammate.
    Invite,
    /// Join a team with an invite from a teammate.
    Join { invite: String },
    /// Use (or stop using, with --off) a teammate's build outputs from the shared cache.
    Trust {
        user: String,
        #[arg(long)]
        off: bool,
    },
}

#[derive(clap::Subcommand)]
enum CacheCmd {
    /// Run a command unless its outputs for exactly these inputs are already cached (by you or
    /// a teammate whose builds you trust); cache them after a successful run. The key covers the
    /// command, OS and CPU, the tool's version, the listed environment variables and the content
    /// of every input file. E.g. gm cache run --inputs Cargo.lock,crates --outputs target/release/gm -- cargo build --release
    Run {
        /// Files, folders or globs (relative to the repo root) whose content decides the result.
        #[arg(long, value_delimiter = ',')]
        inputs: Vec<String>,
        /// Files or folders the command produces (relative to the repo root).
        #[arg(long, value_delimiter = ',')]
        outputs: Vec<String>,
        /// Environment variables that change the result.
        #[arg(long, value_delimiter = ',')]
        env: Vec<String>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// Hits, misses, what came from teammates, and disk use.
    Stats,
}

#[derive(Subcommand)]
enum CiWhat {
    /// Where the time goes between push and merge: for the pull requests merged in the period, how
    /// long each waited on CI, how many runs it took, which failed, which passed only on a re-run,
    /// and which merged before CI finished. By author (person, bot or agent) and by workflow.
    Report {
        /// The period, in days back from now.
        #[arg(long, default_value_t = 30)]
        days: u64,
        #[arg(long)]
        json: bool,
    },
    /// Where a run's time goes: each job's queue, setup and test time, the jobs the run waited on,
    /// and shards of one job that finished far apart, with what an even split would save. Without
    /// --run, the slowest successful pull request runs of the period.
    Times {
        /// A GitHub Actions run id.
        #[arg(long = "run", id = "times_run")]
        run: Option<u64>,
        /// The period, in days back from now.
        #[arg(long, default_value_t = 14)]
        days: u64,
        #[arg(long)]
        json: bool,
    },
    /// For a GitHub Actions job of a pull request: whether a trusted, passing verified result
    /// (`gm verify --record --publish`) covers this job for exactly the tree CI checked out. Sets
    /// the step outputs `verified` (true or false) and `reason`, so later steps can be skipped
    /// with `if: steps.<id>.outputs.verified != 'true'`. Trusts only hubs whose keys are in
    /// .gittem/verified-keys on the base branch. Never fails the job.
    Verified {
        /// The job's key in the workflow: `${{ github.job }}`.
        #[arg(long = "job", id = "verified_job")]
        job: String,
        /// The job's matrix values: `${{ toJSON(matrix) }}`.
        #[arg(long)]
        matrix: Option<String>,
        /// The workflow file (default: from GITHUB_WORKFLOW_REF).
        #[arg(long)]
        workflow: Option<String>,
        /// The commit verified (default: the pull request's head).
        #[arg(long)]
        commit: Option<String>,
        /// The commit to read the trusted keys from (default: the base the merge was made on).
        #[arg(long = "base", id = "verified_base")]
        base: Option<String>,
        #[arg(long, default_value = "origin")]
        remote: String,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Tests that failed and then passed on a re-run of the same commit in CI: flaky, not fixed.
    /// Read from the failed attempts' logs.
    Flaky {
        /// The period, in days back from now.
        #[arg(long, default_value_t = 30)]
        days: u64,
        #[arg(long)]
        json: bool,
    },
    /// In a CI job whose tests failed: exit 0 when every test the log says failed is quarantined in
    /// .gittem/quarantine.yaml on the base commit (a push: this commit), else 1. Quarantined
    /// tests still run; their failures don't block.
    Quarantined {
        /// The test run's output (`-` for stdin).
        #[arg(long)]
        log: std::path::PathBuf,
        /// The commit to read the list from (default: the base of the pull request).
        #[arg(long, id = "quarantined_base")]
        base: Option<String>,
    },
    /// Tests on the CI flaky list that aren't quarantined yet, as entries for
    /// .gittem/quarantine.yaml, each with an owner from CODEOWNERS or the test's history.
    Quarantine {
        /// Add them to the working copy's file instead of printing them.
        #[arg(long)]
        write: bool,
        /// The period the flaky list covers, in days back from now.
        #[arg(long, default_value_t = 30)]
        days: u64,
        /// Only tests that failed and then passed on a re-run at least this many times.
        #[arg(long, default_value_t = 2)]
        min: u64,
    },
    /// Escapes: failures CI found on the default branch that the merged pull request's own checks
    /// didn't, and why (the workflow or job didn't run on it, the base moved before the merge, it
    /// merged red, or it passed on the PR). Names a gittem verified result for the PR when there is
    /// one.
    Escapes {
        /// The period, in days back from now.
        #[arg(long, default_value_t = 14)]
        days: u64,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum Cmd {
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
    /// Bring an existing repository into gittem: report what it has (languages, tests, CI, agent
    /// rules, services, its GitHub origin), write .gittem/project.yaml and add it to the hub.
    /// Existing files are never changed.
    Onboard {
        #[arg(default_value = ".")]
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
    /// Run a hub: web GUI, API, code index, and the node coordinator.
    Hub {
        /// Address to listen on. Use 0.0.0.0:7420 to let other machines join.
        #[arg(long, default_value = "127.0.0.1:7420")]
        listen: SocketAddr,
        /// Repository to index and to sync to nodes.
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Access token (default: GITTEM_TOKEN or ~/.gittem/hub.token, created if missing).
        #[arg(long)]
        token: Option<String>,
        /// Display name of the hub.
        #[arg(long, default_value = "personal hub")]
        name: String,
        /// Also listen here for teammates' hubs (only signed team routes), e.g. your tailnet
        /// address 100.x.y.z:7421 or 0.0.0.0:7421 on a trusted LAN.
        #[arg(long)]
        team_listen: Option<SocketAddr>,
        /// The URL teammates use to reach the team listener, if not http://<team-listen>.
        #[arg(long)]
        team_url: Option<String>,
    },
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
    },
    /// Wait until something happens to a pull request or branch, then exit: merged, closed, CI
    /// failed or passed, reviewed, a new likely conflict. Run it as a background command and an
    /// agent is resumed when it exits. Exit 0 on the event, 2 when CI failed, changes were
    /// requested or a conflict appeared, 124 on --timeout.
    Wait {
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: String,
        /// Pull request number.
        #[arg(long)]
        pr: Option<u64>,
        /// Branch (default: the one checked out here, when no --pr).
        #[arg(long)]
        branch: Option<String>,
        /// What to wait for: merged, closed, ci, ci_failed, ci_passed, review, approved,
        /// changes_requested, conflict, base_moved, any. Comma-separated.
        #[arg(long, default_value = "merged,closed,ci,review,conflict")]
        until: String,
        #[arg(long)]
        project: Option<String>,
        /// Give up after this many seconds (default: wait until it happens).
        #[arg(long)]
        timeout: Option<u64>,
        /// Print the event as JSON.
        #[arg(long)]
        json: bool,
    },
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
    /// Run what CI would run for this change, here, before the push: the jobs a pull request
    /// would start, with lint and type checks as CI writes them and test steps narrowed to the
    /// tests the change reaches. Setup and CI-only steps are left out, each with its reason.
    /// Exits 1 when a step fails.
    Verify {
        #[arg(long, default_value = ".")]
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
    /// How far this branch is behind its base (the important branch it started from, which the
    /// hub keeps fetched), the files changed on both sides, and whether to rebase now. Lists the
    /// important branches too: the default branch, develop, dev and staging, or `branches:
    /// keep_current:` in .gittem/project.yaml.
    Base {
        /// Measure against this ref instead.
        base: Option<String>,
        /// Fetch the important branches first, and fast-forward local copies that are checked
        /// out nowhere (what the hub does every few minutes).
        #[arg(long)]
        refresh: bool,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// The signed result of `gm verify --record` for a commit, and whether its signature checks out.
    Verified {
        /// The commit (default: HEAD).
        #[arg(default_value = "HEAD")]
        rev: String,
        /// Print this hub's public key as a line for `.gittem/verified-keys`, which CI reads to
        /// trust its results (`gm ci verified`).
        #[arg(long)]
        key: bool,
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Verify the enforced rules in .gittem/checks.yaml. Exits 1 on failing `error` checks,
    /// 2 on an invalid checks file. By default only files changed vs the base are checked.
    Check {
        /// Repository to check.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Base revision for the change (default: `base:` in the file, else main/master, else HEAD).
        #[arg(long)]
        base: Option<String>,
        /// Check the whole tree instead of only the change.
        #[arg(long)]
        all: bool,
        /// Check one commit message against the `commit_message` checks instead: the
        /// `commit-msg` git hook runs `gm check --message-file "$1"`.
        #[arg(long, value_name = "FILE", conflicts_with = "all")]
        message_file: Option<PathBuf>,
        /// Print the report as JSON.
        #[arg(long)]
        json: bool,
    },
    /// The project's tools, per language: type checker, linter, formatter, tests, coverage. From
    /// `tools:` in .gittem/project.yaml, else what the repository uses, else gittem's defaults.
    Tools {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Type-check and lint the change with the project's own tools, and show only the problems it
    /// introduced (vs the base commit, checked the same way and cached). Exits 1 when it added errors.
    Diag {
        #[arg(long, default_value = ".")]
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
    /// Set up a repository for work, with agents, in one step: start (or find) the hub, add the
    /// project, record its toolchain in .gittem/project.yaml, install its dependencies, give
    /// agents gittem's tools (.mcp.json), and warm up the checkers. Safe to run again.
    Up {
        #[arg(default_value = ".")]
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
    /// Secrets for this project: synced from the team's secret manager (AWS Secrets Manager) into
    /// an encrypted store on this machine and given to commands by `gm run`, so no .env files
    /// hold them. Agents get them only as the reviewed .gittem/secrets.yaml allows.
    Secrets {
        #[command(subcommand)]
        cmd: secrets::Cmd,
        #[arg(long, default_value = ".", global = true)]
        repo: PathBuf,
    },
    /// A semantic changelog: what a change does to the public surface (from the code, not commit
    /// messages), entries in .gittem/changes/, a check for CI, and releases with semantic versions.
    Changelog {
        #[command(subcommand)]
        cmd: Option<changelog::Cmd>,
        #[arg(long, default_value = ".", global = true)]
        repo: PathBuf,
    },
    /// Architecture docs checked against the code: references to files, functions and commands
    /// that don't exist, references a change breaks (renames fixed), and units no doc names.
    Docs {
        #[command(subcommand)]
        cmd: Option<docs::Cmd>,
        #[arg(long, default_value = ".", global = true)]
        repo: PathBuf,
    },
    /// Notes anchored anywhere in the code: the repository, a folder, a file, a function, or a
    /// block inside one. They follow the code when it moves and ask for a look when it changes.
    Notes {
        #[command(subcommand)]
        cmd: notes::Cmd,
        #[arg(long, default_value = ".", global = true)]
        repo: PathBuf,
    },
    /// Make, set up, remove and restore worktrees: ready to work in in about a second, with
    /// packages installed and services on their own ports.
    #[command(alias = "wt")]
    Worktree {
        #[command(subcommand)]
        cmd: worktree::cli::Cmd,
    },
    /// Local services from .gittem/services.yaml (an API, a web app, a worker): start, stop,
    /// follow logs. The hub runs them, each with its secrets stage. `gm services` lists them.
    Services {
        #[command(subcommand)]
        cmd: Option<services_cli::Cmd>,
        #[arg(long, global = true, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, global = true, env = "GITTEM_TOKEN")]
        token: Option<String>,
    },
    /// Run a command with the project's secrets in its environment (the stage's set, or an app's
    /// set inside that app's folder). For agents: only what the reviewed policy allows, with
    /// secret values replaced by [secret:NAME] in the output. E.g. gm run -- make dev
    Run {
        /// Stage (default: the policy's default_stage).
        #[arg(long)]
        stage: Option<String>,
        /// Replace secret values in the output (always on for agents).
        #[arg(long)]
        redact: bool,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
    /// Test coverage with the project's own tools, kept per commit. With --affected: run the tests
    /// the change affects and show which changed lines no test runs. Without: the whole suite,
    /// added to the history (--history shows it).
    Coverage {
        #[arg(long, default_value = ".")]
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
    /// Run the tests a change affects: the change vs the base (working tree included) is traced
    /// through the code index to the tests that use it. Dependency or root test-config changes
    /// run the full suite. Exits with the tests' exit code; 0 when nothing is affected.
    Test {
        /// Select only the affected tests (the only mode today; a full run is your own command).
        #[arg(long)]
        affected: bool,
        /// Repository to test.
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Base revision (default: main/master merge-base).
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
        /// How far to follow dependents.
        #[arg(long, default_value_t = 2)]
        depth: usize,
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
    /// Dependencies: every package the lockfiles pin, with licenses, the license check against
    /// the project license and `.gittem/licenses.yaml`, and (online) release dates, latest
    /// versions and known vulnerabilities. Only public-registry packages are looked up.
    Deps {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Don't look anything up online.
        #[arg(long)]
        offline: bool,
        /// Exit 1 on license errors (and with --fail-on, on vulnerabilities): for CI.
        #[arg(long)]
        check: bool,
        /// With --check: also fail on vulnerabilities of this severity or worse (critical, high, moderate, low).
        #[arg(long)]
        fail_on: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Write a software bill of materials for the repository's dependencies.
    Sbom {
        #[arg(long, default_value = ".")]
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
    /// The project's design system: tokens, components and variants. Writes a DESIGN.md for agents
    /// and serves a live component gallery.
    Design {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
        /// Write DESIGN.md (agent guidance) into the repo and print checks that enforce it.
        #[arg(long)]
        write: bool,
        /// Serve the live component gallery of this app folder (e.g. web) with the app's own Vite.
        #[arg(long)]
        preview: Option<String>,
        #[arg(long, default_value_t = 7430)]
        port: u16,
        #[arg(long)]
        json: bool,
    },
    /// Your team: teammates' hubs, what they are working on, invites.
    Team {
        #[command(subcommand)]
        cmd: TeamCmd,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
    /// Messages from teammates and their agents for you (or for the branch checked out here).
    /// With --pending it prints only unread ones to stderr and exits 2 when there are any, for
    /// agent hooks (a Claude Code Stop hook then shows them to the agent).
    Inbox {
        #[arg(long)]
        pending: bool,
        /// Mark them read.
        #[arg(long)]
        ack: bool,
        /// Every team message, not just ones for you.
        #[arg(long)]
        all: bool,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: Option<String>,
    },
    /// The shared cache: reuse build outputs from your earlier runs or a teammate's.
    Cache {
        #[command(subcommand)]
        cmd: CacheCmd,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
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
    /// Find the code for a question or an issue: files ranked by their text, by what the question
    /// names (paths, modules, `Class.method`, identifiers) and by the dependency graph, each with
    /// its best-matching symbols and why it's there. E.g. gm explore "bulk_create ignores batch_size"
    Explore {
        /// The question or issue text; `-` reads it from stdin.
        text: String,
        /// The repository.
        #[arg(long, default_value = ".")]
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
    /// Index a repository locally and print a summary.
    Index {
        #[arg(default_value = ".")]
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

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    // MCP speaks JSON-RPC on stdout, so logs go to stderr. Commands that print an answer and
    // exit keep to warnings, so the answer isn't buried.
    let level =
        if matches!(cli.cmd, Cmd::Notes { .. } | Cmd::Explore { .. } | Cmd::Context { .. }) { "warn" } else { "info" };
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| level.into()))
        .init();
    match cli.cmd {
        Cmd::Init { path, name, hub, token, no_hub, json } => {
            let (created, report) = onboard::init(&path, name, &onboard::hub_target(hub, token, no_hub)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", onboard::render(&report, Some(created)));
            }
            Ok(())
        }
        Cmd::Onboard { path, name, hub, token, no_hub, dry_run, json } => {
            let report = onboard::onboard(&path, name, dry_run, &onboard::hub_target(hub, token, no_hub)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", onboard::render(&report, None));
            }
            Ok(())
        }
        Cmd::Hub { listen, repo, token, name, team_listen, team_url } => {
            hub::run(hub::HubArgs { listen, repo, token, name, team_listen, team_url }).await
        }
        Cmd::Node { hub, token, name, kind, workdir, labels } => {
            node::run(node::NodeArgs { hub, token, name, kind, workdir, labels }).await
        }
        Cmd::Tool { name, args, hub, token } => {
            let Some(name) = name else {
                print!("{}", mcp_cli::listing(&mcp::tool_names()));
                return Ok(());
            };
            let token = match token {
                Some(t) => t,
                None => std::fs::read_to_string(crate::sysdetect::gittem_dir().join("hub.token"))
                    .map(|t| t.trim().to_string())
                    .map_err(|_| anyhow::anyhow!("no hub token: run `gm up` (or pass --token / GITTEM_TOKEN)"))?,
            };
            match mcp::run_tool(hub, token, &name, mcp_cli::parse_args(&args)?).await? {
                serde_json::Value::String(t) => println!("{t}"),
                v => println!("{}", serde_json::to_string_pretty(&v)?),
            }
            Ok(())
        }
        Cmd::Mcp { hub, token, tools } => {
            let token = match token {
                Some(t) => t,
                None => std::fs::read_to_string(crate::sysdetect::gittem_dir().join("hub.token"))
                    .map(|t| t.trim().to_string())
                    .map_err(|_| anyhow::anyhow!("no hub token: run `gm up` (or pass --token / GITTEM_TOKEN)"))?,
            };
            mcp::run(mcp::McpArgs { hub, token, tools }).await
        }
        Cmd::Ci { what, hub, token, run, pr, branch, project } => {
            let token = token
                .or_else(|| {
                    std::fs::read_to_string(sysdetect::gittem_dir().join("hub.token"))
                        .ok()
                        .map(|t| t.trim().to_string())
                })
                .unwrap_or_default();
            match what {
                Some(CiWhat::Report { days, json }) => {
                    std::process::exit(mcp::ci_report_cli(&hub, &token, "report", project, days, json).await?)
                }
                Some(CiWhat::Verified { job, matrix, workflow, commit, base, remote, repo }) => {
                    let o = verified::CiCheck {
                        job,
                        matrix: matrix
                            .as_deref()
                            .and_then(|m| serde_json::from_str(m).ok())
                            .map(|v| verified::strmap(&v))
                            .unwrap_or_default(),
                        workflow,
                        commit,
                        base,
                        remote,
                    };
                    let (ok, why) = verified::ci_check(&repo, &o);
                    let line = why.replace(['\n', '\r'], " ");
                    if let Ok(p) = std::env::var("GITHUB_OUTPUT") {
                        use std::io::Write;
                        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(p) {
                            let _ = writeln!(f, "verified={ok}\nreason={line}");
                        }
                    }
                    if let Ok(p) = std::env::var("GITHUB_STEP_SUMMARY") {
                        use std::io::Write;
                        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(p) {
                            let _ = writeln!(
                                f,
                                "{} **gittem**: {}\n",
                                if ok { "✅ Skipped, verified." } else { "Runs as usual." },
                                line
                            );
                        }
                    }
                    println!("{}: {line}", if ok { "verified, skipping" } else { "not verified, running" });
                    Ok(())
                }
                Some(CiWhat::Flaky { days, json }) => {
                    std::process::exit(mcp::ci_report_cli(&hub, &token, "flaky", project, days, json).await?)
                }
                Some(CiWhat::Quarantined { log, base }) => {
                    let root = std::env::current_dir()?;
                    let (ok, why) = quarantine::ci_quarantined(&root, &log, base);
                    if let Ok(p) = std::env::var("GITHUB_STEP_SUMMARY") {
                        use std::io::Write;
                        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(p) {
                            let _ = writeln!(
                                f,
                                "{} **gittem**: {}\n",
                                if ok { "⚠️ Passed with quarantined failures." } else { "❌" },
                                why.replace('\n', " ")
                            );
                        }
                    }
                    println!("{why}");
                    std::process::exit(if ok { 0 } else { 1 });
                }
                Some(CiWhat::Quarantine { write, days, min }) => std::process::exit(
                    quarantine::propose_cli(&hub, &token, &std::env::current_dir()?, days, min, write).await?,
                ),
                Some(CiWhat::Escapes { days, json }) => {
                    std::process::exit(mcp::ci_report_cli(&hub, &token, "escapes", project, days, json).await?)
                }
                Some(CiWhat::Times { run, days, json }) => std::process::exit(
                    mcp::ci_report_cli(
                        &hub,
                        &token,
                        &match run {
                            Some(r) => format!("times?run={r}&"),
                            None => "times?".into(),
                        },
                        project,
                        days,
                        json,
                    )
                    .await?,
                ),
                None => std::process::exit(mcp::ci_cli(&hub, &token, run, pr, branch, project).await?),
            }
        }
        Cmd::Wait { hub, token, pr, branch, until, project, timeout, json } => {
            let code = mcp::wait(&hub, &token, pr, branch, &until, project, timeout, json).await?;
            std::process::exit(code);
        }
        Cmd::Verify {
            repo,
            base,
            plan,
            all,
            setup,
            only,
            job,
            fail_fast,
            timeout,
            record,
            publish,
            logs,
            since,
            hub,
            token,
            json,
        } => {
            let root = repo.canonicalize()?;
            if record {
                let token = token
                    .or_else(|| {
                        std::fs::read_to_string(sysdetect::gittem_dir().join("hub.token"))
                            .ok()
                            .map(|t| t.trim().to_string())
                    })
                    .unwrap_or_default();
                let req = serde_json::json!({ "cwd": root, "base": base, "all": all, "job": job, "timeout": timeout, "publish": publish });
                std::process::exit(mcp::verify_record_cli(&hub, &token, req, json).await?);
            }
            let since = match since.as_deref() {
                None => None,
                Some("auto") => verified::nearest(&root).map(|r| verified::since_of(&r)),
                Some(rev) => {
                    let (commit, _) =
                        verified::resolve(&root, rev).ok_or_else(|| anyhow::anyhow!("no commit {rev}"))?;
                    let r = verified::load(&commit).filter(|r| r.ok && verified::valid(r)).ok_or_else(|| {
                        anyhow::anyhow!("{} has no passing verified result (gm verify --record)", &commit[..12])
                    })?;
                    Some(verified::since_of(&r))
                }
            };
            let opts = verify::Options { base, all, setup, only, job, since };
            let p = verify::plan(&root, &opts)?;
            if plan {
                if json {
                    println!("{}", serde_json::to_string_pretty(&p)?);
                } else {
                    print!("{}", verify::render_plan(&p));
                }
                return Ok(());
            }
            if !json {
                print!("{}", verify::render_header(&p));
            }
            let mut job = String::new();
            let out =
                verify::run(&root, p, std::time::Duration::from_secs(timeout), fail_fast, logs.as_deref(), |s, r| {
                    if json {
                        return;
                    }
                    let j = format!("{} · {}", s.workflow, s.job);
                    if j != job {
                        println!("\n{j}");
                        job = j;
                    }
                    print!("{}", verify::render_ran(s, r));
                    use std::io::Write;
                    let _ = std::io::stdout().flush();
                });
            if json {
                println!("{}", serde_json::to_string_pretty(&out)?);
            } else {
                print!("{}", verify::render_end(&out));
            }
            std::process::exit(if out.ok { 0 } else { 1 });
        }
        Cmd::Verified { key: true, .. } => {
            let Some((id, user)) = hub::team::my_id() else {
                eprintln!("gm verified: this machine's hub has no key yet: start it once (gm hub)");
                std::process::exit(2);
            };
            println!("{id}  {user}@{}", sysdetect::host_name());
            Ok(())
        }
        Cmd::Base { base, refresh, repo, json } => {
            let s = branches::settings(&repo);
            let kept = branches::refresh(&repo, &s, refresh);
            let b = branches::behind(&repo, &s, base.as_deref());
            if json {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "branch": b, "important": kept }))?);
                return Ok(());
            }
            match &b {
                Some(b) if b.rebase => println!("{}", branches::advice(b)),
                Some(b) if b.behind > 0 => {
                    println!("{}. Not far enough to rebase yet.", branches::advice(b).trim_end_matches('.'))
                }
                Some(b) => println!(
                    "Up to date with `{}`{}.",
                    b.base,
                    if b.ahead > 0 { format!(", {} ahead", b.ahead) } else { String::new() }
                ),
                None => println!("No base found: this checkout has no commits, or none of the important branches."),
            }
            if let Some(e) = &kept.error {
                println!("{}: {e}", if refresh { "fetch" } else { "important branches" });
            }
            for k in &kept.branches {
                let behind = if k.behind > 0 { format!(", {} behind", k.behind) } else { String::new() };
                println!(
                    "  {}: {}{behind}{}",
                    k.branch,
                    k.state,
                    k.note.as_deref().map(|n| format!(" ({n})")).unwrap_or_default()
                );
            }
            Ok(())
        }
        Cmd::Verified { rev, repo, hub, token, json, .. } => {
            let token = token
                .or_else(|| {
                    std::fs::read_to_string(sysdetect::gittem_dir().join("hub.token"))
                        .ok()
                        .map(|t| t.trim().to_string())
                })
                .unwrap_or_default();
            let root = repo.canonicalize()?;
            std::process::exit(mcp::verified_cli(&hub, &token, &root, &rev, json).await?);
        }
        Cmd::Check { repo, base, all, message_file: Some(file), json } => {
            let _ = (base, all);
            let text = if file.as_os_str() == "-" {
                std::io::read_to_string(std::io::stdin())?
            } else {
                std::fs::read_to_string(&file).map_err(|e| anyhow::anyhow!("reading {}: {e}", file.display()))?
            };
            let cfg = checks::load(&repo);
            let problems = checks::check_message(&cfg, &text);
            let failed = problems.iter().any(|(_, sev, _)| sev == "error");
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "ok": !failed, "problems": problems.iter().map(|(id, sev, p)| serde_json::json!({ "check": id, "severity": sev, "problem": p })).collect::<Vec<_>>() })
                    )?
                );
            } else if !problems.is_empty() {
                let header = commits::clean(&text).lines().next().unwrap_or("").to_string();
                eprintln!("gm check: the commit message `{header}` doesn't follow the project's rules:");
                for (id, sev, p) in &problems {
                    eprintln!("  {}  {id}: {p}", if sev == "error" { "FAIL" } else { "warn" });
                }
                eprintln!(
                    "  Format: type(scope): description, e.g. `feat(cli): add gm base`. See https://www.conventionalcommits.org/en/v1.0.0/"
                );
            }
            std::process::exit(if failed { 1 } else { 0 });
        }
        Cmd::Check { repo, base, all, message_file: None, json } => {
            let mode = if all { checks::Mode::Tree } else { checks::Mode::Change };
            let report = checks::run(&repo, mode, base.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", checks::render(&report));
            }
            let code = if !report.parse_errors.is_empty() {
                2
            } else if report.ok {
                0
            } else {
                1
            };
            std::process::exit(code);
        }
        Cmd::Tools { repo, json } => {
            let root = repo.canonicalize()?;
            let tc = crate::toolchain::resolve(&root, &languages_of(&root));
            if json {
                println!("{}", serde_json::to_string_pretty(&tc)?);
            } else {
                for t in &tc.tools {
                    let units = t
                        .units
                        .iter()
                        .map(|u| if u.is_empty() { "." } else { u.as_str() })
                        .collect::<Vec<_>>()
                        .join(", ");
                    let units = if units.len() > 60 { format!("{} folders", t.units.len()) } else { units };
                    println!(
                        "{:<11} {:<10} {:<13} {:<10} {:<24} {}",
                        t.lang,
                        t.job,
                        t.tool,
                        t.source,
                        units,
                        match &t.path {
                            Some(_) => "ok".to_string(),
                            None => format!("missing: {}", t.install),
                        }
                    );
                }
            }
            Ok(())
        }
        Cmd::Diag { repo, base, jobs, json } => {
            let root = repo.canonicalize()?;
            let tc = crate::toolchain::resolve(&root, &languages_of(&root));
            let jobs: Vec<&str> = jobs.split(',').map(str::trim).collect();
            let r = crate::diagnostics::check(&root, &tc, base.as_deref(), &jobs)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                for run in &r.runs {
                    println!(
                        "{} {} in {}: {} ({} ms){}",
                        run.job,
                        run.tool,
                        if run.unit.is_empty() { "." } else { &run.unit },
                        run.status,
                        run.ms,
                        run.detail
                            .as_deref()
                            .map(|d| format!("\n    {}", d.replace('\n', "\n    ")))
                            .unwrap_or_default()
                    );
                }
                for d in &r.new {
                    println!("{}:{}:{}: {} {} {} [{}]", d.path, d.line, d.col, d.severity, d.tool, d.message, d.code);
                }
                let errors = r.new.iter().filter(|d| d.severity == "error").count();
                println!(
                    "{} new problems ({errors} errors){}; {} ms",
                    r.new.len(),
                    if r.base.is_some() { format!(", {} already in the base", r.existing) } else { String::new() },
                    r.ms
                );
            }
            if r.new.iter().any(|d| d.severity == "error") {
                std::process::exit(1);
            }
            Ok(())
        }
        Cmd::Secrets { cmd, repo } => {
            let root = up::git_root(&repo).unwrap_or(repo);
            std::process::exit(secrets::cli(&root, cmd).await?);
        }
        Cmd::Changelog { cmd, repo } => std::process::exit(changelog::run(&repo, cmd)?),
        Cmd::Docs { cmd, repo } => std::process::exit(docs::run(&repo, cmd)?),
        Cmd::Notes { cmd, repo } => std::process::exit(notes::run(&repo, cmd)?),
        Cmd::Worktree { cmd } => std::process::exit(worktree::cli::run(cmd).await?),
        Cmd::Services { cmd, hub, token } => std::process::exit(services_cli::run(hub, token, cmd).await?),
        Cmd::Run { stage, redact, command } => {
            let cwd = std::env::current_dir()?;
            let root = up::git_root(&cwd).unwrap_or(cwd);
            std::process::exit(secrets::run(&root, stage, redact, &command)?);
        }
        Cmd::Up { path, hub, yes, no_install } => up::run(up::UpArgs { path, hub, yes, no_install }).await,
        Cmd::Coverage { repo, affected, base, history, json } => {
            let root = repo.canonicalize()?;
            if history {
                let h = crate::coverage::history(&root);
                if json {
                    println!("{}", serde_json::to_string_pretty(&h)?);
                } else if h.is_empty() {
                    println!("No coverage kept yet: run `gm coverage`.");
                } else {
                    let mut prev: Option<f64> = None;
                    for p in &h {
                        let d = prev.map(|x| format!("{:+.1}", p.pct - x)).unwrap_or_default();
                        println!(
                            "{}  {}  {:<8} {:>6.1}% {:>6}  {} of {} lines{}",
                            crate::sysdetect::fmt_ms_date(p.at),
                            p.commit.get(..9).unwrap_or(""),
                            p.scope,
                            p.pct,
                            d,
                            p.covered,
                            p.lines,
                            if p.dirty { " (uncommitted changes)" } else { "" }
                        );
                        if p.scope == "full" {
                            prev = Some(p.pct);
                        }
                    }
                }
                return Ok(());
            }
            let tc = crate::toolchain::resolve(&root, &languages_of(&root));
            let (tests, base_commit) = if affected {
                let idx = index::CodeIndex::build(&root)?;
                let req = impact::Request {
                    base: base.as_deref(),
                    configured_base: None,
                    rev: None,
                    depth: 3,
                    sources_only: false,
                    mentions: true,
                    exact_base: false,
                };
                let report = impact::analyze(&root, &idx, &req)?;
                let run = crate::coverage::tests_for_patch(&root, &idx, &report);
                let sel = report.selection(&report.runnable_tests(&root));
                if sel.full_suite.is_some() {
                    (None, Some(crate::diagnostics::merge_base(&root, base.as_deref())?))
                } else {
                    if run.is_empty() {
                        println!("No tests are affected by this change, so none of its lines are run by tests.");
                    }
                    (Some(run), Some(crate::diagnostics::merge_base(&root, base.as_deref())?))
                }
            } else {
                (None, None)
            };
            if tests.as_ref().is_some_and(|t| t.is_empty()) {
                return Ok(());
            }
            let r = crate::coverage::run(&root, &tc, tests.as_deref());
            if !r.files.is_empty() {
                crate::coverage::store(&root, &r)?;
            }
            let patch = base_commit.as_deref().map(|b| crate::coverage::patch(&root, b, &r));
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "run": { "commit": r.commit, "scope": r.scope, "pct": r.pct(), "lines": r.lines, "covered": r.covered, "runs": r.runs, "ms": r.ms }, "patch": patch })
                    )?
                );
                return Ok(());
            }
            for t in &r.runs {
                println!(
                    "{} in {}: {} ({} ms{}){}",
                    t.tool,
                    if t.unit.is_empty() { "." } else { &t.unit },
                    t.status,
                    t.ms,
                    t.exit.map(|c| format!(", exit {c}")).unwrap_or_default(),
                    t.detail.as_deref().map(|d| format!("\n    {}", d.replace('\n', "\n    "))).unwrap_or_default()
                );
            }
            println!("{:.1}% of {} lines in {} files run by these tests", r.pct(), r.lines, r.files.len());
            if let Some(p) = patch {
                let pct = if p.lines == 0 { 100.0 } else { 100.0 * p.covered as f64 / p.lines as f64 };
                println!("\nYour change: {} of {} changed code lines run by tests ({pct:.0}%)", p.covered, p.lines);
                for (f, rs) in &p.uncovered {
                    println!(
                        "  not run: {f}:{}",
                        rs.iter()
                            .map(|(a, b)| if a == b { a.to_string() } else { format!("{a}-{b}") })
                            .collect::<Vec<_>>()
                            .join(",")
                    );
                }
                for f in &p.not_measured {
                    println!("  no test loads {f}");
                }
                for d in p.files.iter().filter(|d| d.before.is_some()) {
                    println!("  {}: {:.1}% → {:.1}%", d.path, d.before.unwrap_or(0.0), d.now);
                }
            } else if let Some(prev) = crate::coverage::history(&root).iter().rev().filter(|p| p.scope == "full").nth(1)
            {
                println!(
                    "previous full run ({}): {:.1}% → now {:.1}% ({:+.1})",
                    prev.commit.get(..9).unwrap_or(""),
                    prev.pct,
                    r.pct(),
                    r.pct() - prev.pct
                );
            }
            Ok(())
        }
        Cmd::Test { affected, repo, base, rev, cmd, depth, plan, json, flaky } => {
            if flaky {
                let root = up::git_root(&repo).unwrap_or(repo.clone());
                let f = testruns::flaky(&root);
                if json {
                    println!("{}", serde_json::to_string_pretty(&f)?);
                } else if f.is_empty() {
                    println!("No flaky tests seen: none has failed and passed on the same code.");
                } else {
                    for x in &f {
                        println!("{}", x.describe());
                    }
                }
                return Ok(());
            }
            if !affected {
                anyhow::bail!("only `gm test --affected` is supported: run your full suite with its own command");
            }
            std::process::exit(affected_tests(
                &repo,
                base.as_deref(),
                rev.as_deref(),
                cmd.as_deref(),
                depth,
                plan,
                json,
            )?);
        }
        Cmd::Deps { repo, offline, check, fail_on, json } => {
            let mut inv = deps::inventory(&repo, None)?;
            if !offline {
                deps::enrich(&mut inv, &repo).await?;
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&inv)?);
            } else {
                print!("{}", render_deps(&inv));
            }
            let rank = |s: &str| ["critical", "high", "moderate", "low"].iter().position(|x| *x == s).unwrap_or(9);
            let vuln_fail = fail_on.as_deref().is_some_and(|f| {
                inv.components
                    .iter()
                    .flat_map(|c| &c.vulns)
                    .any(|v| rank(v.severity.as_deref().unwrap_or("")) <= rank(f))
            });
            if check && (inv.summary.license_errors > 0 || vuln_fail) {
                std::process::exit(1);
            }
            Ok(())
        }
        Cmd::Sbom { repo, format, out, offline } => {
            let mut inv = deps::inventory(&repo, None)?;
            if !offline {
                deps::enrich(&mut inv, &repo).await?;
            }
            let name = std::fs::canonicalize(&repo)?
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "project".into());
            let doc = match format.as_str() {
                "cyclonedx" | "cdx" => deps::cyclonedx(&inv, &name),
                "spdx" => deps::spdx(&inv, &name),
                f => anyhow::bail!("unknown format `{f}`: use cyclonedx or spdx"),
            };
            let text = serde_json::to_string_pretty(&doc)?;
            match out {
                Some(p) => {
                    std::fs::write(&p, text)?;
                    eprintln!("wrote {} ({} components)", p.display(), inv.components.len());
                }
                None => println!("{text}"),
            }
            Ok(())
        }
        Cmd::Design { repo, write, preview, port, json } => {
            let ds = design::detect(&repo);
            if let Some(app) = preview {
                let a = ds.apps.iter().find(|a| a.root == app.trim_matches('/')).ok_or_else(|| {
                    anyhow::anyhow!(
                        "no UI app at `{app}` (found: {})",
                        ds.apps.iter().map(|a| a.root.as_str()).collect::<Vec<_>>().join(", ")
                    )
                })?;
                let dir = repo.join(&a.root);
                let harness = design::write_harness(&dir, a, port)?;
                eprintln!("gallery of {} components: http://127.0.0.1:{port}/  (Ctrl-C to stop)", a.components.len());
                let mut child = design::spawn_preview(&dir, &harness)?;
                child.wait().await?;
                return Ok(());
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&ds)?);
                return Ok(());
            }
            for a in &ds.apps {
                let prim = a.components.iter().filter(|c| c.kind == "primitive").count();
                println!(
                    "{:<20} {} + {}  {} primitives, {} shared components, {} tokens ({} colors){}",
                    if a.root.is_empty() { "." } else { &a.root },
                    a.framework,
                    a.bundler,
                    prim,
                    a.components.len() - prim,
                    a.tokens.len(),
                    a.tokens.iter().filter(|t| t.kind == "color").count(),
                    if a.shadcn.is_some() { "  shadcn/ui" } else { "" }
                );
            }
            if ds.apps.is_empty() {
                println!("no UI apps found (React, Vue, Svelte or Solid with a package.json)");
            }
            if !ds.guidance.is_empty() {
                println!("guidance: {}", ds.guidance.join(", "));
            }
            if write {
                let path = repo.join("DESIGN.md");
                if path.exists() && !std::fs::read_to_string(&path)?.contains("Generated by gittem") {
                    anyhow::bail!("DESIGN.md exists and wasn't generated by gittem: not overwriting it");
                }
                std::fs::write(&path, design::guide(&ds))?;
                eprintln!("wrote {}", path.display());
                let checks = design::suggested_checks(&ds);
                if !checks.is_empty() {
                    println!("\n# Add to .gittem/checks.yaml under `checks:` to enforce it:\n{checks}");
                }
            }
            eprintln!("({} ms)", ds.duration_ms);
            Ok(())
        }
        Cmd::Team { cmd, hub, token } => {
            let h = team_cli::Hub::new(hub, token)?;
            match cmd {
                TeamCmd::Status => team_cli::status(&h).await?,
                TeamCmd::Invite => team_cli::invite(&h).await?,
                TeamCmd::Join { invite } => team_cli::join(&h, &invite).await?,
                TeamCmd::Trust { user, off } => team_cli::trust(&h, &user, !off).await?,
            }
            Ok(())
        }
        Cmd::Context { cmd, hub, token } => {
            let code = context_cli::run(cmd, hub, token).await?;
            std::process::exit(code);
        }
        Cmd::Inbox { pending, ack, all, hub, token } => {
            let h = team_cli::Hub::new(hub, token)?;
            let code = team_cli::inbox(&h, pending, ack, all).await?;
            std::process::exit(code);
        }
        Cmd::Cache { cmd, hub, token } => {
            let h = team_cli::Hub::new(hub, token)?;
            match cmd {
                CacheCmd::Run { inputs, outputs, env, command } => {
                    let code = team_cli::run(&h, &inputs, &outputs, &env, &command.join(" ")).await?;
                    std::process::exit(code);
                }
                CacheCmd::Stats => team_cli::stats(&h).await?,
            }
            Ok(())
        }
        Cmd::Explore { text, repo, limit, budget, tests, json } => {
            let text = if text == "-" {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                s
            } else {
                text
            };
            let idx = index::CodeIndex::build(&repo)?;
            let r = idx.explore(&text, &index::ExploreOptions { limit, budget, tests });
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
                return Ok(());
            }
            for f in &r.files {
                println!("{:<7.3} {}", f.score, f.path);
                for s in f.symbols.iter().take(3) {
                    println!("          {}:{} {}", s.line, s.end_line, s.sig.as_deref().unwrap_or(&s.name));
                }
                if !f.why.is_empty() {
                    println!("          ({})", f.why.join("; "));
                }
            }
            if !r.code.is_empty() {
                println!("\n{}", r.code);
            }
            Ok(())
        }
        Cmd::Index { path, find, contracts, services } => {
            let idx = index::CodeIndex::build(&path)?;
            println!("{}", serde_json::to_string_pretty(&idx.summary())?);
            if contracts {
                println!("{}", serde_json::to_string_pretty(idx.contracts())?);
            }
            if services {
                println!("{}", serde_json::to_string_pretty(idx.topology())?);
            }
            if let Some(q) = find {
                for s in idx.search(&q, 10) {
                    println!("{:<10} {:<30} {}:{}", s.kind, s.name, s.path, s.line);
                }
            }
            Ok(())
        }
    }
}

fn affected_tests(
    repo: &std::path::Path,
    base: Option<&str>,
    rev: Option<&str>,
    cmd: Option<&str>,
    depth: usize,
    plan: bool,
    json: bool,
) -> anyhow::Result<i32> {
    let t0 = std::time::Instant::now();
    let idx = index::CodeIndex::build(repo)?;
    let index_ms = t0.elapsed().as_millis() as u64;
    let req = impact::Request {
        base,
        configured_base: None,
        rev,
        depth,
        sources_only: false,
        mentions: true,
        exact_base: false,
    };
    let report = impact::analyze(repo, &idx, &req)?;
    let run = report.runnable_tests(repo);
    let command = report.test_command(repo, cmd);
    let sel = report.selection(&run);
    if plan && json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "selection": sel, "index_ms": index_ms, "paths": run, "command": command, "changed": report.changed.iter().map(|c| &c.path).collect::<Vec<_>>(),
                "contract_links": report.contract_links, "commands": report.commands,
            }))?
        );
        return Ok(0);
    }
    let what = match (&sel.full_suite, command.is_some()) {
        (Some(why), _) => format!("full suite: {why}"),
        (None, true) => format!("{} of {} test files", sel.tests, sel.tests_total),
        (None, false) => format!("no tests affected by {} changed file(s)", sel.changed_files),
    };
    let what = if report.uncovered.is_empty() {
        what
    } else {
        format!(
            "{what}; {} changed file(s) in languages gittem doesn't index (e.g. {}) need their own suite",
            report.uncovered.len(),
            report.uncovered[0]
        )
    };
    eprintln!("gm test: {what} (index {index_ms} ms, analysis {} ms)", report.duration_ms);
    let Some(command) = command else { return Ok(0) };
    if plan {
        println!("{command}");
        return Ok(0);
    }
    eprintln!("gm test: {command}");
    // Shown as it runs, and kept (the last 4 MB) to record which tests failed and passed.
    let mut child = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("exec 2>&1\n{command}"))
        .current_dir(repo)
        .stdout(std::process::Stdio::piped())
        .spawn()?;
    let mut kept: Vec<u8> = Vec::new();
    if let Some(mut out) = child.stdout.take() {
        use std::io::{Read, Write};
        let mut buf = [0u8; 16384];
        let mut so = std::io::stdout();
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            let _ = so.write_all(&buf[..n]);
            let _ = so.flush();
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > 8 << 20 {
                kept.drain(..kept.len() - (4 << 20));
            }
        }
    }
    let status = child.wait()?;
    let code = status.code().unwrap_or(1);
    eprintln!("gm test: exit {code} after {:.1}s", t0.elapsed().as_secs_f64());
    let root = up::git_root(repo).unwrap_or(repo.to_path_buf());
    let r = testruns::record(&root, repo, &command, &String::from_utf8_lossy(&kept), "gm test");
    for f in &r.flaky_failed {
        eprintln!(
            "gm test: `{}` failed, but it's flaky: {}. Run it again before changing code for it.",
            f.id,
            f.counts()
        );
    }
    for f in &r.flaky_passed {
        eprintln!("gm test: `{}` passed, but it's flaky: {}.", f.id, f.counts());
    }
    Ok(code)
}

fn render_deps(inv: &deps::Inventory) -> String {
    use std::fmt::Write;
    let s = &inv.summary;
    let mut o = String::new();
    let _ = writeln!(
        o,
        "{} packages ({} direct, {} dev-only) from {} lockfile(s) in {} ms",
        s.total,
        s.direct,
        s.dev,
        inv.lockfiles.len(),
        inv.duration_ms
    );
    let _ = writeln!(
        o,
        "  by ecosystem: {}",
        s.by_ecosystem.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")
    );
    let _ = writeln!(
        o,
        "  licenses: {} of {} known; {}",
        s.license_known,
        s.total,
        s.by_license_class.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")
    );
    let _ = writeln!(
        o,
        "  project license: {} ({}), distribution: {}",
        inv.project.spdx.as_deref().unwrap_or("none declared"),
        inv.project.source.as_deref().unwrap_or("no LICENSE file"),
        inv.distribution
    );
    if inv.enrichment.status != "none" {
        let _ = writeln!(
            o,
            "  online ({} looked up in {} ms): {} vulnerable packages ({} advisories: {}), {} outdated, {} deprecated",
            inv.enrichment.looked_up,
            inv.enrichment.duration_ms,
            s.vulnerable,
            s.vulns,
            s.vulns_by_severity.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "),
            s.outdated,
            s.deprecated
        );
        for e in &inv.enrichment.errors {
            let _ = writeln!(o, "  ! {e}");
        }
    }
    if !inv.unsupported.is_empty() {
        let _ = writeln!(o, "  not read: {}", inv.unsupported.join(", "));
    }
    if !inv.findings.is_empty() {
        let _ = writeln!(o, "\nlicense findings: {} error(s), {} warning(s)", s.license_errors, s.license_warnings);
        for f in inv.findings.iter().filter(|f| f.severity != "info").take(40) {
            let _ = writeln!(o, "  {:<7} {}@{}  {}", f.severity, f.name, f.version, f.message);
        }
    }
    let mut vul: Vec<&deps::Component> = inv.components.iter().filter(|c| !c.vulns.is_empty()).collect();
    vul.sort_by_key(|c| {
        (
            c.vulns
                .iter()
                .map(|v| match v.severity.as_deref() {
                    Some("critical") => 0,
                    Some("high") => 1,
                    Some("moderate") => 2,
                    _ => 3,
                })
                .min(),
            c.name.clone(),
        )
    });
    if !vul.is_empty() {
        let _ = writeln!(o, "\nvulnerable:");
        for c in vul.iter().take(30) {
            let fix =
                c.vulns.iter().filter_map(|v| v.fixed.as_deref()).max_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
            let _ = writeln!(
                o,
                "  {}@{}  {} advisories (worst: {}){}",
                c.name,
                c.version,
                c.vulns.len(),
                c.vulns[0].severity.as_deref().unwrap_or("?"),
                fix.map(|f| format!(", fixed in {f}")).unwrap_or_default()
            );
        }
    }
    o
}

/// File counts per language, by extension (no index needed).
pub(crate) fn languages_of(root: &std::path::Path) -> std::collections::BTreeMap<String, usize> {
    let mut m = std::collections::BTreeMap::new();
    let walker = ignore::WalkBuilder::new(root)
        .hidden(true)
        .filter_entry(|e| !e.file_name().to_str().map(crate::index::skip_dir).unwrap_or(false))
        .build();
    for e in walker.flatten() {
        if let Some(l) = crate::index::Lang::from_path(e.path()) {
            *m.entry(l.name().to_string()).or_default() += 1;
        }
    }
    m
}
