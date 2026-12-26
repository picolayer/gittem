//! gm: the gittem binary. One binary, several modes (see docs/spec/08-architecture.md).
//!
//! `cli` defines the commands and runs the longer ones; `main` parses the command line and runs
//! the rest.
#![recursion_limit = "256"]

mod ast;
mod background;
mod basemove;
mod branches;
mod breaking;
mod build_cache;
mod changelog;
mod checks;
mod ciescapes;
mod cifail;
mod cireport;
mod citimes;
mod cli;
mod cmdfail;
mod comments;
mod commit_hooks;
mod commits;
mod config;
mod context_cli;
mod context_health;
mod contracts;
mod coverage;
mod credentials;
mod deadcode;
mod deps;
mod design;
mod design_issues;
mod diagnostics;
mod disk;
mod docs;
mod down;
mod dropped;
mod effects;
mod ext;
mod failures;
mod feedback_cli;
mod files;
mod forge;
mod generate;
mod git;
mod github;
mod github_cli;
mod gitstate;
mod history;
mod hub;
mod hub_service;
mod impact;
mod imports;
mod inbox_cli;
mod index;
mod licenses;
mod machine;
mod mcp;
mod mcp_cli;
mod migrations;
mod node;
mod nohub;
mod notes;
mod onboard;
mod parse_cache;
mod paths;
mod protocol;
mod quarantine;
mod ready;
mod release;
mod resources;
mod resources_cli;
mod rules;
mod secrets;
mod services_cli;
mod similar;
mod similar_cli;
mod snapshots;
mod sync;
mod sysdetect;
mod team_cli;
mod testruns;
mod text;
mod toolchain;
mod topology;
mod tsconfigs;
mod ttl;
mod up;
mod verified;
mod verify;
mod worktree;

use clap::FromArgMatches;

/// Which build this is: the release, or the release and the commits since (see build.rs).
pub(crate) const VERSION: &str = env!("GM_VERSION");

use cli::{CacheCmd, Cli, Cmd, TeamCmd, ci, failures as failures_cli, packages, quality};

/// A file's text, or standard input for `-`.
fn read_or_stdin(file: &std::path::Path) -> anyhow::Result<String> {
    if file.as_os_str() == "-" {
        return Ok(std::io::read_to_string(std::io::stdin())?);
    }
    std::fs::read_to_string(file).map_err(|e| anyhow::anyhow!("reading {}: {e}", file.display()))
}

fn main() -> std::process::ExitCode {
    if std::env::args_os().nth(1).is_some_and(|a| a == "hub") {
        hub::memory::start();
    }
    start()
}

#[tokio::main]
async fn start() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e:?}");
            nohub::exit_code(&e).into()
        }
    }
}

