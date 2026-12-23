//! `gm down`: take back what `gm up` and `gm context install --project` did in a repository.
//!
//! The hub forgets the project, and stops when it was the last one. gittem's entries come out of
//! the files it shares with other tools (`.mcp.json`, the agents' settings), which stay otherwise as
//! they are. What holds someone's work or settings (`.gittem/`, the data folder) is only listed,
//! with the command that removes it, unless `--purge` says to remove it too.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use crate::context_cli::{Dialect, setup};

pub struct DownArgs {
    pub path: PathBuf,
    pub hub: String,
    pub purge: bool,
    pub yes: bool,
}

pub async fn run(a: DownArgs) -> anyhow::Result<()> {
    let root = a.path.canonicalize()?;
    let root = crate::up::git_root(&root).unwrap_or(root);
    println!("gm down: {}\n", root.display());
    let data = crate::sysdetect::gittem_dir();
    let token = std::env::var("GITTEM_TOKEN")
        .ok()
        .filter(|t| !t.is_empty())
        .or_else(|| std::fs::read_to_string(data.join("hub.token")).ok().map(|t| t.trim().to_string()));
    let hub = Hub { url: a.hub.trim_end_matches('/').to_string(), token: token.unwrap_or_default() };

    // Asked before anything changes, so a "no" leaves everything as it was.
    let settings = root.join(".gittem");
    let answers = hub.projects().await;
    // A stopped hub on this machine: what it had is in its file.
    let stored = data.join("hub-projects.json");
    let projects = match &answers {
        None if hub.local_port().is_some() => read_stored(&stored),
        _ => answers.clone(),
    };
    let others: Vec<&Value> = projects.iter().flatten().filter(|p| !is_at(p, &root)).collect();
    let remove_data = a.purge && projects.is_some() && others.is_empty() && is_data_dir(&data);
    if a.purge {
        let mut what = Vec::new();
        if settings.is_dir() {
            what.push(format!("{} (notes, extensions, settings)", settings.display()));
        }
        if root.join(crate::config::FILE).is_file() {
            what.push(format!("{} (settings, checks)", root.join(crate::config::FILE).display()));
        }
        if remove_data {
            what.push(format!("{} (the hub's data: token, secrets store, caches, history)", data.display()));
        }
        if !what.is_empty() && !a.yes {
            confirm(&what)?;
        }
    }

    let here = projects.iter().flatten().find(|p| is_at(p, &root));
    match (&answers, here) {
        (Some(_), Some(p)) => {
            hub.remove(p["id"].as_str().unwrap_or_default()).await?;
            println!("✓ the hub at {} forgot this project", hub.url);
        }
        (None, Some(_)) => {
            forget_stored(&stored, &root)?;
            println!("✓ the hub, which isn't running, forgot this project");
        }
        (_, None) => println!("· the hub at {} doesn't have this project", hub.url),
    }
    match hub.local_port() {
        Some(port) if projects.is_some() && others.is_empty() => {
            if crate::hub_service::stop(port).await? {
                println!("✓ stopped the hub: it has no other project");
            }
            if let Some(file) = crate::hub_service::uninstall(port)? {
                println!("✓ it no longer starts at login (removed {})", file.display());
            }
        }
        Some(_) if projects.is_some() => println!("· the hub stays for {} other project(s)", others.len()),
        _ => {}
    }

    let mcp = root.join(".mcp.json");
    if remove_mcp(&mcp)? {
        println!("✓ took gittem out of .mcp.json");
    }
    for d in [Dialect::Claude, Dialect::Codex, Dialect::Gemini] {
        let file = setup::hooks_file(d, Some(&root));
        if setup::installed(&file) {
            setup::install(&file, d, "gm", true)?;
            // Nothing else was in it: the file gittem made, and its folder.
            if std::fs::read_to_string(&file).is_ok_and(|t| t.trim() == "{}") {
                std::fs::remove_file(&file)?;
                if let Some(dir) = file.parent() {
                    std::fs::remove_dir(dir).ok();
                }
            }
            println!("✓ took gittem's hooks out of {}", file.strip_prefix(&root).unwrap_or(&file).display());
        }
    }

    if projects.is_some() && others.is_empty() {
        for (file, done) in crate::secrets::stop_protecting() {
            match done {
                Ok(()) => println!("✓ took gm's settings for secrets out of {}", file.display()),
                Err(e) => println!("· {} is left as it is: {e:#}", file.display()),
            }
        }
    } else if crate::secrets::protects() {
        println!("· gm's settings for secrets stay in your agents' settings: other projects may use them");
    }

    let mut left: Vec<(String, String)> = Vec::new();
    if settings.is_dir() {
        if a.purge {
            std::fs::remove_dir_all(&settings)?;
            println!("✓ removed .gittem/");
        } else {
            left.push((".gittem/ (notes, extensions, older settings)".into(), format!("rm -r {}", quoted(&settings))));
        }
    }
    let file = root.join(crate::config::FILE);
    if file.is_file() {
        if a.purge {
            std::fs::remove_file(&file)?;
            println!("✓ removed {}", crate::config::FILE);
        } else {
            left.push((format!("{} (settings, checks)", crate::config::FILE), format!("rm {}", quoted(&file))));
        }
    }
    for (d, name) in [(Dialect::Claude, "claude"), (Dialect::Codex, "codex"), (Dialect::Gemini, "gemini")] {
        let file = setup::hooks_file(d, None);
        if setup::installed(&file) {
            left.push((
                format!("hooks for every repository, in {}", file.display()),
                format!("gm context install {name} --remove"),
            ));
        }
    }
    if remove_data {
        std::fs::remove_dir_all(&data)?;
        println!("✓ removed {}", data.display());
    } else if is_data_dir(&data) {
        let what = if others.is_empty() { "the hub's data" } else { "the hub's data, which other projects use" };
        left.push((format!("{} ({what})", data.display()), format!("rm -r {}", quoted(&data))));
    }
    if let Ok(gm) = std::env::current_exe() {
        left.push(("the gm command".into(), format!("rm {}", quoted(&gm))));
    }
    println!("\nLeft, with the command that removes each:");
    for (what, how) in left {
        println!("  {what}\n    {how}");
    }
    Ok(())
}

