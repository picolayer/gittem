//! `gm mcp`: a stdio MCP server that exposes the hub to coding agents.
//!
//! The server reads JSON-RPC from stdin and answers each tool call through `Client`, which
//! talks to the hub. Its parts:
//! - `catalog`: every tool's description and parameters, and which ones are listed;
//! - `dispatch`: one tool call by name;
//! - `code` and `references`: code tools that read the agent's checkout;
//! - `workdir`: notes, why, edit and context;
//! - `views` and `change`: hub answers cut down for an agent;
//! - `checkout`: the checkout the agent runs in;
//! - `cli`: `gm ci`, `gm verify --record`, `gm verified` and `gm wait`.

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

mod budget;
mod catalog;
mod change;
mod checkout;
mod cli;
mod code;
mod dispatch;
mod extensions;
mod feedback;
mod references;
mod views;
mod workdir;

pub use catalog::tool_names;
pub use cli::{WaitFor, ci_cli, ci_report_cli, verified_cli, verify_record_cli, wait};

use catalog::{help, listed, selected, takes_project};
use checkout::{checkout_paths, local_root, project_holding, root_dir};
use dispatch::call;

pub struct McpArgs {
    pub hub: String,
    pub token: String,
    /// `default`, `all`, or tool names separated by commas.
    pub tools: Option<String>,
    /// The repository the agent works in (default: the directory the server runs in, or the
    /// client's MCP roots).
    pub repo: Option<std::path::PathBuf>,
}

struct Client {
    hub: String,
    token: String,
    http: reqwest::Client,
    /// The last `x-gittem-index` report the hub sent during this tool call (hub/fresh.rs).
    index: std::sync::Mutex<Option<Value>>,
    /// Whether this session was told that the index is of another checkout.
    told_checkout: std::sync::atomic::AtomicBool,
    /// Files the index couldn't read that this session was already told about.
    told_unparsed: std::sync::Mutex<std::collections::HashSet<String>>,
    /// The hub project holding the agent's checkout, once found.
    home: std::sync::Mutex<Option<String>>,
    /// The session's last tool calls, for a report about one.
    calls: std::sync::Mutex<std::collections::VecDeque<Value>>,
}

/// An HTTP client that tells the hub which agent is asking (jobs and watch wake-ups it starts
/// then run under agent rules for secrets).
fn http_as(agent: Option<String>) -> reqwest::Client {
    let mut h = reqwest::header::HeaderMap::new();
    if let Some(v) = agent.and_then(|a| reqwest::header::HeaderValue::from_str(&a).ok()) {
        h.insert("x-gittem-agent", v);
    }
    reqwest::Client::builder().default_headers(h).build().unwrap_or_default()
}

