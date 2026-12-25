//! `gm similar`: issues and pull requests like a text, and who is on an issue already.

use serde_json::{Value, json};

use crate::team_cli::Hub;

pub struct Asked {
    pub text: Vec<String>,
    pub body: Option<String>,
    pub number: Option<u64>,
    pub limit: usize,
    pub project: Option<String>,
    pub json: bool,
}

pub async fn run(h: &Hub, a: Asked) -> anyhow::Result<()> {
    let body = match a.body.as_deref() {
        Some("-") => std::io::read_to_string(std::io::stdin())?,
        Some(f) => std::fs::read_to_string(f).map_err(|e| anyhow::anyhow!("{f}: {e}"))?,
        None => String::new(),
    };
    let title = a.text.join(" ");
    let ask = json!({ "title": title, "body": body, "number": a.number, "limit": a.limit, "project": a.project,
        "cwd": std::env::current_dir().ok() });
    let v = h.post("/similar", ask).await?;
    if let Some(e) = v["error"].as_str() {
        anyhow::bail!("{e}");
    }
    if a.json {
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        println!("{}", text(&v));
    }
    Ok(())
}

fn text(v: &Value) -> String {
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut out = Vec::new();
    if let Some(n) = v["number"].as_u64() {
        let title = v["title"].as_str().map(|t| format!("  {t} ({})", s(v, "state"))).unwrap_or_default();
        out.push(format!("#{n}{title}"));
        let on = v["on_it"].as_array().cloned().unwrap_or_default();
        if on.is_empty() {
            out.push("  nobody gittem knows of is on it".into());
        }
        out.extend(on.iter().map(|o| format!("  on it: {}", s(o, "text"))));
        out.push(String::new());
    }
    let read = &v["read"];
    let near = v["similar"].as_array().cloned().unwrap_or_default();
    for h in &near {
        let mark = if h["strong"] == true { "  << near match" } else { "" };
        let kind = if h["kind"] == "issue" { "issue" } else { "pull request" };
        out.push(format!("#{} {}{mark}", h["number"], s(h, "title")));
        let of = h["duplicate_of"].as_u64().map(|n| format!(" as a duplicate of #{n}")).unwrap_or_default();
        out.push(format!("    {}{of} {kind}, {}", s(h, "state"), s(h, "url")));
        for x in h["via"].as_array().into_iter().flatten() {
            let kind = if x["kind"] == "issue" { "its duplicate" } else { "pull request" };
            out.push(format!("    {kind} #{} {} ({})", x["number"], s(x, "title"), s(x, "state")));
        }
        let shares: Vec<&str> = h["shares"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !shares.is_empty() {
            out.push(format!("    shares: {}", shares.join(", ")));
        }
    }
    if near.is_empty() && !read["at"].is_null() {
        out.push("Nothing like it.".into());
    }
    match (read["error"].as_str(), read["at"].as_u64()) {
        (Some(e), None) => out.push(format!("Couldn't read the issues: {e}")),
        (Some(e), Some(at)) => out.push(format!("As of {}: {e}", crate::testruns::ago(at))),
        (None, None) => out.push("The issues are still being read: ask again in a minute.".into()),
        (None, Some(_)) => out.push(format!(
            "Compared with {} issues and {} pull requests: open ones, and those closed in the last {} days.",
            read["issues"],
            read["pull_requests"],
            crate::similar::RECENT_DAYS
        )),
    }
    out.join("\n")
}
