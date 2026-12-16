//! gm: the gittem binary. One binary, several modes (see docs/spec/08-architecture.md).

mod checks;
mod contracts;
mod topology;
mod imports;
mod forge;
mod onboard;
mod hub;
mod deps;
mod design;
mod design_issues;
mod context_health;
mod comments;
mod deadcode;
mod impact;
mod licenses;
mod index;
mod team_cli;
mod ast;
mod toolchain;
mod diagnostics;
mod parse_cache;
mod mcp;
mod node;
mod protocol;
mod rules;
mod sync;
mod sysdetect;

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
    /// Stdio MCP server exposing the hub to coding agents (Claude Code, Codex, ...).
    Mcp {
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420")]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN")]
        token: String,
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
        /// Select for this one commit (vs its parent) instead of the working tree vs the base.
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
    // MCP speaks JSON-RPC on stdout, so logs go to stderr.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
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
        Cmd::Hub { listen, repo, token, name, team_listen, team_url } => hub::run(hub::HubArgs { listen, repo, token, name, team_listen, team_url }).await,
        Cmd::Node { hub, token, name, kind, workdir, labels } => {
            node::run(node::NodeArgs { hub, token, name, kind, workdir, labels }).await
        }
        Cmd::Mcp { hub, token } => mcp::run(mcp::McpArgs { hub, token }).await,
        Cmd::Wait { hub, token, pr, branch, until, project, timeout, json } => {
            let code = mcp::wait(&hub, &token, pr, branch, &until, project, timeout, json).await?;
            std::process::exit(code);
        }
        Cmd::Check { repo, base, all, json } => {
            let mode = if all { checks::Mode::Tree } else { checks::Mode::Change };
            let report = checks::run(&repo, mode, base.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", checks::render(&report));
            }
            let code = if !report.parse_errors.is_empty() { 2 } else if report.ok { 0 } else { 1 };
            std::process::exit(code);
        }
        Cmd::Tools { repo, json } => {
            let root = repo.canonicalize()?;
            let tc = crate::toolchain::resolve(&root, &languages_of(&root));
            if json {
                println!("{}", serde_json::to_string_pretty(&tc)?);
            } else {
                for t in &tc.tools {
                    let units = t.units.iter().map(|u| if u.is_empty() { "." } else { u.as_str() }).collect::<Vec<_>>().join(", ");
                    let units = if units.len() > 60 { format!("{} folders", t.units.len()) } else { units };
                    println!("{:<11} {:<10} {:<13} {:<10} {:<24} {}", t.lang, t.job, t.tool, t.source, units, match &t.path { Some(_) => "ok".to_string(), None => format!("missing: {}", t.install) });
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
                    println!("{} {} in {}: {} ({} ms){}", run.job, run.tool, if run.unit.is_empty() { "." } else { &run.unit }, run.status, run.ms, run.detail.as_deref().map(|d| format!("\n    {}", d.replace('\n', "\n    "))).unwrap_or_default());
                }
                for d in &r.new {
                    println!("{}:{}:{}: {} {} {} [{}]", d.path, d.line, d.col, d.severity, d.tool, d.message, d.code);
                }
                let errors = r.new.iter().filter(|d| d.severity == "error").count();
                println!("{} new problems ({errors} errors){}; {} ms", r.new.len(), if r.base.is_some() { format!(", {} already in the base", r.existing) } else { String::new() }, r.ms);
            }
            if r.new.iter().any(|d| d.severity == "error") {
                std::process::exit(1);
            }
            Ok(())
        }
        Cmd::Test { affected, repo, base, rev, cmd, depth, plan, json } => {
            if !affected {
                anyhow::bail!("only `gm test --affected` is supported: run your full suite with its own command");
            }
            std::process::exit(affected_tests(&repo, base.as_deref(), rev.as_deref(), cmd.as_deref(), depth, plan, json)?);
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
            let vuln_fail = fail_on.as_deref().is_some_and(|f| inv.components.iter().flat_map(|c| &c.vulns).any(|v| rank(v.severity.as_deref().unwrap_or("")) <= rank(f)));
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
            let name = std::fs::canonicalize(&repo)?.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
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
                let a = ds.apps.iter().find(|a| a.root == app.trim_matches('/')).ok_or_else(|| anyhow::anyhow!("no UI app at `{app}` (found: {})", ds.apps.iter().map(|a| a.root.as_str()).collect::<Vec<_>>().join(", ")))?;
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

fn affected_tests(repo: &std::path::Path, base: Option<&str>, rev: Option<&str>, cmd: Option<&str>, depth: usize, plan: bool, json: bool) -> anyhow::Result<i32> {
    let t0 = std::time::Instant::now();
    let idx = index::CodeIndex::build(repo)?;
    let index_ms = t0.elapsed().as_millis() as u64;
    let req = impact::Request { base, configured_base: None, rev, depth, sources_only: false, mentions: true };
    let report = impact::analyze(repo, &idx, &req)?;
    let run = report.runnable_tests(repo);
    let command = report.test_command(repo, cmd);
    let sel = report.selection(&run);
    if plan && json {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({
            "selection": sel, "index_ms": index_ms, "paths": run, "command": command, "changed": report.changed.iter().map(|c| &c.path).collect::<Vec<_>>(),
            "contract_links": report.contract_links, "commands": report.commands,
        }))?);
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
        format!("{what}; {} changed file(s) in languages gittem doesn't index (e.g. {}) need their own suite", report.uncovered.len(), report.uncovered[0])
    };
    eprintln!("gm test: {what} (index {index_ms} ms, analysis {} ms)", report.duration_ms);
    let Some(command) = command else { return Ok(0) };
    if plan {
        println!("{command}");
        return Ok(0);
    }
    eprintln!("gm test: {command}");
    let status = std::process::Command::new("sh").arg("-c").arg(&command).current_dir(repo).status()?;
    eprintln!("gm test: exit {} after {:.1}s", status.code().unwrap_or(1), t0.elapsed().as_secs_f64());
    Ok(status.code().unwrap_or(1))
}

