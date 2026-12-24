//! `gm secrets`: import, sync, list, get, set, unset, trust, log and export.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::audit::audit;
use super::env::{Given, env_for};
use super::store::{Item, Meta, read_items, write_items};
use super::sync::{SyncReport, sync, sync_opts};
use super::{
    Every, POLICY, Policy, PolicyFrom, decide, detect_agent, dir, hash, keystore, load_policy, read_audit, read_meta,
    requests,
};
use crate::text::visible;
use anyhow::{Context, Result, anyhow, bail};

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Propose a gittem.toml from the script, .env.example or mapping you have today.
    ///
    /// Shell, Python, JavaScript and TypeScript scripts, JSON and YAML mappings of variables to
    /// secret names, and .env.example files. gm reads the text only: it doesn't run a script,
    /// ask the secret manager, or open a .env file, and says what it couldn't work out.
    Import {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Write the proposal to gittem.toml instead of printing it (never over one that exists).
        #[arg(long)]
        write: bool,
    },
    /// Fetch the stage's secrets from the source (e.g. AWS Secrets Manager) into the encrypted
    /// store on this machine. Other people's personal secrets are never fetched.
    Sync {
        #[arg(long)]
        stage: Vec<String>,
        /// Every stage in the policy.
        #[arg(long)]
        all: bool,
        /// Only list the names each stage would get (reads no value, writes nothing).
        #[arg(long)]
        dry_run: bool,
    },
    /// Names on this machine per stage (never values), when they were synced, and the policy.
    List {
        #[arg(long)]
        stage: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Print one value (people only, at a terminal).
    Get {
        name: String,
        #[arg(long)]
        stage: Option<String>,
    },
    /// Store a value only on this machine (kept across syncs), read from stdin.
    Set {
        name: String,
        #[arg(long)]
        stage: Option<String>,
    },
    /// Remove a value stored with `set`.
    Unset {
        name: String,
        #[arg(long)]
        stage: Option<String>,
    },
    /// Let agents use the working copy of gittem.toml before it is merged (people only).
    Trust,
    /// Let an agent use the secrets it asked for with `gm run --ask` (people only). Without an
    /// id: what is waiting for an answer.
    Approve {
        id: Option<String>,
        /// Say no, or end an approval given earlier.
        #[arg(long, requires = "id")]
        refuse: bool,
    },
    /// Who used which secrets, when (agents and you).
    Log {
        #[arg(long, default_value_t = 30)]
        last: usize,
    },
    /// Write the stage's variables to a file for a program that only reads .env files (people
    /// only; prefer gm run). The file is written 0600; delete it when done.
    Export {
        #[arg(long)]
        stage: Option<String>,
        #[arg(long)]
        out: PathBuf,
    },
}

fn person_only(what: &str) -> Result<()> {
    if let Some(a) = detect_agent() {
        bail!("{what} is for people, not agents ({a} detected); agents use secrets through gm run");
    }
    Ok(())
}

