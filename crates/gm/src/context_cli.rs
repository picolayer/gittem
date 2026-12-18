//! `gm context`: the hub's context engine for agents' hooks and from a shell.
//!
//! `gm context hook` is what an agent's hooks run. It reads the hook's JSON on stdin, works out
//! locally what it can (which symbols an edit touches, in the agent's own copy of the file), asks
//! the hub, and prints the answer in the agent's format. It never gets in the agent's way:
//! without a hub, or when the hub is slow, it prints nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// For agents' hooks: read the hook's JSON on stdin and answer on stdout in the agent's format.
    /// Prints nothing when there is nothing to say or no hub.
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
    /// What an agent would be given at a moment: session-start, prompt, read, edit, edited, stop.
    Show {
        moment: String,
        /// The file read or edited.
        #[arg(long)]
        path: Option<String>,
        /// The prompt, for `prompt` (`-` reads stdin).
        #[arg(long)]
        prompt: Option<String>,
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
    let c = reqwest::Client::builder().connect_timeout(Duration::from_millis(300)).timeout(limit).build().ok()?;
    let r =
        c.post(format!("{}/api/context", hub.trim_end_matches('/'))).bearer_auth(token).json(body).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json().await.ok()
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
        Cmd::Show { moment, path, prompt, json: as_json } => {
            let t = token(token_arg).ok_or_else(|| anyhow::anyhow!("no token: pass --token or set GITTEM_TOKEN"))?;
            let prompt = match prompt.as_deref() {
                Some("-") => {
                    let mut s = String::new();
                    std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                    Some(s)
                }
                p => p.map(String::from),
            };
            let cwd = std::env::current_dir()?;
            let path = path.map(|p| absolute(&cwd, &p));
            let body = json!({ "moment": moment_name(&moment), "cwd": cwd, "path": path, "prompt": prompt, "repeat": true, "agent": "cli" });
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
            let v: Value = c.get(url).bearer_auth(&t).send().await?.json().await?;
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

/// The hook entries, by agent and event: (event, matcher, timeout). Timeouts are in seconds, except
/// Gemini CLI's, which are in milliseconds.
fn hooks_for(d: Dialect) -> &'static [(&'static str, Option<&'static str>, u64)] {
    match d {
        Dialect::Claude => &[
            ("SessionStart", None, 10),
            ("UserPromptSubmit", None, 10),
            ("PreToolUse", Some("Read|Edit|MultiEdit|Write|NotebookEdit|Grep|Bash"), 5),
            ("PostToolUse", Some("Edit|MultiEdit|Write|Bash"), 5),
            ("Stop", None, 30),
        ],
        Dialect::Codex => &[
            ("SessionStart", None, 10),
            ("UserPromptSubmit", None, 10),
            ("PreToolUse", Some("^(Bash|apply_patch)$"), 10),
            ("PostToolUse", Some("^(Bash|apply_patch)$"), 10),
            ("Stop", None, 30),
        ],
        Dialect::Gemini => &[
            ("SessionStart", None, 10_000),
            ("BeforeAgent", None, 10_000),
            (
                "BeforeTool",
                Some("^(read_file|write_file|replace|run_shell_command|grep_search|search_file_content)$"),
                10_000,
            ),
            (
                "AfterTool",
                Some("^(write_file|replace|run_shell_command|read_file|grep_search|search_file_content)$"),
                10_000,
            ),
            ("AfterAgent", None, 30_000),
        ],
    }
}

fn is_ours(cmd: &str) -> bool {
    cmd.contains("context hook")
}

/// The file an agent reads its hooks from: the user's, or the repository's (`project`).
pub fn hooks_file(d: Dialect, project: Option<&Path>) -> PathBuf {
    let home = || PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    match (d, project) {
        (Dialect::Claude, Some(r)) => r.join(".claude/settings.json"),
        (Dialect::Claude, None) => crate::worktree::integrate::claude_settings(),
        (Dialect::Codex, Some(r)) => r.join(".codex/hooks.json"),
        (Dialect::Codex, None) => std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home().join(".codex"))
            .join("hooks.json"),
        (Dialect::Gemini, Some(r)) => r.join(".gemini/settings.json"),
        (Dialect::Gemini, None) => home().join(".gemini/settings.json"),
    }
}

pub fn install(file: &Path, d: Dialect, gm: &str, remove: bool) -> anyhow::Result<()> {
    use crate::worktree::integrate::{read_json_file, write_json_file};
    let mut v = read_json_file(file)?;
    let o = v.as_object_mut().ok_or_else(|| anyhow::anyhow!("{} isn't a JSON object", file.display()))?;
    let hooks = o.entry("hooks").or_insert_with(|| json!({}));
    let h = hooks.as_object_mut().ok_or_else(|| anyhow::anyhow!("`hooks` in {} isn't an object", file.display()))?;
    // Drop ours (and groups left empty), then add them back once.
    for (_, groups) in h.iter_mut() {
        if let Some(a) = groups.as_array_mut() {
            for g in a.iter_mut() {
                if let Some(hs) = g["hooks"].as_array_mut() {
                    hs.retain(|x| !x["command"].as_str().is_some_and(is_ours));
                }
            }
            a.retain(|g| g["hooks"].as_array().is_none_or(|hs| !hs.is_empty()));
        }
    }
    h.retain(|_, g| g.as_array().is_none_or(|a| !a.is_empty()));
    if !remove {
        let cmd = match d {
            Dialect::Claude => format!("{gm} context hook"),
            Dialect::Codex => format!("{gm} context hook --agent codex"),
            Dialect::Gemini => format!("{gm} context hook --agent gemini"),
        };
        for (event, matcher, timeout) in hooks_for(d) {
            let mut g = json!({ "hooks": [{ "type": "command", "command": cmd, "timeout": timeout }] });
            if d == Dialect::Gemini {
                g["hooks"][0]["name"] = json!("gittem context");
            }
            if let Some(m) = matcher {
                g["matcher"] = json!(m);
            }
            let groups = h.entry(event.to_string()).or_insert_with(|| json!([]));
            if let Some(a) = groups.as_array_mut() {
                a.push(g);
            }
        }
    }
    if v["hooks"].as_object().is_some_and(|h| h.is_empty())
        && let Some(o) = v.as_object_mut()
    {
        o.remove("hooks");
    }
    write_json_file(file, &v)
}

