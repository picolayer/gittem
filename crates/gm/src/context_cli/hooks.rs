//! `gm context hook`: one hook call, read in the agent's own events and tools, asked of the hub
//! with what the edit touches, and answered in the agent's format.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::shell::{elsewhere, is_test_command, only_reads, read_target, shell_search};
use super::{Dialect, absolute, ask};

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
    command: Option<String>,
    output: Option<String>,
    /// What a shell command did outside the repository.
    effects: Vec<crate::effects::Effect>,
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

/// A shell command after it ran: a test run's output, what it did outside the repository (a
/// container started, a pull request opened) or undid, and, unless it only read, which of the
/// checkout's files it changed (the hub looks): agents edit through the shell too.
fn shell_after(cmd: &str, cwd: &Path, response: &Value) -> Option<Ask> {
    let output = run_output(response);
    let effects = crate::effects::locate(crate::effects::recognize(cmd, &output), cmd, cwd);
    if is_test_command(cmd) {
        return Some(Ask {
            moment: "tested",
            limit: 4,
            command: Some(cmd.into()),
            output: Some(output),
            effects,
            ..Default::default()
        });
    }
    (!effects.is_empty() || crate::effects::may_undo(cmd) || !only_reads(cmd)).then(|| Ask {
        moment: "did",
        limit: 2,
        command: Some(cmd.into()),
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
    match d {
        Dialect::Claude => {
            let file = input["file_path"].as_str().or(input["notebook_path"].as_str()).map(String::from);
            match (event, tool) {
                ("SessionStart", _) => lifecycle("session_start", 8),
                ("UserPromptSubmit", _) => prompt(),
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
                ("PostToolUse", "Bash") => shell_after(&command()?, &cwd, &v["tool_response"]),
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
                ("UserPromptSubmit", _) => prompt(),
                ("PreToolUse" | "PostToolUse", _) if patch.is_some() => {
                    let before = event == "PreToolUse";
                    let files = patch_files(&patch?, &cwd, before);
                    Some(Ask { moment: if before { "edit" } else { "edited" }, limit: 3, files, ..Default::default() })
                }
                ("PreToolUse", "Bash") => shell_before(&command()?, &cwd, true),
                ("PostToolUse", "Bash") => shell_after(&command()?, &cwd, &v["tool_response"]),
                ("Stop", _) => lifecycle("stop", 25),
                _ => None,
            }
        }
        Dialect::Gemini => match (event, tool) {
            ("SessionStart", _) => lifecycle("session_start", 8),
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
            ("AfterTool", "run_shell_command") => shell_after(&command()?, &cwd, &v["tool_response"]),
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
    let reset = event == "SessionStart" && matches!(source, Some("compact" | "clear"));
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
            "cwd": v["cwd"],
            "agent": d.name(),
            "path": f.map(|f| f.0.clone()),
            "prompt": v["prompt"],
            "pattern": a.pattern,
            "symbols": symbols,
            "command": a.command,
            "output": a.output,
            "reset": reset,
            "mcp": mcp,
            "effects": a.effects,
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
    let Some(token) = token else { return 0 };
    let event = v["hook_event_name"].as_str().unwrap_or("");
    let held = if d == Dialect::Gemini && event == "AfterTool" { unstash(&v) } else { String::new() };
    // What a shell command needs (a container engine) is made sure of before it runs, and what it
    // started is read after. That runs alongside the context, so both fit in the hook's time limit.
    let asked = async {
        match ask_for(d, &v) {
            Some(a) => answer(hub, &token, d, &v, &a).await,
            None => None,
        }
    };
    let needs = async {
        let Some(cmd) = super::needs::shell_command(&v) else { return (None, Vec::new()) };
        match event {
            "PreToolUse" | "BeforeTool" => super::needs::before(hub, &token, d, &v, &cmd).await,
            "PostToolUse" | "AfterTool" => {
                super::needs::after(hub, &token, &v, &cmd).await;
                (None, Vec::new())
            }
            _ => (None, Vec::new()),
        }
    };
    let (got, (refuse, notes)) = tokio::join!(asked, needs);
    let (mut deny, mut text, block) = got.unwrap_or_default();
    deny = refuse.or(deny);
    if !notes.is_empty() {
        text = [notes.join("\n"), text].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n");
    }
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
