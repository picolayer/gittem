//! `gm changelog`: its subcommands and what each prints.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::git;

use super::diff::{diff, render_diff};
use super::entries::{add, check, draft, entries};
use super::release::{next_version, release, version_now};
use super::{Bump, DIR, Entry, FILE};

/// `gm changelog`.
#[derive(clap::Subcommand)]
pub enum Cmd {
    /// What the change does to the public surface (the default): declarations, routes and
    /// migrations added, removed or changed, and the version bump that asks for.
    Diff {
        /// Compare with the merge-base of this ref (default: the default branch).
        #[arg(long)]
        base: Option<String>,
        /// Compare this one commit with its parent instead of the working tree with the base.
        #[arg(long)]
        rev: Option<String>,
        /// List every change, not only the first 40.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Fail when the change moves the public surface without an entry, or breaks callers without
    /// an entry that says so. Prints a draft entry to start from.
    Check {
        #[arg(long)]
        base: Option<String>,
        /// List every change, not only the first 40.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// Write an entry for this branch in .gittem/changes/. Without TEXT, writes the draft worked
    /// out from the change, for you to edit.
    Add {
        /// added, changed, deprecated, removed, fixed or security. Default: from the change.
        #[arg(long = "type", short = 't')]
        kind: Option<String>,
        /// It breaks callers (a major bump; minor before 1.0).
        #[arg(long)]
        breaking: bool,
        /// It changes a public signature, but callers keep working.
        #[arg(long, conflicts_with = "breaking")]
        not_breaking: bool,
        /// Package, app or area, in a monorepo.
        #[arg(long)]
        scope: Option<String>,
        /// File name (default: the branch name).
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        base: Option<String>,
        text: Vec<String>,
    },
    /// The entries waiting for the next release, and the version they ask for.
    Pending {
        #[arg(long)]
        json: bool,
    },
    /// Fold the entries into CHANGELOG.md under the next version and delete them.
    Release {
        /// The version (default: worked out from the entries, semantic versioning).
        #[arg(long)]
        version: Option<String>,
        /// Print the section; change nothing.
        #[arg(long)]
        dry_run: bool,
        #[arg(long)]
        json: bool,
    },
}

/// Run `gm changelog`; returns the exit code.
pub fn run(repo: &Path, cmd: Option<Cmd>) -> Result<i32> {
    let root = git::read(repo, &["rev-parse", "--show-toplevel"])
        .map(|s| PathBuf::from(s.trim()))
        .with_context(|| format!("{} is not in a git checkout", repo.display()))?;
    match cmd.unwrap_or(Cmd::Diff { base: None, rev: None, all: false, json: false }) {
        Cmd::Diff { base, rev, all, json } => {
            let d = diff(&root, base.as_deref(), rev.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&d)?);
            } else {
                print!("{}", render_diff(&d, all));
            }
            Ok(0)
        }
        Cmd::Check { base, all, json } => {
            let d = diff(&root, base.as_deref(), None)?;
            let c = check(&root, &d);
            if json {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "diff": d, "check": c }))?);
            } else if c.ok {
                let n = c.entries.len();
                let entries = format!("{n} entr{}", if n == 1 { "y" } else { "ies" });
                if d.bump == Bump::None {
                    println!("changelog: ok ({entries}; the public surface is unchanged)");
                } else {
                    println!("changelog: ok ({entries} for a {}-level change)", d.bump.name());
                }
            } else {
                print!("{}", render_diff(&d, all));
                for p in &c.problems {
                    println!("changelog: {p}");
                }
                if let Some(e) = &c.draft {
                    println!(
                        "\nStart from this draft (edit the text to say what it means for users):\n  gm changelog add -t {}{} \"{}\"",
                        e.kind,
                        if e.breaking == Some(true) { " --breaking" } else { "" },
                        e.text.replace('"', "\\\"")
                    );
                }
            }
            Ok(if c.ok { 0 } else { 1 })
        }
        Cmd::Add { kind, breaking, not_breaking, scope, id, base, text } => {
            let breaking = if breaking {
                Some(true)
            } else if not_breaking {
                Some(false)
            } else {
                None
            };
            let text = text.join(" ");
            let drafted = if text.trim().is_empty() || kind.is_none() {
                draft(&diff(&root, base.as_deref(), None)?)
            } else {
                None
            };
            let mut e =
                Entry { id: id.unwrap_or_default(), kind: kind.clone().unwrap_or_default(), breaking, scope, text };
            if let Some(dr) = drafted {
                if e.kind.is_empty() {
                    e.kind = dr.kind;
                }
                if e.breaking.is_none() && kind.is_none() {
                    e.breaking = dr.breaking;
                }
                if e.text.trim().is_empty() {
                    e.text = dr.text;
                }
            }
            if e.kind.is_empty() {
                bail!("the change has no public surface to draft from: give --type and the text");
            }
            if e.text.trim().is_empty() {
                bail!("give the entry's text");
            }
            let p = add(&root, &e)?;
            println!("{}", p.strip_prefix(&root).unwrap_or(&p).display());
            Ok(0)
        }
        Cmd::Pending { json } => {
            let (es, bad) = entries(&root);
            let bump = es.iter().map(Entry::bump).max().unwrap_or_default();
            let settings = crate::release::settings(&root)?;
            let (cur, cur_from) =
                version_now(&root, &std::fs::read_to_string(root.join(FILE)).unwrap_or_default(), &settings).unzip();
            let next = next_version(cur.unwrap_or((0, 0, 0)), bump);
            let commits = crate::release::commits(&root, &settings);
            let notes = commits.as_ref().map(|c| crate::release::disagreements(c, bump)).unwrap_or_default();
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "entries": es.iter().map(|e| serde_json::json!({ "id": e.id, "type": e.kind, "breaking": e.breaking, "scope": e.scope, "text": e.text })).collect::<Vec<_>>(), "invalid": bad, "bump": bump, "current": cur.map(|(a, b, c)| format!("{a}.{b}.{c}")), "current_from": cur_from, "next": format!("{}.{}.{}", next.0, next.1, next.2), "commits": commits, "notes": notes })
                    )?
                );
            } else {
                for e in &es {
                    println!(
                        "{:<10} {}{}{}",
                        e.kind,
                        if e.breaking == Some(true) { "[breaking] " } else { "" },
                        e.scope.as_deref().map(|s| format!("{s}: ")).unwrap_or_default(),
                        e.text.lines().next().unwrap_or("")
                    );
                }
                for b in &bad {
                    println!("invalid: {b}");
                }
                println!(
                    "{} entr{}; next version {}.{}.{} ({}{})",
                    es.len(),
                    if es.len() == 1 { "y" } else { "ies" },
                    next.0,
                    next.1,
                    next.2,
                    bump.name(),
                    match (&cur, &cur_from) {
                        (Some((a, b, c)), Some(from)) => format!(" from {a}.{b}.{c}, by {from}"),
                        _ => String::new(),
                    }
                );
                if let Some(c) = &commits {
                    println!(
                        "{} commit{} since {}: {} ({} not in the Conventional Commits form)",
                        c.count,
                        if c.count == 1 { "" } else { "s" },
                        c.since,
                        c.bump.name(),
                        c.unreadable
                    );
                }
                for n in &notes {
                    println!("note: {n}");
                }
            }
            Ok(if bad.is_empty() { 0 } else { 1 })
        }
        Cmd::Release { version, dry_run, json } => {
            let r = release(&root, version.as_deref(), dry_run)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
                return Ok(0);
            }
            print!("{}", r.section);
            println!(
                "\n{} {} ({} entries, {} bump)",
                if r.written { "wrote" } else { "would write" },
                r.version,
                r.entries,
                r.bump.name()
            );
            for f in &r.files {
                println!(
                    "{} the version in {}: {} -> {}",
                    if r.written { "set" } else { "would set" },
                    f.path,
                    f.was,
                    r.version
                );
            }
            for n in &r.notes {
                println!("note: {n}");
            }
            if r.written {
                let mut add = vec![FILE.to_string(), DIR.to_string()];
                add.extend(r.files.iter().map(|f| f.path.clone()));
                println!(
                    "\nNext: git add {} && git commit -m \"chore(release): {}\" && git tag -a {} -m \"{}\" && git push origin HEAD {}",
                    add.join(" "),
                    r.tag,
                    r.tag,
                    r.tag,
                    r.tag
                );
            }
            Ok(0)
        }
    }
}
