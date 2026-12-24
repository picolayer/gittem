//! `gm hub install`, `uninstall`, `stop` and `status`: the hub as something the machine runs.
//!
//! `gm up` starts a hub as a plain background process, which a reboot ends. Installed, it starts at
//! login: a launchd agent on macOS, a systemd user unit on Linux. The service file holds the hub's
//! flags and the PATH to find git and the project's tools with, never the token: the hub reads that
//! from its own file.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use clap::{Args, Subcommand};
use serde_json::{Value, json};

#[derive(Args, Debug, Clone)]
pub struct HubArgs {
    /// Address to listen on. Use 0.0.0.0:7420 to let other machines join.
    #[arg(long, default_value = "127.0.0.1:7420")]
    pub listen: SocketAddr,
    /// Repository to index and to sync to nodes.
    #[arg(long)]
    pub repo: Option<PathBuf>,
    /// Access token (default: GITTEM_TOKEN or ~/.gittem/hub.token, created if missing).
    #[arg(long)]
    pub token: Option<String>,
    /// Display name of the hub.
    #[arg(long, default_value = "personal hub")]
    pub name: String,
    /// Also listen here for teammates' hubs (only signed team routes), e.g. your tailnet
    /// address 100.x.y.z:7421 or 0.0.0.0:7421 on a trusted LAN.
    #[arg(long)]
    pub team_listen: Option<SocketAddr>,
    /// The URL teammates use to reach the team listener, if not http://<team-listen>.
    #[arg(long)]
    pub team_url: Option<String>,
    /// Also listen here for coding agents on other machines or in containers: only `/mcp`, which
    /// reads code, with a key from `gm hub key add`. E.g. your tailnet address 100.x.y.z:7422.
    #[arg(long)]
    pub mcp_listen: Option<SocketAddr>,
}

#[derive(Subcommand, Debug)]
pub enum HubCmd {
    /// Start the hub now and at every login, with these flags (launchd on macOS, systemd on Linux).
    Install(HubArgs),
    /// Stop the hub and don't start it at login any more. Its data stays.
    Uninstall {
        #[arg(long, default_value_t = 7420)]
        port: u16,
    },
    /// Stop the hub on this machine. An installed one starts again at the next login.
    Stop {
        #[arg(long, default_value_t = 7420)]
        port: u16,
    },
    /// Whether a hub runs here, since when, with which projects, and whether it starts at login.
    /// Exits 1 when none runs.
    Status {
        #[arg(long, default_value_t = 7420)]
        port: u16,
    },
    /// Keys that let a coding agent on another machine or in a container read code from this
    /// hub over MCP, without a gm of its own.
    Key {
        #[command(subcommand)]
        cmd: KeyCmd,
        #[arg(long, env = "GITTEM_HUB", default_value = "http://127.0.0.1:7420", global = true)]
        hub: String,
        #[arg(long, env = "GITTEM_TOKEN", global = true)]
        token: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum KeyCmd {
    /// Make a key for one machine. It is shown once.
    Add {
        /// The machine or container it is for.
        name: String,
        /// A project it opens (an id from `gm tool list_projects`). Repeat it for more.
        #[arg(long = "project", required_unless_present = "all_projects")]
        projects: Vec<String>,
        /// Open every project, also those added later.
        #[arg(long, conflicts_with = "projects")]
        all_projects: bool,
    },
    /// The keys there are, what each opens and when it was last used.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Take a key back, by its name or id. It stops working at once.
    Revoke { key: String },
}

async fn key(cmd: KeyCmd, hub: String, token: Option<String>) -> anyhow::Result<()> {
    let h = crate::team_cli::Hub::for_caller(hub, token, crate::secrets::detect_agent().as_deref())?;
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    match cmd {
        KeyCmd::Add { name, projects, all_projects } => {
            let body = json!({ "name": name, "projects": projects, "all_projects": all_projects });
            let v = h.post("/mcp-keys", body).await?;
            anyhow::ensure!(
                v["key"].is_string(),
                "{}",
                v["error"].as_str().unwrap_or("this hub makes no keys: update it")
            );
            let at = match projects.as_slice() {
                [one] => format!("{}?project={}", s(&v["address"]), crate::mcp::urlencode(one)),
                _ => s(&v["address"]),
            };
            println!("The key for {name}, shown only now:\n\n  {}\n", s(&v["key"]));
            println!("On that machine, for Claude Code:\n");
            println!("  claude mcp add --transport http gittem '{at}' --header 'Authorization: Bearer <key>'\n");
            println!("Put an address it can reach there. It reads code only; `gm hub key revoke` takes it back.");
        }
        KeyCmd::List { json } => {
            let v = h.get("/mcp-keys").await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&v)?);
                return Ok(());
            }
            let keys = v["keys"].as_array().cloned().unwrap_or_default();
            if keys.is_empty() {
                println!("No keys. `gm hub key add <machine> --project <id>` makes one.");
            }
            for k in &keys {
                let opens = k["projects"]
                    .as_array()
                    .map_or_else(|| "every project".into(), |l| l.iter().map(s).collect::<Vec<_>>().join(", "));
                let used = if k["used_at"].is_null() {
                    "not used since the hub started"
                } else {
                    "used since the hub started"
                };
                println!("{}  {}  opens {opens}; {used}", s(&k["id"]), s(&k["name"]));
            }
        }
        KeyCmd::Revoke { key } => {
            h.delete(&format!("/mcp-keys/{}", crate::mcp::urlencode(&key))).await?;
            println!("Revoked {key}.");
        }
    }
    Ok(())
}

