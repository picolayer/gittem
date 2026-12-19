//! Whether the agent running a hook has gittem's MCP tools: gittem's plugin runs the hook (and
//! brings the tools), or an MCP config the agent reads, in the repository or the user's own,
//! starts `gm mcp`. The context then names those tools; otherwise only `gm` commands.

use std::path::Path;

use serde_json::Value;

use super::Dialect;

/// Whether gittem's MCP server is connected to this agent, working in `root`.
pub(super) fn gittem_mcp(d: Dialect, root: &Path) -> bool {
    // The plugin's `gm` wrapper says so; the plugin brings the MCP server with its hooks.
    if std::env::var_os("GITTEM_PLUGIN").is_some_and(|v| !v.is_empty()) {
        return true;
    }
    let agent = agent_key(d);
    if let Ok(r) = crate::rules::scan_mcp(root)
        && r.servers.iter().any(|s| s.agent == agent && !s.disabled && is_gittem(&s.name, s.command.as_deref()))
    {
        return true;
    }
    std::env::var_os("HOME").is_some_and(|h| in_user_config(d, Path::new(&h), root))
}

fn agent_key(d: Dialect) -> &'static str {
    match d {
        Dialect::Claude => "claude",
        Dialect::Codex => "codex",
        Dialect::Gemini => "gemini",
    }
}

/// A server named `gittem`, or one whose command is `gm … mcp` (or `gittem … mcp`).
fn is_gittem(name: &str, command: Option<&str>) -> bool {
    if name.eq_ignore_ascii_case("gittem") {
        return true;
    }
    let words: Vec<&str> = command.unwrap_or("").split_whitespace().collect();
    let gm = words.iter().any(|w| matches!(w.rsplit(['/', '\\']).next(), Some("gm" | "gm.exe" | "gittem")));
    gm && words.contains(&"mcp")
}

/// An MCP server entry's command line: `command` (a string or a list) and `args`.
fn command_of(v: &Value) -> String {
    let mut words: Vec<String> = match &v["command"] {
        Value::String(c) => vec![c.clone()],
        Value::Array(a) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    words.extend(v["args"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)));
    words.join(" ")
}

fn any_gittem(servers: &Value) -> bool {
    servers.as_object().is_some_and(|m| {
        m.iter()
            .any(|(name, v)| v["disabled"] != true && v["enabled"] != false && is_gittem(name, Some(&command_of(v))))
    })
}

/// The user's own MCP config for this agent: Claude Code's `~/.claude.json` (its user servers,
/// and those it keeps for this project), Codex's `~/.codex/config.toml`, Gemini CLI's
/// `~/.gemini/settings.json`.
fn in_user_config(d: Dialect, home: &Path, root: &Path) -> bool {
    match d {
        Dialect::Claude => {
            let Some(v) = read_json(&home.join(".claude.json")) else { return false };
            let here = root.to_string_lossy();
            any_gittem(&v["mcpServers"]) || any_gittem(&v["projects"][here.as_ref()]["mcpServers"])
        }
        Dialect::Codex => {
            let Ok(text) = std::fs::read_to_string(home.join(".codex/config.toml")) else { return false };
            let Ok(t) = toml::from_str::<toml::Table>(&text) else { return false };
            serde_json::to_value(t).is_ok_and(|v| any_gittem(&v["mcp_servers"]))
        }
        Dialect::Gemini => read_json(&home.join(".gemini/settings.json")).is_some_and(|v| any_gittem(&v["mcpServers"])),
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_gittem_in_an_agents_mcp_config() {
        assert!(is_gittem("gittem", Some("sh /x/scripts/gm mcp")));
        assert!(is_gittem("code", Some("/home/a/.cargo/bin/gm mcp --repo .")));
        assert!(is_gittem("x", Some("${CLAUDE_PLUGIN_ROOT}/scripts/gm mcp")));
        assert!(!is_gittem("gm-docs", Some("npx some-mcp-server")));
        assert!(!is_gittem("search", Some("gm search")));

        let home = std::env::temp_dir().join(format!("gm-mcp-here-{}", uuid::Uuid::new_v4()));
        let root = Path::new("/work/repo");
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::create_dir_all(home.join(".gemini")).unwrap();
        for d in [Dialect::Claude, Dialect::Codex, Dialect::Gemini] {
            assert!(!in_user_config(d, &home, root), "no config, no tools");
        }
        let claude = |servers: &str| {
            format!(r#"{{"mcpServers": {{}}, "projects": {{"/work/repo": {{"mcpServers": {servers}}}}}}}"#)
        };
        std::fs::write(home.join(".claude.json"), claude(r#"{"other": {"command": "node", "args": ["s.js"]}}"#))
            .unwrap();
        assert!(!in_user_config(Dialect::Claude, &home, root));
        std::fs::write(home.join(".claude.json"), claude(r#"{"g": {"command": "gm", "args": ["mcp"]}}"#)).unwrap();
        assert!(in_user_config(Dialect::Claude, &home, root));
        assert!(!in_user_config(Dialect::Claude, &home, Path::new("/work/other")), "another project's servers");
        std::fs::write(home.join(".codex/config.toml"), "[mcp_servers.gittem]\ncommand = \"gm\"\nargs = [\"mcp\"]\n")
            .unwrap();
        assert!(in_user_config(Dialect::Codex, &home, root));
        std::fs::write(
            home.join(".gemini/settings.json"),
            r#"{"mcpServers": {"gittem": {"command": "gm", "args": ["mcp"], "disabled": true}}}"#,
        )
        .unwrap();
        assert!(!in_user_config(Dialect::Gemini, &home, root), "a disabled server isn't there");
        let _ = std::fs::remove_dir_all(&home);
    }
}
