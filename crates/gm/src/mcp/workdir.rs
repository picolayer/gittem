//! Tools the hub answers for the agent's working directory: the team's notes, edits by anchor, why
//! code is like it is, and the context engine's answer for a moment.

use serde_json::{Value, json};

use super::{Client, urlencode};

/// The notes for a path, or a new one written as proposed.
/// Where a note on a pattern applies: how many places, and the first ones.
fn places(v: &Value) -> String {
    let Some(at) = v["at"].as_array() else { return String::new() };
    let mut s = format!("{} places in {} files", v["total"], v["files"]);
    for p in at.iter().take(10) {
        let line = p["line"].as_u64().filter(|l| *l > 0).map(|l| format!(":{l}")).unwrap_or_default();
        s.push_str(&format!("\n- `{}{line}`", p["path"].as_str().unwrap_or("")));
    }
    s
}

pub(super) async fn notes(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let cwd = std::env::current_dir().ok().map(|d| d.to_string_lossy().into_owned());
    let project = args.get("project").and_then(|v| v.as_str()).filter(|p| !p.is_empty());
    if args["action"] == "add" {
        let mut body = json!({ "cwd": cwd, "anchor": args["anchor"], "text": args["text"], "kind": args["kind"], "dry_run": args["dry_run"] == true, "broad": args["broad"] == true });
        if let Some(p) = project {
            body["project"] = json!(p);
        }
        let v = c.post("/notes", body).await?;
        let places = places(&v["places"]);
        if args["dry_run"] == true {
            let at = if places.is_empty() { ".".into() } else { format!(": {places}") };
            return Ok(Value::String(format!(
                "Nothing written. It would be on `{}`{at}",
                v["anchor"].as_str().unwrap_or("")
            )));
        }
        let at = if places.is_empty() { String::new() } else { format!("\nIt's on {places}") };
        return Ok(Value::String(format!(
            "Wrote `{}`: a proposed {} note on `{}`. A person accepts it with `gm notes verify`.{at}",
            v["file"].as_str().unwrap_or(""),
            v["note"]["kind"].as_str().unwrap_or("note"),
            v["note"]["anchor"].as_str().unwrap_or("")
        )));
    }
    let mut q = vec![format!("cwd={}", urlencode(cwd.as_deref().unwrap_or("")))];
    if let Some(p) = args["path"].as_str().filter(|p| !p.is_empty()) {
        q.push(format!("path={}", urlencode(p)));
    }
    if let Some(p) = project {
        q.push(format!("project={}", urlencode(p)));
    }
    let v = c.get(&format!("/notes?{}", q.join("&"))).await?;
    let rows = v["notes"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        return Ok(Value::String("No notes here.".into()));
    }
    let mut out = String::new();
    for r in rows {
        let n = &r["note"];
        let st = &r["state"];
        let state = match st["state"].as_str() {
            Some("current") => String::new(),
            Some("moved") => format!(" (its code moved to `{}`)", st["moved_to"].as_str().unwrap_or("?")),
            Some("changed") => {
                format!(" (its code changed since: check it still holds; {})", st["why"].as_str().unwrap_or(""))
            }
            Some("orphaned") => " (the code it describes is gone)".into(),
            _ => String::new(),
        };
        let proposed = if n["status"] == "proposed" { ", proposed" } else { "" };
        out.push_str(&format!(
            "- {} on `{}`{proposed}{state}: {}\n",
            n["kind"].as_str().unwrap_or("note"),
            n["anchor"].as_str().unwrap_or(""),
            n["text"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ")
        ));
    }
    // For the whole repository only: about the notes, not about one file.
    if args["path"].as_str().is_none_or(str::is_empty) {
        for r in v["repeated"].as_array().into_iter().flatten() {
            let ids: Vec<&str> = r["lessons"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            out.push_str(&format!(
                "Lessons with the same cause: `{}`. Suggest a rule to the user: \"{}\"{}\n",
                ids.join("`, `"),
                r["rule"].as_str().unwrap_or(""),
                r["check"].as_str().map_or(String::new(), |c| format!(", and a check for .gittem/checks.yaml:\n{c}"))
            ));
        }
    }
    Ok(Value::String(out))
}

pub(super) async fn edit(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let cwd = std::env::current_dir().ok().map(|d| d.to_string_lossy().into_owned());
    let mut body = json!({ "cwd": cwd, "action": args["action"].as_str().unwrap_or("") });
    for k in ["anchor", "code", "new_name", "preview", "project"] {
        if let Some(v) = args.get(k).and_then(|v| v.as_str()).filter(|v| !v.is_empty()) {
            body[k] = json!(v);
        }
    }
    let v = c.post("/edit", body).await?;
    Ok(Value::String(v["text"].as_str().unwrap_or("").to_string()))
}

/// Notes, commits and docs behind a piece of code.
pub(super) async fn why(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let cwd = std::env::current_dir().ok().map(|d| d.to_string_lossy().into_owned());
    let mut q = vec![
        format!("cwd={}", urlencode(cwd.as_deref().unwrap_or(""))),
        format!("anchor={}", urlencode(args["anchor"].as_str().unwrap_or(""))),
    ];
    if let Some(p) = args.get("project").and_then(|v| v.as_str()).filter(|p| !p.is_empty()) {
        q.push(format!("project={}", urlencode(p)));
    }
    let v = c.get(&format!("/why?{}", q.join("&"))).await?;
    Ok(Value::String(render_why(&v)))
}

fn render_why(v: &Value) -> String {
    let mut out = format!("Why `{}` is like it is", v["anchor"].as_str().unwrap_or(""));
    if let Some(l) = v["lines"].as_object() {
        out.push_str(&format!(" (lines {}–{})", l["start"], l["end"]));
    }
    out.push_str(":\n");
    let notes = v["notes"].as_array().cloned().unwrap_or_default();
    if !notes.is_empty() {
        out.push_str("\nNotes:\n");
        for n in &notes {
            let text: String = n["text"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
            out.push_str(&format!(
                "- {} {} on `{}` ({}{}): {}\n",
                if n["kind"].as_str().is_some_and(|k| k.starts_with(['a', 'e', 'i', 'o', 'u'])) { "An" } else { "A" },
                n["kind"].as_str().unwrap_or("note"),
                n["anchor"].as_str().unwrap_or(""),
                n["relation"].as_str().unwrap_or(""),
                if n["proposed"] == true { ", proposed by an agent" } else { "" },
                text
            ));
            out.push_str(&format!("  [{}]\n", n["file"].as_str().unwrap_or("")));
        }
    }
    let commits = v["commits"].as_array().cloned().unwrap_or_default();
    if !commits.is_empty() {
        out.push_str(&format!(
            "\nCommits that changed {}, newest first{}:\n",
            v["history_of"].as_str().unwrap_or("it"),
            if v["uncommitted"] == true { " (the file also has uncommitted changes)" } else { "" }
        ));
        for c in &commits {
            let hash: String = c["commit"].as_str().unwrap_or("").chars().take(10).collect();
            out.push_str(&format!(
                "- {} {} {}: {}",
                c["date"].as_str().unwrap_or(""),
                hash,
                c["author"].as_str().unwrap_or(""),
                c["subject"].as_str().unwrap_or("")
            ));
            if let Some(u) = c["url"].as_str() {
                out.push_str(&format!(" <{u}>"));
            }
            out.push('\n');
            if let Some(b) = c["body"].as_str().filter(|b| !b.is_empty()) {
                out.push_str(&format!("  \"{b}\"\n"));
            }
        }
    } else if v["history_of"].as_str().is_some_and(|h| !h.is_empty()) {
        out.push_str("\nNo commit history for it (new, or the history isn't here).\n");
    }
    let docs = v["docs"].as_array().cloned().unwrap_or_default();
    if !docs.is_empty() {
        out.push_str("\nDocs that name it:\n");
        for d in &docs {
            let ls: Vec<String> =
                d["lines"].as_array().map(|a| a.iter().map(|x| x.to_string()).collect()).unwrap_or_default();
            out.push_str(&format!(
                "- `{}`:{} names `{}`\n",
                d["doc"].as_str().unwrap_or(""),
                ls.join(","),
                d["names"].as_str().unwrap_or("")
            ));
        }
    }
    if notes.is_empty() && commits.is_empty() && docs.is_empty() {
        out.push_str("Nothing recorded: no notes, commits or docs. If you learn why, a note (`notes` add) keeps it for the next agent.\n");
    }
    out.trim_end().to_string()
}

/// The context engine's answer for a moment, asked for instead of pushed by a hook.
pub(super) async fn context(c: &Client, args: &Value) -> anyhow::Result<Value> {
    let cwd = std::env::current_dir().ok();
    let path =
        args["path"].as_str().filter(|p| !p.is_empty()).map(|p| match (&cwd, std::path::Path::new(p).is_absolute()) {
            (Some(d), false) => d.join(p).to_string_lossy().into_owned(),
            _ => p.to_string(),
        });
    let mut body = json!({ "moment": args["moment"], "cwd": cwd, "path": path, "prompt": args["prompt"], "pattern": args["pattern"], "command": args["command"], "output": args["output"], "repeat": true, "agent": "mcp" });
    if let Some(p) = args.get("project").and_then(|v| v.as_str()).filter(|p| !p.is_empty()) {
        body["project"] = json!(p);
    }
    let a = c.post("/context", body).await?;
    if let Some(d) = a["deny"].as_str() {
        return Ok(Value::String(format!("An edit here would be refused: {d}")));
    }
    let text = a["text"].as_str().unwrap_or("");
    Ok(Value::String(if text.is_empty() { "Nothing for this moment.".into() } else { text.to_string() }))
}