/// The symbols around each piece of text in a file: the innermost one at its first and last
/// line, and the top-level ones it covers.
fn touched(file: &str, needles: &[&str]) -> Vec<Value> {
    let Ok(content) = std::fs::read_to_string(file) else { return vec![] };
    let Some(lang) = crate::index::Lang::from_path(Path::new(file)) else { return vec![] };
    let Some(p) = crate::index::parse_source(lang, file, &content) else { return vec![] };
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    let mut push = |s: &crate::index::Symbol| {
        let k = (s.container.clone(), s.name.clone());
        if !out.contains(&k) {
            out.push(k);
        }
    };
    for n in needles.iter().filter(|n| !n.trim().is_empty()) {
        let Some(off) = content.find(n) else { continue };
        let a = content[..off].matches('\n').count() + 1;
        let b = a + n.trim_end_matches('\n').matches('\n').count();
        for l in [a, b] {
            if let Some(s) = crate::index::enclosing(&p.syms, l) {
                push(s);
            }
        }
        for s in p.syms.iter().filter(|s| s.line >= a && s.line <= b && s.container.is_none()) {
            push(s);
        }
    }
    out.truncate(3);
    out.into_iter().map(|(c, n)| json!({ "name": n, "container": c })).collect()
}

/// The edit's text before (`old`) or after it, per tool.
fn edit_texts(tool: &str, input: &Value, old: bool) -> Vec<String> {
    let key = if old { "old_string" } else { "new_string" };
    match tool {
        "Edit" => input[key].as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
        "MultiEdit" => input["edits"]
            .as_array()
            .map(|a| a.iter().filter_map(|e| e[key].as_str().map(String::from)).collect())
            .unwrap_or_default(),
        _ => vec![],
    }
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

/// What one hook call asks the hub: the moment, how long to wait, and the files it is about, each
/// with the text whose symbols it touches.
#[derive(Debug, Default)]
struct Ask {
    moment: &'static str,
    limit: u64,
    files: Vec<(String, Vec<String>)>,
    pattern: Option<String>,
    command: Option<String>,
    output: Option<String>,
}

fn file_ask(moment: &'static str, limit: u64, file: Option<String>, needles: Vec<String>) -> Option<Ask> {
    // Without the file there is nothing to say about it.
    Some(Ask { moment, limit, files: vec![(file?, needles)], ..Default::default() })
}

/// A shell command before it runs: a search, a test run or (`reads`) a file read through the shell.
fn shell_before(cmd: &str, cwd: &Path, reads: bool) -> Option<Ask> {
    if let Some((p, paths)) = shell_search(cmd) {
        if elsewhere(cwd, &paths) {
            return None;
        }
        return Some(Ask { moment: "search", limit: 2, pattern: Some(p), ..Default::default() });
    }
    if is_test_command(cmd) {
        return Some(Ask { moment: "tests", limit: 2, command: Some(cmd.into()), ..Default::default() });
    }
    if reads {
        return file_ask("read", 3, read_target(cmd, cwd), vec![]);
    }
    None
}

fn shell_after(cmd: &str, response: &Value) -> Option<Ask> {
    is_test_command(cmd).then(|| Ask {
        moment: "tested",
        limit: 4,
        command: Some(cmd.into()),
        output: Some(run_output(response)),
        ..Default::default()
    })
}

/// The moment a hook call is, in each agent's own events and tools. None: nothing to ask.
fn ask_for(d: Dialect, v: &Value) -> Option<Ask> {
    let event = v["hook_event_name"].as_str().unwrap_or("");
    let tool = v["tool_name"].as_str().unwrap_or("");
    let input = &v["tool_input"];
    let cwd = PathBuf::from(v["cwd"].as_str().unwrap_or("."));
    let path = |k: &str| input[k].as_str().map(|p| absolute(&cwd, p));
    let command = || match &input["command"] {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")),
        _ => None,
    };
    let lifecycle = |m: &'static str, limit: u64| Some(Ask { moment: m, limit, ..Default::default() });
    match d {
        Dialect::Claude => {
            let file = input["file_path"].as_str().or(input["notebook_path"].as_str()).map(String::from);
            match (event, tool) {
                ("SessionStart", _) => lifecycle("session_start", 8),
                ("UserPromptSubmit", _) => lifecycle("prompt", 8),
                ("PreToolUse", "Grep")
                    if !elsewhere(&cwd, &input["path"].as_str().map(|p| vec![p.to_string()]).unwrap_or_default()) =>
                {
                    Some(Ask {
                        moment: "search",
                        limit: 2,
                        pattern: input["pattern"].as_str().map(String::from),
                        ..Default::default()
                    })
                }
                ("PreToolUse", "Bash") => shell_before(&command()?, &cwd, false),
                ("PreToolUse", "Read") => file_ask("read", 3, file, vec![]),
                ("PreToolUse", "Edit" | "MultiEdit" | "Write" | "NotebookEdit") => {
                    file_ask("edit", 3, file, edit_texts(tool, input, true))
                }
                ("PostToolUse", "Edit" | "MultiEdit" | "Write") => {
                    file_ask("edited", 3, file, edit_texts(tool, input, false))
                }
                ("PostToolUse", "Bash") => shell_after(&command()?, &v["tool_response"]),
                ("Stop", _) => lifecycle("stop", 25),
                _ => None,
            }
        }
        // Codex's shell is `Bash` (files are read through it too) and its edits are `apply_patch`,
        // with the patch in `command`.
        Dialect::Codex => {
            let patch = command().filter(|c| tool == "apply_patch" || c.contains("*** Begin Patch"));
            match (event, tool) {
                ("SessionStart", _) => lifecycle("session_start", 8),
                ("UserPromptSubmit", _) => lifecycle("prompt", 8),
                ("PreToolUse" | "PostToolUse", _) if patch.is_some() => {
                    let before = event == "PreToolUse";
                    let files = patch_files(&patch?, &cwd, before);
                    Some(Ask { moment: if before { "edit" } else { "edited" }, limit: 3, files, ..Default::default() })
                }
                ("PreToolUse", "Bash") => shell_before(&command()?, &cwd, true),
                ("PostToolUse", "Bash") => shell_after(&command()?, &v["tool_response"]),
                ("Stop", _) => lifecycle("stop", 25),
                _ => None,
            }
        }
        Dialect::Gemini => match (event, tool) {
            ("SessionStart", _) => lifecycle("session_start", 8),
            ("BeforeAgent", _) => lifecycle("prompt", 8),
            ("BeforeTool", "read_file") => file_ask("read", 3, path("file_path"), vec![]),
            ("BeforeTool", "grep_search" | "search_file_content")
                if !elsewhere(
                    &cwd,
                    &input["path"]
                        .as_str()
                        .or(input["dir_path"].as_str())
                        .map(|p| vec![p.to_string()])
                        .unwrap_or_default(),
                ) =>
            {
                Some(Ask {
                    moment: "search",
                    limit: 2,
                    pattern: input["pattern"].as_str().map(String::from),
                    ..Default::default()
                })
            }
            ("BeforeTool", "write_file") => file_ask("edit", 3, path("file_path"), vec![]),
            ("BeforeTool", "replace") => file_ask(
                "edit",
                3,
                path("file_path"),
                input["old_string"].as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
            ),
            ("BeforeTool", "run_shell_command") => shell_before(&command()?, &cwd, false),
            ("AfterTool", "write_file") => file_ask("edited", 3, path("file_path"), vec![]),
            ("AfterTool", "replace") => file_ask(
                "edited",
                3,
                path("file_path"),
                input["new_string"].as_str().map(|s| vec![s.to_string()]).unwrap_or_default(),
            ),
            ("AfterTool", "run_shell_command") => shell_after(&command()?, &v["tool_response"]),
            ("AfterAgent", _) => lifecycle("stop", 25),
            _ => None,
        },
    }
}

/// The files an `apply_patch` patch changes, each with its hunks' text as it was (`old`) or will be.
fn patch_files(patch: &str, cwd: &Path, old: bool) -> Vec<(String, Vec<String>)> {
    fn flush(out: &mut [(String, Vec<String>)], hunk: &mut String) {
        if let Some(last) = out.last_mut()
            && !hunk.trim().is_empty()
        {
            last.1.push(std::mem::take(hunk));
        }
        hunk.clear();
    }
    let (mine, theirs) = if old { ('-', '+') } else { ('+', '-') };
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut hunk = String::new();
    for line in patch.lines() {
        let file =
            ["*** Update File: ", "*** Add File: ", "*** Delete File: "].iter().find_map(|p| line.strip_prefix(p));
        if let Some(f) = file {
            flush(&mut out, &mut hunk);
            out.push((absolute(cwd, f.trim()), vec![]));
        } else if line.starts_with("***") || line.starts_with("@@") {
            flush(&mut out, &mut hunk);
        } else if line.starts_with(theirs) {
        } else if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix(mine)) {
            hunk.push_str(rest);
            hunk.push('\n');
        } else if line.is_empty() {
            hunk.push('\n');
        }
    }
    flush(&mut out, &mut hunk);
    out.truncate(3);
    out
}

