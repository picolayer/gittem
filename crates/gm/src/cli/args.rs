//! Subcommands of the command line's groups (`gm team …`, `gm ci …`).

use std::path::PathBuf;

use clap::Subcommand;

use super::folder;

#[derive(clap::Subcommand)]
pub(crate) enum GithubCmd {
    /// What is left of each account's limit, and what the requests were for (the default).
    Usage,
    /// Make a GitHub App for an organization, so the hub reads with a limit of its own instead of
    /// yours. Prints a link to open: GitHub asks you to confirm, then which repositories it may read.
    Connect {
        /// The organization or person it is for [default: the owner of this repository].
        #[arg(long)]
        owner: Option<String>,
        /// The owner is a person, not an organization.
        #[arg(long, requires = "owner")]
        personal: bool,
        /// A GitHub Enterprise host.
        #[arg(long, requires = "owner")]
        host: Option<String>,
        /// One more app for an owner that has one. GitHub's terms don't allow sharing tokens to
        /// exceed its limits.
        #[arg(long)]
        extra: bool,
    },
    /// Forget an app and delete its key from this hub. Its owner deletes the app itself on GitHub.
    Disconnect {
        /// The app's id, as `gm github` shows it.
        id: u64,
    },
}

#[derive(clap::Subcommand)]
pub(crate) enum ResourcesCmd {
    /// Each resource: whether it runs, who started it, and which sessions use it (the default).
    List,
    /// Make sure it runs: start it if it doesn't, and wait until it's ready. Agents run this when
    /// their hook says a resource is still starting.
    Need {
        name: String,
        /// Seconds to wait for it.
        #[arg(long, default_value_t = 180)]
        wait: u64,
    },
    /// Start it now. gittem stops it again when no session has used it for a while.
    Start { name: String },
    /// Stop it now, whoever started it.
    Stop { name: String },
    /// How much of this machine's memory the hub may take, and how it keeps to it.
    Memory {
        /// The new setting (people only): `auto`, a size (`2GB`) or a part of this machine's
        /// memory (`10%`). Over it, gittem moves what it can to disk.
        setting: Option<String>,
    },
}

#[derive(clap::Subcommand)]
pub(crate) enum TeamCmd {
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
    /// Unpair from a teammate's hub: by name, or by key when two share a name.
    Remove { user: String },
}

#[derive(clap::Subcommand)]
pub(crate) enum CacheCmd {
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
    #[command(flatten)]
    Compile(crate::build_cache::cli::Cmd),
}

#[derive(Subcommand)]
pub(crate) enum CiWhat {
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
        #[arg(long, default_value = ".", value_parser = folder)]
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
    /// Gaps in CI, before they let something through: source files whose change starts no job,
    /// path filters that match nothing or the opposite of what they say, a pull request's own text
    /// run as code, jobs that never run, gates that pass when a job failed, and tools a scheduled
    /// job uses before installing them. Reads the workflow files here; asks GitHub nothing. Exits
    /// 1 when there's something to fix, 2 when there was nothing it could check.
    Check {
        #[arg(long)]
        json: bool,
        #[arg(long, default_value = ".", value_parser = folder)]
        repo: PathBuf,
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