async fn run() -> anyhow::Result<()> {
    let cli = Cli::from_arg_matches(&cli::help::command().get_matches()).unwrap_or_else(|e| e.exit());
    // MCP speaks JSON-RPC on stdout, so logs go to stderr. Commands that print an answer and
    // exit keep to warnings, so the answer isn't buried.
    let level =
        if matches!(cli.cmd, Cmd::Notes { .. } | Cmd::Explore { .. } | Cmd::Context { .. }) { "warn" } else { "info" };
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| level.into()))
        .init();
    // `gm check` and `gm config` list what's wrong with the settings themselves; the hub, `gm mcp`
    // and hooks have nobody reading their stderr.
    if !matches!(
        cli.cmd,
        Cmd::Check { .. }
            | Cmd::Config { .. }
            | Cmd::Hub { .. }
            | Cmd::Mcp { .. }
            | Cmd::Node { .. }
            | Cmd::Context { .. }
    ) {
        config::say_problems();
    }
    match cli.cmd {
        Cmd::Init { path, name, hub, token, no_hub, json } => {
            let (created, report) = onboard::init(&path, name, &onboard::hub_target(hub, token, no_hub)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", onboard::render(&report, Some(created), false));
            }
            Ok(())
        }
        Cmd::Onboard { path, name, hub, token, no_hub, dry_run, json } => {
            let report = onboard::onboard(&path, name, dry_run, &onboard::hub_target(hub, token, no_hub)).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", onboard::render(&report, None, dry_run));
            }
            Ok(())
        }
        Cmd::Hub { cmd: Some(cmd), .. } => std::process::exit(hub_service::run(cmd).await?),
        Cmd::Hub { run, cmd: None } => {
            let hub_service::HubArgs { listen, repo, token, name, team_listen, team_url, mcp_listen } = run;
            hub::run(hub::HubArgs { listen, repo, token, name, team_listen, team_url, mcp_listen }).await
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
            let (answer, note) = mcp::run_tool(hub, token, &name, mcp_cli::parse_args(&args)?).await?;
            match answer {
                serde_json::Value::String(t) => println!("{t}"),
                v => println!("{}", serde_json::to_string_pretty(&v)?),
            }
            if let Some(n) = note {
                eprintln!("{n}");
            }
            Ok(())
        }
        Cmd::Mcp { hub, token, tools, repo } => {
            let token = match token {
                Some(t) => t,
                None => std::fs::read_to_string(crate::sysdetect::gittem_dir().join("hub.token"))
                    .map(|t| t.trim().to_string())
                    .map_err(|_| anyhow::anyhow!("no hub token: run `gm up` (or pass --token / GITTEM_TOKEN)"))?,
            };
            mcp::run(mcp::McpArgs { hub, token, tools, repo }).await
        }
        Cmd::Ci { what, hub, token, run, pr, branch, project } => {
            ci::ci(what, hub, token, run, pr, branch, project).await
        }
        Cmd::Wait { hub, token, what, json } => {
            let token = token
                .or_else(|| std::fs::read_to_string(sysdetect::gittem_dir().join("hub.token")).ok())
                .map(|t| t.trim().to_string())
                .unwrap_or_default();
            let code = mcp::wait(&hub, &token, what, json).await?;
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
            allow_side_effects,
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
            let opts = verify::Options { base, all, setup, only, job, since, allow_side_effects };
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
            let dropped = b.as_ref().and_then(|b| dropped::check(&repo, &b.base, None));
            let forks = b.as_ref().map(|b| migrations::against_base(&repo, &b.base)).unwrap_or_default();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "branch": b, "dropped": dropped, "migrations": forks, "important": kept })
                    )?
                );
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
                None => match base.is_none().then(|| branches::base(&repo)).flatten() {
                    Some(b) => println!("Nothing to compare with: the base is `{}` itself ({}).", b.name, b.why),
                    None => println!("No base found: this checkout has no commits, or none of the important branches."),
                },
            }
            if let Some(b) = &b {
                forks.iter().for_each(|f| println!("{}", f.say(&format!("`{}`", b.base), true)));
            }
            if let Some(d) = &dropped {
                d.lines().iter().for_each(|l| println!("{l}"));
                if let Some(why) = &d.not_checked {
                    println!("Not checked whether the branch drops changes of `{}`: {why}.", d.base);
                }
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
        Cmd::Check { repo, message_file: Some(file), json, .. } => {
            let text = read_or_stdin(&file)?;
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
        Cmd::Check { repo, record: Some(id), base, .. } if id == breaking::check::ID => {
            println!("{}", breaking::record(&repo, base.as_deref())?);
            Ok(())
        }
        Cmd::Check { repo, record: Some(id), shrink, .. } => {
            println!("{}", checks::known::record(&repo, &id, shrink)?);
            Ok(())
        }
        Cmd::Check { repo, base, all, only, body_file, json, .. } => {
            let mode = if all { checks::Mode::Tree } else { checks::Mode::Change };
            let body = body_file.map(|f| read_or_stdin(&f)).transpose()?;
            let asked = checks::Asked { body: body.as_deref(), only: only.as_deref(), store: true };
            let report = checks::run_with(&repo, mode, base.as_deref(), &asked)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                print!("{}", checks::render(&report));
            }
            let code = if !report.parse_errors.is_empty() {
                2
            } else if report.ok != Some(false) {
                0
            } else {
                1
            };
            std::process::exit(code);
        }
        Cmd::Generate(a) => std::process::exit(generate::cli::main(a)?),
        Cmd::Tools { repo, json } => quality::tools(repo, json),
        Cmd::Config { cmd, repo, json } => {
            let root = up::git_root(&repo).unwrap_or(repo);
            std::process::exit(config::cli::run(&root, cmd, json)?);
        }
        Cmd::Diag { repo, base, jobs, json } => quality::diag(repo, base, jobs, json),
        Cmd::Secrets { cmd, repo } => {
            let root = up::git_root(&repo).unwrap_or(repo);
            std::process::exit(secrets::cli(&root, cmd).await?);
        }
        Cmd::Ext { cmd, repo } => std::process::exit(ext::cli(&repo, cmd).await?),
        Cmd::Changelog { cmd, repo } => std::process::exit(changelog::run(&repo, cmd)?),
        Cmd::Docs { cmd, repo } => std::process::exit(docs::run(&repo, cmd)?),
        Cmd::Notes { cmd, repo } => std::process::exit(notes::run(&repo, cmd)?),
        Cmd::Worktree { cmd } => std::process::exit(worktree::cli::run(cmd).await?),
        Cmd::Services { cmd, json, hub, token } => {
            // `gm services --json` is `gm services list --json`.
            let cmd = if json && cmd.is_none() { Some(services_cli::Cmd::List { json }) } else { cmd };
            std::process::exit(services_cli::run(hub, token, cmd).await?)
        }
        Cmd::Run(args) => {
            let cwd = std::env::current_dir()?;
            let root = up::git_root(&cwd).unwrap_or(cwd);
            std::process::exit(secrets::run(&root, &args)?);
        }
        Cmd::Down { path, hub, purge, yes } => down::run(down::DownArgs { path, hub, purge, yes }).await,
        Cmd::Up { path, hub, yes, no_install } => up::run(up::UpArgs { path, hub, yes, no_install }).await,
        Cmd::Coverage { repo, affected, base, history, json } => quality::coverage(repo, affected, base, history, json),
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
            std::process::exit(quality::affected_tests(
                &repo,
                base.as_deref(),
                rev.as_deref(),
                cmd.as_deref(),
                depth.unwrap_or(0).into(),
                plan,
                json,
            )?);
        }
        Cmd::Deploy { affected, repo, base, rev, depth, json } => {
            if !affected {
                anyhow::bail!("only `gm deploy --affected` is supported: gittem doesn't deploy");
            }
            quality::affected_deploys(&repo, base.as_deref(), rev.as_deref(), depth, json)
        }
        Cmd::Failures { tests, repo, baseline, timeout, offline, json } => {
            std::process::exit(failures_cli::run(tests, repo, baseline, timeout, offline, json).await?)
        }
        Cmd::Deps { repo, offline, check, fail_on, json } => packages::deps(repo, offline, check, fail_on, json).await,
        Cmd::Sbom { repo, format, out, offline } => packages::sbom(repo, format, out, offline).await,
        Cmd::Design { repo, write, check, preview, port, json } => {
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
            if check {
                let now = std::fs::read_to_string(repo.join("DESIGN.md"))
                    .map_err(|_| anyhow::anyhow!("no DESIGN.md here: `gm design --write` writes one"))?;
                if !now.contains("Generated by gittem") {
                    println!("DESIGN.md is written by hand: nothing to compare it with");
                    return Ok(());
                }
                let want = design::guide(&ds);
                if now.trim_end() == want.trim_end() {
                    println!("DESIGN.md matches the code");
                    return Ok(());
                }
                let (had, has): (Vec<&str>, Vec<&str>) = (now.lines().collect(), want.lines().collect());
                for l in had.iter().filter(|l| !has.contains(l)) {
                    println!("- {l}");
                }
                for l in has.iter().filter(|l| !had.contains(l)) {
                    println!("+ {l}");
                }
                anyhow::bail!("DESIGN.md is out of date: run `gm design --write`");
            }
            for a in &ds.apps {
                let prim = a.components.iter().filter(|c| c.kind == "primitive").count();
                let tokens = match &a.tokens_note {
                    Some(_) => "tokens unsupported".to_string(),
                    None => format!(
                        "{} tokens ({} colors)",
                        a.tokens.len(),
                        a.tokens.iter().filter(|t| t.kind == "color").count()
                    ),
                };
                println!(
                    "{:<20} {} + {}  {} primitives, {} shared components, {tokens}{}",
                    if a.root.is_empty() { "." } else { &a.root },
                    a.framework,
                    a.bundler,
                    prim,
                    a.components.len() - prim,
                    if a.shadcn.is_some() { "  shadcn/ui" } else { "" }
                );
                if let Some(n) = &a.tokens_note {
                    println!("{:<20} {n}", "");
                }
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
                    println!("\n# Add to gittem.toml to enforce it:\n{checks}");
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
                TeamCmd::Remove { user } => team_cli::remove(&h, &user).await?,
                TeamCmd::Trust { user, off } => team_cli::trust(&h, &user, !off).await?,
            }
            Ok(())
        }
        Cmd::Context { cmd, hub, token } => {
            let code = context_cli::run(cmd, hub, token).await?;
            std::process::exit(code);
        }
        Cmd::Similar { text, body, number, limit, project, json, hub, token } => {
            let h = team_cli::Hub::new(hub, token)?;
            similar_cli::run(&h, similar_cli::Asked { text, body, number, limit, project, json }).await
        }
        Cmd::Effects { all, session, project, done, limit, json, hub, token } => {
            let h = team_cli::Hub::new(hub, token)?;
            let v = match done {
                Some(id) => h.post(&format!("/effects/{}/done", text::urlencode(&id)), serde_json::json!({})).await?,
                None => {
                    let mut q = format!("/effects?all={all}&limit={}", limit.unwrap_or(50));
                    for (k, v) in [("session", session), ("project", project)] {
                        if let Some(v) = v {
                            q.push_str(&format!("&{k}={}", text::urlencode(&v)));
                        }
                    }
                    h.get(&q).await?
                }
            };
            if let Some(e) = v["error"].as_str() {
                anyhow::bail!("{e}");
            }
            if json {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                println!("{}", v["text"].as_str().unwrap_or(""));
            }
            Ok(())
        }
        Cmd::Github { cmd, json, hub, token } => github_cli::run(cmd, json, hub, token).await,
        Cmd::Resources { cmd, json, hub, token } => {
            let code = resources_cli::run(cmd, json, hub, token).await?;
            std::process::exit(code);
        }
        Cmd::Inbox { cmd, pending, ack, all, json, hub, token } => {
            if cmd.is_some() || !(pending || all || ack.is_some()) {
                return inbox_cli::run(cmd, json, hub, token).await;
            }
            let h = team_cli::Hub::new(hub, token)?;
            let code = team_cli::inbox(&h, pending, ack, all).await?;
            std::process::exit(code);
        }
        Cmd::Feedback { cmd, json, hub, token } => feedback_cli::run(cmd, json, hub, token).await,
        Cmd::Send { text, to, re, project, hub, token } => {
            let h = team_cli::Hub::new(hub, token)?;
            team_cli::send(&h, &text, to, re, project).await
        }
        Cmd::Cache { cmd: CacheCmd::Compile(cmd), .. } => build_cache::cli::run(cmd),
        Cmd::Cache { cmd, hub, token } => {
            let h = team_cli::Hub::new(hub, token)?;
            match cmd {
                CacheCmd::Run { inputs, outputs, env, command } => {
                    let code = team_cli::run(&h, &inputs, &outputs, &env, &command.join(" ")).await?;
                    std::process::exit(code);
                }
                CacheCmd::Stats => team_cli::stats(&h).await?,
                CacheCmd::Compile(_) => {}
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
            if r.confidence.level == "low" {
                println!("low confidence: {}\n", r.confidence.why);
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
            if let Some(n) = index::unparsed_note(&index::unparsed_languages(&path)) {
                eprintln!("{n}");
            }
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