fn confirm(what: &[String]) -> anyhow::Result<()> {
    println!("--purge deletes for good:");
    for w in what {
        println!("  {w}");
    }
    anyhow::ensure!(std::io::stdin().is_terminal(), "nothing was changed: run it again with --yes to delete these");
    print!("Delete? [y/N] ");
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    anyhow::ensure!(matches!(answer.trim(), "y" | "Y" | "yes"), "nothing was changed");
    println!();
    Ok(())
}

fn quoted(p: &Path) -> String {
    let s = p.display().to_string();
    let plain = s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c));
    if plain { s } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

/// GITTEM_HOME can name any folder: only one a hub wrote to is gittem's to delete.
fn is_data_dir(p: &Path) -> bool {
    p.join("hub.token").is_file()
}

fn is_at(project: &Value, root: &Path) -> bool {
    project["path"].as_str().is_some_and(|p| Path::new(p).canonicalize().is_ok_and(|p| p == root))
}

/// Take the `gittem` server out of an `.mcp.json`, and the file when nothing else is in it.
fn remove_mcp(path: &Path) -> anyhow::Result<bool> {
    let Ok(text) = std::fs::read_to_string(path) else { return Ok(false) };
    let mut v: Value = serde_json::from_str(&text)
        .map_err(|e| anyhow::anyhow!("{} isn't valid JSON ({e}): take the gittem entry out by hand", path.display()))?;
    let Some(servers) = v["mcpServers"].as_object_mut() else { return Ok(false) };
    if servers.shift_remove("gittem").is_none() {
        return Ok(false);
    }
    let empty = servers.is_empty() && v.as_object().is_some_and(|o| o.len() == 1);
    if empty {
        std::fs::remove_file(path)?;
    } else {
        std::fs::write(path, serde_json::to_string_pretty(&v)? + "\n")?;
    }
    Ok(true)
}

