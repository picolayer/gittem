//! The code tools over Streamable HTTP, on the hub at `/mcp`: for an agent in a container or on
//! another machine, which has no `gm` of its own.
//!
//! The hub can't see such an agent's folder. Each call says which project and branch it is
//! about, and is answered from the checkout of that branch on the hub's machine, or refused
//! when there is none. Only tools that read code are served: one about the agent's own change
//! would answer for somebody else's. Nothing is kept between requests.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::protocol::{self, Era};
use super::{Client, asked, catalog, checkout, dispatch, tool_result};
use crate::hub::SharedHub;
use crate::hub::keys::Key;
use crate::hub::projects::Project;

/// What an agent the hub can't see may ask: these read a project's code and what is known about
/// it, and change nothing.
const TOOLS: &[&str] = &[
    "list_projects",
    "explore",
    "read_symbol",
    "find_references",
    "search_symbols",
    "symbol_context",
    "repo_map",
    "file_outline",
    "ast_search",
    "code_summary",
    "notes",
    "why",
    "dependencies",
    "design_system",
    "comments",
    "dead_code",
    "services",
];

const INSTRUCTIONS: &str = "gittem: code intelligence over the projects of a hub on another machine. Find code with explore, read_symbol and find_references. The hub can't see your files: pass `project` and `branch` (the branch you work on), unless the server's address has them. Answers come from the hub's own checkout of that branch, so changes made only on your side aren't in them.";

/// Calls answered at once; more wait. Each may parse files and run git.
static RUNNING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(8);

pub(crate) fn router() -> Router<SharedHub> {
    Router::new().route("/mcp", post(receive)).layer(DefaultBodyLimit::max(1 << 20))
}

/// What the address says for every call: `/mcp?project=web&branch=main`.
#[derive(Deserialize, Default)]
struct Address {
    project: Option<String>,
    branch: Option<String>,
}

async fn receive(
    State(hub): State<SharedHub>,
    Query(address): Query<Address>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let refuse = |code: StatusCode, rpc: i64, why: &str| {
        let e = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": rpc, "message": why } });
        (code, Json(e)).into_response()
    };
    // A browser says where a page's request comes from. No page has business here.
    if headers.contains_key(header::ORIGIN) {
        return refuse(StatusCode::FORBIDDEN, -32600, "requests from web pages aren't answered");
    }
    let bearer = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    let Some(key) = bearer.and_then(|v| v.strip_prefix("Bearer ")).and_then(|k| hub.keys.find(k.trim())) else {
        let why = "no valid key: make one on the hub's machine with `gm hub key add`, and send it as `Authorization: Bearer <key>`";
        let mut r = refuse(StatusCode::UNAUTHORIZED, -32600, why);
        r.headers_mut().insert(header::WWW_AUTHENTICATE, header::HeaderValue::from_static("Bearer"));
        return r;
    };
    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        return refuse(StatusCode::BAD_REQUEST, -32700, "the body isn't JSON");
    };
    if !req.is_object() {
        return refuse(StatusCode::BAD_REQUEST, -32600, "send one JSON-RPC message per request");
    }
    // A notification, or an answer to a question the hub never asks.
    let (Some(id), Some(method)) = (req.get("id").cloned(), req["method"].as_str()) else {
        return StatusCode::ACCEPTED.into_response();
    };
    let era = match protocol::era(&req).and_then(|era| protocol::check_headers(era, &req, &headers).map(|()| era)) {
        Ok(era) => era,
        Err(e) => {
            return (StatusCode::BAD_REQUEST, Json(protocol::response(Era::PerRequest, &id, Err(e)))).into_response();
        }
    };
    let result = match method {
        "initialize" => Ok(protocol::initialize(&req["params"], INSTRUCTIONS)),
        "server/discover" if era == Era::PerRequest => Ok(protocol::discover(INSTRUCTIONS)),
        "ping" if era == Era::Handshake => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": catalog::listed_of(tools(), &catalog::selected(None)) })),
        "tools/call" => Ok(call(&hub, &key, address, &req["params"]).await),
        _ => {
            let e = json!({ "code": -32601, "message": format!("method not found: {method}") });
            // Before 2026-07-28 a JSON-RPC error is an answer like any other.
            let code = if era == Era::PerRequest { StatusCode::NOT_FOUND } else { StatusCode::OK };
            return (code, Json(protocol::response(era, &id, Err(e)))).into_response();
        }
    };
    Json(protocol::response(era, &id, result)).into_response()
}

/// The tools served here, with the parameters that say what a call is about.
fn tools() -> Value {
    let mut all = catalog::tools();
    if let Some(list) = all.as_array_mut() {
        list.retain(|t| t["name"].as_str().is_some_and(|n| TOOLS.contains(&n)));
        for t in list.iter_mut().filter(|t| t["inputSchema"]["properties"]["project"].is_object()) {
            let p = &mut t["inputSchema"]["properties"];
            p["project"]["description"] = json!("Project id from list_projects.");
            p["branch"] = json!({ "type": "string", "description": "The branch you work on." });
        }
    }
    all
}

