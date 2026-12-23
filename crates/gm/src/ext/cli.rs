//! `gm ext`: check, trust, list and run extensions, and read their log.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde_json::json;

use super::call::{self, By};
use super::log::Entry;
use super::manifest::warnings;
use super::pool::Pool;
use super::scaffold::{self, Lang};
use super::trust::{self, State};
use super::version::{self, Version};
use super::{FOLDER, MANIFEST, Place, guard, log, permissions, tools, view};
use crate::secrets::detect_agent;
use crate::text::visible;

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Check an extension's manifest, without running anything.
    Validate {
        /// An extension's id, or a folder with a gittem-extension.yaml (default: all of them).
        extension: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Start a new extension: a program that works, its tests, and a guide.
    New {
        /// Its id and folder, like bookshop.orders.
        id: String,
        #[arg(long, value_enum, default_value = "python")]
        lang: Lang,
        /// What it is for, in a few words.
        #[arg(long, default_value = "A tool of our team")]
        description: String,
        #[arg(long)]
        json: bool,
    },
    /// The repository's extensions: whether you trust them, what they may do, their tools.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Let an extension run, as it is now (people only). Shows what it runs and asks for, and what
    /// changed since you last trusted it. A later change asks again.
    Trust {
        id: String,
        /// Trust the version merged on the default branch, not this checkout's.
        #[arg(long)]
        merged: bool,
        /// Don't ask.
        #[arg(long)]
        yes: bool,
    },
    /// Take trust back: no version of the extension runs (people only).
    Untrust { id: String },
    /// Call a tool, with flags from its JSON schema. Without a tool: the tools and their flags.
    #[command(disable_help_flag = true)]
    Run {
        id: String,
        tool: Option<String>,
        /// The tool's flags, or one JSON object. `--json` prints the whole result.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Who called which tool, when, and how it ended. Argument names, never their values.
    Log {
        id: Option<String>,
        #[arg(long, default_value_t = 30)]
        last: usize,
        #[arg(long)]
        json: bool,
    },
    /// The parent of an extension's process: stops it when gm goes away.
    #[command(hide = true)]
    Guard {
        #[arg(long)]
        dir: Option<PathBuf>,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        command: Vec<String>,
    },
}

fn person_only(what: &str) -> Result<()> {
    if let Some(a) = detect_agent() {
        bail!("{what} is for people, not agents ({a} detected): ask the person you work for to run it");
    }
    Ok(())
}

pub async fn cli(repo: &Path, cmd: Cmd) -> Result<i32> {
    match cmd {
        Cmd::Validate { extension, json } => validate(repo, extension, json),
        Cmd::New { id, lang, description, json } => {
            let place = Place::of(repo)?;
            let dir = scaffold::new(&place.checkout, &id, lang, &description)?;
            let (folder, test) = (format!("{FOLDER}/{id}"), lang.run_tests());
            if json {
                let next = format!(
                    "write its tools as {folder}/AGENTS.md says, run `{test}` there, then `gm ext validate {id}`. A person runs `gm ext trust {id}` before it can be called"
                );
                println!("{}", serde_json::json!({ "folder": dir, "next": next }));
            } else {
                println!("✓ {folder}: a working extension with one tool, `greet`");
                println!("  its tests:  cd {folder} && {test}");
                println!("  let it run: gm ext trust {id}");
                println!("  call it:    gm ext run {id} greet --name Ada");
                println!("  AGENTS.md in the folder says how to go on.");
            }
            Ok(0)
        }
        Cmd::List { json } => list(&Place::of(repo)?, json),
        Cmd::Trust { id, merged, yes } => {
            person_only("gm ext trust")?;
            trust_one(&Place::of(repo)?, &id, merged, yes).await
        }
        Cmd::Untrust { id } => {
            person_only("gm ext untrust")?;
            if !trust::untrust(&Place::of(repo)?, &id)? {
                bail!("{id} isn't trusted here");
            }
            println!("✓ no version of {id} runs any more");
            Ok(0)
        }
        Cmd::Run { id, tool, args } => run(&Place::of(repo)?, &id, tool, args).await,
        Cmd::Log { id, last, json } => {
            let entries = log::read(&Place::of(repo)?, id.as_deref(), last);
            if json {
                println!("{}", serde_json::to_string_pretty(&entries)?);
                return Ok(0);
            }
            if entries.is_empty() {
                println!("No calls yet.");
            }
            for e in entries.iter().rev() {
                let what = format!("{}.{}({})", e.extension, e.action, e.args.join(", "));
                let at = crate::sysdetect::fmt_ms_date(e.at);
                let (who, what) = (visible(&e.who), visible(&what));
                println!("{at}  {who:<20} {:<11} {:>6} ms  {what}  {}", e.outcome, e.ms, e.version);
            }
            Ok(0)
        }
        Cmd::Guard { dir, command } => guard::run(dir, &command).await,
    }
}

fn list(place: &Place, as_json: bool) -> Result<i32> {
    let v = view::view(place, None)?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&short(&v))?);
        return Ok(0);
    }
    let all = v["extensions"].as_array().cloned().unwrap_or_default();
    if all.is_empty() {
        println!("No extensions in {FOLDER}. https://gittem.com/docs/guide/extensions/ says how to write one.");
    }
    let s = |v: &serde_json::Value| visible(v.as_str().unwrap_or(""));
    for e in &all {
        let state = match (s(&e["state"]).as_str(), e["runs"].is_null()) {
            ("trusted", _) => "trusted".to_string(),
            ("new", _) => format!("not trusted: a person runs `gm ext trust {}`", s(&e["id"])),
            ("invalid", _) => format!("its manifest has problems: `gm ext validate {}`", s(&e["id"])),
            (_, true) => format!("changed since it was trusted: a person runs `gm ext trust {}`", s(&e["id"])),
            (_, false) => format!(
                "changed since it was trusted: {} runs, as merged on the default branch",
                s(&e["runs"]["version"])
            ),
        };
        println!("{} {}  {state}", s(&e["id"]), s(&e["version"]));
        println!("    {}", s(&e["description"]));
        if let Some(t) = e["tools"].as_array().filter(|t| !t.is_empty()) {
            let name = |t: &serde_json::Value| {
                s(&t["name"]) + if t["approval"] == true { " (a person approves an agent's call)" } else { "" }
            };
            println!("    tools: {}", t.iter().map(name).collect::<Vec<_>>().join(", "));
        }
    }
    Ok(0)
}