pub async fn cli(root: &Path, cmd: Cmd) -> Result<i32> {
    // `trust` refuses them itself.
    if detect_agent().is_none() && !matches!(cmd, Cmd::Import { .. } | Cmd::Trust) {
        super::warn_about_policy(root);
    }
    match cmd {
        Cmd::Import { files, write } => super::import::cli(root, &files, write),
        Cmd::Sync { stage, all, dry_run } => {
            let (p, from) = load_policy(root, detect_agent().is_some())?;
            let stages = if all {
                p.stages.clone()
            } else if stage.is_empty() {
                vec![p.default_stage()]
            } else {
                stage
            };
            for s in &stages {
                if !p.stages.is_empty() && !p.stages.contains(s) {
                    bail!("{s} isn't a stage in {POLICY} ({})", p.stages.join(", "));
                }
            }
            if from == PolicyFrom::Working {
                eprintln!("note: {POLICY} has changes not on the default branch; agents keep using the reviewed one");
            }
            if dry_run {
                for r in sync_opts(root, &p, &stages, detect_agent(), true).await? {
                    println!("{}: would get {} names (skipped: {})", r.stage, r.synced, skipped(&r));
                    for n in &r.names {
                        println!("  {n}");
                    }
                    print_remarks(&r);
                }
                return Ok(0);
            }
            let mut code = 0;
            for r in sync(root, &p, &stages, detect_agent()).await? {
                let secs = r.ms as f64 / 1000.0;
                if r.failed.is_empty() {
                    println!("✓ {}: {} secrets synced in {secs:.1}s (skipped: {})", r.stage, r.synced, skipped(&r));
                } else {
                    code = 1;
                    print_failed(&r);
                }
                print_remarks(&r);
                if !r.no_text.is_empty() {
                    println!("· no text value in the source, so left out: {}", some(&r.no_text));
                }
            }
            println!(
                "Run commands with them: gm run -- <command>   (stored encrypted, key in the {})",
                keystore().replace('-', " ")
            );
            Ok(code)
        }
        Cmd::List { stage, json } => {
            let (p, from) = load_policy(root, false)?;
            let stages = stage
                .map(|s| vec![s])
                .unwrap_or_else(|| if p.stages.is_empty() { vec![p.default_stage()] } else { p.stages.clone() });
            if json {
                let v: Vec<_> = stages.iter().filter_map(|s| read_meta(root, s)).collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "policy": from, "keystore": keystore(), "stages": v })
                    )?
                );
                return Ok(0);
            }
            println!(
                "policy: {}",
                match &from {
                    PolicyFrom::Reviewed(r) => format!("reviewed ({r})"),
                    PolicyFrom::Trusted => "trusted working copy".into(),
                    PolicyFrom::Working => "working copy, not reviewed (agents can't use it)".into(),
                }
            );
            for s in stages {
                match read_meta(root, &s) {
                    Some(m) => {
                        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
                        m.names.values().for_each(|n| *by.entry(n.kind.as_str()).or_insert(0) += 1);
                        let kinds: Vec<String> = by.iter().map(|(k, n)| format!("{n} {k}")).collect();
                        println!(
                            "\n{s}: {} names, synced {} ({})",
                            m.names.len(),
                            m.synced_at.map(crate::sysdetect::fmt_ms_date).unwrap_or_else(|| "never".into()),
                            kinds.join(", ")
                        );
                        print_kept(&m.kept);
                        let names: Vec<&String> = m.names.keys().collect();
                        for chunk in names.chunks(4) {
                            println!("  {}", chunk.iter().map(|n| format!("{n:<34}")).collect::<String>().trim_end());
                        }
                    }
                    None => println!("\n{s}: not synced (gm secrets sync --stage {s})"),
                }
            }
            Ok(0)
        }
        Cmd::Get { name, stage } => {
            person_only("gm secrets get")?;
            let (p, _) = load_policy(root, false)?;
            let stage = stage.unwrap_or_else(|| p.default_stage());
            let items = read_items(root, &stage)?;
            let i = items.get(&name).ok_or_else(|| anyhow!("no {name} in {stage}"))?;
            audit(root, &None, "get", &stage, &name, 1, true);
            println!("{}", i.value);
            Ok(0)
        }
        Cmd::Set { name, stage } => {
            person_only("gm secrets set")?;
            let (p, _) = load_policy(root, false)?;
            let stage = stage.unwrap_or_else(|| p.default_stage());
            let mut v = String::new();
            std::io::stdin().read_to_string(&mut v)?;
            let v = v.trim_end_matches(['\n', '\r']).to_string();
            let mut items = read_items(root, &stage)?;
            items.insert(name.clone(), Item { value: v, from: "local".into(), kind: "local".into() });
            let meta = read_meta(root, &stage).unwrap_or(Meta {
                stage: stage.clone(),
                source: "local".into(),
                ..Default::default()
            });
            write_items(root, &stage, &items, meta)?;
            audit(root, &None, "set", &stage, &name, 1, true);
            println!("✓ {name} stored for {stage} on this machine");
            Ok(0)
        }
        Cmd::Unset { name, stage } => {
            person_only("gm secrets unset")?;
            let (p, _) = load_policy(root, false)?;
            let stage = stage.unwrap_or_else(|| p.default_stage());
            let mut items = read_items(root, &stage)?;
            if items.get(&name).is_none_or(|i| i.kind != "local") {
                bail!("{name} isn't a local value in {stage}");
            }
            items.remove(&name);
            write_items(root, &stage, &items, read_meta(root, &stage).unwrap_or_default())?;
            audit(root, &None, "unset", &stage, &name, 1, true);
            println!("✓ removed {name} from {stage}");
            Ok(0)
        }
        Cmd::Trust => {
            person_only("gm secrets trust")?;
            let text = super::working_policy(root)?.context("no `[secrets]` in gittem.toml")?;
            Policy::parse_for_agents(&text)?;
            std::fs::create_dir_all(dir(root))?;
            crate::files::write_private(&dir(root).join("trusted-policy"), hash(&text).as_bytes())?;
            audit(root, &None, "trust", "", &hash(&text), 0, true);
            println!("✓ agents here now use this copy of {POLICY}, until it changes");
            Ok(0)
        }
        Cmd::Approve { id: None, .. } => {
            let open: Vec<_> =
                requests(root).into_iter().filter(|r| r.waiting() || r.active()).map(|r| r.shown()).collect();
            if open.is_empty() {
                println!("No agent is waiting for an answer.");
            }
            for r in open {
                // Its later lines start with a mark, so none passes for another request.
                let command = r.command.replace('\n', "\n        | ");
                if r.tool {
                    println!(
                        "{}  waiting   {} wants to call an extension's tool once\n          {}\n          in {}",
                        r.id, r.who, command, r.folder
                    );
                    continue;
                }
                println!(
                    "{}  {}  {} wants {} ({}, for {})\n          {}\n          in {}",
                    r.id,
                    if r.waiting() { "waiting " } else { "approved" },
                    r.who,
                    r.names.iter().cloned().collect::<Vec<_>>().join(", "),
                    r.stage,
                    if r.every == Every::Run { "this command once" } else { "its session" },
                    command,
                    r.folder
                );
            }
            Ok(0)
        }
        Cmd::Approve { id: Some(id), refuse } => {
            person_only("gm secrets approve")?;
            let r = decide(root, &id, !refuse)?.shown();
            let names = r.names.iter().cloned().collect::<Vec<_>>().join(", ");
            let how = match (r.tool, refuse) {
                (true, false) => "can make this call of",
                (true, true) => "can't make this call of",
                (false, false) => "can use",
                (false, true) => "doesn't get",
            };
            println!("✓ {} {how} {names}", r.who);
            Ok(0)
        }
        Cmd::Log { last } => {
            for e in read_audit(root, last) {
                println!(
                    "{}  {:<18} {:<8} {:<12} {:>4} names  {}{}",
                    crate::sysdetect::fmt_ms_date(e.at),
                    visible(&e.who),
                    e.action,
                    visible(&e.stage),
                    e.names,
                    if e.allowed { "" } else { "DENIED " },
                    visible(&e.detail)
                );
            }
            Ok(0)
        }
        Cmd::Export { stage, out } => {
            person_only("gm secrets export")?;
            let (p, _) = load_policy(root, false)?;
            let stage = stage.unwrap_or_else(|| p.default_stage());
            let target = if out.is_absolute() { out } else { std::env::current_dir()?.join(&out) };
            let Given { items, app, .. } = env_for(root, &p, &stage, target.parent().unwrap_or(root), None)?;
            let mut s = format!(
                "# written by gm secrets export ({stage}{}); prefer `gm run`, and delete this file when done\n",
                app.map(|a| format!(", {a}")).unwrap_or_default()
            );
            s.push_str(&super::envfile::dotenv(&items));
            crate::files::write_private(&target, s.as_bytes())?;
            audit(root, &None, "export", &stage, &target.to_string_lossy(), items.len(), true);
            println!("✓ {} variables written to {} (0600)", items.len(), target.display());
            Ok(0)
        }
    }
}