impl Client {
    fn keep_index(&self, r: &reqwest::Response) {
        if let Some(v) =
            r.headers().get("x-gittem-index").and_then(|h| h.to_str().ok()).and_then(|s| serde_json::from_str(s).ok())
        {
            *self.index.lock().unwrap() = Some(v);
        }
    }
    async fn get(&self, path: &str) -> anyhow::Result<Value> {
        let r = self.http.get(format!("{}/api{path}", self.hub)).bearer_auth(&self.token).send().await;
        let r = r.map_err(|e| crate::nohub::explain(&self.hub, e))?;
        self.keep_index(&r);
        let status = r.status();
        let v: Value = r.json().await?;
        if !status.is_success() {
            anyhow::bail!("{}", v["error"].as_str().unwrap_or("request failed"));
        }
        Ok(v)
    }
    /// Point a call that names no project at the agent's own: the hub project holding its
    /// checkout. When none does, the hub's default answers, and the note returned says so.
    async fn scope(&self, name: &str, args: &mut Value) -> Option<String> {
        if !takes_project(name)
            || !(args.is_object() || args.is_null())
            || args.get("project").and_then(Value::as_str).is_some_and(|p| !p.is_empty())
        {
            return None;
        }
        let home = self.home.lock().unwrap().clone();
        if let Some(id) = home {
            args["project"] = json!(id);
            return None;
        }
        let projects = self.get("/projects").await.ok()?;
        let paths = checkout_paths();
        if let Some(id) = project_holding(&projects, &paths) {
            *self.home.lock().unwrap() = Some(id.clone());
            args["project"] = json!(id);
            return None;
        }
        let d = projects["projects"].as_array()?.iter().find(|p| p["default"] == true)?;
        let here = match paths.first() {
            Some(p) => format!("your checkout `{}`", p.display()),
            None => "the directory gittem runs in, which isn't a git checkout".into(),
        };
        Some(format!(
            "This answer is for the hub's default project `{}` (`{}`): no hub project holds {here}. Pass `project` (see list_projects) for another, or add this repository to the hub (`gm onboard` in it).",
            d["id"].as_str().unwrap_or(""),
            d["path"].as_str().unwrap_or("")
        ))
    }
    async fn post(&self, path: &str, body: Value) -> anyhow::Result<Value> {
        let r = self.http.post(format!("{}/api{path}", self.hub)).bearer_auth(&self.token).json(&body).send().await;
        let r = r.map_err(|e| crate::nohub::explain(&self.hub, e))?;
        self.keep_index(&r);
        let status = r.status();
        let v: Value = r.json().await?;
        if !status.is_success() {
            anyhow::bail!("{}", v["error"].as_str().unwrap_or("request failed"));
        }
        Ok(v)
    }
}

/// Run one tool as the server would, for `gm tool`: the same code, the same answer. The second
/// value is the note the server adds when the hub's default project answered.
pub async fn run_tool(
    hub: String,
    token: String,
    name: &str,
    mut args: Value,
) -> anyhow::Result<(Value, Option<String>)> {
    if name == "help" {
        return Ok((help(args["name"].as_str().unwrap_or(""))?, None));
    }
    let agent = crate::secrets::detect_agent();
    let client = Client {
        hub: hub.trim_end_matches('/').to_string(),
        token,
        http: http_as(agent),
        index: Default::default(),
        told_checkout: Default::default(),
        told_unparsed: Default::default(),
        home: Default::default(),
        calls: Default::default(),
    };
    if !is_tool(name)
        && let Some(r) = extensions::call(&client, name, &args).await
    {
        extensions::stop().await;
        let v = r?;
        let text = crate::ext::text(&v);
        return if v["isError"] == true { Err(anyhow::anyhow!("{text}")) } else { Ok((json!(text), None)) };
    }
    let note = client.scope(name, &mut args).await;
    match (call(&client, name, &args).await, note) {
        (Ok(v), note) => Ok((v, note)),
        // A miss in another project isn't a miss in this one.
        (Err(e), Some(note)) => Err(anyhow::anyhow!("{e}\n{note}")),
        (Err(e), None) => Err(e),
    }
}

/// Whether gittem itself has a tool of that name: an extension's can't stand in for it.
fn is_tool(name: &str) -> bool {
    tool_names().iter().any(|n| n == name)
}

/// `?project=` / `&project=` suffix for the optional project argument.
fn proj(args: &Value, first: bool) -> String {
    match args.get("project").and_then(|v| v.as_str()).filter(|p| !p.is_empty()) {
        Some(p) => format!("{}project={}", if first { '?' } else { '&' }, urlencode(p)),
        None => String::new(),
    }
}