/// The list for an agent or a script: what it can call, and what to do about the rest. The hub's
/// API has everything.
fn short(v: &serde_json::Value) -> serde_json::Value {
    let one = |e: &serde_json::Value| {
        let id = e["id"].as_str().unwrap_or("");
        let mut o = serde_json::json!({ "id": id, "state": e["state"], "description": e["description"] });
        for k in ["runs", "tools", "problems"] {
            if !e[k].is_null() {
                o[k] = e[k].clone();
            }
        }
        match e["state"].as_str() {
            Some("trusted") => {}
            Some("invalid") => o["next"] = format!("fix the manifest: gm ext validate {id}").into(),
            _ => o["next"] = format!("ask a person to run `gm ext trust {id}`").into(),
        }
        o
    };
    v["extensions"].as_array().into_iter().flatten().map(one).collect()
}

async fn trust_one(place: &Place, id: &str, merged: bool, yes: bool) -> Result<i32> {
    let f = trust::find(place, id)?;
    let v = if merged { f.merged.as_ref() } else { f.version() };
    let Some(v) = v else { bail!("{id} isn't on the default branch") };
    let m = match &v.manifest {
        Ok(m) => m,
        Err(p) => bail!("{id} can't be trusted, its manifest has problems: {}", p[0]),
    };
    println!("{id} {}: {}", m.version, visible(&m.description));
    match f.changes(v) {
        Some(c) => print!("\nChanged since you trusted it:\n{}\nNow:\n", c.render()),
        None if f.state() == State::Trusted => println!("You trust this version already."),
        None => {}
    }
    print!("{}", trust::summary(m));
    warnings(m).iter().for_each(|w| println!("  note: {w}"));
    println!("  {} files in {FOLDER}/{id}", v.files.len());
    println!("\n{}", permissions::NO_SANDBOX);
    if !yes {
        use std::io::{BufRead, IsTerminal, Write};
        if !std::io::stdin().is_terminal() {
            bail!("nobody to ask: run this in a terminal, or pass --yes");
        }
        print!("Let it run? [y/N] ");
        std::io::stdout().flush()?;
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line)?;
        if !matches!(line.trim().to_lowercase().as_str(), "y" | "yes") {
            println!("Not trusted.");
            return Ok(1);
        }
    }
    super::trust(place, id, &v.hash)?;
    println!("✓ {id} {} can run, until it changes", m.version);
    // Once now, so its tools are known and a broken one shows while a person is looking.
    let pool = Pool::default();
    let started = super::start(&pool, place, id).await;
    pool.shut_down().await;
    match started {
        Ok(t) => {
            let names: Vec<&str> = t.iter().filter_map(|t| t["name"].as_str()).collect();
            println!("  tools: {}", names.join(", "));
            Ok(0)
        }
        Err(e) => {
            println!("  it doesn't start: {e}");
            Ok(1)
        }
    }
}