fn render_deps(inv: &deps::Inventory) -> String {
    use std::fmt::Write;
    let s = &inv.summary;
    let mut o = String::new();
    let _ = writeln!(o, "{} packages ({} direct, {} dev-only) from {} lockfile(s) in {} ms", s.total, s.direct, s.dev, inv.lockfiles.len(), inv.duration_ms);
    let _ = writeln!(o, "  by ecosystem: {}", s.by_ecosystem.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "));
    let _ = writeln!(o, "  licenses: {} of {} known; {}", s.license_known, s.total, s.by_license_class.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "));
    let _ = writeln!(o, "  project license: {} ({}), distribution: {}", inv.project.spdx.as_deref().unwrap_or("none declared"), inv.project.source.as_deref().unwrap_or("no LICENSE file"), inv.distribution);
    if inv.enrichment.status != "none" {
        let _ = writeln!(o, "  online ({} looked up in {} ms): {} vulnerable packages ({} advisories: {}), {} outdated, {} deprecated", inv.enrichment.looked_up, inv.enrichment.duration_ms, s.vulnerable, s.vulns, s.vulns_by_severity.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "), s.outdated, s.deprecated);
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
    vul.sort_by_key(|c| (c.vulns.iter().map(|v| match v.severity.as_deref() { Some("critical") => 0, Some("high") => 1, Some("moderate") => 2, _ => 3 }).min(), c.name.clone()));
    if !vul.is_empty() {
        let _ = writeln!(o, "\nvulnerable:");
        for c in vul.iter().take(30) {
            let fix = c.vulns.iter().filter_map(|v| v.fixed.as_deref()).max_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
            let _ = writeln!(o, "  {}@{}  {} advisories (worst: {}){}", c.name, c.version, c.vulns.len(), c.vulns[0].severity.as_deref().unwrap_or("?"), fix.map(|f| format!(", fixed in {f}")).unwrap_or_default());
        }
    }
    o
}

/// File counts per language, by extension (no index needed).
fn languages_of(root: &std::path::Path) -> std::collections::BTreeMap<String, usize> {
    let mut m = std::collections::BTreeMap::new();
    let walker = ignore::WalkBuilder::new(root).hidden(true).filter_entry(|e| !e.file_name().to_str().map(crate::index::skip_dir).unwrap_or(false)).build();
    for e in walker.flatten() {
        if let Some(l) = crate::index::Lang::from_path(e.path()) {
            *m.entry(l.name().to_string()).or_default() += 1;
        }
    }
    m
}
