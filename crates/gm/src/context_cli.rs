//! `gm context`: the hub's context engine for agents' hooks and from a shell.
//!
//! `gm context hook` is what an agent's hooks run. It reads the hook's JSON on stdin, works out
//! locally what it can (which symbols an edit touches, in the agent's own copy of the file), asks
//! the hub, and prints the answer in the agent's format. It never gets in the agent's way:
//! without a hub, or when the hub is slow, it prints nothing.
//!
//! Its parts: `hooks` answers one hook call, `setup` adds the hooks to an agent's settings, and
//! `shell` reads the shell command lines agents run.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

mod hooks;
mod mcp_here;
mod needs;
mod patience;
pub mod setup;
mod shell;

pub use setup::{hooks_file, install};
pub(crate) use shell::{is_test_command, only_reads, test_runner};

use hooks::hook;

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// For agents' hooks: read the hook's JSON on stdin and answer on stdout in the agent's format.
    /// Prints nothing when there is nothing to say. Without a hub, only snapshots are taken
    /// (`gm worktree snapshots`).
    Hook {
        /// claude, codex or gemini.
        #[arg(long, default_value = "claude")]
        agent: String,
    },
    /// Add gittem's context hooks to an agent's settings (yours, or the project's with --project):
    /// session start, prompt, before reading or editing a file, after an edit, and before
    /// stopping. Agents: claude (Claude Code), codex (Codex), gemini (Gemini CLI).
    Install {
        #[arg(default_value = "claude")]
        agent: String,
        /// This repository's file (`.claude/settings.json`, `.codex/hooks.json`,
        /// `.gemini/settings.json`) instead of yours.
        #[arg(long)]
        project: bool,
        #[arg(long)]
        remove: bool,
    },
    /// Find setup that has silently stopped working: agent rules that never load, and commit
    /// hooks that don't run, with the fix for each. Needs no hub. Exits 1 when it finds any.
    Check {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Every finding about the agent instructions, not only these.
        #[arg(long)]
        all: bool,
        #[arg(long)]
        json: bool,
    },
    /// What an agent would be given at a moment: session-start, prompt, read, edit, edited, stop.
    Show {
        moment: String,
        /// The file read or edited.
        #[arg(long)]
        path: Option<String>,
        /// The prompt, for `prompt` (`-` reads stdin).
        #[arg(long)]
        prompt: Option<String>,
        /// The command, for `failed` and `tests`.
        #[arg(long)]
        command: Option<String>,
        /// What the command printed, for `failed` (`-` reads stdin).
        #[arg(long)]
        output: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// What agents were told: moments, items, reasons, sizes and times.
    Ledger {
        #[arg(long)]
        session: Option<String>,
        #[arg(long, default_value_t = 30)]
        limit: usize,
        #[arg(long)]
        json: bool,
    },
}

fn token(t: Option<String>) -> Option<String> {
    t.or_else(|| {
        std::fs::read_to_string(crate::sysdetect::gittem_dir().join("hub.token")).ok().map(|t| t.trim().to_string())
    })
    .filter(|t| !t.is_empty())
}

async fn ask(hub: &str, token: &str, body: &Value, limit: Duration) -> Option<Value> {
    post(hub, token, "/api/context", body, limit).await
}

/// POST to the hub; None on any failure, as a hook must never fail or hold up the agent. A hub that
/// keeps taking calls without answering them isn't asked again for a while.
async fn post(hub: &str, token: &str, path: &str, body: &Value, limit: Duration) -> Option<Value> {
    let patience = patience::Patience::with(&crate::sysdetect::gittem_dir(), hub);
    if patience.spent() {
        return None;
    }
    let c = reqwest::Client::builder().connect_timeout(Duration::from_millis(300)).timeout(limit).build().ok()?;
    let sent = c.post(format!("{}{path}", hub.trim_end_matches('/'))).bearer_auth(token).json(body).send();
    let answer = async {
        let r = sent.await?;
        if r.status().is_success() { r.json().await.map(Some) } else { Ok(None) }
    };
    match answer.await {
        Ok(v) => {
            patience.answered();
            v
        }
        Err(e) => {
            if e.is_timeout() && !e.is_connect() {
                patience.timed_out();
            }
            None
        }
    }
}

fn moment_name(m: &str) -> String {
    m.replace('-', "_")
}