/// The one file a shell command reads (`cat`, `sed -n`, `head`, `tail`, `nl`, `bat`), after any
/// `cd` before it. None when it reads several, or none that exists.
fn read_target(cmd: &str, cwd: &Path) -> Option<String> {
    let mut dir = cwd.to_path_buf();
    for words in commands(cmd) {
        let w: Vec<&str> =
            words.iter().map(String::as_str).skip_while(|x| x.contains('=') && !x.starts_with('-')).collect();
        let Some(prog) = w.first().map(|p| p.rsplit('/').next().unwrap_or(p)) else { continue };
        if prog == "cd" {
            if let Some(d) = w.get(1) {
                dir = dir.join(d);
            }
            continue;
        }
        if !matches!(prog, "cat" | "head" | "tail" | "nl" | "sed" | "bat" | "less") {
            continue;
        }
        let files: Vec<PathBuf> =
            w[1..].iter().filter(|a| !a.starts_with('-')).map(|a| dir.join(a)).filter(|p| p.is_file()).collect();
        if let [one] = files.as_slice() {
            return Some(one.canonicalize().unwrap_or_else(|_| one.clone()).to_string_lossy().into_owned());
        }
        return None;
    }
    None
}

/// Gemini CLI can't add context before a tool runs, only after it: what the hub says before a
/// call waits here for that call's AfterTool.
fn stash_path(v: &Value) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (v["session_id"].as_str().unwrap_or(""), v["tool_name"].as_str().unwrap_or(""), v["tool_input"].to_string())
        .hash(&mut h);
    crate::sysdetect::gittem_dir().join("state/hook-stash").join(format!("{:016x}", h.finish()))
}

