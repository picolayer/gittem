//! `gm worktree` (alias `gm wt`): make, set up, remove and restore worktrees.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow};
use clap::Subcommand;

use super::{NewOpts, RemoveOpts, Repo};

#[derive(Subcommand)]
pub enum Cmd {
    /// Make a worktree for a branch (new from the default branch, or an existing one), ready to work
    /// in: packages installed, local files copied, services on their own ports.
    New {
        branch: String,
        /// Start a new branch from this commit or branch (default: the remote's default branch).
        #[arg(long)]
        base: Option<String>,
        /// Folder to make it in (default: next to the repository, in <repo>.worktrees/).
        #[arg(long)]
        path: Option<PathBuf>,
        /// Tool or agent asking (recorded and shown in the GUI).
        #[arg(long)]
        by: Option<String>,
        /// Skip setup steps.
        #[arg(long)]
        no_setup: bool,
        /// Print only the new worktree's path.
        #[arg(short, long)]
        quiet: bool,
        #[arg(long)]
        json: bool,
        /// Then run this shell command in it, e.g. `-x claude` or `-x "codex 'fix the login bug'"`.
        #[arg(short = 'x', long = "exec")]
        exec: Option<String>,
    },
    /// Every worktree of this repository: branch, port offset, who made it, how.
    #[command(alias = "ls")]
    List {
        #[arg(long)]
        json: bool,
    },
    /// Remove worktrees (by path, folder name or branch; `.` is the one you're in). They go to the trash: `restore` brings
    /// them back. Local services in them are stopped and teardown commands run first.
    #[command(alias = "remove")]
    Rm {
        #[arg(required = true)]
        targets: Vec<String>,
        /// Even with uncommitted changes (they go to the trash with it).
        #[arg(short, long)]
        force: bool,
        /// Also delete the branch, if all its commits are pushed or in the default branch.
        #[arg(short = 'd', long)]
        delete_branch: bool,
        /// Delete at once instead of keeping it in the trash.
        #[arg(long)]
        purge: bool,
    },
    /// Put a removed worktree back (without an id: what's in the trash).
    Restore { id: Option<String> },
    /// Snapshots of this checkout's uncommitted work: taken before an agent's command that throws
    /// it away (`git reset --hard`, `git checkout -- .`, `git clean`, `rm -r`) and at the end of its turns.
    Snapshots {
        /// The checkout (default: the one you're in).
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Put this checkout back as a snapshot has it: files, index and branch. How it is now becomes a
    /// snapshot first, so this can be undone too.
    Back {
        /// From `gm worktree snapshots` (its first characters are enough).
        id: String,
        /// Only this file or folder (repeatable); the index and the branch stay.
        #[arg(long = "file", value_name = "PATH")]
        files: Vec<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Set up a worktree another tool made (Orca, Conductor, Codex, …): installed folders copied
    /// from the template, then the steps still needed. Default: the current folder.
    Setup {
        path: Option<PathBuf>,
        #[arg(long)]
        by: Option<String>,
    },
    /// Run the teardown commands and stop local services of a worktree (before another tool deletes
    /// it). Default: the current folder.
    Teardown { path: Option<PathBuf> },
    /// Remove worktrees whose work has landed (PR merged, remote branch deleted, or merged into
    /// the default branch) and that have nothing uncommitted.
    Clean {
        /// List only.
        #[arg(long)]
        dry_run: bool,
        /// Also delete their branches (when nothing would be lost).
        #[arg(short = 'd', long)]
        delete_branch: bool,
    },
    /// The template new worktrees are copied from: status, or `build` to bring it up to date now.
    Template {
        #[arg(value_parser = ["status", "build", "spare"], default_value = "status")]
        action: String,
    },
    /// Make Claude Code, T3 Code, Orca or Conductor use gittem worktrees. Without a tool: what's set up.
    Integrate {
        tool: Option<String>,
        #[arg(long)]
        remove: bool,
    },
    /// Mount worktrees again after a restart (macOS: each lives on a disk image). The hub does this
    /// when it starts.
    Mount,
    /// Detach a removed worktree's disk image (run in the background by `rm`).
    #[command(hide = true)]
    Detach {
        mount: PathBuf,
        #[arg(long)]
        delete: Vec<PathBuf>,
    },
    /// Called by Claude Code's hooks (JSON on stdin).
    #[command(hide = true)]
    Hook {
        #[arg(value_parser = ["claude-create", "claude-remove"])]
        event: String,
    },
}

fn here() -> Result<Repo> {
    Repo::discover(&std::env::current_dir()?)
}

fn agent() -> bool {
    crate::secrets::detect_agent().is_some()
}

fn log(s: &str) {
    eprintln!("  {s}");
}

fn quiet_log(_: &str) {}

fn secs(ms: u64) -> String {
    format!("{:.1}s", ms as f64 / 1000.0)
}

pub async fn run(cmd: Cmd) -> Result<i32> {
    match cmd {
        Cmd::New { branch, base, path, by, no_setup, quiet, json, exec } => {
            let repo = here()?;
            let by = by.or_else(crate::secrets::detect_agent);
            let o = NewOpts { branch, base, path, by, agent: agent(), no_setup };
            let lg: &(dyn Fn(&str) + Sync) = if quiet || json { &quiet_log } else { &log };
            let c = tokio::task::spawn_blocking(move || super::new(&repo, &o, lg)).await??;
            if json {
                println!("{}", serde_json::to_string_pretty(&c)?);
            } else if quiet {
                println!("{}", c.path);
            } else {
                println!(
                    "{}  ({}, {} in {})",
                    c.path,
                    c.branch,
                    if c.how == "copy" { "copied from the template" } else { "checked out" },
                    secs(c.ms)
                );
                for n in &c.notes {
                    println!("  {n}");
                }
                println!(
                    "  {}",
                    c.phases.iter().map(|(p, ms)| format!("{p} {}", secs(*ms))).collect::<Vec<_>>().join(", ")
                );
                let failed: Vec<_> = c.steps.iter().filter(|s| !s.ok).collect();
                for f in &failed {
                    println!("  setup step {} failed:\n{}", f.name, f.tail);
                }
                if c.port_offset > 0 {
                    println!("  local services run on their port + {}", c.port_offset);
                }
            }
            if let Some(cmd) = exec {
                let st = std::process::Command::new("sh")
                    .args(["-c", &cmd])
                    .envs(crate::build_cache::env(Path::new(&c.path)))
                    .current_dir(&c.path)
                    .status()
                    .map_err(|e| anyhow!("{cmd}: {e}"))?;
                return Ok(crate::secrets::exit_code(st));
            }
            Ok(0)
        }
        Cmd::List { json } => {
            let repo = here()?;
            let (cfg, _) = repo.config(false)?;
            let metas = repo.metas();
            let rows: Vec<serde_json::Value> = crate::hub::worktrees::list(&repo.main)
                .into_iter()
                .map(|crate::hub::worktrees::Listed { path: p, branch: b, .. }| {
                    let m = metas.iter().find(|m| Path::new(&m.path) == p);
                    serde_json::json!({ "path": p, "branch": b, "main": p == repo.main, "port_offset": repo.slot_peek(&p).unwrap_or(0) * cfg.port_stride.unwrap_or(10), "by": m.and_then(|m| m.by.clone()), "how": m.map(|m| m.how.clone()), "created": m.map(|m| m.created) })
                })
                .collect();
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else {
                for r in rows {
                    let extra = [
                        r["by"].as_str().map(|b| format!("by {b}")),
                        r["port_offset"].as_u64().filter(|p| *p > 0).map(|p| format!("ports +{p}")),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", ");
                    println!(
                        "{:<40} {}{}",
                        r["branch"].as_str().unwrap_or("(detached)"),
                        r["path"].as_str().unwrap_or(""),
                        if extra.is_empty() { String::new() } else { format!("  ({extra})") }
                    );
                }
            }
            Ok(0)
        }
        Cmd::Rm { targets, force, delete_branch, purge } => {
            let repo = here()?;
            let mut code = 0;
            for t in targets {
                let r = (|| -> Result<super::Removed> {
                    let path = super::resolve(&repo, &std::env::current_dir()?, &t)?;
                    stop_services(&path);
                    super::remove(&repo, &path, &RemoveOpts { force, delete_branch, purge, agent: agent() }, &log)
                })();
                match r {
                    Ok(r) => {
                        println!(
                            "removed {}{}",
                            r.path,
                            r.trash.as_ref().map(|id| format!(" (gm worktree restore {id})")).unwrap_or_default()
                        );
                        if r.branch_deleted {
                            println!(
                                "  branch deleted{}",
                                if r.trash.is_some() { " (restore recreates it)" } else { "" }
                            );
                        }
                        for n in r.notes {
                            println!("  {n}");
                        }
                    }
                    Err(e) => {
                        eprintln!("{t}: {e}");
                        code = 1;
                    }
                }
            }
            Ok(code)
        }
        Cmd::Restore { id } => {
            let repo = here()?;
            match id {
                Some(id) => {
                    let r = super::restore(&repo, &id)?;
                    println!("restored {}", r.path);
                    for n in r.notes {
                        println!("  {n}");
                    }
                }
                None => {
                    let t = super::trash(&repo);
                    if t.is_empty() {
                        println!("the trash is empty");
                    }
                    for e in t {
                        let ago = (crate::sysdetect::now_ms().saturating_sub(e.removed)) / 60_000;
                        println!(
                            "{:<40} {} ({} min ago{})",
                            e.id,
                            e.path,
                            ago,
                            if e.changed > 0 { format!(", {} uncommitted", e.changed) } else { String::new() }
                        );
                    }
                }
            }
            Ok(0)
        }
        Cmd::Snapshots { path, json } => {
            let root = crate::snapshots::checkout(&path.unwrap_or(std::env::current_dir()?))?;
            let all = crate::snapshots::compared(&root)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&all)?);
            } else {
                print!("{}", crate::snapshots::print(&all));
            }
            Ok(0)
        }
        Cmd::Back { id, files, json } => {
            let cwd = std::env::current_dir()?;
            let root = crate::snapshots::checkout(&cwd)?;
            let only = files.iter().map(|f| crate::snapshots::inside(&root, &cwd, f)).collect::<Result<Vec<_>>>()?;
            let why = crate::snapshots::Why { agent: crate::secrets::detect_agent(), ..Default::default() };
            let b = crate::snapshots::back(&root, &id, &only, why)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&b)?);
                return Ok(0);
            }
            println!("back to {}: {}", b.id, b.did());
            for n in &b.notes {
                println!("  {n}");
            }
            println!("  undo: gm worktree back {}", b.undo);
            Ok(0)
        }
        Cmd::Setup { path, by } => {
            let path = path.unwrap_or(std::env::current_dir()?);
            let ag = agent();
            let by = by.or_else(crate::secrets::detect_agent);
            let c = tokio::task::spawn_blocking(move || super::setup(&path, by, ag, &log)).await??;
            println!("set up {} in {}", c.path, secs(c.ms));
            for n in &c.notes {
                println!("  {n}");
            }
            println!(
                "  {}",
                c.phases.iter().map(|(p, ms)| format!("{p} {}", secs(*ms))).collect::<Vec<_>>().join(", ")
            );
            let failed = c.steps.iter().filter(|s| !s.ok).count();
            for f in c.steps.iter().filter(|s| !s.ok) {
                println!("  setup step {} failed:\n{}", f.name, f.tail);
            }
            Ok(if failed > 0 { 1 } else { 0 })
        }
        Cmd::Teardown { path } => {
            let path = path.unwrap_or(std::env::current_dir()?).canonicalize()?;
            let repo = Repo::discover(&path)?;
            stop_services(&path);
            let (cfg, _) = repo.config(agent()).unwrap_or_default();
            for r in super::teardown(&repo, &path, &cfg) {
                println!("{}: {}", r.name, if r.ok { "done" } else { "failed" });
            }
            Ok(0)
        }
        Cmd::Clean { dry_run, delete_branch } => {
            let repo = here()?;
            let merged = merged_prs().await;
            let landed = super::landed(&repo, &merged);
            if landed.is_empty() {
                println!("nothing to clean");
            }
            for (path, b, why) in landed {
                if dry_run {
                    println!("would remove {} ({b}: {why})", path.display());
                    continue;
                }
                stop_services(&path);
                match super::remove(
                    &repo,
                    &path,
                    &RemoveOpts { delete_branch, agent: agent(), ..Default::default() },
                    &log,
                ) {
                    Ok(r) => println!(
                        "removed {} ({b}: {why}){}",
                        r.path,
                        if r.branch_deleted { ", branch deleted" } else { "" }
                    ),
                    Err(e) => eprintln!("{}: {e}", path.display()),
                }
            }
            Ok(0)
        }
        Cmd::Template { action } => {
            let repo = here()?;
            if action == "spare" {
                super::fill_spare(&repo)?;
                return Ok(0);
            }
            if action == "build" {
                let (cfg, _) = repo.config(agent())?;
                let r2 = repo.clone();
                let t = tokio::task::spawn_blocking(move || super::build_template(&r2, &cfg, &log)).await??;
                println!("template at {} ({}) in {}", &t.commit[..10.min(t.commit.len())], t.base, secs(t.ms));
            }
            match repo.template() {
                Some(t) => {
                    println!(
                        "{}\n  {} at {} ({}), built {} min ago in {}",
                        t.image.as_deref().unwrap_or(&t.root),
                        t.base,
                        &t.commit[..10.min(t.commit.len())],
                        t.how,
                        crate::sysdetect::now_ms().saturating_sub(t.built) / 60_000,
                        secs(t.ms)
                    );
                    for s in &t.steps {
                        println!("  {}: {} in {}", s.name, if s.ok { "ok" } else { "FAILED" }, secs(s.ms));
                    }
                    println!(
                        "  {} step(s) ready: {}",
                        t.hashes.len(),
                        t.hashes.keys().cloned().collect::<Vec<_>>().join(", ")
                    );
                }
                None => {
                    println!("no template yet: the first `gm worktree new` builds it (or `gm worktree template build`)")
                }
            }
            Ok(0)
        }
        Cmd::Integrate { tool, remove } => {
            let root = std::env::current_dir().ok().and_then(|c| crate::up::git_root(&c));
            match tool {
                Some(t) => {
                    let d = super::integrate::install(&t, root.as_deref(), remove)?;
                    println!("{}: {}", d.file.display(), d.what);
                }
                None => {
                    for (t, on, file) in super::integrate::status(root.as_deref()) {
                        println!("{:<10} {:<4} {file}", t, if on { "on" } else { "off" });
                    }
                }
            }
            Ok(0)
        }
        Cmd::Mount => {
            let repo = here()?;
            let (done, errors) = super::mount_all(&repo);
            for p in &done {
                println!("mounted {}", p.display());
            }
            for e in &errors {
                eprintln!("{e}");
            }
            if done.is_empty() && errors.is_empty() {
                println!("every worktree is mounted");
            }
            Ok(if errors.is_empty() { 0 } else { 1 })
        }
        Cmd::Detach { mount, delete } => {
            super::image::detach_and_delete(&mount, &delete)?;
            Ok(0)
        }
        Cmd::Hook { event } => hook(&event).await,
    }
}

