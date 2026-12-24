//! `gm up`: everything a developer (or their agent) needs in a repository, in one command.
//!
//! 1. The project's gittem settings (onboarding writes gittem.toml when missing).
//! 2. A hub: reuse the running one, or start one in the background.
//! 3. The toolchain: what type-checks, lints, formats, tests and measures coverage per language,
//!    written to gittem.toml so the team shares it; dependencies installed with the project's own
//!    command; tools the project lacks added (with --yes) from gittem's fast defaults.
//! 4. Agents: the gittem MCP server in .mcp.json (no secret: it reads ~/.gittem/hub.token). In a
//!    project with secrets, also the agents' own settings (`secrets::protect_from_agents`).
//! 5. Warm-up: checkers and indexes start, so the first question an agent asks is fast.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::text::urlencode;
use crate::toolchain::{Resolved, Toolchain};

pub struct UpArgs {
    pub path: PathBuf,
    pub hub: String,
    pub yes: bool,
    pub no_install: bool,
}

fn step(ok: bool, what: &str) {
    println!("{} {what}", if ok { "✓" } else { "·" });
}

pub async fn run(a: UpArgs) -> anyhow::Result<()> {
    let t0 = Instant::now();
    std::fs::create_dir_all(&a.path)?;
    let root = a.path.canonicalize()?;
    let root = git_root(&root).unwrap_or(root);
    println!("gm up: {}\n", root.display());

    // 2. A hub (before onboarding, so the project is added to it).
    let token = crate::hub::load_or_create_token(None)?;
    let hub_started = ensure_hub(&a.hub, &token, &root).await?;
    step(
        true,
        &if hub_started {
            format!("started a hub at {} (log: {})", a.hub, crate::sysdetect::gittem_dir().join("hub.log").display())
        } else {
            format!("hub at {}", a.hub)
        },
    );

    // 1. Project settings, and the project added to the hub.
    let target = crate::onboard::hub_target(a.hub.clone(), Some(token.clone()), false);
    let fresh = !crate::config::any(&root);
    let (_, report) = crate::onboard::init(&root, None, &target).await?;
    step(
        true,
        &format!(
            "project {}{}: {}",
            report.name,
            if fresh { " (settings written to gittem.toml)" } else { "" },
            report.hub.as_deref().unwrap_or("")
        ),
    );

    // 3. Toolchain.
    let langs = languages(&root);
    let tc = crate::toolchain::resolve(&root, &langs);
    if write_tools(&root, &tc)? {
        step(true, "toolchain recorded in gittem.toml ([tools]), so teammates and agents use the same ones");
    }
    let mut tc = tc;
    if !a.no_install {
        // The languages' own toolchains first: nothing else installs without them.
        let need = runtimes(&root, &tc);
        for r in &need {
            if a.yes {
                println!("  installing {} ({}): {}", r.name, r.why, r.script);
                let ok = Command::new("sh")
                    .arg("-c")
                    .arg(&r.script)
                    .env("PATH", crate::toolchain::path_env())
                    .env("PNPM_HOME", crate::toolchain::pnpm_home())
                    .stdin(Stdio::null())
                    .status()
                    .is_ok_and(|s| s.success())
                    && crate::toolchain::locate(&root, "", r.bin).is_some();
                step(ok, &format!("{} {}", r.name, if ok { "installed" } else { "failed to install" }));
            } else {
                step(
                    false,
                    &format!("{} isn't installed ({}): `gm up --yes` installs it with {}", r.name, r.why, r.script),
                );
            }
        }
        if need.is_empty() || a.yes {
            tc = install(&root, tc, &langs, a.yes)?;
        }
    }
    for t in &tc.tools {
        let units =
            if t.units.iter().all(|u| u.is_empty()) { String::new() } else { format!(" in {}", short_units(&t.units)) };
        match &t.path {
            Some(_) => step(true, &format!("{} {}: {}{units}", t.lang, t.job, t.tool)),
            None => step(false, &format!("{} {}: {}{units} is missing — {}", t.lang, t.job, t.tool, t.install)),
        }
    }

    // Secrets: synced into the encrypted store, used through `gm run` (no .env files).
    if crate::config::has(&root, crate::config::Section::Secrets) && !a.no_install {
        let agent = crate::secrets::detect_agent();
        match crate::secrets::load_policy(&root, agent.is_some()) {
            Ok((p, _)) => {
                if agent.is_none() {
                    crate::secrets::warn_about_policy(&root);
                }
                let stage = p.default_stage();
                match crate::secrets::sync(&root, &p, std::slice::from_ref(&stage), agent).await {
                    Ok(r) if r.iter().any(|r| !r.failed.is_empty()) => {
                        for r in &r {
                            let why = r.failed.first().map_or("", |f| &f.1);
                            let (failed, kept) = (r.failed.len(), r.kept.len());
                            step(
                                false,
                                &format!(
                                    "secrets: {failed} {stage} secrets couldn't be read ({why}), and {kept} of them keep their value from an earlier sync. Try again with gm secrets sync"
                                ),
                            );
                        }
                    }
                    Ok(r) => step(
                        true,
                        &format!(
                            "secrets: {} {stage} secrets synced, encrypted on this machine; commands get them with gm run -- <command>",
                            r.first().map_or(0, |r| r.synced)
                        ),
                    ),
                    Err(e) => step(false, &format!("secrets: {e}; then gm secrets sync")),
                }
            }
            Err(e) => step(false, &format!("secrets: {e}")),
        }
        crate::secrets::protect_from_agents(a.yes);
    }

    // 4. Agents.
    match write_mcp(&root, &a.hub)? {
        Some(f) => {
            step(true, &format!("agents: gittem's MCP tools added to {f} (Claude Code, Cursor and others read it)"))
        }
        None => step(true, "agents: gittem's MCP tools already in .mcp.json"),
    }
    // This machine's folder stays out of a file that is committed.
    if std::env::var_os("GITTEM_HOME").is_some_and(|h| !h.is_empty()) {
        println!("  GITTEM_HOME is set here: start your agents with it set too, so they find this hub's token");
    }

    // 5. Warm-up: the hub starts the resident checkers for this checkout.
    let client = reqwest::Client::new();
    let url =
        format!("{}/api/diagnostics?path={}&wait=0", a.hub.trim_end_matches('/'), urlencode(&root.to_string_lossy()));
    let _ = client.get(&url).bearer_auth(&token).timeout(Duration::from_secs(10)).send().await;
    step(true, "warming up: type checkers and the code index start in the background");

    let missing: Vec<&Resolved> = tc.tools.iter().filter(|t| t.path.is_none()).collect();
    if missing.is_empty() {
        println!(
            "\nReady in {:.1}s. Agents in this folder now have code search, exact references, new-error checks (diagnostics), affected tests and coverage.",
            t0.elapsed().as_secs_f64()
        );
    } else {
        println!(
            "\nPartly ready in {:.1}s: code search, references and affected tests work; {} of {} tools are missing, so checks and coverage for them don't run yet.",
            t0.elapsed().as_secs_f64(),
            missing.len(),
            tc.tools.len()
        );
    }
    let added_dirs: Vec<String> = crate::toolchain::user_tool_dirs()
        .into_iter()
        .filter(|d| d.is_dir() && !std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|x| &x == d)))
        .map(|d| d.display().to_string())
        .collect();
    if !added_dirs.is_empty() {
        println!(
            "Some tools are in folders outside your PATH; open a new shell, or: export PATH=\"{}:$PATH\"",
            added_dirs.join(":")
        );
    }
    if a.no_install && !missing.is_empty() {
        println!("{} tool(s) missing: `gm up` installs them (without --no-install).", missing.len());
    } else if missing.iter().any(|t| t.source == "default") {
        println!(
            "{} tool(s) the project doesn't have yet: `gm up --yes` adds them with the commands above.",
            missing.iter().filter(|t| t.source == "default").count()
        );
    }
    Ok(())
}