fn stash(v: &Value, text: &str) {
    let p = stash_path(v);
    let Some(dir) = p.parent() else { return };
    let _ = std::fs::create_dir_all(dir);
    // A call that never finished (refused by the agent itself) leaves its note behind for a while.
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|a| a > Duration::from_secs(600)))
            {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let _ = std::fs::write(p, text);
}

fn unstash(v: &Value) -> String {
    let p = stash_path(v);
    let t = std::fs::read_to_string(&p).unwrap_or_default();
    let _ = std::fs::remove_file(p);
    t
}

/// The hub's answer for each of the call's files (or once, without one): the first refusal, the
/// texts joined, and a stop's block.
async fn answer(
    hub: &str,
    token: &str,
    d: Dialect,
    v: &Value,
    a: &Ask,
) -> Option<(Option<String>, String, Option<String>)> {
    let event = v["hook_event_name"].as_str().unwrap_or("");
    let source = v["source"].as_str();
    // After a compaction or a clear the agent no longer has what it was given.
    let reset = event == "SessionStart" && matches!(source, Some("compact" | "clear"));
    let files: Vec<Option<&(String, Vec<String>)>> =
        if a.files.is_empty() { vec![None] } else { a.files.iter().map(Some).collect() };
    let (mut deny, mut texts, mut block, mut any) = (None, Vec::new(), None, false);
    for f in files {
        let symbols = match f {
            Some((file, needles)) if matches!(a.moment, "edit" | "edited") => {
                touched(file, &needles.iter().map(String::as_str).collect::<Vec<_>>())
            }
            _ => vec![],
        };
        let body = json!({
            "moment": a.moment,
            "session": v["session_id"],
            "cwd": v["cwd"],
            "agent": d.name(),
            "path": f.map(|f| f.0.clone()),
            "prompt": v["prompt"],
            "pattern": a.pattern,
            "symbols": symbols,
            "command": a.command,
            "output": a.output,
            "reset": reset,
        });
        let Some(r) = ask(hub, token, &body, Duration::from_secs(a.limit)).await else { continue };
        any = true;
        if deny.is_none() {
            deny = r["deny"].as_str().map(String::from);
        }
        if block.is_none() {
            block = r["block"].as_str().map(String::from);
        }
        if let Some(t) = r["text"].as_str().filter(|t| !t.is_empty()) {
            texts.push(t.to_string());
        }
    }
    any.then(|| (deny, texts.join("\n\n"), block))
}

