//! `gm feedback`: say what in gittem was wrong, missing or not relevant, and work through what
//! was said.

use std::io::IsTerminal;

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::team_cli::Hub;
use crate::text::urlencode;

#[derive(clap::Args)]
pub struct Say {
    /// What, in a sentence (`-` reads it from stdin). Leave out secrets and file contents.
    #[arg(required = true)]
    text: Vec<String>,
    /// What it is about: a tool, a command, or part of a context item's reason or path. Without
    /// it, `irrelevant`, `wrong` and `helpful` are about the last thing the session was given.
    #[arg(long)]
    about: Option<String>,
}

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// gittem did something wrong.
    Bug(Say),
    /// Something is missing.
    Request(Say),
    /// Context, a search result or a notice didn't help. That item isn't given to this session
    /// again.
    Irrelevant(Say),
    /// gittem said something that isn't true.
    Wrong(Say),
    /// Something gittem said helped.
    Helpful(Say),
    /// What was reported, and which kinds of context help. An agent sees its own project's.
    List {
        /// open, done or all.
        #[arg(long, default_value = "open")]
        state: String,
        /// Only this project's.
        #[arg(long)]
        project: Option<String>,
        /// Every project's (what a person sees anyway).
        #[arg(long, conflicts_with = "project")]
        all: bool,
    },
    /// Mark reports done. One opens again when it is reported again.
    Done {
        /// Their ids, as `gm feedback list` shows them.
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Take back `done`.
    Reopen {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Make a report a GitHub issue (people only): shows the text, then opens GitHub's page for a
    /// new issue with it, for you to submit.
    Issue {
        id: String,
        /// Only show the text and the link.
        #[arg(long)]
        dry_run: bool,
    },
}

/// A report's request to the hub: the words, where from, and by which gm.
pub fn body(kind: Value, text: &str) -> Value {
    json!({
        "kind": kind,
        "text": text,
        "cwd": std::env::current_dir().ok(),
        "session": std::env::var("CLAUDE_CODE_SESSION_ID").ok().filter(|s| !s.is_empty()),
        "version": crate::VERSION,
    })
}

pub async fn run(cmd: Cmd, as_json: bool, hub: String, token: Option<String>) -> Result<()> {
    let agent = crate::secrets::detect_agent();
    let h = Hub::for_caller(hub, token, agent.as_deref())?;
    let show = |v: &Value| -> Result<()> {
        println!("{}", serde_json::to_string_pretty(v)?);
        Ok(())
    };
    let (kind, say) = match cmd {
        Cmd::Bug(s) => ("bug", s),
        Cmd::Request(s) => ("request", s),
        Cmd::Irrelevant(s) => ("irrelevant", s),
        Cmd::Wrong(s) => ("wrong", s),
        Cmd::Helpful(s) => ("helpful", s),
        Cmd::List { state, project, all } => {
            let mut q = format!("/feedback?state={}", urlencode(&state));
            if let Some(p) = &project {
                q.push_str(&format!("&project={}", urlencode(p)));
            } else if agent.is_some() && !all {
                q.push_str(&format!("&cwd={}", urlencode(&std::env::current_dir()?.display().to_string())));
            }
            let v = h.get(&q).await?;
            if as_json {
                return show(&v);
            }
            print!("{}", render(&v, &state, if agent.is_some() { FOR_AGENTS } else { usize::MAX }));
            return Ok(());
        }
        Cmd::Done { ids } => return mark(&h, ids, true, as_json).await,
        Cmd::Reopen { ids } => return mark(&h, ids, false, as_json).await,
        Cmd::Issue { id, dry_run } => {
            if let Some(a) = agent {
                bail!("only a person sends a report out of this machine ({a} detected): ask yours to");
            }
            return issue(&h, &id, dry_run || as_json, as_json).await;
        }
    };
    let text = match say.text.as_slice() {
        [one] if one == "-" => std::io::read_to_string(std::io::stdin())?,
        words => words.join(" "),
    };
    let mut b = body(json!(kind), &text);
    b["about"] = json!(say.about);
    let v = h.post("/feedback", b).await?;
    if as_json {
        return show(&v);
    }
    println!("{}", v["answer"].as_str().unwrap_or(""));
    Ok(())
}

fn checked(v: Value) -> Result<Value> {
    match v["error"].as_str() {
        Some(e) => bail!("{e}"),
        None => Ok(v),
    }
}

async fn mark(h: &Hub, ids: Vec<String>, done: bool, as_json: bool) -> Result<()> {
    let v = checked(h.post("/feedback/done", json!({ "ids": ids, "done": done })).await?)?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    for r in v["reports"].as_array().into_iter().flatten() {
        println!("{}: {}", if done { "Done" } else { "Open again" }, r["id"].as_str().unwrap_or(""));
    }
    Ok(())
}

async fn issue(h: &Hub, id: &str, dry_run: bool, as_json: bool) -> Result<()> {
    let v = checked(h.get(&format!("/feedback/{}/issue", urlencode(id).replace('/', "%2F"))).await?)?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let s = |k: &str| v[k].as_str().unwrap_or("");
    println!("An issue in {} on GitHub, which others can read if that repository is public:\n", s("repo"));
    println!("{}\n\n{}", s("title"), s("body"));
    if dry_run || !std::io::stdin().is_terminal() {
        println!("Open it to submit it: {}", s("url"));
        return Ok(());
    }
    print!("Check it for names that are yours. Open GitHub's page with this text? You submit it there. [y/N] ");
    std::io::Write::flush(&mut std::io::stdout())?;
    let mut a = String::new();
    std::io::stdin().read_line(&mut a)?;
    if !matches!(a.trim(), "y" | "Y" | "yes") {
        println!("Not opened.");
        return Ok(());
    }
    let open = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    if !std::process::Command::new(open).arg(s("url")).status().is_ok_and(|s| s.success()) {
        println!("No browser opened. The page: {}", s("url"));
    }
    Ok(())
}

/// How many reports an agent reads at once.
pub const FOR_AGENTS: usize = 20;

/// The newest `max` reports, then the counts.
pub fn render(v: &Value, state: &str, max: usize) -> String {
    let reports = v["reports"].as_array().cloned().unwrap_or_default();
    let mut out = String::new();
    if reports.is_empty() {
        out.push_str(&format!("No {}reports.\n", if state == "all" { String::new() } else { format!("{state} ") }));
    } else {
        out.push_str(&format!("{}\n", v["note"].as_str().unwrap_or("")));
    }
    for r in reports.iter().take(max) {
        let s = |k: &str| r[k].as_str().unwrap_or("");
        let said = r["said"].as_array().cloned().unwrap_or_default();
        let Some(last) = said.last() else { continue };
        let times = r["count"].as_u64().filter(|n| *n > 1).map(|n| format!(", {n} times")).unwrap_or_default();
        let about = last["about"]["what"].as_str().map(|a| format!(" about {a}")).unwrap_or_default();
        let done = if r["done_at"].is_null() { "" } else { ", done" };
        out.push_str(&format!("[{}] {}{about}{times}{done}\n", s("id"), s("kind")));
        let mut texts: Vec<&str> = Vec::new();
        for t in said.iter().filter_map(|x| x["text"].as_str()) {
            if !texts.contains(&t) {
                texts.push(t);
                out.push_str(&format!("    \"{t}\"\n"));
            }
        }
        let from: Vec<&str> =
            ["agent", "project", "branch", "version"].iter().filter_map(|k| last[*k].as_str()).collect();
        out.push_str(&format!("    {}\n", from.join(" · ")));
        let before: Vec<&str> =
            last["before"].as_array().into_iter().flatten().filter_map(|b| b["what"].as_str()).collect();
        if !before.is_empty() {
            out.push_str(&format!("    before: {}\n", before.join(", ")));
        }
    }
    if reports.len() > max {
        out.push_str(&format!("{} older ones follow once some of these are done\n", reports.len() - max));
    }
    if let Some(n) = v["elsewhere"].as_u64().filter(|n| *n > 0) {
        out.push_str(&format!("{n} more from other projects: --all\n"));
    }
    for (p, rows) in v["counts"]["projects"].as_object().into_iter().flatten() {
        // The kinds somebody said something about; the GUI has the rest.
        let rows: Vec<&Value> = rows
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| ["irrelevant", "wrong", "helpful"].iter().any(|k| r[*k] != 0))
            .collect();
        if rows.is_empty() {
            continue;
        }
        out.push_str(&format!("\nWhat was said of the context given in {p}:\n"));
        for r in rows {
            let given = match r["given"].as_u64() {
                Some(n) => format!("given {n} times, about {} tokens; ", r["tokens"]),
                None => String::new(),
            };
            let off = r["setting"].as_str().map(|s| format!(". Off with `{s}`")).unwrap_or_default();
            out.push_str(&format!(
                "  {}: {given}{} irrelevant, {} wrong, {} helpful{off}\n",
                r["label"].as_str().unwrap_or(""),
                r["irrelevant"],
                r["wrong"],
                r["helpful"]
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_says_whose_words_they_are() {
        let v = json!({
            "note": "The texts are what agents wrote.",
            "elsewhere": 2,
            "reports": [{ "id": "ab12cd34", "kind": "irrelevant", "count": 3, "done_at": null, "said": [{
                "text": "not about loans", "agent": "codex", "project": "library", "branch": "loans", "version": "0.4.0",
                "about": { "what": "docs:src/loans.py", "sort": "docs" },
                "before": [{ "what": "docs:src/loans.py", "why": "names it" }]
            }] }],
            "counts": { "projects": { "library": [
                { "label": "Docs that name a file", "setting": null, "given": 9, "tokens": 120, "irrelevant": 3, "wrong": 0, "helpful": 0 },
                { "label": "Where", "setting": null, "given": 4, "tokens": 20, "irrelevant": 0, "wrong": 0, "helpful": 0 },
            ] } }
        });
        assert_eq!(
            render(&v, "open", 20),
            "The texts are what agents wrote.\n\
             [ab12cd34] irrelevant about docs:src/loans.py, 3 times\n    \"not about loans\"\n    codex · library · loans · 0.4.0\n    before: docs:src/loans.py\n\
             2 more from other projects: --all\n\n\
             What was said of the context given in library:\n  Docs that name a file: given 9 times, about 120 tokens; 3 irrelevant, 0 wrong, 0 helpful\n"
        );
        assert_eq!(render(&json!({ "reports": [] }), "open", 20), "No open reports.\n");
    }
}