pub async fn run(cmd: Cmd, hub: String, token_arg: Option<String>) -> anyhow::Result<i32> {
    match cmd {
        Cmd::Hook { agent } => Ok(match Dialect::parse(&agent) {
            Some(d) => hook(&hub, token(token_arg), d).await,
            None => 0,
        }),
        Cmd::Check { path, all, json } => {
            let root = crate::up::git_root(&path).unwrap_or(path);
            let mut found = crate::rules::scan(&root)?.findings;
            found.retain(|f| all || matches!(f.kind.as_str(), "silent" | "hooks"));
            let failed = found.iter().any(|f| f.severity == "warning");
            if json {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "findings": found }))?);
                return Ok(i32::from(failed));
            }
            for f in &found {
                println!("{}: {}\n  {}", f.severity, f.title, f.detail);
                for r in f.rules.iter().take(5) {
                    println!("  {}:{}  {}", r.path, r.line, r.text);
                }
                if f.rules.len() > 5 {
                    println!("  and {} more", f.rules.len() - 5);
                }
            }
            if found.is_empty() {
                println!("Every agent rule can load, and the commit hooks run.");
            }
            Ok(i32::from(failed))
        }
        Cmd::Install { agent, project, remove } => {
            let d = Dialect::parse(&agent).ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown agent {agent}: claude, codex or gemini (others can call the MCP `context` tool)"
                )
            })?;
            let root = if project {
                let top = std::process::Command::new(crate::sysdetect::git())
                    .args(["rev-parse", "--show-toplevel"])
                    .env("GIT_OPTIONAL_LOCKS", "0")
                    .output()?;
                anyhow::ensure!(top.status.success(), "run it inside the repository");
                Some(PathBuf::from(String::from_utf8_lossy(&top.stdout).trim()))
            } else {
                None
            };
            let file = hooks_file(d, root.as_deref());
            let gm =
                if root.is_some() { crate::worktree::integrate::gm() } else { crate::worktree::integrate::gm_path() };
            install(&file, d, &gm, remove)?;
            println!(
                "{} gittem's context hooks {} {}",
                if remove { "Removed" } else { "Added" },
                if remove { "from" } else { "to" },
                file.display()
            );
            if d == Dialect::Codex && !remove {
                println!("Codex runs them once you trust them: /hooks in Codex.");
            }
            Ok(0)
        }
        Cmd::Show { moment, path, prompt, command, output, json: as_json } => {
            let t = token(token_arg).ok_or_else(|| anyhow::anyhow!("no token: pass --token or set GITTEM_TOKEN"))?;
            let given = |a: Option<String>| match a.as_deref() {
                Some("-") => std::io::read_to_string(std::io::stdin()).map(Some),
                _ => Ok(a),
            };
            let (prompt, output) = (given(prompt)?, given(output)?);
            let cwd = std::env::current_dir()?;
            let path = path.map(|p| absolute(&cwd, &p));
            let body = json!({ "moment": moment_name(&moment), "cwd": cwd, "path": path, "prompt": prompt, "command": command, "output": output, "repeat": true, "agent": "cli" });
            let a = ask(&hub, &t, &body, Duration::from_secs(30))
                .await
                .ok_or_else(|| anyhow::anyhow!("no answer from the hub at {hub}"))?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&a)?);
            } else if let Some(d) = a["deny"].as_str() {
                println!("Refused: {d}");
            } else {
                let text = a["text"].as_str().unwrap_or("");
                println!("{}", if text.is_empty() { "Nothing for this moment." } else { text });
                eprintln!("({} ms)", a["ms"]);
            }
            Ok(0)
        }
        Cmd::Ledger { session, limit, json: as_json } => {
            let t = token(token_arg).ok_or_else(|| anyhow::anyhow!("no token: pass --token or set GITTEM_TOKEN"))?;
            let c = reqwest::Client::builder().timeout(Duration::from_secs(10)).build()?;
            let mut url = format!("{}/api/context/ledger?limit={limit}", hub.trim_end_matches('/'));
            if let Some(s) = &session {
                url.push_str(&format!("&session={s}"));
            }
            let r = c.get(url).bearer_auth(&t).send().await.map_err(|e| crate::nohub::explain(&hub, e))?;
            let v: Value = r.json().await?;
            if as_json {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(0);
            }
            for e in v["entries"].as_array().into_iter().flatten() {
                let items: Vec<String> = e["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|i| format!("{} ({} ch)", i["key"].as_str().unwrap_or(""), i["chars"]))
                    .collect();
                println!(
                    "{}  {:<13} {:>4} ms  {:>5} ch  {}{}{}",
                    e["session"].as_str().map(|s| &s[..s.len().min(8)]).unwrap_or("-"),
                    e["moment"].as_str().unwrap_or(""),
                    e["ms"],
                    e["chars"],
                    if e["deny"] == true {
                        "DENIED "
                    } else if e["block"] == true {
                        "BLOCKED "
                    } else {
                        ""
                    },
                    items.join(", "),
                    if e["repeated"].as_u64().unwrap_or(0) > 0 {
                        format!("  (+{} already given)", e["repeated"])
                    } else {
                        String::new()
                    }
                );
            }
            Ok(0)
        }
    }
}

fn absolute(cwd: &Path, p: &str) -> String {
    let pb = Path::new(p);
    if pb.is_absolute() { p.to_string() } else { cwd.join(pb).to_string_lossy().into_owned() }
}

/// Which agent's hooks call: their events, tool names and answers differ.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dialect {
    Claude,
    Codex,
    Gemini,
}

impl Dialect {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "claude" | "claude-code" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "gemini" | "gemini-cli" => Some(Self::Gemini),
            _ => None,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::Gemini => "Gemini CLI",
        }
    }
}