async fn hook(hub: &str, token: Option<String>, d: Dialect) -> i32 {
    let mut raw = String::new();
    if std::io::Read::read_to_string(&mut std::io::stdin(), &mut raw).is_err() {
        return 0;
    }
    let Ok(v) = serde_json::from_str::<Value>(&raw) else { return 0 };
    let Some(token) = token else { return 0 };
    let event = v["hook_event_name"].as_str().unwrap_or("");
    let held = if d == Dialect::Gemini && event == "AfterTool" { unstash(&v) } else { String::new() };
    let got = match ask_for(d, &v) {
        Some(a) => answer(hub, &token, d, &v, &a).await,
        None => None,
    };
    let (deny, text, block) = got.unwrap_or_default();
    let context = |e: &str, t: &str| json!({ "hookSpecificOutput": { "hookEventName": e, "additionalContext": t } });
    let again = v["stop_hook_active"] != true;
    let out = match (d, event) {
        (Dialect::Claude | Dialect::Codex, "PreToolUse") => match deny {
            Some(r) => {
                json!({ "hookSpecificOutput": { "hookEventName": event, "permissionDecision": "deny", "permissionDecisionReason": r } })
            }
            None if !text.is_empty() => context(event, &text),
            None => return 0,
        },
        // The agent is already going on because of a stop hook: say it once, don't hold it.
        (Dialect::Claude | Dialect::Codex, "Stop") => match block {
            Some(b) if again => json!({ "decision": "block", "reason": b }),
            _ => return 0,
        },
        (Dialect::Gemini, "BeforeTool") => {
            if let Some(r) = deny {
                json!({ "decision": "deny", "reason": r })
            } else {
                if !text.is_empty() {
                    stash(&v, &text);
                }
                return 0;
            }
        }
        (Dialect::Gemini, "AfterTool") => {
            let all = [held.as_str(), text.as_str()]
                .iter()
                .filter(|t| !t.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("\n\n");
            if all.is_empty() {
                return 0;
            }
            context(event, &all)
        }
        // Gemini's way to have the agent go on: deny its stop, with the reason as the next prompt.
        (Dialect::Gemini, "AfterAgent") => match block {
            Some(b) if again => json!({ "decision": "deny", "reason": b }),
            _ => return 0,
        },
        _ if !text.is_empty() => context(event, &text),
        _ => return 0,
    };
    println!("{out}");
    0
}

/// A shell command's output, from the hook's `tool_response`: stdout then stderr, the last 2 MB.
fn run_output(r: &Value) -> String {
    let mut s = match r {
        Value::String(s) => s.clone(),
        _ if r["llmContent"].is_string() => r["llmContent"].as_str().unwrap_or("").to_string(),
        _ => format!("{}\n{}", r["stdout"].as_str().unwrap_or(""), r["stderr"].as_str().unwrap_or("")),
    };
    const MAX: usize = 2 << 20;
    if s.len() > MAX {
        let mut cut = s.len() - MAX;
        while !s.is_char_boundary(cut) {
            cut += 1;
        }
        s.drain(..cut);
    }
    s
}

/// The pattern of a search run through the shell: the first `rg`, `grep`, `egrep`, `fgrep`,
/// `ag`, `ack` or `git grep` in the command line. None for any other command.
#[cfg(test)]
fn search_pattern(cmd: &str) -> Option<String> {
    shell_search(cmd).map(|(p, _)| p)
}

/// Whether a path a search names is in the repository the session works in. A search of files
/// elsewhere (notes in /tmp, another checkout) is about them, not about this code.
fn in_repo(cwd: &Path, p: &str) -> bool {
    let abs = absolute(cwd, p);
    if abs.starts_with(&*cwd.to_string_lossy()) && !p.split('/').any(|s| s == "..") {
        return true;
    }
    let top = std::process::Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    // `..` resolved first: a path that doesn't exist can't be canonicalized.
    let canon = |s: &str| {
        let mut out = PathBuf::new();
        for c in Path::new(s).components() {
            match c {
                std::path::Component::ParentDir => {
                    out.pop();
                }
                std::path::Component::CurDir => {}
                c => out.push(c),
            }
        }
        std::fs::canonicalize(&out).unwrap_or(out)
    };
    top.is_some_and(|t| canon(&abs).starts_with(canon(&t)))
}

/// A search that names only paths outside the repository: nothing to say about it.
fn elsewhere(cwd: &Path, paths: &[String]) -> bool {
    !paths.is_empty() && !paths.iter().any(|p| in_repo(cwd, p))
}

/// A shell search's pattern and the paths it searches (none: the current folder).
fn shell_search(cmd: &str) -> Option<(String, Vec<String>)> {
    for (piped, words) in piped_commands(cmd) {
        if piped {
            continue; // it filters the output of the command before it
        }
        let mut w = words.iter().map(String::as_str).skip_while(|x| x.contains('=') && !x.starts_with('-')).peekable();
        let Some(prog) = w.next() else { continue };
        let prog = prog.rsplit('/').next().unwrap_or(prog);
        let args: Vec<&str> = match prog {
            "rg" | "grep" | "egrep" | "fgrep" | "ag" | "ack" => w.collect(),
            "git" => {
                let rest: Vec<&str> = w.collect();
                match rest.iter().position(|x| *x == "grep") {
                    Some(i) => rest[i + 1..].to_vec(),
                    None => continue,
                }
            }
            _ => continue,
        };
        // Options that take a value as the next word.
        let value: &[&str] = &[
            "-g",
            "--glob",
            "--iglob",
            "-t",
            "--type",
            "-T",
            "--type-not",
            "-A",
            "-B",
            "-C",
            "--context",
            "--after-context",
            "--before-context",
            "-m",
            "--max-count",
            "-f",
            "--file",
            "--max-depth",
            "-M",
            "--max-columns",
            "-j",
            "--threads",
            "--include",
            "--exclude",
            "--exclude-dir",
            "--ignore-file",
            "--color",
            "--colors",
            "--encoding",
            "--sort",
            "--sortr",
        ];
        let rg = prog == "rg"; // rg -r is --replace and -E --encoding; grep's are flags
        let (mut pattern, mut positional) = (None, Vec::new());
        let mut i = 0;
        let mut options = true;
        while i < args.len() {
            let a = args[i];
            if options && a == "--" {
                options = false;
            } else if options && (a == "-e" || a == "--regexp") {
                pattern = pattern.or(args.get(i + 1).map(|s| s.to_string()));
                i += 1;
            } else if let Some(p) = a.strip_prefix("--regexp=").filter(|_| options) {
                pattern = pattern.or(Some(p.to_string()));
            } else if options && a.starts_with('-') && a.len() > 1 {
                let takes = value.contains(&a) || (rg && matches!(a, "-r" | "--replace" | "-E"));
                i += usize::from(takes);
            } else {
                positional.push(a.to_string());
            }
            i += 1;
        }
        // Without -e the first word is the pattern; the rest are paths.
        let pattern = match pattern {
            Some(p) => p,
            None if !positional.is_empty() => positional.remove(0),
            None => return None,
        };
        return Some((pattern, positional));
    }
    None
}

/// Whether a command line runs tests: a test runner, or a package manager's or build tool's test
/// command, anywhere in it.
pub(crate) fn is_test_command(cmd: &str) -> bool {
    commands(cmd).iter().any(|words| {
        let w: Vec<&str> =
            words.iter().map(String::as_str).skip_while(|x| x.contains('=') && !x.starts_with('-')).collect();
        let base = |i: usize| w.get(i).map(|p| p.rsplit('/').next().unwrap_or(p)).unwrap_or("");
        // Wrappers: `uv run pytest`, `python -m pytest`, `npx vitest`, `bundle exec rspec`, `gm run -- …`.
        let mut i = 0;
        loop {
            match (base(i), base(i + 1)) {
                ("uv" | "poetry" | "pdm" | "hatch" | "rye" | "pipenv", "run") | ("bundle", "exec") => i += 2,
                ("timeout", d) if d.starts_with(|c: char| c.is_ascii_digit()) => i += 2,
                ("npx" | "bunx" | "pnpx" | "time" | "nice" | "env", _) => i += 1,
                ("gm", "run") => i += if base(i + 2) == "--" { 3 } else { 2 },
                (p, "-m") if p.starts_with("python") => i += 2,
                _ => break,
            }
            if i >= w.len() {
                return false;
            }
        }
        let (a, b, c) = (base(i), base(i + 1), base(i + 2));
        matches!(
            a,
            "pytest"
                | "py.test"
                | "jest"
                | "vitest"
                | "mocha"
                | "ava"
                | "rspec"
                | "phpunit"
                | "tox"
                | "nox"
                | "unittest"
                | "ctest"
                | "nextest"
        ) || (matches!(a, "cargo") && matches!(b, "test" | "nextest"))
            || (matches!(
                a,
                "go" | "dotnet" | "deno" | "bun" | "mix" | "swift" | "gradle" | "./gradlew" | "mvn" | "sbt" | "zig"
            ) && b == "test")
            || (matches!(a, "npm" | "pnpm" | "yarn")
                && (b == "test" || b == "t" || (b == "run" && c.starts_with("test")) || b.starts_with("test")))
            || (a == "make" && b.starts_with("test"))
            || (a == "gm" && matches!(b, "test" | "coverage"))
    })
}

/// A command line's simple commands, as words: split at unquoted `|`, `;` and `&`; quotes and
/// backslashes as a POSIX shell reads them. `$(…)` and redirections aren't interpreted.
fn commands(line: &str) -> Vec<Vec<String>> {
    piped_commands(line).into_iter().map(|(_, c)| c).collect()
}

/// The commands of a command line, each with whether it reads the one before it through a pipe:
/// `make | grep error` filters make's output and searches nothing.
fn piped_commands(line: &str) -> Vec<(bool, Vec<String>)> {
    let (mut out, mut cmd, mut word) = (Vec::new(), Vec::new(), None::<String>);
    let (mut piped, mut prev) = (false, '\0');
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                for d in it.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    w.push(d);
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                while let Some(d) = it.next() {
                    match d {
                        '"' => break,
                        '\\' => {
                            if let Some(e) = it.next() {
                                if !matches!(e, '"' | '\\' | '$' | '`') {
                                    w.push('\\');
                                }
                                w.push(e);
                            }
                        }
                        _ => w.push(d),
                    }
                }
            }
            '\\' => {
                if let Some(e) = it.next() {
                    word.get_or_insert_with(String::new).push(e);
                }
            }
            '|' | ';' | '&' | '\n' => {
                cmd.extend(word.take());
                if !cmd.is_empty() {
                    out.push((piped, std::mem::take(&mut cmd)));
                }
                // A lone `|` (or `|&`) pipes; `||` runs the next command on its own.
                if !(c == '&' && prev == '|') {
                    piped = c == '|' && prev != '|' && it.peek() != Some(&'|');
                }
            }
            c if c.is_whitespace() => cmd.extend(word.take()),
            c => word.get_or_insert_with(String::new).push(c),
        }
        prev = c;
    }
    cmd.extend(word.take());
    if !cmd.is_empty() {
        out.push((piped, cmd));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_test_command() {
        for yes in [
            "pytest -x tests/test_a.py",
            "uv run pytest -q",
            "python3 -m pytest",
            "cargo test -p gm",
            "cd web && pnpm test",
            "npm run test:unit",
            "go test ./...",
            "npx vitest run",
            "gm test --affected",
            "CI=1 bundle exec rspec spec/a_spec.rb",
            "make test-fast",
            "timeout 600 cargo nextest run",
        ] {
            assert!(is_test_command(yes), "{yes}");
        }
        for no in [
            "cargo build",
            "ls tests",
            "rg pytest",
            "git commit -m 'add tests'",
            "echo pytest",
            "npm install",
            "python -m venv .venv",
        ] {
            assert!(!is_test_command(no), "{no}");
        }
    }

    /// A search of files outside the repository gets nothing; one inside, or of the current
    /// folder, gets its hints.
    #[test]
    fn searches_elsewhere_are_left_alone() {
        let here = std::env::current_dir().unwrap();
        let s = |c: &str| shell_search(c).map(|(_, paths)| elsewhere(&here, &paths));
        assert_eq!(s("rg -n QuerySet /private/tmp/notes"), Some(true));
        // Tests run in crates/gm: three folders up is outside the repository, two is its root.
        assert_eq!(s("grep -rn retry_policy ../../../elsewhere/x.md"), Some(true));
        assert_eq!(s("grep -rn retry_policy ../../docs"), Some(false));
        assert_eq!(s("rg -n QuerySet src/"), Some(false));
        assert_eq!(s("rg QuerySet"), Some(false));
        assert_eq!(s(&format!("rg -e QuerySet {}", here.join("src").display())), Some(false));
        assert_eq!(s("rg -n QuerySet /private/tmp/notes src"), Some(false), "one path in the repository is enough");
        assert_eq!(
            shell_search("rg -t py -C 3 -e parse_file src lib"),
            Some(("parse_file".into(), vec!["src".into(), "lib".into()]))
        );
    }

    #[test]
    fn finds_the_pattern_of_a_shell_search() {
        let p = |c: &str| search_pattern(c);
        assert_eq!(p(r#"rg -n "def flush\(" src/"#).as_deref(), Some(r"def flush\("));
        assert_eq!(p("grep -rn retry_policy . | head -20").as_deref(), Some("retry_policy"));
        assert_eq!(p("cd app && git grep -n 'QuerySet.bulk_create'").as_deref(), Some("QuerySet.bulk_create"));
        assert_eq!(p("rg -t py -C 3 -e parse_file --glob '!tests'").as_deref(), Some("parse_file"));
        assert_eq!(p("rg -r X foo").as_deref(), Some("foo"));
        assert_eq!(p("LC_ALL=C grep -E 'a|b' x").as_deref(), Some("a|b"));
        assert_eq!(p("git -C repo grep -w Batcher").as_deref(), Some("Batcher"));
        assert_eq!(p("rg -- -weird").as_deref(), Some("-weird"));
        // A grep reading a pipe filters the output before it; it searches nothing.
        assert_eq!(p("claude plugin validate . 2>&1 | grep -E 'ICON|warn'"), None);
        assert_eq!(p("cargo test |& grep FAILED"), None);
        assert_eq!(p("make || grep -rn retry_policy src").as_deref(), Some("retry_policy"));
        assert_eq!(p("echo 'a | b' && rg QuerySet").as_deref(), Some("QuerySet"));
        for none in ["ls -la", "cargo test", "echo grep foo", "git log --grep fix", "pytest -k grep"] {
            assert_eq!(p(none), None, "{none}");
        }
    }

    /// The plugins' hooks are the ones `gm context install` writes, run through the plugin's
    /// launcher with each agent's variable for the plugin's folder.
    #[test]
    fn plugin_hooks_match_the_installed_ones() {
        for (file, d, root) in [
            (
                include_str!("../../../plugins/gittem/hooks/hooks.json"),
                Dialect::Claude,
                "\"${CLAUDE_PLUGIN_ROOT}/scripts/gm\" context hook",
            ),
            (
                include_str!("../../../plugins/gittem/hooks/codex.json"),
                Dialect::Codex,
                "\"${PLUGIN_ROOT}/scripts/gm\" context hook --agent codex",
            ),
            (
                include_str!("../../../plugins/gemini/hooks/hooks.json"),
                Dialect::Gemini,
                "\"${extensionPath}/scripts/gm\" context hook --agent gemini",
            ),
        ] {
            let v: Value = serde_json::from_str(file).unwrap();
            let h = v["hooks"].as_object().unwrap();
            let table = hooks_for(d);
            assert_eq!(h.len(), table.len(), "{}", d.name());
            for (event, matcher, timeout) in table {
                let g = &h[*event][0];
                assert_eq!(g["matcher"].as_str(), *matcher, "{} {event}", d.name());
                assert_eq!(g["hooks"][0]["timeout"].as_u64(), Some(*timeout), "{} {event}", d.name());
                assert_eq!(g["hooks"][0]["command"].as_str(), Some(root), "{} {event}", d.name());
            }
        }
        assert_eq!(
            include_str!("../../../plugins/gittem/scripts/gm"),
            include_str!("../../../plugins/gemini/scripts/gm"),
            "one launcher for every plugin"
        );
    }

    #[test]
    fn installs_hooks_once_and_removes_only_ours() {
        let dir = std::env::temp_dir().join(format!("gm-ctx-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.json");
        std::fs::write(
            &f,
            r#"{"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"gm inbox --pending --ack"}]}]}}"#,
        )
        .unwrap();
        install(&f, Dialect::Claude, "gm", false).unwrap();
        install(&f, Dialect::Claude, "gm", false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["model"], "x");
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2, "theirs and ours, once");
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "Read|Edit|MultiEdit|Write|NotebookEdit|Grep|Bash");
        assert_eq!(v["hooks"]["PostToolUse"][0]["matcher"], "Edit|MultiEdit|Write|Bash");
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 1);
        install(&f, Dialect::Claude, "gm", true).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert!(v["hooks"].get("PreToolUse").is_none());
        std::fs::write(&f, "{}").unwrap();
        install(&f, Dialect::Claude, "gm", false).unwrap();
        install(&f, Dialect::Claude, "gm", true).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap().trim(), "{}", "nothing left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn installs_for_codex_and_gemini() {
        let dir = std::env::temp_dir().join(format!("gm-ctx-a-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("hooks.json");
        // Another tool's hooks stay.
        std::fs::write(
            &f,
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"rex session-start"}]}]}}"#,
        )
        .unwrap();
        install(&f, Dialect::Codex, "gm", false).unwrap();
        install(&f, Dialect::Codex, "gm", false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v["hooks"]["SessionStart"].as_array().unwrap().len(), 2);
        assert!(
            v["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
                .as_str()
                .unwrap()
                .ends_with("context hook --agent codex")
        );
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "^(Bash|apply_patch)$");
        let g = dir.join("settings.json");
        std::fs::write(&g, r#"{"general":{"vimMode":true}}"#).unwrap();
        install(&g, Dialect::Gemini, "gm", false).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&g).unwrap()).unwrap();
        assert_eq!(v["general"]["vimMode"], true);
        assert_eq!(v["hooks"]["AfterAgent"][0]["hooks"][0]["timeout"], 30_000, "milliseconds");
        assert!(v["hooks"]["BeforeTool"][0]["matcher"].as_str().unwrap().contains("read_file"));
        install(&g, Dialect::Gemini, "gm", true).unwrap();
        assert_eq!(std::fs::read_to_string(&g).unwrap().trim(), "{\n  \"general\": {\n    \"vimMode\": true\n  }\n}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_codex_and_gemini_calls() {
        let dir = std::env::temp_dir().join(format!("gm-ctx-d-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.py"), "class Batcher:\n    def flush(self):\n        return 1\n").unwrap();
        let cwd = dir.to_str().unwrap();
        let file = dir.join("src/a.py").canonicalize().unwrap().to_string_lossy().into_owned();
        // Codex: a patch, before and after.
        let patch = "*** Begin Patch\n*** Update File: src/a.py\n@@ class Batcher:\n     def flush(self):\n-        return 1\n+        return 2\n*** Add File: src/b.py\n+x = 1\n*** End Patch\n";
        let v = json!({ "hook_event_name": "PreToolUse", "tool_name": "apply_patch", "cwd": cwd, "tool_input": { "command": patch } });
        let a = ask_for(Dialect::Codex, &v).unwrap();
        assert_eq!(a.moment, "edit");
        assert_eq!(a.files.len(), 2);
        assert_eq!(a.files[0].1, vec!["    def flush(self):\n        return 1\n".to_string()]);
        assert_eq!(
            touched(&a.files[0].0, &a.files[0].1.iter().map(String::as_str).collect::<Vec<_>>()),
            vec![json!({ "name": "flush", "container": "Batcher" })]
        );
        let v = json!({ "hook_event_name": "PostToolUse", "tool_name": "apply_patch", "cwd": cwd, "tool_input": { "command": patch } });
        assert_eq!(
            ask_for(Dialect::Codex, &v).unwrap().files[0].1,
            vec!["    def flush(self):\n        return 2\n".to_string()]
        );
        // Codex reads files through the shell.
        let v = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": cwd, "tool_input": { "command": "cd src && sed -n '1,200p' a.py" } });
        let a = ask_for(Dialect::Codex, &v).unwrap();
        assert_eq!((a.moment, a.files[0].0.as_str()), ("read", file.as_str()));
        let v = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": cwd, "tool_input": { "command": "rg -n flush src" } });
        assert_eq!(ask_for(Dialect::Codex, &v).unwrap().pattern.as_deref(), Some("flush"));
        let v = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": cwd, "tool_input": { "command": "ls src" } });
        assert!(ask_for(Dialect::Codex, &v).is_none());
        let v = json!({ "hook_event_name": "PostToolUse", "tool_name": "Bash", "cwd": cwd, "tool_input": { "command": "pytest -q" }, "tool_response": "1 failed" });
        assert_eq!(ask_for(Dialect::Codex, &v).unwrap().output.as_deref(), Some("1 failed"));
        // Gemini CLI.
        let v = json!({ "hook_event_name": "BeforeTool", "tool_name": "read_file", "cwd": cwd, "tool_input": { "file_path": "src/a.py" } });
        let a = ask_for(Dialect::Gemini, &v).unwrap();
        assert_eq!(a.moment, "read");
        assert!(a.files[0].0.ends_with("src/a.py"));
        let v = json!({ "hook_event_name": "BeforeTool", "tool_name": "replace", "cwd": cwd, "tool_input": { "file_path": "src/a.py", "old_string": "        return 1\n", "new_string": "        return 3\n" } });
        let a = ask_for(Dialect::Gemini, &v).unwrap();
        assert_eq!((a.moment, a.files[0].1.clone()), ("edit", vec!["        return 1\n".to_string()]));
        let v = json!({ "hook_event_name": "AfterTool", "tool_name": "run_shell_command", "cwd": cwd, "tool_input": { "command": "go test ./..." }, "tool_response": { "llmContent": "FAIL x", "returnDisplay": "FAIL x" } });
        assert_eq!(ask_for(Dialect::Gemini, &v).unwrap().output.as_deref(), Some("FAIL x"));
        for (e, m) in [("SessionStart", "session_start"), ("BeforeAgent", "prompt"), ("AfterAgent", "stop")] {
            assert_eq!(ask_for(Dialect::Gemini, &json!({ "hook_event_name": e, "cwd": cwd })).unwrap().moment, m);
        }
        // What Gemini is told before a call waits for that call to finish.
        let v = json!({ "session_id": format!("t-{}", uuid::Uuid::new_v4()), "tool_name": "read_file", "tool_input": { "file_path": "src/a.py" } });
        stash(&v, "note");
        assert_eq!(unstash(&v), "note");
        assert_eq!(unstash(&v), "", "once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_the_symbols_an_edit_touches() {
        let dir = std::env::temp_dir().join(format!("gm-ctx-t-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a.py");
        std::fs::write(&f, "class Batcher:\n    def flush(self):\n        return 1\n\n    def size(self):\n        return 2\n\ndef helper():\n    pass\n").unwrap();
        let t = touched(f.to_str().unwrap(), &["        return 1\n"]);
        assert_eq!(t, vec![json!({ "name": "flush", "container": "Batcher" })]);
        let t = touched(f.to_str().unwrap(), &["def helper():\n    pass"]);
        assert_eq!(t[0]["name"], "helper");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
