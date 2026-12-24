//! Coding agents a person starts from the GUI, one per worktree: the hub runs the agent's own
//! command line without a terminal, keeps what it says, and stops it. It runs like a local service
//! (own process group, stopped before its worktree is removed, marked as an agent for the secrets
//! policy). Taking over in a terminal, or going on with another message, uses the agent's session.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use axum::{
    Json,
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::api::{err, request_agent};
use super::procs::{Restart, ServiceDef};
use super::state::SharedHub;
use crate::sysdetect::now_ms;
use crate::worktree::Repo;

/// Its name among the checkout's processes; no service can have it.
pub const NAME: &str = "the agent";
const TASK_MAX: usize = 50_000;

/// A command line gittem knows how to start. The task is in `$GITTEM_TASK`, so nothing in it is
/// read by the shell.
struct Tool {
    id: &'static str,
    name: &'static str,
    bin: &'static str,
    /// (what the agent may do, its command).
    modes: &'static [(&'static str, &'static str)],
    /// Whether it can go on with a session: `{session}` becomes the flag for a new or known one.
    sessions: bool,
    read: Option<fn(&str) -> Vec<String>>,
}

macro_rules! claude {
    ($mode:literal) => {
        concat!(
            "printf %s \"$GITTEM_TASK\" | claude -p --output-format stream-json --verbose --permission-mode ",
            $mode,
            " {session}"
        )
    };
}

/// `plan`: reads and answers. `edit`: also changes files. `auto`: also runs commands, by the
/// agent's own judgment or sandbox. None of them turns an agent's checks off.
const TOOLS: &[Tool] = &[
    Tool {
        id: "claude",
        name: "Claude Code",
        bin: "claude",
        modes: &[("edit", claude!("acceptEdits")), ("auto", claude!("auto")), ("plan", claude!("plan"))],
        sessions: true,
        read: Some(claude_says),
    },
    Tool {
        id: "codex",
        name: "Codex",
        bin: "codex",
        modes: &[
            ("auto", "codex exec --sandbox workspace-write -- \"$GITTEM_TASK\""),
            ("plan", "codex exec --sandbox read-only -- \"$GITTEM_TASK\""),
        ],
        sessions: false,
        read: None,
    },
    Tool {
        id: "gemini",
        name: "Gemini CLI",
        bin: "gemini",
        modes: &[("edit", "gemini --approval-mode auto_edit --prompt=\"$GITTEM_TASK\"")],
        sessions: false,
        read: None,
    },
];

/// What one line of Claude Code's stream says, for a person: its words, what it does, what failed
/// and what it wasn't allowed.
fn claude_says(line: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return vec![line.to_string()] };
    let blocks = || v["message"]["content"].as_array().into_iter().flatten();
    let text = |v: &Value| match v {
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n"),
        v => v.as_str().unwrap_or("").to_string(),
    };
    match v["type"].as_str().unwrap_or("") {
        "assistant" => blocks()
            .filter_map(|b| match b["type"].as_str()? {
                "text" => Some(b["text"].as_str()?.to_string()),
                "tool_use" => Some(format!("▸ {}", used(b["name"].as_str()?, &b["input"]))),
                _ => None,
            })
            .collect(),
        "user" => blocks()
            .filter(|b| b["is_error"] == true)
            .map(|b| format!("  failed: {}", clip(&text(&b["content"]), 400)))
            .collect(),
        "result" => {
            let mut out = Vec::new();
            // The words of a result are the last message's again, unless it's an error.
            if v["is_error"] == true {
                out.push(text(&v["result"]));
            }
            let denied: Vec<String> = v["permission_denials"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|d| used(d["tool_name"].as_str().unwrap_or("?"), &d["tool_input"]))
                .collect();
            if !denied.is_empty() {
                out.push(format!("Not allowed: {}", denied.join("; ")));
            }
            out.push(format!("Finished after {} turns", v["num_turns"].as_u64().unwrap_or(0)));
            out
        }
        _ => Vec::new(),
    }
}

/// A tool with the one input that says what it's used on.
fn used(tool: &str, input: &Value) -> String {
    let on = ["command", "file_path", "path", "pattern", "url", "query", "description"]
        .iter()
        .find_map(|k| input[k].as_str())
        .unwrap_or("");
    clip(&format!("{tool} {on}"), 300)
}

/// One line of at most `max` characters.
fn clip(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max { s } else { s.chars().take(max).chain(['…']).collect() }
}

/// The last thing an agent was started on in a worktree.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Run {
    agent: String,
    mode: String,
    task: String,
    #[serde(default)]
    session: Option<String>,
    started_at: u64,
}