/// The line under an answer from the index: what it may be missing (hub/fresh.rs), and once
/// per session, that the index is of another checkout than the agent's.
fn index_note(c: &Client, report: &Value) -> String {
    // Each file the index couldn't read is named once per session.
    let mut report = report.clone();
    if let Some(here) = report["unparsed"]["here"].as_array().cloned() {
        let mut told = c.told_unparsed.lock().unwrap();
        let new: Vec<Value> =
            here.into_iter().filter(|x| x["path"].as_str().is_some_and(|p| told.insert(p.to_string()))).collect();
        let unshown = report["unparsed"]["here_total"]
            .as_u64()
            .unwrap_or(0)
            .saturating_sub(report["unparsed"]["here"].as_array().map_or(0, |a| a.len() as u64));
        report["unparsed"]["here_total"] = json!(if new.is_empty() { 0 } else { new.len() as u64 + unshown });
        report["unparsed"]["here"] = json!(new);
    }
    let report = &report;
    let mut note = crate::hub::fresh::note(report);
    let root = report["root"].as_str().map(std::path::PathBuf::from);
    let here = local_root().and_then(|r| r.canonicalize().ok());
    if let (Some(root), Some(here)) = (root, here)
        && root.canonicalize().unwrap_or(root.clone()) != here
        && !c.told_checkout.swap(true, std::sync::atomic::Ordering::Relaxed)
    {
        let at = match (report["branch"].as_str(), report["commit"].as_str()) {
            (Some(b), Some(h)) => format!(" ({b} at {})", &h[..h.len().min(10)]),
            (None, Some(h)) => format!(" (at {})", &h[..h.len().min(10)]),
            _ => String::new(),
        };
        let line = format!(
            "gittem's index is of `{}`{at}, not of your checkout `{}`: `read_symbol` and `file_outline` read your copy, but search results and references don't include changes made only here.",
            root.display(),
            here.display()
        );
        note = if note.is_empty() { line } else { format!("{note} {line}") };
    }
    note
}

pub(crate) fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The id of the server's own `roots/list` request to the client.
const ROOTS_ID: &str = "gittem-roots";

/// Work in the client's root: stay when the directory is inside one of them, else move to the
/// first that exists.
fn enter_roots(result: &Value) {
    let dirs: Vec<std::path::PathBuf> = result["roots"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r["uri"].as_str())
        .filter_map(root_dir)
        .collect();
    let here = std::env::current_dir().ok().and_then(|d| d.canonicalize().ok());
    let inside =
        |d: &std::path::PathBuf| here.as_ref().is_some_and(|h| d.canonicalize().is_ok_and(|d| h.starts_with(d)));
    if dirs.iter().any(inside) {
        return;
    }
    if let Some(d) = dirs.first() {
        let _ = std::env::set_current_dir(d);
    }
}