async fn run(place: &Place, id: &str, tool: Option<String>, mut args: Vec<String>) -> Result<i32> {
    let pool = Pool::default();
    let r = run_in(&pool, place, id, tool, &mut args).await;
    pool.shut_down().await;
    r
}

async fn run_in(pool: &Pool, place: &Place, id: &str, tool: Option<String>, args: &mut Vec<String>) -> Result<i32> {
    let by = detect_agent().map_or(By::You, By::Agent);
    let u = call::usable(place, id).await.inspect_err(|_| {
        let tool = tool.as_deref().unwrap_or("");
        log::write(place, &Entry::new(by.name(), id, "", tool, "not trusted"));
    })?;
    let all = call::tools_of(pool, place, &u).await?;
    let Some(name) = tool.filter(|t| !t.starts_with('-')) else {
        println!("{id}: {}\n", u.manifest.description);
        all.iter().for_each(|t| println!("{}\n", tools::usage(t)));
        return Ok(0);
    };
    let tool = tools::find(&u, &all, &name)?;
    let takes = |n: &str| tool["inputSchema"]["properties"].get(n).is_some();
    if args.iter().any(|a| a == "--help") && !takes("help") {
        println!("{}", tools::usage(tool));
        return Ok(0);
    }
    let as_json = !takes("json") && args.iter().any(|a| a == "--json");
    if as_json {
        args.retain(|a| a != "--json");
    }
    let given = tools::arguments(tool, args)?;
    let v = call::call(pool, place, id, &name, given, by).await?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else if v["isError"] == true {
        eprintln!("{}", call::text(&v));
    } else {
        println!("{}", call::text(&v));
    }
    Ok(i32::from(v["isError"] == true))
}

fn validate(repo: &Path, which: Option<String>, as_json: bool) -> Result<i32> {
    let folder = which.as_ref().map(PathBuf::from).filter(|p| p.join(MANIFEST).is_file());
    let found: Vec<(String, Version)> = match (folder, which) {
        (Some(f), _) => vec![(f.display().to_string(), version::in_folder(&f)?)],
        (None, which) => {
            let mut all = version::working(&Place::of(repo)?.checkout)?;
            match which {
                Some(id) => match all.remove(&id) {
                    Some(v) => vec![(id, v)],
                    None => bail!("no extension `{id}` in {FOLDER}"),
                },
                None => all.into_iter().collect(),
            }
        }
    };
    let ok = found.iter().all(|(_, v)| v.manifest.is_ok());
    if as_json {
        let list: Vec<_> = found
            .iter()
            .map(|(id, v)| {
                let m = v.manifest.as_ref().ok();
                json!({
                    "extension": id,
                    "hash": v.hash,
                    "ok": m.is_some(),
                    "problems": v.manifest.as_ref().err(),
                    "warnings": m.map(warnings),
                    "permissions": m.map(permissions::describe),
                    "note": m.map(|_| permissions::NO_SANDBOX),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&json!({ "ok": ok, "extensions": list }))?);
        return Ok(i32::from(!ok));
    }
    if found.is_empty() {
        println!("No extensions in {FOLDER}.");
    }
    for (id, v) in &found {
        match &v.manifest {
            Ok(m) => {
                println!("{id} {}: the manifest is valid ({} files)", m.version, v.files.len());
                warnings(m).iter().for_each(|w| println!("  note: {w}"));
                print!("{}", permissions::render(m));
                println!("  {}", permissions::NO_SANDBOX);
            }
            Err(problems) => {
                println!("{}: {}", visible(id), if problems.len() == 1 { "1 problem" } else { "problems" });
                problems.iter().for_each(|p| println!("  {p}"));
            }
        }
    }
    Ok(i32::from(!ok))
}
