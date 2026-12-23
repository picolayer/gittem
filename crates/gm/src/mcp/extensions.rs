//! Extensions' tools as the agent's own: `<id>.<tool>` among the listed tools, or named by the
//! `gittem` tool, and a call to one. The hub runs them; without one, this server does.

use std::sync::OnceLock;

use serde_json::{Value, json};

use super::Client;
use super::checkout::local_root;
use crate::ext::{self, By, Place, Pool};

/// More than this many are named by the `gittem` tool instead: every listed tool costs the
/// agent's context on every turn.
const LISTED: usize = 20;
/// The longest text of an answer. A dashboard's whole export would fill an agent's context.
const LONGEST: usize = 40_000;

static POOL: OnceLock<Pool> = OnceLock::new();

/// Clients that allow only letters, digits, `_` and `-` in a name send it this way.
fn plain(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

async fn offered() -> Vec<ext::Offered> {
    let Some(place) = local_root().and_then(|r| Place::of(&r).ok()) else { return Vec::new() };
    tokio::task::spawn_blocking(move || ext::offered(&place)).await.unwrap_or_default()
}

/// Add the tools of trusted extensions to the listed ones.
pub(super) async fn list(tools: &mut Value) {
    add(tools, offered().await);
}

fn add(tools: &mut Value, all: Vec<ext::Offered>) {
    let Some(list) = tools.as_array_mut() else { return };
    let mut rest = Vec::new();
    for (i, o) in all.into_iter().filter(|o| o.tool["name"].is_string()).enumerate() {
        let name = format!("{}.{}", o.id, o.tool["name"].as_str().unwrap_or(""));
        if o.listed && i < LISTED {
            let mut t = o.tool;
            t["name"] = json!(name);
            if o.approval {
                let d = t["description"].as_str().unwrap_or("");
                t["description"] = json!(format!("{d} A person approves each call: it waits for the answer."));
            }
            list.push(t);
        } else {
            rest.push(name);
        }
    }
    let gittem = list.iter_mut().find(|t| t["name"] == "gittem");
    if let Some(g) = gittem.filter(|_| !rest.is_empty()) {
        let d = g["description"].as_str().unwrap_or("");
        g["description"] = json!(format!("{d} From this repository's extensions: {}.", rest.join(", ")));
    }
}

/// A tool's parameters, for `help`.
pub(super) async fn help(name: &str) -> Option<Value> {
    let o = find(name).await?;
    let mut t = o.tool.clone();
    t["name"] = json!(format!("{}.{}", o.id, o.tool["name"].as_str().unwrap_or("")));
    Some(t)
}

async fn find(name: &str) -> Option<ext::Offered> {
    let is = |o: &ext::Offered| {
        let full = format!("{}.{}", o.id, o.tool["name"].as_str().unwrap_or(""));
        full == name || plain(&full) == name
    };
    offered().await.into_iter().find(is)
}

/// Call an extension's tool. None: no extension has that name, so it isn't one's tool.
pub(super) async fn call(c: &Client, name: &str, args: &Value) -> Option<anyhow::Result<Value>> {
    let (id, tool) = match find(name).await {
        Some(o) => (o.id, o.tool["name"].as_str().unwrap_or("").to_string()),
        // Not trusted, or its tools aren't known yet: the call says which.
        None => {
            let place = Place::of(&local_root()?).ok()?;
            let (id, tool) = name.rsplit_once('.')?;
            ext::exists(&place, id).then(|| (id.to_string(), tool.to_string()))?
        }
    };
    let root = local_root()?;
    let body = json!({ "path": root, "tool": tool, "args": args });
    Some(
        match c.post(&format!("/extensions/{id}/call"), body).await {
            Ok(v) if v["served"] != false => Ok(v["result"].clone()),
            Err(e) if e.downcast_ref::<crate::nohub::NoHub>().is_none() => Err(e),
            // No hub, or one that doesn't have this repository.
            _ => match Place::of(&root) {
                Ok(p) => {
                    let by = By::Agent(crate::secrets::detect_agent().unwrap_or_else(|| "agent".into()));
                    ext::call(POOL.get_or_init(Pool::default), &p, &id, &tool, args.clone(), by).await
                }
                Err(e) => Err(e),
            },
        }
        .map(shortened),
    )
}

/// The answer with its texts cut to what an agent can read.
fn shortened(mut v: Value) -> Value {
    let mut left = LONGEST;
    let mut cut = false;
    for c in v["content"].as_array_mut().into_iter().flatten() {
        let Some(t) = c["text"].as_str() else { continue };
        let n = t.chars().count();
        if n > left {
            c["text"] = json!(t.chars().take(left).collect::<String>());
            cut = true;
        }
        left = left.saturating_sub(n);
    }
    // The same data again, for programs. An agent would read it twice.
    if let Some(o) = v.as_object_mut()
        && o.get("content").and_then(Value::as_array).is_some_and(|c| !c.is_empty())
    {
        o.remove("structuredContent");
    }
    if cut && let Some(c) = v["content"].as_array_mut() {
        let note = format!("(cut to {LONGEST} characters: ask for less, with the tool's own filters)");
        c.push(json!({ "type": "text", "text": note }));
    }
    v
}

pub(super) async fn stop() {
    if let Some(p) = POOL.get() {
        p.shut_down().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(id: &str, n: usize, listed: bool) -> Vec<ext::Offered> {
        let tool = |i| json!({ "name": format!("t{i}"), "description": "Does it.", "inputSchema": {} });
        (0..n).map(|i| ext::Offered { id: id.into(), tool: tool(i), listed, approval: i == 0 }).collect()
    }

    #[test]
    fn lists_a_few_and_names_the_rest() {
        let mut t = json!([{ "name": "gittem", "description": "Others." }]);
        add(&mut t, [offer("a.b", 22, true), offer("c", 1, false)].concat());
        let t = t.as_array().unwrap();
        assert_eq!(t.len(), 1 + LISTED);
        assert_eq!(t[0]["description"], "Others. From this repository's extensions: a.b.t20, a.b.t21, c.t0.");
        assert_eq!(t[1]["name"], "a.b.t0");
        assert!(t[1]["description"].as_str().unwrap().contains("A person approves"));
        assert_eq!(t[2]["description"], "Does it.");
        assert_eq!(plain("a.b.t0"), "a_b_t0");
    }

    #[test]
    fn a_long_answer_is_cut_and_says_so() {
        let v =
            shortened(json!({ "content": [{ "type": "text", "text": "x".repeat(50_000) }], "structuredContent": {} }));
        assert_eq!(v["content"][0]["text"].as_str().unwrap().len(), LONGEST);
        assert!(v["content"][1]["text"].as_str().unwrap().contains("cut to"));
        assert!(v.get("structuredContent").is_none());
        let short = json!({ "content": [{ "type": "text", "text": "x" }], "isError": true });
        assert_eq!(shortened(short.clone()), short);
    }
}