/// Claude Code hooks. Create: print the worktree's path (and nothing else) on stdout.
async fn hook(event: &str) -> Result<i32> {
    let mut input = String::new();
    std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
    let v: serde_json::Value = serde_json::from_str(&input).unwrap_or_default();
    let cwd = v["cwd"].as_str().map(PathBuf::from).unwrap_or(std::env::current_dir()?);
    match event {
        "claude-create" => {
            let name = v["name"].as_str().ok_or_else(|| anyhow!("hook input has no name"))?.to_string();
            let repo = Repo::discover(&cwd)?;
            let o = NewOpts { branch: name, by: Some("claude".into()), agent: true, ..Default::default() };
            let c = tokio::task::spawn_blocking(move || super::new(&repo, &o, &|s| eprintln!("{s}"))).await??;
            println!("{}", c.path);
        }
        _ => {
            let path =
                PathBuf::from(v["worktree_path"].as_str().ok_or_else(|| anyhow!("hook input has no worktree_path"))?);
            if !path.exists() {
                return Ok(0);
            }
            let repo = Repo::discover(&path)?;
            stop_services(&path);
            // Claude Code asked the person already; the trash keeps anything uncommitted.
            super::remove(&repo, &path, &RemoveOpts { force: true, agent: true, ..Default::default() }, &|s| {
                eprintln!("{s}")
            })?;
        }
    }
    Ok(0)
}