pub async fn run(cmd: HubCmd) -> anyhow::Result<i32> {
    match cmd {
        HubCmd::Install(a) => install(a).await?,
        HubCmd::Key { cmd, hub, token } => key(cmd, hub, token).await?,
        HubCmd::Uninstall { port } => {
            let stopped = stop(port).await?;
            match uninstall(port)? {
                Some(file) => println!("The hub no longer starts at login (removed {}).", file.display()),
                None => println!("No hub is installed for port {port}."),
            }
            if stopped {
                println!("Stopped the hub on port {port}. Its data is still in {}.", data_dir());
            }
        }
        HubCmd::Stop { port } => {
            if !stop(port).await? {
                println!("No hub runs on port {port}.");
            } else {
                println!("Stopped the hub on port {port}.");
                if service_file(port)?.is_file() {
                    println!("It starts again at the next login; `gm hub uninstall` ends that.");
                }
            }
        }
        HubCmd::Status { port } => return status(port).await,
    }
    Ok(0)
}

fn data_dir() -> String {
    crate::sysdetect::gittem_dir().display().to_string()
}

fn label(port: u16) -> String {
    let base = if cfg!(target_os = "macos") { "com.gittem.hub" } else { "gittem-hub" };
    if port == 7420 { base.into() } else { format!("{base}-{port}") }
}

fn service_file(port: u16) -> anyhow::Result<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").ok_or_else(|| anyhow::anyhow!("HOME isn't set"))?);
    Ok(if cfg!(target_os = "macos") {
        home.join("Library/LaunchAgents").join(format!("{}.plist", label(port)))
    } else {
        let config = std::env::var_os("XDG_CONFIG_HOME").map_or_else(|| home.join(".config"), PathBuf::from);
        config.join("systemd/user").join(format!("{}.service", label(port)))
    })
}

/// The command line the service runs.
fn command_line(gm: &Path, a: &HubArgs, repo: Option<&Path>) -> Vec<String> {
    let mut v = vec![gm.display().to_string(), "hub".into(), "--listen".into(), a.listen.to_string()];
    if let Some(r) = repo {
        v.extend(["--repo".into(), r.display().to_string()]);
    }
    v.extend(["--name".into(), a.name.clone()]);
    if let Some(t) = a.team_listen {
        v.extend(["--team-listen".into(), t.to_string()]);
    }
    if let Some(u) = &a.team_url {
        v.extend(["--team-url".into(), u.clone()]);
    }
    if let Some(m) = a.mcp_listen {
        v.extend(["--mcp-listen".into(), m.to_string()]);
    }
    v
}