pub fn git_root(p: &Path) -> Option<PathBuf> {
    let o = crate::git::read_command(p).args(["rev-parse", "--show-toplevel"]).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| PathBuf::from(String::from_utf8_lossy(&o.stdout).trim()))
}

fn short_units(u: &[String]) -> String {
    let v: Vec<&str> = u.iter().map(|x| if x.is_empty() { "." } else { x.as_str() }).collect();
    if v.len() > 3 { format!("{} folders", v.len()) } else { v.join(", ") }
}

pub fn languages(root: &Path) -> std::collections::BTreeMap<String, usize> {
    crate::languages_of(root)
}

/// A hub answering at `url`, or a new one started in the background.
async fn ensure_hub(url: &str, token: &str, root: &Path) -> anyhow::Result<bool> {
    let client = reqwest::Client::new();
    let info = format!("{}/api/hub", url.trim_end_matches('/'));
    let up = |c: &reqwest::Client| c.get(&info).bearer_auth(token).timeout(Duration::from_secs(2)).send();
    if up(&client).await.is_ok_and(|r| r.status().is_success()) {
        return Ok(false);
    }
    let listen = url.trim_start_matches("http://").trim_end_matches('/').to_string();
    if !crate::hub_service::start_installed(&listen) {
        let log = crate::files::append_private(&crate::sysdetect::gittem_dir().join("hub.log"))?;
        Command::new(std::env::current_exe()?)
            .args(["hub", "--listen", &listen, "--repo"])
            .arg(root)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log)
            .spawn()?;
    }
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if up(&client).await.is_ok_and(|r| r.status().is_success()) {
            return Ok(true);
        }
    }
    anyhow::bail!("started a hub, but it didn't answer at {url}: see ~/.gittem/hub.log")
}

