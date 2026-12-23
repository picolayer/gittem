//! `gm resources`: what this machine runs for agents (a container engine and the like), and
//! making sure of one (`need`), or starting and stopping it by hand.

use serde_json::json;

use crate::cli::ResourcesCmd;
use crate::team_cli::Hub;
use crate::text::urlencode;

pub async fn run(cmd: Option<ResourcesCmd>, as_json: bool, hub: String, token: Option<String>) -> anyhow::Result<i32> {
    let h = Hub::new(hub, token)?;
    let v = match &cmd {
        None | Some(ResourcesCmd::List) => h.get("/resources").await?,
        Some(ResourcesCmd::Need { name, wait }) => {
            let cwd = std::env::current_dir().ok().map(|p| p.display().to_string());
            h.post(&format!("/resources/{}/need", urlencode(name)), json!({ "wait_ms": wait * 1000, "cwd": cwd }))
                .await?
        }
        Some(ResourcesCmd::Start { name }) => {
            h.post(&format!("/resources/{}/start", urlencode(name)), json!({ "by": "cli" })).await?
        }
        Some(ResourcesCmd::Stop { name }) => {
            h.post(&format!("/resources/{}/stop", urlencode(name)), json!({ "by": "cli" })).await?
        }
        Some(ResourcesCmd::Memory { setting: None }) => h.get("/memory").await?,
        Some(ResourcesCmd::Memory { setting: Some(s) }) => {
            if let Some(a) = crate::secrets::detect_agent() {
                anyhow::bail!("how much memory gittem may take is a person's choice ({a} detected): ask yours");
            }
            h.put("/memory", json!({ "memory": s })).await?
        }
    };
    if let Some(e) = v["error"].as_str().filter(|_| v["allowed_mb"].is_null()) {
        anyhow::bail!("{e}");
    }
    if as_json {
        println!("{}", serde_json::to_string_pretty(&v)?);
    }
    let Some(ResourcesCmd::Need { name, .. }) = &cmd else {
        if !as_json {
            println!("{}", v["text"].as_str().unwrap_or("").trim_end());
        }
        return Ok(0);
    };
    if v["known"] != true {
        anyhow::bail!("no resource `{name}` on this machine: `gm resources` lists them");
    }
    let title = v["title"].as_str().unwrap_or(name);
    let text = v["text"].as_str().unwrap_or("");
    if v["ready"] == true {
        if !as_json {
            println!("{}", if text.is_empty() { format!("{title} is running.") } else { text.to_string() });
        }
        return Ok(0);
    }
    if !as_json {
        let why = if v["starting"] == true {
            format!("{title} isn't ready yet: it's still starting. Run this again to wait longer.")
        } else {
            text.to_string()
        };
        eprintln!("{why}");
    }
    Ok(1)
}