pub async fn run(args: McpArgs) -> anyhow::Result<()> {
    // Whoever talks MCP is an agent; name it if we can tell which.
    let agent = crate::secrets::detect_agent().unwrap_or_else(|| "agent".into());
    let only = selected(args.tools.as_deref());
    let named = args.tools.as_deref().is_some_and(|t| !matches!(t.trim(), "" | "default" | "all"));
    // `--repo` is where the agent works: every tool that reads the checkout reads it there.
    if let Some(repo) = &args.repo {
        std::env::set_current_dir(repo).map_err(|e| anyhow::anyhow!("--repo {}: {e}", repo.display()))?;
    }
    let client = Client {
        hub: args.hub.trim_end_matches('/').to_string(),
        token: args.token,
        http: http_as(Some(agent)),
        index: Default::default(),
        told_checkout: Default::default(),
        told_unparsed: Default::default(),
        home: Default::default(),
        calls: Default::default(),
    };
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    // Whether to ask the client for its roots: it offers them, and `--repo` didn't name the repository.
    let mut ask_roots = false;
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let method = req["method"].as_str().unwrap_or("");
        // The client's answer to our `roots/list`: the folders it works in.
        if method.is_empty() && req["id"] == ROOTS_ID {
            if req["result"].is_object() {
                enter_roots(&req["result"]);
                *client.home.lock().unwrap() = None;
            }
            continue;
        }
        if ask_roots && matches!(method, "notifications/initialized" | "notifications/roots/list_changed") {
            let ask = json!({ "jsonrpc": "2.0", "id": ROOTS_ID, "method": "roots/list" });
            stdout.write_all(format!("{ask}\n").as_bytes()).await?;
            stdout.flush().await?;
        }
        let Some(id) = req.get("id").cloned() else { continue }; // notification
        if method == "initialize" {
            ask_roots = args.repo.is_none() && req["params"]["capabilities"]["roots"].is_object();
        }
        let result = match method {
            "initialize" => Ok(json!({
                "protocolVersion": req["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "gittem", "version": crate::VERSION },
                "instructions": "gittem: code intelligence over the hub's projects, and jobs on the user's machines. Find code with explore, read_symbol and find_references before grepping, and call check_changes before finishing. If gittem is wrong, unhelpful or lacks something, say so with its feedback tool. Other tools (worktrees, conflicts, CI watches, team, services) are one call away through the gittem tool. Tools answer for the hub project that holds your checkout; pass `project` for another repository."
            })),
            "ping" => Ok(json!({})),
            "tools/list" => {
                let mut tools = listed(&only);
                // `--tools` with names lists those and nothing else.
                if !named {
                    extensions::list(&mut tools).await;
                }
                Ok(json!({ "tools": tools }))
            }
            "tools/call" => {
                let mut name = req["params"]["name"].as_str().unwrap_or("").to_string();
                let mut args = req["params"]["arguments"].clone();
                // The `gittem` tool runs any other tool; listed or not, every tool answers by name.
                if name == "gittem" {
                    name = args["tool"].as_str().unwrap_or("help").to_string();
                    args = if name == "help" {
                        args["args"].clone()
                    } else {
                        // The tool's arguments in `args`, or next to `tool` when an agent puts them there.
                        args.get("args").cloned().filter(Value::is_object).unwrap_or_else(|| {
                            let mut rest = args.as_object().cloned().unwrap_or_default();
                            rest.remove("tool");
                            rest.remove("args");
                            Value::Object(rest)
                        })
                    };
                }
                let other_project = client.scope(&name, &mut args).await;
                *client.index.lock().unwrap() = None;
                let res = if name == "help" {
                    let of = args["name"].as_str().unwrap_or("");
                    match help(of) {
                        Err(e) => extensions::help(of).await.ok_or(e),
                        ok => ok,
                    }
                } else if !is_tool(&name)
                    && let Some(r) = extensions::call(&client, &name, &args).await
                {
                    // Already an MCP result: images and all.
                    match r {
                        Ok(v) => {
                            let resp = json!({ "jsonrpc": "2.0", "id": id, "result": v });
                            stdout.write_all(format!("{resp}\n").as_bytes()).await?;
                            stdout.flush().await?;
                            continue;
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    call(&client, &name, &args).await
                };
                feedback::remember(&client, &name, &args, res.is_err());
                let mut r = match res {
                    // Code and other text-shaped answers go out as text, not as a JSON string.
                    Ok(Value::String(t)) => json!({ "content": [{ "type": "text", "text": t }] }),
                    Ok(v) => json!({ "content": [{ "type": "text", "text": serde_json::to_string(&v)? }] }),
                    Err(e) => {
                        json!({ "content": [{ "type": "text", "text": format!("error: {e}") }], "isError": true })
                    }
                };
                // Which project answered, when it isn't the one holding the agent's checkout.
                if let Some(note) = other_project
                    && let Some(c) = r["content"].as_array_mut()
                {
                    c.push(json!({ "type": "text", "text": note }));
                }
                // What an answer from the index may be missing, as a line of its own.
                let report = client.index.lock().unwrap().take();
                if let Some(report) = report {
                    let note = index_note(&client, &report);
                    if !note.is_empty()
                        && let Some(c) = r["content"].as_array_mut()
                    {
                        c.push(json!({ "type": "text", "text": note }));
                    }
                }
                Ok(r)
            }
            _ => Err(json!({ "code": -32601, "message": format!("method not found: {method}") })),
        };
        let resp = match result {
            Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
            Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
        };
        stdout.write_all(format!("{resp}\n").as_bytes()).await?;
        stdout.flush().await?;
    }
    extensions::stop().await;
    Ok(())
}