fn skipped(r: &SyncReport) -> String {
    let each: Vec<String> = r.skipped.iter().map(|(k, n)| format!("{n} {k}")).collect();
    if each.is_empty() { "none".into() } else { each.join(", ") }
}

/// The first few names, and how many more.
fn some(names: &[String]) -> String {
    let more = names.len().saturating_sub(8);
    let first = names.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
    if more > 0 { format!("{first} and {more} more") } else { first }
}

/// A sync that couldn't read everything: what the source said, and what is still here.
fn print_failed(r: &SyncReport) {
    println!("✗ {}: {} secret(s) couldn't be read (skipped: {})", r.stage, r.failed.len(), skipped(r));
    let mut why: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (n, e) in &r.failed {
        why.entry(e).or_default().push(n.clone());
    }
    for (e, names) in why.iter().take(3) {
        println!("  {}: {}", some(names), visible(e));
    }
    if why.len() > 3 {
        println!("  and {} other error(s)", why.len() - 3);
    }
    print_kept(&r.kept);
    let gone: Vec<String> = r.failed.iter().map(|f| f.0.clone()).filter(|n| !r.kept.contains_key(n)).collect();
    if !gone.is_empty() {
        println!("· not on this machine: {}", some(&gone));
    }
}

/// Values from an earlier sync, by when they were read.
fn print_kept(kept: &BTreeMap<String, Option<u64>>) {
    let mut by: BTreeMap<Option<u64>, Vec<String>> = BTreeMap::new();
    for (n, at) in kept {
        by.entry(*at).or_default().push(n.clone());
    }
    for (at, names) in by {
        let when = at.map_or_else(|| "earlier".into(), crate::sysdetect::fmt_ms_date);
        println!("· still the value read {when}: {}", some(&names));
    }
}

/// What a person should look at, though nothing went wrong.
fn print_remarks(r: &SyncReport) {
    let n = &r.look_like_other_stage;
    if !n.is_empty() {
        println!("· shared with every stage, though another stage's name is in the middle: {}", some(n));
    }
    let two: Vec<String> = r.hidden.iter().map(|h| format!("{} is {}, not {}", h.name, h.used, h.instead_of)).collect();
    if !two.is_empty() {
        println!("· two secrets for one name: {}", some(&two));
    }
    if !r.plain.is_empty() {
        println!(
            "· plain values in the policy that a rule for agents matches, but agents get them as they are: {}",
            some(&r.plain)
        );
    }
}