fn hub_token() -> Option<(String, String)> {
    let url = std::env::var("GITTEM_HUB").unwrap_or_else(|_| "http://127.0.0.1:7420".into());
    let token = std::env::var("GITTEM_TOKEN")
        .ok()
        .or_else(|| std::fs::read_to_string(crate::sysdetect::gittem_dir().join("hub.token")).ok())
        .map(|t| t.trim().to_string())?;
    Some((url, token))
}

/// Ask the hub (when it runs) to stop the local services running in `path`.
fn stop_services(path: &Path) {
    let Some((url, token)) = hub_token() else { return };
    let path = path.to_string_lossy().into_owned();
    let _ = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
        rt.block_on(async {
            let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build().ok()?;
            http.post(format!("{url}/api/worktrees/stop-services"))
                .bearer_auth(&token)
                .json(&serde_json::json!({ "path": path }))
                .send()
                .await
                .ok()
        })
    })
    .join();
}

/// Branches whose pull request was merged, from the hub (when it runs).
async fn merged_prs() -> Vec<String> {
    let Some((url, token)) = hub_token() else { return Vec::new() };
    let Ok(http) = reqwest::Client::builder().timeout(std::time::Duration::from_secs(5)).build() else {
        return Vec::new();
    };
    let Ok(r) = http.get(format!("{url}/api/worktrees")).bearer_auth(&token).send().await else { return Vec::new() };
    let v: serde_json::Value = r.json().await.unwrap_or_default();
    let list = v["worktrees"].as_array().or_else(|| v.as_array()).cloned().unwrap_or_default();
    list.iter()
        .filter(|w| w["pr"]["state"].as_str() == Some("merged"))
        .filter_map(|w| w["branch"].as_str().map(String::from))
        .collect()
}