/// Kept on disk, so a session can go on after the hub restarted.
#[derive(Default)]
pub struct Agents {
    runs: Mutex<Option<BTreeMap<String, Run>>>,
}

fn file() -> PathBuf {
    crate::sysdetect::gittem_dir().join("agent-runs.json")
}

impl Agents {
    fn with<T>(&self, f: impl FnOnce(&mut BTreeMap<String, Run>) -> T) -> T {
        let mut g = self.runs.lock().unwrap();
        f(g.get_or_insert_with(|| {
            std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
        }))
    }

    fn set(&self, path: &Path, run: Run) {
        self.with(|m| {
            m.retain(|p, _| Path::new(p).is_dir());
            m.insert(path.display().to_string(), run);
            crate::files::save(&file(), serde_json::to_vec_pretty(m).unwrap_or_default());
        });
    }
}

fn installed(t: &Tool) -> bool {
    std::env::split_paths(&crate::toolchain::path_env()).any(|d| d.join(t.bin).is_file())
}

/// The linked worktree `path` is, of a project this hub serves. Not the main checkout: that's
/// where the person works.
fn worktree_at(hub: &SharedHub, path: &str) -> Result<PathBuf, Response> {
    let bad = |m: &str| err(StatusCode::BAD_REQUEST, m.to_string());
    let at = Path::new(path).canonicalize().map_err(|_| bad("no such folder"))?;
    let repo = Repo::discover(&at).map_err(|e| bad(&e.to_string()))?;
    if !hub.projects().iter().any(|p| Repo::cached(&p.path).is_ok_and(|r| r.common == repo.common)) {
        return Err(err(StatusCode::NOT_FOUND, "that folder isn't in a project this hub knows"));
    }
    if repo.main.canonicalize().is_ok_and(|m| m == at) || !at.join(".git").is_file() {
        return Err(bad("agents are started in a worktree of their own, not in the main checkout"));
    }
    Ok(at)
}

fn def(command: String, read: Option<fn(&str) -> Vec<String>>, env: BTreeMap<String, String>) -> ServiceDef {
    ServiceDef {
        run: command,
        cwd: None,
        stage: None,
        port: None,
        env,
        depends_on: vec![],
        description: None,
        restart: Some(Restart::No),
        read,
    }
}

fn shown(hub: &SharedHub, path: &str, r: &Run) -> Value {
    let st = hub.procs.status(Path::new(path), NAME, &def(String::new(), None, BTreeMap::new()));
    let takeover = r.session.as_ref().filter(|_| r.agent == "claude").map(|s| format!("claude --resume {s}"));
    json!({ "path": path, "agent": r.agent, "mode": r.mode, "task": r.task, "started_at": r.started_at,
        "state": st.state, "exit_code": st.exit_code, "ended_at": st.ended_at, "resume": takeover })
}

/// The agents that can be started here, and the last run in each worktree.
pub async fn list(State(hub): State<SharedHub>) -> Response {
    let tools: Vec<Value> = TOOLS
        .iter()
        .filter(|t| installed(t))
        .map(|t| json!({ "id": t.id, "name": t.name, "modes": t.modes.iter().map(|m| m.0).collect::<Vec<_>>() }))
        .collect();
    let runs = hub.agents.with(|m| m.clone());
    let runs: Vec<Value> = runs.iter().filter(|(p, _)| Path::new(p).is_dir()).map(|(p, r)| shown(&hub, p, r)).collect();
    Json(json!({ "agents": tools, "runs": runs })).into_response()
}

#[derive(Deserialize)]
pub struct StartReq {
    path: String,
    agent: String,
    task: String,
    #[serde(default)]
    mode: Option<String>,
    /// Go on with the session of the last run here.
    #[serde(default, rename = "continue")]
    go_on: bool,
}