/// A launchd agent. It restarts after a crash, not after a clean stop.
fn plist(label: &str, command: &[String], env: &[(String, String)], log: &Path) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let args: String = command.iter().map(|c| format!("    <string>{}</string>\n", esc(c))).collect();
    let env: String =
        env.iter().map(|(k, v)| format!("    <key>{}</key><string>{}</string>\n", esc(k), esc(v))).collect();
    let log = esc(&log.display().to_string());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Written by `gm hub install`; `gm hub uninstall` removes it. -->
<plist version="1.0">
<dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key>
  <array>
{args}  </array>
  <key>EnvironmentVariables</key>
  <dict>
{env}  </dict>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardOutPath</key><string>{log}</string>
  <key>StandardErrorPath</key><string>{log}</string>
</dict>
</plist>
"#
    )
}

/// A systemd user unit.
fn unit(command: &[String], env: &[(String, String)]) -> String {
    // Quoted, with systemd's own escapes: `%` starts a specifier and `$` a variable.
    let quote =
        |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%").replace('$', "$$"));
    let env: String = env
        .iter()
        // `$` isn't expanded in Environment=.
        .map(|(k, v)| format!("Environment={}\n", quote(&format!("{k}={v}")).replace("$$", "$")))
        .collect();
    format!(
        "# Written by `gm hub install`; `gm hub uninstall` removes it.\n[Unit]\nDescription=gittem hub\n\n[Service]\nExecStart={}\n{env}Restart=on-failure\nRestartSec=5\n\n[Install]\nWantedBy=default.target\n",
        command.iter().map(|c| quote(c)).collect::<Vec<_>>().join(" ")
    )
}

fn sh(program: &str, args: &[&str]) -> anyhow::Result<()> {
    let o = Command::new(program).args(args).stdin(Stdio::null()).output()?;
    let said = String::from_utf8_lossy(&o.stderr);
    anyhow::ensure!(o.status.success(), "{program} {} failed: {}", args.join(" "), said.trim());
    Ok(())
}

/// launchd's name for this user's login session.
#[cfg(unix)]
fn gui_domain() -> String {
    // SAFETY: getuid takes nothing and can't fail.
    format!("gui/{}", unsafe { libc::getuid() })
}
#[cfg(not(unix))]
fn gui_domain() -> String {
    String::new()
}

fn start_service(port: u16, file: &Path) -> anyhow::Result<()> {
    if cfg!(target_os = "macos") {
        sh("launchctl", &["bootstrap", &gui_domain(), &file.display().to_string()])
    } else {
        sh("systemctl", &["--user", "daemon-reload"])?;
        sh("systemctl", &["--user", "enable", "--now", &format!("{}.service", label(port))])
    }
}

fn stop_service(port: u16) -> anyhow::Result<()> {
    if cfg!(target_os = "macos") {
        sh("launchctl", &["bootout", &format!("{}/{}", gui_domain(), label(port))])
    } else {
        sh("systemctl", &["--user", "stop", &format!("{}.service", label(port))])
    }
}

/// Stop starting the hub at login; the service file it removed, if there was one.
pub fn uninstall(port: u16) -> anyhow::Result<Option<PathBuf>> {
    let file = service_file(port)?;
    if !file.is_file() {
        return Ok(None);
    }
    if !cfg!(target_os = "macos") {
        sh("systemctl", &["--user", "disable", &format!("{}.service", label(port))]).ok();
    }
    std::fs::remove_file(&file)?;
    if !cfg!(target_os = "macos") {
        sh("systemctl", &["--user", "daemon-reload"]).ok();
    }
    Ok(Some(file))
}