async fn call(hub: &SharedHub, key: &Key, address: Address, params: &Value) -> Value {
    let (name, mut args) = asked(params);
    let failed =
        |e: anyhow::Error| json!({ "content": [{ "type": "text", "text": format!("error: {e}") }], "isError": true });
    if name == "help" {
        let help = catalog::help_of(&tools(), args["name"].as_str().unwrap_or(""));
        return help.map_or_else(failed, |v| json!({ "content": [{ "type": "text", "text": v.to_string() }] }));
    }
    if let Err(e) = served(&name, &args) {
        return failed(e);
    }
    let allowed: Vec<Arc<Project>> = hub.projects().into_iter().filter(|p| key.opens(p)).collect();
    if name == "list_projects" {
        let list: Vec<Value> = allowed.iter().map(|p| json!({ "id": p.id, "name": p.name })).collect();
        return json!({ "content": [{ "type": "text", "text": json!({ "projects": list }).to_string() }] });
    }
    let mut take = |k: &str| args.as_object_mut().and_then(|a| a.remove(k)).and_then(|v| v.as_str().map(String::from));
    let project = take("project").filter(|p| !p.is_empty()).or(address.project);
    let branch = take("branch").filter(|b| !b.is_empty()).or(address.branch);
    let project = match chosen(&allowed, project.as_deref()) {
        Ok(p) => p,
        Err(e) => return failed(e),
    };
    if !args.is_object() {
        args = json!({});
    }
    args["project"] = json!(project.id);
    let client = Client::new(&hub.keys.own_address(), hub.token.clone(), hub.keys.http.clone());
    let Ok(_turn) = RUNNING.acquire().await else { return failed(anyhow::anyhow!("the hub is stopping")) };
    // Tools read files and run git as they go, which the hub's own threads mustn't wait for.
    let runtime = tokio::runtime::Handle::current();
    let done = tokio::task::spawn_blocking(move || {
        let (root, commit) = match checkout_of(&project.path, branch.as_deref()) {
            Ok(found) => found,
            Err(e) => return json!({ "content": [{ "type": "text", "text": format!("error: {e}") }], "isError": true }),
        };
        let from = format!(
            "From the hub's checkout of `{}` at {}: changes made only on your side aren't in it.",
            branch.unwrap_or_default(),
            &commit[..commit.len().min(10)]
        );
        runtime.block_on(checkout::at(root, async {
            let res = dispatch::call(&client, &name, &args).await;
            tool_result(&client, res, Some(from))
        }))
    });
    done.await.unwrap_or_else(|e| failed(anyhow::anyhow!("the call failed: {e}")))
}

/// Whether the call may be answered here at all.
fn served(name: &str, args: &Value) -> anyhow::Result<()> {
    if !TOOLS.contains(&name) {
        let known = super::is_tool(name);
        anyhow::ensure!(known, "unknown tool `{name}`; over HTTP there are: {}", TOOLS.join(", "));
        anyhow::bail!(
            "`{name}` isn't served over HTTP: it is about your own checkout or acts on the hub's machine, and the hub can't see where you work. Run `gm mcp` next to your code for it. Over HTTP there are: {}",
            TOOLS.join(", ")
        );
    }
    anyhow::ensure!(
        name != "notes" || matches!(args["action"].as_str(), None | Some("" | "list")),
        "over HTTP notes can be read, not written: a note goes into a checkout, and the hub can't see yours"
    );
    for k in ["path", "anchor"] {
        let p = Path::new(args[k].as_str().unwrap_or(""));
        let outside = p.is_absolute() || p.components().any(|c| c == std::path::Component::ParentDir);
        anyhow::ensure!(!outside, "`{k}` is relative to the repository's root, without `..`");
    }
    Ok(())
}

/// The project a call is about, among those the key opens. One that exists and isn't open to
/// the key is answered like one that doesn't.
fn chosen(allowed: &[Arc<Project>], asked: Option<&str>) -> anyhow::Result<Arc<Project>> {
    let ids = || allowed.iter().map(|p| format!("`{}`", p.id)).collect::<Vec<_>>().join(", ");
    match asked {
        Some(id) => allowed
            .iter()
            .find(|p| p.id == id)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("no project `{id}` for this key; it opens: {}", ids())),
        None if allowed.len() == 1 => Ok(allowed[0].clone()),
        None if allowed.is_empty() => anyhow::bail!("this key opens no project the hub still has"),
        None => anyhow::bail!("say which `project`: {}", ids()),
    }
}

/// The checkout on this machine that has the branch, with its commit.
fn checkout_of(repo: &Path, branch: Option<&str>) -> anyhow::Result<(PathBuf, String)> {
    let list = crate::git::run(repo, &["worktree", "list", "--porcelain"])
        .map_err(|e| anyhow::anyhow!("the hub couldn't read the project's branches: {e}"))?;
    let found = checkouts(&list);
    let names = || found.iter().map(|(b, ..)| format!("`{b}`")).collect::<Vec<_>>().join(", ");
    let Some(branch) = branch else {
        anyhow::bail!("say which `branch` you work on; the hub has checkouts of: {}", names());
    };
    let Some((_, path, commit)) = found.iter().find(|(b, ..)| b == branch) else {
        anyhow::bail!(
            "the hub has no checkout of `{branch}`, so it can't answer for that code. It has: {}. Pass one of those as `branch` if its code will do, or run `gm mcp` next to your own",
            names()
        );
    };
    // A project can be a folder inside its repository: its paths are relative to that.
    let root = crate::git::run(repo, &["rev-parse", "--show-prefix"]).unwrap_or_default();
    Ok((path.join(root.trim()), commit.clone()))
}

/// Branch, folder and commit of each checkout in `git worktree list --porcelain`.
fn checkouts(list: &str) -> Vec<(String, PathBuf, String)> {
    let of = |block: &str| {
        let line = |k: &str| block.lines().find_map(|l| l.strip_prefix(k)).map(String::from);
        let branch = line("branch refs/heads/")?;
        Some((branch, PathBuf::from(line("worktree ")?), line("HEAD ")?))
    };
    list.split("\n\n").filter_map(of).filter(|(_, p, _)| p.is_dir()).collect()
}

#[cfg(test)]
#[path = "http_tests.rs"]
mod tests;
