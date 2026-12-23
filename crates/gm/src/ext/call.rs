//! One call of an extension's tool, whoever makes it: the version a person trusted, a person's
//! yes where the manifest asks for one, a deadline, and a line in the audit log however it ends.

use std::time::Instant;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use super::log::Entry;
use super::manifest::Repo;
use super::pool::Pool;
use super::session::Failure;
use super::trust::{self, Usable};
use super::{Place, log, tools};

/// Who a call is for.
#[derive(Clone, Debug, PartialEq)]
pub enum By {
    You,
    Agent(String),
    /// A hook, on this event.
    Event(String),
}

impl By {
    pub fn name(&self) -> String {
        match self {
            By::You => "you".into(),
            By::Agent(a) => format!("agent:{a}"),
            By::Event(e) => format!("event:{e}"),
        }
    }
}

/// The version of `id` that runs from this checkout, or why none does.
pub async fn usable(place: &Place, id: &str) -> Result<Usable> {
    let (p, id) = (place.clone(), id.to_string());
    tokio::task::spawn_blocking(move || trust::find(&p, &id)?.usable(&p)).await?
}

/// Its tools: those remembered, or the ones it has when it starts.
pub async fn tools_of(pool: &Pool, place: &Place, u: &Usable) -> Result<Vec<Value>> {
    match tools::known(u) {
        Some(t) => Ok(t),
        None => pool.tools(place, u).await.map_err(|e| anyhow!("{}: {e}", u.id)),
    }
}

/// Call a tool. The answer is MCP's result: `content`, and `isError` when the tool says it failed.
pub async fn call(pool: &Pool, place: &Place, id: &str, tool: &str, args: Value, by: By) -> Result<Value> {
    let started = Instant::now();
    let mut entry = Entry::new(by.name(), id, "", tool, "not run");
    entry.args = args.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let r = attempt(pool, place, id, tool, args, &by, &mut entry).await;
    entry.ms = started.elapsed().as_millis() as u64;
    log::write(place, &entry);
    r
}

async fn attempt(
    pool: &Pool,
    place: &Place,
    id: &str,
    tool: &str,
    args: Value,
    by: &By,
    entry: &mut Entry,
) -> Result<Value> {
    let u = usable(place, id).await.inspect_err(|_| entry.outcome = "not trusted".into())?;
    entry.version = u.hash.chars().take(12).collect();
    if !(args.is_object() || args.is_null()) {
        bail!("{id}.{tool} takes its arguments as an object, not `{args}`");
    }
    let known = tools_of(pool, place, &u).await?;
    tools::find(&u, &known, tool)?;
    let args = if args.is_null() { json!({}) } else { args };
    if let By::Agent(who) = by
        && u.manifest.agent.approval.contains_key(tool)
    {
        let (root, who, name) = (place.main.clone(), who.clone(), format!("{id}.{tool}"));
        let (asked, folder) = (format!("{name} {args}"), place.checkout.clone());
        let ask = move || crate::secrets::ask_call(&root, &who, &name, &asked, &folder);
        tokio::task::spawn_blocking(ask).await?.inspect_err(|_| entry.outcome = "not approved".into())?;
        // The yes is for the version that asked: a person may have taken trust back meanwhile.
        if usable(place, id).await.inspect_err(|_| entry.outcome = "not trusted".into())?.hash != u.hash {
            bail!("{id} changed while a person was asked about this call: call it again");
        }
    }
    let mut meta = json!({ "gittem/caller": by.name() });
    if u.manifest.permissions.repo != Repo::None {
        meta["gittem/checkout"] = json!(place.checkout);
    }
    let r = pool.call(place, &u, json!({ "name": tool, "arguments": args, "_meta": meta })).await;
    entry.outcome = match &r {
        Ok(v) if v["isError"] == true => "error",
        Ok(_) => "ok",
        Err(Failure::Answer(_)) => "error",
        Err(Failure::Timeout(_)) => "timeout",
        Err(Failure::Ended(_)) => "crashed",
    }
    .into();
    r.map_err(|e| anyhow!("{id}.{tool}: {e}"))
}

/// A result as text: what a terminal or an agent reads.
pub fn text(result: &Value) -> String {
    let parts = result["content"].as_array().into_iter().flatten().map(|c| match c["type"].as_str() {
        Some("text") => c["text"].as_str().unwrap_or("").to_string(),
        Some("resource") => {
            c["resource"]["text"].as_str().map_or_else(|| c["resource"]["uri"].to_string(), str::to_string)
        }
        Some("resource_link") => c["uri"].as_str().unwrap_or("").to_string(),
        kind => format!("[{} {}]", kind.unwrap_or("content"), c["mimeType"].as_str().unwrap_or("")),
    });
    let text = parts.collect::<Vec<_>>().join("\n");
    match &result["structuredContent"] {
        Value::Null => text,
        s if text.trim().is_empty() => s.to_string(),
        _ => text,
    }
}