struct Runtime {
    name: &'static str,
    bin: &'static str,
    why: String,
    script: String,
}

/// The language toolchains this project needs that aren't installed, with their official
/// installers (all install for this user only, under the home folder).
fn runtimes(root: &Path, tc: &Toolchain) -> Vec<Runtime> {
    let has = |bin: &str| crate::toolchain::locate(root, "", bin).is_some();
    let read = |p: &str| std::fs::read_to_string(root.join(p)).unwrap_or_default();
    let mut out = Vec::new();
    let uses = |lang: &str| tc.languages.contains_key(lang);
    if uses("python") && root.join("pyproject.toml").is_file() && !root.join("poetry.lock").is_file() && !has("uv") {
        out.push(Runtime {
            name: "uv",
            bin: "uv",
            why: "Python and its packages".into(),
            script: "curl -LsSf https://astral.sh/uv/install.sh | sh".into(),
        });
    }
    if uses("typescript")
        && (root.join("package.json").is_file() || !crate::toolchain::find_units(root, "package.json").is_empty())
    {
        let pkg = read("package.json");
        let pnpm = root.join("pnpm-lock.yaml").is_file() || pkg.contains("\"pnpm@");
        // Node version: .nvmrc / .node-version, else engines.node's major, else the current LTS.
        let node = [".nvmrc", ".node-version"]
            .iter()
            .map(|f| read(f).trim().trim_start_matches('v').to_string())
            .find(|v| !v.is_empty())
            .or_else(|| {
                let v: serde_json::Value = serde_json::from_str(&pkg).ok()?;
                let e = v["engines"]["node"].as_str()?;
                let major: String =
                    e.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
                (!major.is_empty()).then_some(major)
            })
            .unwrap_or_else(|| "lts".into());
        let pnpm_version = pkg
            .split("\"pnpm@")
            .nth(1)
            .and_then(|r| r.split(['"', '+']).next())
            .map(|v| format!("PNPM_VERSION={v} "))
            .unwrap_or_default();
        if !has("pnpm") && (pnpm || !has("node")) {
            out.push(Runtime {
                name: "pnpm",
                bin: "pnpm",
                why: "Node.js packages".into(),
                script: format!(
                    "curl -fsSL https://get.pnpm.io/install.sh | {}sh -",
                    if pnpm_version.is_empty() { String::new() } else { format!("env {pnpm_version}") }
                ),
            });
        }
        if !has("node") {
            out.push(Runtime {
                name: "node",
                bin: "node",
                why: format!("Node.js {node}"),
                script: format!("pnpm env use --global {node}"),
            });
        }
    }
    if uses("csharp") && !has("dotnet") {
        // SDK channel: global.json's sdk.version, else the newest netX.Y target, else LTS.
        let global: serde_json::Value = serde_json::from_str(&read("global.json")).unwrap_or_default();
        let channel = global["sdk"]["version"]
            .as_str()
            .map(|v| v.split('.').take(2).collect::<Vec<_>>().join("."))
            .or_else(|| {
                let re = regex::Regex::new(r"<TargetFrameworks?>[^<]*?net(\d+\.\d+)").unwrap();
                crate::toolchain::find_units(root, ".csproj")
                    .iter()
                    .filter_map(|u| std::fs::read_dir(root.join(u)).ok())
                    .flatten()
                    .flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "csproj"))
                    .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                    .filter_map(|t| re.captures(&t).map(|c| c[1].to_string()))
                    .max_by(|a, b| a.parse::<f32>().unwrap_or(0.0).total_cmp(&b.parse::<f32>().unwrap_or(0.0)))
            })
            .unwrap_or_else(|| "LTS".into());
        out.push(Runtime { name: ".NET SDK", bin: "dotnet", why: format!("C#, channel {channel}"), script: format!("curl -sSL https://dot.net/v1/dotnet-install.sh | bash -s -- --channel {channel} --install-dir \"$HOME/.dotnet\"") });
    }
    if uses("rust") && !has("cargo") {
        out.push(Runtime {
            name: "rustup",
            bin: "cargo",
            why: "Rust".into(),
            script: "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal".into(),
        });
    }
    out
}

