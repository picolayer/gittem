//! `gm github`: what the hub uses of GitHub's request limits, and the GitHub Apps it reads with.

use serde_json::json;

use crate::cli::GithubCmd;
use crate::team_cli::Hub;

pub async fn run(cmd: Option<GithubCmd>, as_json: bool, hub: String, token: Option<String>) -> anyhow::Result<()> {
    let h = Hub::new(hub, token)?;
    let (v, text) = match cmd.unwrap_or(GithubCmd::Usage) {
        GithubCmd::Usage => {
            let v = h.get("/github").await?;
            let text = v["text"].as_str().unwrap_or("").trim_end().to_string();
            (v, text)
        }
        GithubCmd::Connect { owner, personal, host, extra } => {
            let cwd = std::env::current_dir().ok().map(|p| p.display().to_string());
            let body = json!({ "owner": owner, "personal": personal, "host": host, "extra": extra, "cwd": cwd, "origin": h.url });
            let v = h.post("/github/apps", body).await?;
            let text = format!(
                "Open this in your browser, within the hour, to make the app for {}:\n\n  {}\n\n\
                 GitHub asks you to confirm it, then which repositories it may read. `gm github` shows it once connected.",
                v["owner"].as_str().unwrap_or("you"),
                v["url"].as_str().unwrap_or("")
            );
            (v, text)
        }
        GithubCmd::Disconnect { id } => {
            let v = h.delete(&format!("/github/apps/{id}")).await?;
            let a = &v["removed"];
            let text = format!(
                "Forgot {} and deleted its key from this hub. The app is still on GitHub, where its owner can delete it: {}",
                a["name"].as_str().unwrap_or("the app"),
                a["url"].as_str().unwrap_or("")
            );
            (v, text)
        }
    };
    if let Some(e) = v["error"].as_str() {
        anyhow::bail!("{e}");
    }
    if as_json {
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        println!("{text}");
    }
    Ok(())
}
