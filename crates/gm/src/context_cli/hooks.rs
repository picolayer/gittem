//! `gm context hook`: one hook call, read in the agent's own events and tools, asked of the hub
//! with what the edit touches, and answered in the agent's format.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::shell::{elsewhere, is_test_command, only_reads, read_target, shell_search};
use super::{Dialect, absolute, ask};
use crate::testruns::folder;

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

/// What one hook call asks the hub: the moment, how long to wait, and the files it is about, each
/// with the text whose symbols it touches.
#[derive(Debug, Default)]
struct Ask {
    moment: &'static str,
    limit: u64,
    files: Vec<(String, Vec<String>)>,
    pattern: Option<String>,
    /// Where a search looks: its paths, and the globs or file types it's limited to.
    paths: Vec<String>,
    kinds: Vec<String>,
    command: Option<String>,
    output: Option<String>,
    /// Whether the shell command failed, when the agent's hook says.
    failed: Option<bool>,
    /// What a shell command did outside the repository.
    effects: Vec<crate::effects::Effect>,
    /// The folder a shell search runs in, when a `cd` came before it.
    dir: Option<PathBuf>,
}

fn file_ask(moment: &'static str, limit: u64, file: Option<String>, needles: Vec<String>) -> Option<Ask> {
    // Without the file there is nothing to say about it.
    Some(Ask { moment, limit, files: vec![(file?, needles)], ..Default::default() })
}

/// A shell command before it runs: a search, a test run, (`reads`) a file read through the shell,
/// or work in another checkout, which the hub looks at first to tell later what it changed there.
fn shell_before(cmd: &str, cwd: &Path, reads: bool) -> Option<Ask> {
    if let Some(s) = shell_search(cmd, cwd) {
        // Where it searches isn't known: nothing said is better than something about other files.
        let dir = s.dir?;
        if elsewhere(&dir, &s.paths) {
            return None;
        }
        let (paths, kinds) = (s.paths, s.kinds);
        let pattern = Some(s.pattern);
        return Some(Ask { moment: "search", limit: 2, pattern, paths, kinds, dir: Some(dir), ..Default::default() });
    }
    if crate::similar::opening(cmd, cwd).is_some() {
        return Some(Ask { moment: "filing", limit: 4, command: Some(cmd.into()), ..Default::default() });
    }
    if is_test_command(cmd) {
        return Some(Ask { moment: "tests", limit: 2, command: Some(cmd.into()), ..Default::default() });
    }
    if let Some(f) = read_target(cmd, cwd).filter(|_| reads) {
        return file_ask("read", 3, Some(f), vec![]);
    }
    let here = folder::checkout(cwd);
    let leaves =
        || folder::worked(cmd, cwd).folders.iter().any(|d| folder::checkout(d).is_some_and(|c| Some(c) != here));
    (!only_reads(cmd) && leaves()).then(|| Ask {
        moment: "before",
        limit: 2,
        command: Some(cmd.into()),
        ..Default::default()
    })
}