/// Record the resolved toolchain as `[tools]`, unless the repository has one.
fn write_tools(root: &Path, tc: &Toolchain) -> anyhow::Result<bool> {
    let bad = |e: String| anyhow::anyhow!("{e}");
    // An older gittem's file: `gm up` doesn't rewrite it.
    if tc.tools.is_empty() || root.join(crate::config::project_file()).exists() {
        return Ok(false);
    }
    let (name, text) = crate::config::to_write(root, crate::config::project_file()).map_err(bad)?;
    if text.parse::<toml::Table>().is_ok_and(|t| t.contains_key("tools")) {
        return Ok(false);
    }
    let mut s =
        String::from("# The tools gittem and agents use per language (gm tools). Change one, or set it to \"off\".\n");
    for lang in tc.languages.keys() {
        let mine: Vec<&Resolved> = tc.tools.iter().filter(|t| &t.lang == lang).collect();
        if mine.is_empty() {
            continue;
        }
        s += &format!("[tools.{lang}]\n");
        for t in mine {
            s += &format!("{} = {}\n", t.job, crate::config::quoted(t.tool));
        }
        s.push('\n');
    }
    crate::config::write(root, name, &crate::config::with(&text, &format!("{}\n", s.trim_end()))).map_err(bad)?;
    Ok(true)
}

