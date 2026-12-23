//! `gm notes`: the subcommands and what each prints.

use std::path::Path;

use anyhow::{Context, Result, bail};

use super::import::{Imported, found_adr, found_reverts, found_serena, found_sgx, import};
use super::incidents::{found_incidents, repeated};
use super::{DIR, Resolved, Resolver, State, add, anchor_from, clean, follow, load, propose, verify, worth};
use crate::index::CodeIndex;

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Write a note. ANCHOR is `.` (the repository), a folder, a file, `path#Class.method`,
    /// `path:LINE` for the block or function at that line, or a pattern for every place it
    /// matches: `code: datetime.now() in src/app/**`, `text: …` or `regex: …`; or something the
    /// system is made of: `table:orders`, `route:POST /api/loans`, `graphql:loans`, `unit:web`,
    /// `dep:requests`, `env:SMTP_HOST`.
    Add {
        anchor: String,
        /// The note: the first line is its title.
        #[arg(short, long, required_unless_present = "dry_run")]
        message: Option<String>,
        /// decision, rule, gotcha, concept, question or lesson.
        #[arg(long, default_value = "gotcha")]
        kind: String,
        /// What makes it need a look: body, surface or none.
        #[arg(long)]
        watch: Option<String>,
        /// Show what it would be on, and how many places a pattern matches; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Save it even if the pattern matches in a great many files.
        #[arg(long)]
        broad: bool,
    },
    /// The notes for a path (a file or folder, with what holds it and what's inside), or all.
    List {
        path: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Check every note against the code: current, moved, needs a look, or orphaned. Exits 1 when
    /// a note needs a look or is orphaned. --fix follows moved notes.
    Check {
        #[arg(long)]
        fix: bool,
        #[arg(long)]
        json: bool,
    },
    /// Record that a note still holds for the code as it is now (and accept a proposed one).
    Verify { id: String },
    /// Draft the check that enforces a note on a pattern, for `.gittem/checks.yaml`, and say what
    /// breaks it today. It's printed; with --write it's added there turned off, for a person to
    /// turn on in a reviewed change.
    ToCheck {
        id: String,
        #[arg(long)]
        write: bool,
        #[arg(long)]
        json: bool,
    },
    /// Bring in notes written for other tools: sgx's `.sgx/notes/`, Serena's `.serena/memories/`
    /// and architecture decision records (`docs/adr/`, `docs/decisions/`, …); with `--from
    /// reverts`, propose lessons from the last year's reverts, and with `--from incidents`, from
    /// incident write-ups (`docs/postmortems/`, `docs/incidents/`, … or DIR). Each keeps where it came from, so
    /// importing again skips it; the originals are left as they are.
    Import {
        /// sgx, serena, adr, reverts or incidents; sgx, serena and adr by default.
        #[arg(long)]
        from: Option<String>,
        /// The folder of write-ups, with `--from incidents`.
        dir: Option<String>,
        /// Show what would be written, and write nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

pub fn run(repo: &Path, cmd: Cmd) -> Result<i32> {
    let root = crate::up::git_root(repo).unwrap_or_else(|| repo.to_path_buf());
    let idx = CodeIndex::build(&root)?;
    let mut rs = Resolver::new(&root, &idx);
    let (notes, errors) = load(&root);
    for e in &errors {
        eprintln!("gm notes: {e}");
    }
    match cmd {
        Cmd::Import { from, dir, dry_run } => {
            let which = from.as_deref().unwrap_or("all");
            if dir.is_some() && which != "incidents" {
                bail!("a folder goes with --from incidents");
            }
            let mut found = Vec::new();
            if matches!(which, "all" | "sgx") {
                found.extend(found_sgx(&root));
            }
            if matches!(which, "all" | "serena") {
                found.extend(found_serena(&root));
            }
            if matches!(which, "all" | "adr") {
                found.extend(found_adr(&root));
            }
            if which == "reverts" {
                found.extend(found_reverts(&root));
            }
            let mut silent = Vec::new();
            if which == "incidents" {
                let dir = dir.as_deref().map(clean);
                if let Some(d) = dir.as_deref().filter(|d| !root.join(d).is_dir()) {
                    bail!("no folder `{d}`");
                }
                (found, silent) = found_incidents(&root, &idx, dir.as_deref());
            }
            if !matches!(which, "all" | "sgx" | "serena" | "adr" | "reverts" | "incidents") {
                bail!("--from is sgx, serena, adr, reverts or incidents");
            }
            for (file, why) in &silent {
                println!("skipped {file}: {why}");
            }
            if found.is_empty() {
                println!(
                    "{}",
                    if !silent.is_empty() {
                        "Nothing to import."
                    } else if which == "incidents" {
                        "No write-ups found: name their folder, as in `gm notes import --from incidents docs/reviews`."
                    } else if which == "reverts" {
                        "No reverts of code in the last year of history."
                    } else {
                        "No notes to import: no .sgx/notes/, .serena/memories/ or decision records here."
                    }
                );
                return Ok(0);
            }
            let agent = crate::secrets::detect_agent();
            let Imported { wrote, skipped, widened } = import(&mut rs, &notes, found, agent.clone(), dry_run)?;
            for (id, anchor, from) in &wrote {
                if dry_run {
                    println!("would import {from} → a note on `{anchor}`");
                } else {
                    println!("{DIR}/{id}.md: on `{anchor}`, from {from}");
                }
            }
            for w in &widened {
                println!("  anchored wider, its code wasn't found: {w}");
            }
            println!(
                "{} {}{}{}",
                if dry_run { "Would import" } else { "Imported" },
                wrote.len(),
                if skipped > 0 { format!(", {skipped} already imported") } else { String::new() },
                if !dry_run && !wrote.is_empty() && (agent.is_some() || matches!(which, "reverts" | "incidents")) {
                    ". They're proposed: a person accepts each with `gm notes verify`"
                } else {
                    ""
                }
            );
            if !dry_run {
                repeated(&load(&root).0).iter().for_each(|r| println!("\n{}", r.line()));
            }
            Ok(0)
        }
        Cmd::Add { anchor, message, kind, watch, dry_run, broad } => {
            let a = anchor_from(&mut rs, &anchor)?;
            let places = rs.places(&a);
            if dry_run {
                println!("`{}`{}", a.render(), places.as_ref().map(|p| format!(": {}", p.count())).unwrap_or_default());
                for p in places.iter().flat_map(|p| &p.at) {
                    println!("  {p}");
                }
                if let Some(more) = places.as_ref().map(|p| p.total - p.at.len()).filter(|n| *n > 0) {
                    println!("  and {more} more");
                }
                return Ok(0);
            }
            if let Some(p) = &places {
                worth(&a, &kind, p, broad)?;
            }
            let agent = crate::secrets::detect_agent();
            let n = add(&mut rs, &a, &kind, watch.as_deref(), &message.unwrap_or_default(), agent.is_some(), agent)?;
            println!(
                "{DIR}/{}.md: {} note on `{}`{}{}",
                n.id,
                n.front.kind,
                n.front.anchor,
                places.map(|p| format!(", {}", p.count())).unwrap_or_default(),
                if n.proposed() { " (proposed: a person accepts it with `gm notes verify`)" } else { "" }
            );
            Ok(0)
        }
        Cmd::List { path, json } => {
            let path = path.map(|p| clean(&p).trim_end_matches('/').to_string());
            let mut rows = Vec::new();
            for n in &notes {
                let whole = n.anchor().scattered();
                if path.as_ref().is_none_or(|p| whole || n.concerns(p)) {
                    let r = rs.resolve(n);
                    if path.as_ref().is_none_or(|p| r.concerns(n, p)) {
                        rows.push((n, r));
                    }
                }
            }
            if json {
                let v: Vec<_> = rows.iter().map(|(n, r)| serde_json::json!({ "note": n, "state": r })).collect();
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else if rows.is_empty() {
                println!("No notes{}.", path.map(|p| format!(" for {p}")).unwrap_or_default());
            }
            for (n, r) in rows.iter().filter(|_| !json) {
                println!(
                    "{:<9} {:<12} {}{}  {}{}",
                    n.front.kind,
                    r.state.label(),
                    n.front.anchor,
                    r.places.as_ref().map(|p| format!(" ({})", p.count())).unwrap_or_default(),
                    n.title(),
                    if n.proposed() { "  (proposed)" } else { "" }
                );
            }
            Ok(0)
        }
        Cmd::Check { fix, json } => {
            let rows: Vec<Resolved> = notes.iter().map(|n| rs.resolve(n)).collect();
            let followed = if fix { follow(&mut rs, &notes)? } else { vec![] };
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "notes": rows, "followed": followed, "errors": errors, "repeated": repeated(&notes) })
                    )?
                );
            } else {
                for r in &rows {
                    if r.state != State::Current {
                        println!(
                            "{:<12} {}{}  ({})",
                            r.state.label(),
                            r.anchor,
                            r.moved_to.as_ref().map(|m| format!(" → {m}")).unwrap_or_default(),
                            r.why
                        );
                    }
                }
                let count = |s: State| rows.iter().filter(|r| r.state == s).count();
                println!(
                    "{} notes: {} current, {} moved{}, {} need a look, {} orphaned",
                    rows.len(),
                    count(State::Current),
                    count(State::Moved),
                    if fix { format!(" ({} followed)", followed.len()) } else { String::new() },
                    count(State::Changed),
                    count(State::Orphaned)
                );
                repeated(&notes).iter().for_each(|r| println!("\n{}", r.line()));
            }
            Ok(if rows.iter().any(|r| matches!(r.state, State::Changed | State::Orphaned)) || !errors.is_empty() {
                1
            } else {
                0
            })
        }
        Cmd::ToCheck { id, write, json } => {
            let n =
                notes.iter().find(|n| n.id == id || n.front.anchor == id).with_context(|| format!("no note `{id}`"))?;
            let p = propose(&root, n, &rs.places(&n.anchor()).unwrap_or_default(), write)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&p)?);
                return Ok(0);
            }
            if p.written {
                println!("{}: added `{}`, turned off:\n", crate::checks::CONFIG_PATH, p.id);
            } else {
                println!("For `checks:` in {} (`--write` adds it there, turned off):\n", crate::checks::CONFIG_PATH);
            }
            p.yaml.lines().for_each(|l| println!("  {l}"));
            println!(
                "\n{} today{}. {}",
                match p.violations {
                    0 => "Nothing breaks it".to_string(),
                    1 => "1 place breaks it".to_string(),
                    n => format!("{n} places break it"),
                },
                if p.files > 1 { format!(", in {} files", p.files) } else { String::new() },
                if p.violations == 0 { "" } else { &p.advice }
            );
            println!(
                "It enforces nothing until a person commits it {}.",
                if p.written { "with `enabled: true`" } else { "there" }
            );
            Ok(0)
        }
        Cmd::Verify { id } => {
            let n =
                notes.iter().find(|n| n.id == id || n.front.anchor == id).with_context(|| format!("no note `{id}`"))?;
            let v = verify(&mut rs, n, crate::secrets::detect_agent().is_none())?;
            println!(
                "{DIR}/{}.md: verified on `{}`{}",
                v.id,
                v.front.anchor,
                if v.proposed() { " (still proposed: a person accepts it)" } else { "" }
            );
            Ok(0)
        }
    }
}