/// Start the installed hub for this address, when there is one: `gm up` uses it instead of a
/// process of its own.
pub fn start_installed(listen: &str) -> bool {
    let Some(port) = listen.rsplit(':').next().and_then(|p| p.parse().ok()) else { return false };
    service_file(port).is_ok_and(|f| f.is_file() && start_service(port, &f).is_ok())
}

async fn install(a: HubArgs) -> anyhow::Result<()> {
    anyhow::ensure!(
        cfg!(any(target_os = "macos", target_os = "linux")),
        "gm hub install knows launchd (macOS) and systemd (Linux)"
    );
    anyhow::ensure!(
        a.token.is_none(),
        "the service file would hold the token: leave --token out, and the hub reads it from {}/hub.token",
        data_dir()
    );
    let port = a.listen.port();
    let repo = a.repo.as_ref().map(|r| r.canonicalize()).transpose()?;
    crate::hub::load_or_create_token(None)?;
    let file = service_file(port)?;
    // Where launchd and systemd start programs, PATH holds the system's folders only.
    let mut env = vec![("PATH".to_string(), std::env::var("PATH").unwrap_or_default())];
    if std::env::var_os("GITTEM_HOME").is_some() {
        env.push(("GITTEM_HOME".into(), data_dir()));
    }
    let command = command_line(&std::env::current_exe()?, &a, repo.as_deref());
    let log = crate::sysdetect::gittem_dir().join("hub.log");
    let text = if cfg!(target_os = "macos") { plist(&label(port), &command, &env, &log) } else { unit(&command, &env) };
    if let Some(pid) = find(port).await {
        println!("Replacing the hub running on port {port} ({}).", command_of(pid).unwrap_or_default());
        stop(port).await?;
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    crate::files::append_private(&log)?;
    std::fs::write(&file, text)?;
    start_service(port, &file)?;
    for _ in 0..100 {
        if info(port).await.is_some() {
            println!("The hub runs at http://127.0.0.1:{port} and starts at every login ({}).", file.display());
            println!("`gm hub stop` stops it until then; `gm hub uninstall` removes it.");
            if cfg!(target_os = "linux") {
                println!("To keep it running while you're logged out: loginctl enable-linger");
            }
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let log = if cfg!(target_os = "macos") {
        log.display().to_string()
    } else {
        format!("journalctl --user -u {}", label(port))
    };
    anyhow::bail!("installed {}, but the hub didn't answer on port {port}: see {log}", file.display())
}

/// What the hub on this machine's `port` says about itself.
async fn info(port: u16) -> Option<serde_json::Value> {
    let token = match std::env::var("GITTEM_TOKEN") {
        Ok(t) if !t.is_empty() => t,
        _ => std::fs::read_to_string(crate::sysdetect::gittem_dir().join("hub.token")).ok()?.trim().to_string(),
    };
    let r = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}/api/hub"))
        .bearer_auth(token)
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .ok()?;
    if !r.status().is_success() {
        return None;
    }
    r.json().await.ok()
}

fn command_of(pid: u32) -> Option<String> {
    let o = Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]).output().ok()?;
    let s = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Whether a command line is a gittem hub, so nothing else that took the port is stopped.
fn is_hub(command: &str) -> bool {
    let Some((program, rest)) = command.split_once(" hub") else { return false };
    matches!(program.rsplit('/').next(), Some("gm" | "gittem")) && (rest.is_empty() || rest.starts_with(' '))
}

/// The hub's process on `port`: it says so itself, or (one with another token, or an older one)
/// it's the gittem process listening there.
async fn find(port: u16) -> Option<u32> {
    let said = info(port).await.and_then(|v| v["pid"].as_u64()).map(|p| p as u32);
    let listening = || {
        let o = Command::new("lsof").args(["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-t"]).output().ok()?;
        String::from_utf8_lossy(&o.stdout).lines().next()?.trim().parse().ok()
    };
    said.or_else(listening).filter(|p| command_of(*p).is_some_and(|c| is_hub(&c)))
}

/// Stop the hub on `port`; false when none runs. Waits until it's gone, so its port is free.
pub async fn stop(port: u16) -> anyhow::Result<bool> {
    let Some(pid) = find(port).await else { return Ok(false) };
    let installed = service_file(port).is_ok_and(|f| f.is_file());
    // The service first, or launchd and systemd would call the hub's end a crash. A hub started
    // by hand on an installed one's port isn't the service's to stop.
    if !(installed && stop_service(port).is_ok() && gone(pid).await) {
        sh("kill", &["-TERM", &pid.to_string()])?;
        anyhow::ensure!(gone(pid).await, "the hub (process {pid}) didn't stop within 10 s");
    }
    Ok(true)
}

async fn gone(pid: u32) -> bool {
    for _ in 0..100 {
        if command_of(pid).is_none_or(|c| !is_hub(&c)) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

async fn status(port: u16) -> anyhow::Result<i32> {
    let file = service_file(port)?;
    let login = if file.is_file() {
        format!("starts at login ({})", file.display())
    } else {
        "doesn't start at login (`gm hub install` makes it)".into()
    };
    let Some(pid) = find(port).await else {
        println!("No hub runs on port {port}; it {login}.");
        return Ok(1);
    };
    let Some(v) = info(port).await else {
        println!(
            "A hub runs on port {port} (process {pid}), but doesn't accept this token ({}/hub.token).",
            data_dir()
        );
        return Ok(0);
    };
    let since = v["started_at"].as_u64().map(crate::sysdetect::fmt_ms_date).unwrap_or_default();
    println!(
        "The hub {} runs at http://127.0.0.1:{port} (process {pid}, since {since} UTC); it {login}.",
        v["version"].as_str().unwrap_or("")
    );
    for p in v["projects"].as_array().into_iter().flatten() {
        println!("  {:<24} {}", p["id"].as_str().unwrap_or(""), p["path"].as_str().unwrap_or(""));
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args() -> HubArgs {
        HubArgs {
            listen: "127.0.0.1:7420".parse().unwrap(),
            repo: None,
            token: None,
            name: "Ann & Bob's 100% hub".into(),
            team_listen: Some("10.0.0.5:7421".parse().unwrap()),
            team_url: None,
            mcp_listen: Some("10.0.0.5:7422".parse().unwrap()),
        }
    }

    #[test]
    fn service_files_carry_the_flags_and_no_token() {
        let command = command_line(Path::new("/opt/my tools/gm"), &args(), Some(Path::new("/src/app")));
        let env = [("PATH".to_string(), "/usr/bin:/opt/$x".to_string())];
        let p = plist("com.gittem.hub", &command, &env, Path::new("/home/ann/.gittem/hub.log"));
        assert!(p.contains("<string>/opt/my tools/gm</string>\n    <string>hub</string>"), "{p}");
        assert!(p.contains("<string>Ann &amp; Bob's 100% hub</string>"), "{p}");
        assert!(p.contains("<string>10.0.0.5:7421</string>") && p.contains("<string>10.0.0.5:7422</string>"), "{p}");
        let u = unit(&command, &env);
        assert!(u.contains("ExecStart=\"/opt/my tools/gm\" \"hub\" \"--listen\" \"127.0.0.1:7420\""), "{u}");
        assert!(u.contains("\"Ann & Bob's 100%% hub\""), "{u}");
        assert!(u.contains("Environment=\"PATH=/usr/bin:/opt/$x\"\n"), "{u}");
        assert!(!p.contains("token") && !u.contains("token"));
    }

    #[test]
    fn only_a_hub_is_stopped() {
        assert!(is_hub("/Users/ann/.cargo/bin/gm hub --listen 127.0.0.1:7420"));
        assert!(is_hub("gm hub"));
        for other in ["gm mcp --hub http://x", "node server.js hub", "/usr/bin/python3 -m hub", "gm hubs", ""] {
            assert!(!is_hub(other), "{other}");
        }
    }
}