/// Install what's missing: the project's own install for tools it declares (no files change but
/// the dependency folders), and, with `yes`, gittem's defaults for tools it lacks.
fn install(
    root: &Path,
    tc: Toolchain,
    langs: &std::collections::BTreeMap<String, usize>,
    yes: bool,
) -> anyhow::Result<Toolchain> {
    let mut cmds: Vec<(String, String)> = Vec::new();
    for t in tc.tools.iter().filter(|t| t.path.is_none()) {
        let declared = t.source != "default";
        if !(declared || yes) {
            continue;
        }
        // "cd unit && cmd" from the project's install, or the tool's own install in its unit.
        let unit = t.units.first().cloned().unwrap_or_default();
        let (dir, cmd) = match t.install.split_once(" && ") {
            Some((cd, c)) if cd.starts_with("cd ") => (cd[3..].to_string(), c.to_string()),
            _ => (unit, t.install.clone()),
        };
        // One `uv add --dev a b` (or pnpm add -D ...) per folder instead of one per tool.
        let adder = ["uv add --dev ", "pnpm add -D ", "npm install -D ", "yarn add -D ", "bun add -d "]
            .into_iter()
            .find(|p| cmd.starts_with(p));
        if let Some(c) = adder.and_then(|p| cmds.iter_mut().find(|c| c.0 == dir && c.1.starts_with(p))) {
            for pkg in cmd.split_whitespace().skip(adder.unwrap().split_whitespace().count()) {
                if !c.1.split_whitespace().any(|w| w == pkg) {
                    c.1 = format!("{} {pkg}", c.1);
                }
            }
        } else if !cmds.iter().any(|c| c.0 == dir && c.1 == cmd) {
            cmds.push((dir, cmd));
        }
    }
    if cmds.is_empty() {
        return Ok(tc);
    }
    for (dir, cmd) in &cmds {
        let at = if dir.is_empty() { ".".to_string() } else { dir.clone() };
        println!("  running in {at}: {cmd}");
        // Run each piece of `a && b` without a shell (no shell parsing of project text).
        let ok = cmd.split(" && ").all(|part| {
            let mut words = part.split_whitespace();
            let Some(bin) = words.next() else { return true };
            Command::new(bin)
                .args(words)
                .current_dir(root.join(dir))
                .env("PATH", crate::toolchain::path_env())
                .env("PNPM_HOME", crate::toolchain::pnpm_home())
                .stdin(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        });
        step(ok, &format!("{cmd} in {at}{}", if ok { "" } else { " failed" }));
    }
    Ok(crate::toolchain::resolve(root, langs))
}

/// Add the gittem MCP server to .mcp.json (creating it, or merging into the servers there).
fn write_mcp(root: &Path, hub: &str) -> anyhow::Result<Option<String>> {
    let path = root.join(".mcp.json");
    let mut v: serde_json::Value = match std::fs::read_to_string(&path) {
        Ok(t) => serde_json::from_str(&t)
            .map_err(|e| anyhow::anyhow!(".mcp.json isn't valid JSON ({e}); add gittem by hand: gm mcp"))?,
        Err(_) => serde_json::json!({}),
    };
    if v["mcpServers"]["gittem"].is_object() {
        return Ok(None);
    }
    // `gm` from PATH keeps the file shareable; this machine's path only when gm isn't on PATH.
    let on_path = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("gm").is_file()));
    let command = if on_path { "gm".to_string() } else { std::env::current_exe()?.to_string_lossy().to_string() };
    let mut server = serde_json::json!({ "command": command, "args": ["mcp"] });
    let mut env = serde_json::Map::new();
    if hub != "http://127.0.0.1:7420" {
        env.insert("GITTEM_HUB".into(), hub.into());
    }
    if !env.is_empty() {
        server["env"] = env.into();
    }
    if !v["mcpServers"].is_object() {
        v["mcpServers"] = serde_json::json!({});
    }
    v["mcpServers"]["gittem"] = server;
    std::fs::write(&path, serde_json::to_string_pretty(&v)? + "\n")?;
    Ok(Some(".mcp.json".into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_merge_and_tools_section() {
        let dir = std::env::temp_dir().join(format!("gm-up-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".gittem")).unwrap();
        std::fs::write(dir.join(".mcp.json"), r#"{"mcpServers":{"other":{"command":"x"}}}"#).unwrap();
        assert_eq!(write_mcp(&dir, "http://127.0.0.1:7420").unwrap().as_deref(), Some(".mcp.json"));
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(".mcp.json")).unwrap()).unwrap();
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert_eq!(v["mcpServers"]["gittem"]["args"][0], "mcp");
        assert!(!v.to_string().contains("gt_"), "no token written");
        assert_eq!(write_mcp(&dir, "http://127.0.0.1:7420").unwrap(), None);

        std::fs::write(dir.join("pyproject.toml"), "[project]\nname='x'\n").unwrap();
        std::fs::write(dir.join("a.py"), "x = 1\n").unwrap();
        std::fs::write(dir.join(crate::config::FILE), "name = \"x\"\n").unwrap();
        let tc = crate::toolchain::resolve(&dir, &languages(&dir));
        assert!(write_tools(&dir, &tc).unwrap());
        let y = std::fs::read_to_string(dir.join(crate::config::FILE)).unwrap();
        assert!(
            y.contains("[tools.python]\n") && y.contains("typecheck = \"ty\"\n") && y.contains("lint = \"ruff\"\n"),
            "{y}"
        );
        assert!(!write_tools(&dir, &tc).unwrap(), "an existing [tools] section is kept");
        // What was written reads back as configured.
        let again = crate::toolchain::resolve(&dir, &languages(&dir));
        assert!(again.tools.iter().all(|t| t.source == "configured"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