/// The projects a hub that isn't running would load.
fn read_stored(file: &Path) -> Option<Vec<Value>> {
    let v: Value = serde_json::from_slice(&std::fs::read(file).ok()?).ok()?;
    v["projects"].as_array().cloned()
}

fn forget_stored(file: &Path, root: &Path) -> anyhow::Result<()> {
    let mut v: Value = serde_json::from_slice(&std::fs::read(file)?)?;
    if let Some(ps) = v["projects"].as_array_mut() {
        ps.retain(|p| !is_at(p, root));
    }
    Ok(crate::files::write_atomic(file, &serde_json::to_vec_pretty(&v)?)?)
}

struct Hub {
    url: String,
    token: String,
}

impl Hub {
    async fn projects(&self) -> Option<Vec<Value>> {
        let r = reqwest::Client::new()
            .get(format!("{}/api/hub", self.url))
            .bearer_auth(&self.token)
            .timeout(Duration::from_secs(3))
            .send()
            .await
            .ok()?;
        if !r.status().is_success() {
            return None;
        }
        r.json::<Value>().await.ok()?["projects"].as_array().cloned()
    }

    async fn remove(&self, id: &str) -> anyhow::Result<()> {
        let url = format!("{}/api/projects/{}", self.url, crate::text::urlencode(id));
        let r = reqwest::Client::new().delete(url).bearer_auth(&self.token).send().await?;
        anyhow::ensure!(r.status().is_success(), "the hub didn't remove the project: {}", r.status());
        Ok(())
    }

    /// The hub's port, when its address is this machine.
    fn local_port(&self) -> Option<u16> {
        let (host, port) = self.url.strip_prefix("http://")?.rsplit_once(':')?;
        matches!(host, "127.0.0.1" | "localhost" | "[::1]").then(|| port.parse().ok())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_gittems_entry_leaves_mcp_json() {
        let dir = std::env::temp_dir().join(format!("gm-down-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join(".mcp.json");
        assert!(!remove_mcp(&f).unwrap(), "no file");
        std::fs::write(&f, r#"{"mcpServers":{"gittem":{"command":"gm"},"other":{"command":"x"}}}"#).unwrap();
        assert!(remove_mcp(&f).unwrap());
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(v, serde_json::json!({ "mcpServers": { "other": { "command": "x" } } }));
        assert!(!remove_mcp(&f).unwrap(), "already out");
        std::fs::write(&f, r#"{"mcpServers":{"gittem":{"command":"gm"}}}"#).unwrap();
        assert!(remove_mcp(&f).unwrap());
        assert!(!f.exists(), "the file gm up made");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_stopped_hub_forgets_only_this_project() {
        let dir = std::env::temp_dir().join(format!("gm-down-{}", uuid::Uuid::new_v4().simple()));
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let f = dir.join("hub-projects.json");
        let stored =
            serde_json::json!({ "default": "a", "projects": [{ "id": "a", "path": a }, { "id": "b", "path": b }] });
        std::fs::write(&f, stored.to_string()).unwrap();
        forget_stored(&f, &a.canonicalize().unwrap()).unwrap();
        let left = read_stored(&f).unwrap();
        assert_eq!(left.iter().map(|p| p["id"].as_str().unwrap()).collect::<Vec<_>>(), ["b"]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_hub_elsewhere_isnt_this_machines() {
        let port = |url: &str| Hub { url: url.into(), token: String::new() }.local_port();
        assert_eq!(port("http://127.0.0.1:7420"), Some(7420));
        assert_eq!(port("http://100.64.0.1:7420"), None);
        assert_eq!(port("https://hub.example.com"), None);
    }
}
