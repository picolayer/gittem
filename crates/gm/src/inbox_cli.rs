//! `gm inbox`: what needs you, from a shell. The messages of teammates that it also shows are
//! `team_cli`'s.

use anyhow::{Result, bail};
use serde_json::{Value, json};

use crate::sysdetect::now_ms;
use crate::team_cli::Hub;
use crate::text::urlencode;

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Only what needs you, most urgent first, without teammates' messages.
    List {
        /// open, snoozed, done or all.
        #[arg(long, default_value = "open")]
        state: String,
        /// Only this project's.
        #[arg(long)]
        project: Option<String>,
    },
    /// Mark items done (people only). One comes back when there is news about it.
    Done {
        /// Their ids, as `gm inbox` shows them.
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Hide items for a while (people only).
    Snooze {
        #[arg(required = true)]
        ids: Vec<String>,
        /// For how long: 30m, 4h, 1d or 2w; 30 days at most.
        #[arg(long = "for", default_value = "1d", value_parser = how_long, value_name = "TIME")]
        time: u64,
    },
    /// Take back `done` or `snooze` (people only).
    Reopen {
        #[arg(required = true)]
        ids: Vec<String>,
    },
}

/// Milliseconds in `30m`, `4h`, `1d` or `2w`.
fn how_long(s: &str) -> std::result::Result<u64, String> {
    let bad = || format!("`{s}` isn't a time: write 30m, 4h, 1d or 2w");
    let (n, unit) = s.split_at(s.find(|c: char| !c.is_ascii_digit()).ok_or_else(bad)?);
    let minutes = match unit {
        "m" => 1,
        "h" => 60,
        "d" => 24 * 60,
        "w" => 7 * 24 * 60,
        _ => return Err(bad()),
    };
    let n: u64 = n.parse().map_err(|_| bad())?;
    let ms = n.checked_mul(minutes * 60_000).filter(|t| *t > 0).ok_or_else(bad)?;
    if ms > crate::hub::inbox::SNOOZE_MAX { Err("30 days at most".into()) } else { Ok(ms) }
}

pub async fn run(cmd: Option<Cmd>, as_json: bool, hub: String, token: Option<String>) -> Result<()> {
    let agent = crate::secrets::detect_agent();
    let h = Hub::for_caller(hub, token, agent.as_deref())?;
    let (state, project, only) = match cmd {
        None => ("open".to_string(), None, false),
        Some(Cmd::List { state, project }) => (state, project, true),
        Some(cmd) => {
            if let Some(a) = agent {
                bail!(
                    "clearing the inbox is for people, not agents ({a} detected): fix the cause, and the item closes"
                );
            }
            return act(&h, cmd, as_json).await;
        }
    };
    let mut q = format!("/inbox?state={}", urlencode(&state));
    if let Some(p) = &project {
        q.push_str(&format!("&project={}", urlencode(p)));
    }
    if agent.is_some() {
        q.push_str(&format!("&cwd={}", urlencode(&std::env::current_dir()?.display().to_string())));
    }
    let mut v = match h.get(&q).await {
        Ok(v) => checked(v)?,
        // With the messages, items are an extra: an agent outside every project has none.
        Err(_) if !only => json!({ "items": [] }),
        Err(e) => return Err(e),
    };
    if as_json {
        if !only {
            v["messages"] = h.get("/team/messages?limit=50&reader=me").await?["messages"].clone();
        }
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let items = v["items"].as_array().cloned().unwrap_or_default();
    if items.is_empty() {
        println!("Nothing {}.", if state == "open" { "needs you" } else { state.as_str() });
    }
    print!("{}", render(&items));
    if !only {
        println!("\nMessages from teammates:");
        crate::team_cli::inbox(&h, false, None, false).await?;
    }
    Ok(())
}

fn checked(v: Value) -> Result<Value> {
    if let Some(e) = v["error"].as_str() {
        bail!("{e}");
    }
    Ok(v)
}

async fn act(h: &Hub, cmd: Cmd, as_json: bool) -> Result<()> {
    let (ids, action, until) = match cmd {
        Cmd::Done { ids } => (ids, "done", None),
        Cmd::Snooze { ids, time } => (ids, "snooze", Some(now_ms() + time)),
        Cmd::Reopen { ids } => (ids, "reopen", None),
        Cmd::List { .. } => unreachable!("listing isn't an action"),
    };
    let v = checked(h.post("/inbox", json!({ "ids": ids, "action": action, "until": until })).await?)?;
    if as_json {
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let said = match action {
        "done" => "Done",
        "snooze" => "Snoozed",
        _ => "Open again",
    };
    for i in v["items"].as_array().into_iter().flatten() {
        println!("{said}: {}", i["title"].as_str().unwrap_or(""));
    }
    Ok(())
}

/// The items under a heading for each priority. `*` marks one with news.
fn render(items: &[Value]) -> String {
    let mut out = String::new();
    for (p, head) in [("urgent", "Now"), ("normal", "Soon"), ("low", "When you have time")] {
        let some: Vec<&Value> = items.iter().filter(|i| i["priority"] == p).collect();
        if some.is_empty() {
            continue;
        }
        out.push_str(&format!("{head}:\n"));
        for i in some {
            let s = |k: &str| i[k].as_str().unwrap_or("");
            let project = i["project"].as_str().map(|p| format!(" ({p})")).unwrap_or_default();
            let mark = if i["read"] == true { ' ' } else { '*' };
            out.push_str(&format!("{mark} [{}] {}{project}\n", s("id"), s("title")));
            for more in [s("detail"), s("url")].iter().filter(|t| !t.is_empty()) {
                out.push_str(&format!("      {more}\n"));
            }
        }
    }
    out
}

/// What an agent needs of the items about its branch.
pub fn for_agent(items: &[Value]) -> Value {
    let some = |i: &Value| {
        let mut o = json!({ "kind": i["kind"], "title": i["title"] });
        for k in ["detail", "url"] {
            if i[k].as_str().is_some_and(|t| !t.is_empty()) {
                o[k] = i[k].clone();
            }
        }
        o
    };
    items.iter().take(10).map(some).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_to_snooze() {
        assert_eq!(how_long("30m"), Ok(30 * 60_000));
        assert_eq!(how_long("2w"), Ok(14 * 24 * 3_600_000));
        for bad in ["", "4", "h", "0h", "4y", "31d", "-1h", "99999999999999999999d"] {
            assert!(how_long(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn items_are_listed_under_their_priority() {
        let i = |id: &str, p: &str, read: bool| json!({ "id": id, "priority": p, "title": "CI failed on tax", "detail": "build failed", "project": "bookshop", "url": null, "read": read });
        assert_eq!(
            render(&[i("a1", "urgent", false), i("b2", "low", true)]),
            "Now:\n* [a1] CI failed on tax (bookshop)\n      build failed\nWhen you have time:\n  [b2] CI failed on tax (bookshop)\n      build failed\n"
        );
        assert_eq!(for_agent(&[i("a1", "urgent", false)])[0]["detail"], "build failed");
        assert!(for_agent(&[i("a1", "urgent", false)])[0].get("url").is_none());
    }
}