pub async fn start(State(hub): State<SharedHub>, headers: HeaderMap, Json(b): Json<StartReq>) -> Response {
    let bad = |m: String| err(StatusCode::BAD_REQUEST, m);
    if let Some(a) = request_agent(&headers) {
        return err(StatusCode::FORBIDDEN, format!("{a} can't start other agents: a person does, in the GUI"));
    }
    let at = match worktree_at(&hub, &b.path) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let Some(tool) = TOOLS.iter().find(|t| t.id == b.agent) else {
        return bad(format!("no agent `{}`", b.agent));
    };
    if !installed(tool) {
        return bad(format!("{} isn't installed: no `{}` on the hub's PATH", tool.name, tool.bin));
    }
    let mode = b.mode.unwrap_or_else(|| tool.modes[0].0.into());
    let Some((_, command)) = tool.modes.iter().find(|m| m.0 == mode) else {
        return bad(format!("{} has no mode `{mode}`", tool.name));
    };
    let task = b.task.trim().to_string();
    if task.is_empty() || task.len() > TASK_MAX || task.contains('\0') {
        return bad(format!("say what to do, in at most {TASK_MAX} bytes"));
    }
    if hub.procs.is_live(&at, NAME) {
        return err(StatusCode::CONFLICT, "an agent is working in this worktree: stop it first, or wait");
    }
    let before = hub.agents.with(|m| m.get(&at.display().to_string()).cloned());
    let known = before.filter(|r| r.agent == b.agent).and_then(|r| r.session);
    let (session, flag) = match (tool.sessions, b.go_on, known) {
        (true, true, Some(s)) => (Some(s.clone()), format!("--resume {s}")),
        (_, true, _) => return bad("there's no session here to go on with".into()),
        (true, ..) => {
            let s = uuid::Uuid::new_v4().to_string();
            (Some(s.clone()), format!("--session-id {s}"))
        }
        _ => (None, String::new()),
    };
    let env = BTreeMap::from([("GITTEM_TASK".to_string(), task.clone())]);
    let d = def(command.replace("{session}", &flag), tool.read, env);
    if let Err(e) = hub.procs.start_one(&hub, &at, NAME, &d, Some(b.agent.clone())) {
        return bad(e);
    }
    let run = Run { agent: b.agent, mode, task, session, started_at: now_ms() };
    hub.agents.set(&at, run.clone());
    Json(shown(&hub, &at.display().to_string(), &run)).into_response()
}

#[derive(Deserialize)]
pub struct At {
    path: String,
    #[serde(default)]
    since: u64,
    last: Option<usize>,
    /// Hold up to this many seconds (max 30) for new lines.
    #[serde(default)]
    wait: u64,
}

pub async fn stop(State(hub): State<SharedHub>, Json(b): Json<At>) -> Response {
    match worktree_at(&hub, &b.path) {
        Ok(p) => Json(json!({ "stopped": hub.procs.stop(&p, NAME).await })).into_response(),
        Err(e) => e,
    }
}

pub async fn logs(State(hub): State<SharedHub>, Query(q): Query<At>) -> Response {
    let at = match worktree_at(&hub, &q.path) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let wait = Duration::from_secs(q.wait.min(30));
    let (lines, seq) = hub.procs.follow(&at, NAME, q.since, q.last.unwrap_or(500).min(3000), wait).await;
    Json(json!({ "lines": lines, "seq": seq, "run": hub.started_at })).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_reads_as_what_it_did() {
        let say = |v: Value| claude_says(&v.to_string());
        assert_eq!(
            say(json!({ "type": "assistant", "message": { "content": [
                { "type": "thinking", "thinking": "hm" },
                { "type": "text", "text": "Looking." },
                { "type": "tool_use", "name": "Bash", "input": { "command": "ls", "description": "list" } },
            ] } })),
            ["Looking.", "▸ Bash ls"]
        );
        let fail = json!({ "type": "user", "message": { "content": [
            { "type": "tool_result", "is_error": true, "content": [{ "type": "text", "text": "no such file" }] },
            { "type": "tool_result", "content": "fine" },
        ] } });
        assert_eq!(say(fail), ["  failed: no such file"]);
        let end = json!({ "type": "result", "is_error": false, "result": "Done.", "num_turns": 3,
            "permission_denials": [{ "tool_name": "Bash", "tool_input": { "command": "git push" } }] });
        assert_eq!(say(end), ["Not allowed: Bash git push", "Finished after 3 turns"]);
        assert!(say(json!({ "type": "system", "subtype": "init" })).is_empty());
        assert_eq!(claude_says("not json"), ["not json"], "an error printed before the stream");
    }

    #[test]
    fn no_mode_turns_an_agents_checks_off_or_puts_the_task_in_the_command() {
        for (t, (mode, c)) in TOOLS.iter().flat_map(|t| t.modes.iter().map(move |m| (t, m))) {
            assert!(!["bypass", "dangerously", "yolo", "full-access"].iter().any(|w| c.contains(w)), "{} {mode}", t.id);
            assert_eq!(c.matches("\"$GITTEM_TASK\"").count(), 1, "{} {mode}: quoted, once", t.id);
            assert_eq!(c.contains("{session}"), t.sessions, "{}", t.id);
        }
    }
}