/// A shell command after it ran: a test run's output, what it did outside the repository (a
/// container started, a pull request opened) or undid, how it failed, and, unless it only read,
/// which of the checkout's files it changed (the hub looks): agents edit through the shell too.
fn shell_after(cmd: &str, cwd: &Path, ended: Ended) -> Option<Ask> {
    let Ended { failed, output } = ended;
    // One command that failed made nothing; of several, the ones before it may have.
    let one = failed == Some(true) && crate::text::shell_commands(cmd).len() == 1;
    let effects =
        if one { vec![] } else { crate::effects::recognize_in(cmd, &output, failed == Some(false), Some(cwd)) };
    let effects = crate::effects::locate(effects, cmd, cwd);
    if is_test_command(cmd) {
        return Some(Ask {
            moment: "tested",
            limit: 4,
            command: Some(cmd.into()),
            output: Some(output),
            failed,
            effects,
            ..Default::default()
        });
    }
    if failed == Some(true) {
        return Some(Ask {
            moment: "failed",
            limit: 3,
            command: Some(cmd.into()),
            output: Some(ends(&output)),
            failed,
            effects,
            ..Default::default()
        });
    }
    (!effects.is_empty() || crate::effects::may_undo(cmd) || !only_reads(cmd)).then(|| Ask {
        moment: "did",
        limit: 2,
        command: Some(cmd.into()),
        // What the agent's hook doesn't call a success may still have failed.
        output: failed.is_none().then(|| ends(&output)),
        failed,
        effects,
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
    // A turn no person typed (a background task's notification) asks nothing.
    let prompt = || {
        let typed = v["prompt"].as_str().is_none_or(|p| crate::hub::context::human_text(p).is_some());
        if typed { lifecycle("prompt", 8) } else { None }
    };
    // Its context was just summarized: what the task needs, not the session's start again.
    let start = || lifecycle(if v["source"] == "compact" { "compacted" } else { "session_start" }, 8);
    match d {
        Dialect::Claude => {
            let file = input["file_path"].as_str().or(input["notebook_path"].as_str()).map(String::from);
            match (event, tool) {
                ("SessionStart", _) => start(),
                ("UserPromptSubmit", _) => prompt(),
                ("PreToolUse", "Grep")
                    if !elsewhere(&cwd, &input["path"].as_str().map(|p| vec![p.to_string()]).unwrap_or_default()) =>
                {
                    Some(Ask {
                        moment: "search",
                        limit: 2,
                        pattern: input["pattern"].as_str().map(String::from),
                        paths: input["path"].as_str().map(String::from).into_iter().collect(),
                        kinds: ["glob", "type"].iter().filter_map(|k| input[k].as_str()).map(String::from).collect(),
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
                ("PostToolUse", "Bash") => shell_after(&command()?, &cwd, ended(d, v)?),
                // Claude Code's own event for a call that failed: a command that exits with an error.
                ("PostToolUseFailure", "Bash") => shell_after(&command()?, &cwd, ended(d, v)?),
                // Something it waits for will wake it: it isn't done, and stops again later.
                ("Stop", _) if waits(v) => None,
                ("Stop", _) => lifecycle("stop", 25),
                _ => None,
            }
        }
        // Codex's shell is `Bash` (files are read through it too) and its edits are `apply_patch`,
        // with the patch in `command`.
        Dialect::Codex => {
            let patch = command().filter(|c| tool == "apply_patch" || c.contains("*** Begin Patch"));
            match (event, tool) {
                ("SessionStart", _) => start(),
                ("UserPromptSubmit", _) => prompt(),
                ("PreToolUse" | "PostToolUse", _) if patch.is_some() => {
                    let before = event == "PreToolUse";
                    let files = patch_files(&patch?, &cwd, before);
                    Some(Ask { moment: if before { "edit" } else { "edited" }, limit: 3, files, ..Default::default() })
                }
                ("PreToolUse", "Bash") => shell_before(&command()?, &cwd, true),
                ("PostToolUse", "Bash") => shell_after(&command()?, &cwd, ended(d, v)?),
                ("Stop", _) => lifecycle("stop", 25),
                _ => None,
            }
        }
        Dialect::Gemini => match (event, tool) {
            ("SessionStart", _) => start(),
            // It can't be told anything as it summarizes: the hook keeps it for the next call.
            ("PreCompress", _) => lifecycle("compacted", 8),
            ("BeforeAgent", _) => prompt(),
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
                    paths: ["path", "dir_path"]
                        .iter()
                        .find_map(|k| input[k].as_str())
                        .map(String::from)
                        .into_iter()
                        .collect(),
                    kinds: ["include", "include_pattern", "glob"]
                        .iter()
                        .filter_map(|k| input[k].as_str())
                        .map(String::from)
                        .collect(),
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
            ("AfterTool", "run_shell_command") => shell_after(&command()?, &cwd, ended(d, v)?),
            ("AfterAgent", _) => lifecycle("stop", 25),
            _ => None,
        },
    }
}

/// Whether the agent has work in flight that wakes it when it ends. A server or a watcher in the
/// background never does.
fn waits(v: &Value) -> bool {
    v["background_tasks"].as_array().into_iter().flatten().any(|t| {
        let ended = matches!(
            t["status"].as_str().unwrap_or(""),
            "completed" | "failed" | "killed" | "stopped" | "cancelled" | "canceled" | "idle"
        );
        let shell = t["type"] == "shell";
        !ended && !(shell && t["command"].as_str().is_some_and(stays))
    })
}

/// Whether a command line is one that runs until it's stopped, by its first words.
fn stays(cmd: &str) -> bool {
    const SERVERS: &[&str] = &[
        "dev",
        "serve",
        "server",
        "start",
        "watch",
        "preview",
        "up",
        "runserver",
        "http.server",
        "port-forward",
        "uvicorn",
        "gunicorn",
        "vite",
        "nodemon",
        "storybook",
        "hub",
    ];
    crate::text::shell_commands(cmd).iter().any(|c| {
        let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
        let rest = crate::text::peel(&words, false).rest;
        let named = |w: &&str| SERVERS.contains(&w.split(':').next().unwrap_or(w));
        rest.iter().take(3).any(named)
            || rest.iter().any(|w| matches!(*w, "--watch" | "--follow"))
            || (matches!(rest.first(), Some(&("tail" | "docker" | "kubectl" | "journalctl"))) && rest.contains(&"-f"))
    })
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

/// Gemini CLI can't add context before a tool runs, only after it: what the hub says before a
/// call waits here for that call's AfterTool.
fn stash_path(v: &Value) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (v["session_id"].as_str().unwrap_or(""), v["tool_name"].as_str().unwrap_or(""), v["tool_input"].to_string())
        .hash(&mut h);
    crate::sysdetect::gittem_dir().join("state/hook-stash").join(format!("{:016x}", h.finish()))
}

/// Keep `text` for the hook call that follows `v`'s tool call. Best effort, like everything a
/// hook does: a failure here must not fail or slow the agent's call, so errors are ignored.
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
    let reset = a.moment == "compacted" || (event == "SessionStart" && source == Some("clear"));
    let files: Vec<Option<&(String, Vec<String>)>> =
        if a.files.is_empty() { vec![None] } else { a.files.iter().map(Some).collect() };
    let (mut deny, mut texts, mut block, mut any) = (None, Vec::new(), None, false);
    // Where teammates' messages come up, the reply names the MCP tools only if the agent has them.
    let mcp = matches!(a.moment, "session_start" | "stop").then(|| {
        let cwd = PathBuf::from(v["cwd"].as_str().unwrap_or("."));
        let root = crate::git::read_trimmed(&cwd, &["rev-parse", "--show-toplevel"]).map(PathBuf::from).unwrap_or(cwd);
        super::mcp_here::gittem_mcp(d, &root)
    });
    // The limit is for the whole call, however many files a patch touches.
    let until = std::time::Instant::now() + Duration::from_secs(a.limit);
    for f in files {
        let left = until.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            break;
        }
        let symbols = match f {
            Some((file, needles)) if matches!(a.moment, "edit" | "edited") => {
                touched(file, &needles.iter().map(String::as_str).collect::<Vec<_>>())
            }
            _ => vec![],
        };
        let body = json!({
            "moment": a.moment,
            "session": v["session_id"],
            "cwd": a.dir.as_ref().map_or_else(|| v["cwd"].clone(), |d| json!(d)),
            "agent": d.name(),
            "path": f.map(|f| f.0.clone()),
            "prompt": v["prompt"],
            "pattern": a.pattern,
            "paths": a.paths,
            "kinds": a.kinds,
            "symbols": symbols,
            "command": a.command,
            "output": a.output,
            "failed": a.failed,
            "reset": reset,
            "mcp": mcp,
            "effects": a.effects,
            "agent_id": v["agent_id"],
            "all_done": v["background_tasks"].is_array(),
        });
        let Some(r) = ask(hub, token, &body, left).await else { continue };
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

pub(super) async fn hook(hub: &str, token: Option<String>, d: Dialect) -> i32 {
    let mut raw = String::new();
    if std::io::Read::read_to_string(&mut std::io::stdin(), &mut raw).is_err() {
        return 0;
    }
    let Ok(v) = serde_json::from_str::<Value>(&raw) else { return 0 };
    let event = v["hook_event_name"].as_str().unwrap_or("");
    let mut held = Vec::new();
    if d == Dialect::Gemini && matches!(event, "BeforeAgent" | "AfterTool") {
        held.push(unstash(&json!({ "session_id": v["session_id"] })));
    }
    if d == Dialect::Gemini && event == "AfterTool" {
        held.push(unstash(&v));
    }
    // What a shell command needs (a container engine) is made sure of before it runs, and what it
    // started is read after. That runs alongside the context, so both fit in the hook's time limit.
    let asked = async {
        let (token, a) = (token.as_deref()?, ask_for(d, &v)?);
        answer(hub, token, d, &v, &a).await
    };
    let needs = async {
        let (Some(token), Some(cmd)) = (token.as_deref(), super::needs::shell_command(&v)) else {
            return (None, Vec::new());
        };
        match event {
            "PreToolUse" | "BeforeTool" => super::needs::before(hub, token, d, &v, &cmd).await,
            "PostToolUse" | "PostToolUseFailure" | "AfterTool" => {
                super::needs::after(hub, token, &v, &cmd).await;
                (None, Vec::new())
            }
            _ => (None, Vec::new()),
        }
    };
    let (got, (refuse, mut notes), kept) = tokio::join!(asked, needs, kept(d, &v));
    notes.extend(kept);
    let (mut deny, mut text, block) = got.unwrap_or_default();
    deny = refuse.or(deny);
    if !notes.is_empty() {
        text = [notes.join("\n"), text].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    }
    held.push(text);
    let text = held.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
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
        (Dialect::Gemini, "PreCompress") => {
            if !text.is_empty() {
                stash(&json!({ "session_id": v["session_id"] }), &text);
            }
            return 0;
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

/// Around a shell command that throws away uncommitted work: a snapshot before it, and after it
/// what is gone and how to get it back. It needs no hub.
async fn kept(d: Dialect, v: &Value) -> Vec<String> {
    let Some(cmd) = super::needs::shell_command(v) else { return vec![] };
    let before = match v["hook_event_name"].as_str() {
        Some("PreToolUse" | "BeforeTool") => true,
        Some("PostToolUse" | "PostToolUseFailure" | "AfterTool") => false,
        _ => return vec![],
    };
    let cwd = PathBuf::from(v["cwd"].as_str().unwrap_or("."));
    let session = v["session_id"].as_str().map(String::from);
    let work = tokio::task::spawn_blocking(move || {
        if before {
            crate::snapshots::take_before(&cmd, &cwd, session.as_deref(), d.name());
            return vec![];
        }
        crate::snapshots::notes_after(&cmd, &cwd, session.as_deref())
    });
    // Claude Code gives a hook 5 s, the others 10.
    let limit = Duration::from_millis(if d == Dialect::Claude { 4_500 } else { 9_000 });
    tokio::time::timeout(limit, work).await.ok().and_then(Result::ok).unwrap_or_default()
}

/// How a shell command ended.
struct Ended {
    /// None: neither the agent's hook nor the output says.
    failed: Option<bool>,
    output: String,
}

/// How the call's shell command ended, as each agent's hook says it. None when a person stopped it.
fn ended(d: Dialect, v: &Value) -> Option<Ended> {
    static EXIT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let exit = EXIT
        .get_or_init(|| regex::Regex::new(r"(?m)^(?:Exit [Cc]ode:? |Process exited with code )(-?\d+)\s*$").unwrap());
    let code = |s: &str| exit.captures(s).and_then(|c| c[1].parse::<i32>().ok());
    if v["hook_event_name"] == "PostToolUseFailure" {
        if v["is_interrupt"] == true {
            return None;
        }
        let e = last_part(v["error"].as_str().unwrap_or("").to_string());
        let output = match e.split_once('\n') {
            Some((first, rest)) if code(first).is_some() => rest.to_string(),
            _ => e,
        };
        return Some(Ended { failed: Some(true), output });
    }
    let r = &v["tool_response"];
    // Codex has also sent its result as JSON in a string.
    let inner = r.as_str().filter(|s| s.starts_with('{')).and_then(|s| serde_json::from_str::<Value>(s).ok());
    if let Some(i) = inner.filter(|i| i["output"].is_string()) {
        let failed = i["metadata"]["exit_code"].as_i64().map(|c| c != 0);
        return Some(Ended { failed, output: last_part(i["output"].as_str().unwrap_or("").to_string()) });
    }
    let output = run_output(r);
    let failed = match d {
        // It succeeded, or this would be the event for a failure. Through a pipe, the status is the
        // last command's (`make | tail`).
        Dialect::Claude => {
            let cmd = v["tool_input"]["command"].as_str().unwrap_or("");
            let piped = crate::text::shell_commands(cmd).last().is_some_and(|c| c.piped);
            (!piped).then_some(false)
        }
        // Its result says so in a line before or after the output.
        Dialect::Codex => code(&output).map(|c| c != 0),
        Dialect::Gemini => Some(code(&output).is_some_and(|c| c != 0)),
    };
    Some(Ended { failed, output })
}

/// A shell command's output, from the hook's `tool_response`: stdout then stderr, the last 2 MB.
fn run_output(r: &Value) -> String {
    last_part(match r {
        Value::String(s) => s.clone(),
        _ if r["llmContent"].is_string() => r["llmContent"].as_str().unwrap_or("").to_string(),
        _ => format!("{}\n{}", r["stdout"].as_str().unwrap_or(""), r["stderr"].as_str().unwrap_or("")),
    })
}

fn last_part(mut s: String) -> String {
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

/// The first and last lines of a long output: where a command says how it failed.
fn ends(s: &str) -> String {
    let (head, tail) = (100, 300);
    let lines: Vec<&str> = s.lines().map(|l| l.char_indices().nth(2000).map_or(l, |(i, _)| &l[..i])).collect();
    if lines.len() <= head + tail {
        return lines.join("\n");
    }
    [&lines[..head], &lines[lines.len() - tail..]].concat().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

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
            let v = json!({ "hook_event_name": e, "cwd": cwd, "prompt": "Why does `Batcher.flush` fail?" });
            assert_eq!(ask_for(Dialect::Gemini, &v).unwrap().moment, m);
        }
        let v = json!({ "hook_event_name": "PreCompress", "trigger": "auto", "cwd": cwd });
        assert_eq!(ask_for(Dialect::Gemini, &v).unwrap().moment, "compacted");
        for (source, m) in [("compact", "compacted"), ("clear", "session_start"), ("resume", "session_start")] {
            let v = json!({ "hook_event_name": "SessionStart", "source": source, "cwd": cwd });
            for d in [Dialect::Claude, Dialect::Codex] {
                assert_eq!(ask_for(d, &v).unwrap().moment, m, "{source}");
            }
        }
        // A background task's notification is a user turn nobody typed: nothing to ask.
        let note = "<task-notification>\n<task-id>b1</task-id>\n<summary>done: `Batcher.flush`</summary>\n</task-notification>";
        for d in [Dialect::Claude, Dialect::Codex] {
            let v = json!({ "hook_event_name": "UserPromptSubmit", "cwd": cwd, "prompt": note });
            assert!(ask_for(d, &v).is_none());
        }
        // What Gemini is told before a call waits for that call to finish.
        let v = json!({ "session_id": format!("t-{}", uuid::Uuid::new_v4()), "tool_name": "read_file", "tool_input": { "file_path": "src/a.py" } });
        stash(&v, "note");
        assert_eq!(unstash(&v), "note");
        assert_eq!(unstash(&v), "", "once");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stop_while_something_runs_asks_nothing() {
        let asks = |tasks: Value| {
            let v = json!({ "hook_event_name": "Stop", "cwd": ".", "background_tasks": tasks });
            ask_for(Dialect::Claude, &v).is_some()
        };
        let shell = |c: &str| json!({ "id": "1", "type": "shell", "status": "running", "command": c });
        assert!(!asks(json!([shell("git commit -F msg.txt")])) && !asks(json!([{ "id": "2", "type": "subagent" }])));
        assert!(!asks(json!([shell("cargo test -p server")])));
        // Nothing in flight, or only what never ends by itself.
        assert!(asks(json!([])) && asks(Value::Null));
        for c in ["npm run dev", "cd web && pnpm dev:web", "python3 -m http.server 8000", "tail -f a.log"] {
            assert!(asks(json!([shell(c)])), "{c}");
        }
        assert!(asks(json!([{ "id": "1", "type": "shell", "status": "completed", "command": "make" }])));
    }

    #[test]
    fn reads_how_each_agents_command_ended() {
        let cwd = std::env::temp_dir().to_string_lossy().into_owned();
        let call = |d: Dialect, event: &str, cmd: &str, more: Value| {
            let tool = if d == Dialect::Gemini { "run_shell_command" } else { "Bash" };
            let mut v =
                json!({ "hook_event_name": event, "tool_name": tool, "cwd": cwd, "tool_input": { "command": cmd } });
            v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            ask_for(d, &v)
        };
        let failure = "PostToolUseFailure";
        let a =
            call(Dialect::Claude, failure, "cat a.txt", json!({ "error": "Exit code 1\ncat: a.txt: No such file" }))
                .unwrap();
        assert_eq!((a.moment, a.failed, a.output.as_deref()), ("failed", Some(true), Some("cat: a.txt: No such file")));
        assert!(call(Dialect::Claude, failure, "make", json!({ "error": "x", "is_interrupt": true })).is_none());
        let a = call(Dialect::Claude, failure, "pytest -q", json!({ "error": "Exit code 1\n1 failed" })).unwrap();
        assert_eq!((a.moment, a.failed, a.output.as_deref()), ("tested", Some(true), Some("1 failed")));
        let ok = json!({ "tool_response": { "stdout": "done", "stderr": "" } });
        assert_eq!(call(Dialect::Claude, "PostToolUse", "make", ok.clone()).unwrap().failed, Some(false));
        let a = call(Dialect::Claude, "PostToolUse", "make 2>&1 | tail -5", ok).unwrap();
        assert_eq!((a.failed, a.output.as_deref()), (None, Some("done")), "the status is tail's");

        let codex = |out: &str| call(Dialect::Codex, "PostToolUse", "make", json!({ "tool_response": out })).unwrap();
        assert_eq!(codex("Exit code: 2\nWall time: 0.1 seconds\nOutput:\nno").moment, "failed");
        assert_eq!(codex("Wall time: 1\nProcess exited with code 0\nOutput:\nyes").failed, Some(false));
        assert_eq!(codex(r#"{"output":"no","metadata":{"exit_code":1}}"#).output.as_deref(), Some("no"));
        assert_eq!(codex("just output").failed, None);
        let gemini = |out: &str| {
            call(Dialect::Gemini, "AfterTool", "make", json!({ "tool_response": { "llmContent": out } })).unwrap()
        };
        assert_eq!(gemini("Output: no\nExit Code: 2").moment, "failed");
        assert_eq!(gemini("Output: yes").failed, Some(false));
        let long = (0..900).map(|i| i.to_string()).collect::<Vec<_>>().join("\n");
        let kept = ends(&long);
        assert!(kept.starts_with("0\n") && kept.ends_with("899") && kept.lines().count() == 400);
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

    /// The hook calls of a session on a large monorepo, rebuilt in a small repository with
    /// the same kinds of names. Background-task notifications, English words in a grep, a
    /// commit-title regex and a long pasted transcript get nothing; only the grep for a rare
    /// private helper gets a hint, once.
    #[test]
    fn a_session_is_told_only_about_code_it_plainly_looks_for() {
        use crate::hub::context::{Request, answer};
        let t = std::env::temp_dir().join(format!("gm-ctx-replay-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, c: &str| {
            let f = t.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, c).unwrap();
        };
        w(
            "mobile/App/Styles/DocStyleDefaults.cs",
            "namespace App.Styles;\npublic static class DocStyleDefaults\n{\n    public static string GitHub => \"github\";\n}\n",
        );
        w("experiments/scan.py", "class _Match:\n    code: str = \"\"\n\n\ndef code():\n    return _Match()\n");
        w("site/lib/scores.ts", "export function impact(value: unknown) {\n  return value;\n}\n");
        w("site/components/page.tsx", "import { impact } from \"../lib/scores\";\nexport const x = impact(1);\n");
        w("web/src/issues/form.ts", "export type Fix = { title: string };\nexport type Bug = { title: string };\n");
        w("conftest.py", "def _outer_class_name(item):\n    return item\n");
        w(
            "scripts/split_tests.py",
            "def _outer_class_name(item):\n    return item.cls\n\n\ndef split(items):\n    return [_outer_class_name(i) for i in items]\n",
        );
        w(
            "src/app/api/context.py",
            "class RequestContext:\n    async def ensure_can_read(self, kind, ident):\n        return None\n",
        );
        w(
            "src/app/api/schema.py",
            "class Query:\n    async def order_status(self, info):\n        return await info.context.ensure_can_read(1, 2)\n",
        );
        w("src/app/tools/plot.py", "def plot(name, anchor):\n    return name, anchor\n");
        w("src/app/alerts/fixtures.py", "class AlertFixtures:\n    mobile = \"m\"\n");
        let git = |a: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&t)
                .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
                .args(a)
                .output()
                .unwrap()
                .status
                .success();
            assert!(ok, "git {a:?}");
        };
        git(&["init", "-q", "-b", "main"]);
        git(&["add", "-A"]);
        git(&["commit", "-qm", "init"]);
        let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(t.to_str().unwrap(), None, true).unwrap();
        hub.reindex_project(&p).unwrap();
        let cwd = t.canonicalize().unwrap().to_string_lossy().into_owned();
        let told = |v: Value| -> Vec<String> {
            let Some(a) = ask_for(Dialect::Claude, &v) else { return vec![] };
            let r = answer(
                &hub,
                &Request {
                    moment: a.moment.into(),
                    session: Some("s1".into()),
                    cwd: Some(cwd.clone()),
                    prompt: v["prompt"].as_str().map(String::from),
                    pattern: a.pattern,
                    ..Default::default()
                },
            );
            r.items.into_iter().map(|i| i.text).collect()
        };
        let bash = |c: &str| json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": cwd, "tool_input": { "command": c } });
        let prompt = |p: &str| json!({ "hook_event_name": "UserPromptSubmit", "cwd": cwd, "prompt": p });
        let transcript = format!(
            "Please look at the release notes. Here is the call transcript: {} and then we moved everything to GitHub, which DocStyleDefaults renders.",
            "we talked about the plan for the week and what to ship next ".repeat(20)
        );
        let note = |body: &str| {
            format!(
                "<task-notification>\n<task-id>a1</task-id>\n<status>completed</status>\n<summary>Agent finished</summary>\n<result>{body}</result>\n</task-notification>"
            )
        };
        let quiet = [
            prompt(&transcript),
            bash("git show origin/main:CLAUDE.md | grep -E 'indexer|code intelligence|impact|blast radius'"),
            bash("grep -nE 'indexer|code intelligence|impact|blast radius' CLAUDE.md"),
            bash(r"git log --oneline -50 | grep -E '\] (Fix|Bug|Hotfix|Improvement):'"),
            bash(r"git log --oneline -50 > /tmp/x && grep -E '\] (Fix|Bug|Hotfix|Improvement):' log.txt"),
            prompt(&note(
                "See `src/app/tools/plot.py`: `name` and `anchor`, `ensure_can_read` in Query.order_status, impact() three times",
            )),
            prompt(&note("styles.ts, diag, tools, design, App, base: files that match")),
            bash("grep -c '^[0-9.]* *mobile/' counts.txt"),
            bash("rg -n tests src"),
            bash("rg -n 'action|order|invoice|auth' src"),
        ];
        for v in quiet {
            assert_eq!(told(v.clone()), Vec::<String>::new(), "{v}");
        }
        let hint = told(bash("git grep -n '_outer_class_name'"));
        assert_eq!(hint.len(), 1, "{hint:?}");
        assert!(hint[0].starts_with("`_outer_class_name` function at scripts/split_tests.py:1"), "{hint:?}");
        assert!(told(bash("rg -n _outer_class_name scripts")).is_empty(), "a hint is given once");
        // A person who names code on purpose still hears where it is.
        let named = told(prompt("Why does `Query.order_status` fail when the user can't read the order?"));
        assert!(
            named.iter().any(|x| x.starts_with("`Query.order_status` method at src/app/api/schema.py:2")),
            "{named:?}"
        );
        // At most three hints from one prompt to the next; the next prompt makes room again.
        let mut total = named.len();
        for q in ["ensure_can_read", "AlertFixtures", "DocStyleDefaults"] {
            total += told(bash(&format!("rg -n {q} src mobile"))).len();
        }
        assert_eq!(total, 3);
        let next = told(prompt("And where is `AlertFixtures` defined?"));
        assert!(next.iter().any(|x| x.starts_with("`AlertFixtures` class")), "{next:?}");
        let _ = std::fs::remove_dir_all(&t);
    }
}
