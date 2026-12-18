//! MCP server configs: each agent's config file, the servers in it, and the servers some agents
//! lack or define differently. Secrets in `env`, `headers` and arguments are never returned.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::analysis::{finding, list};
use super::{AGENTS, Finding, agent_name};

#[derive(Debug, Clone, Serialize)]
pub struct McpServer {
    pub name: String,
    pub agent: String,
    pub file: String,
    /// stdio | http | sse
    pub transport: String,
    /// Command line with secret-looking arguments redacted.
    pub command: Option<String>,
    /// URL without credentials or query values.
    pub url: Option<String>,
    /// Names of environment variables passed to the server. Values are never returned.
    pub env_keys: Vec<String>,
    /// Names of HTTP headers sent to the server. Values are never returned.
    pub header_keys: Vec<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpConfigFile {
    pub path: String,
    pub agents: Vec<String>,
    pub servers: usize,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpRow {
    pub name: String,
    pub agents: Vec<String>,
    pub missing_for: Vec<String>,
    /// Distinct command/url definitions across agents (1 = consistent).
    pub variants: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct McpReport {
    pub root: String,
    pub scanned_at: u64,
    pub files: Vec<McpConfigFile>,
    pub agents_with_config: Vec<String>,
    pub servers: Vec<McpServer>,
    pub matrix: Vec<McpRow>,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Copy)]
enum McpFormat {
    /// `{ "mcpServers": { name: {...} } }` (Claude Code, Cursor, Gemini, Roo)
    McpServers,
    /// `{ "servers": { name: {...} } }` (VS Code / Copilot)
    VsCode,
    /// `{ "mcp": { name: {...} } }` (opencode)
    OpenCode,
    /// `[mcp_servers.name]` (Codex)
    CodexToml,
}

const MCP_FILES: &[(&str, &str, McpFormat)] = &[
    (".mcp.json", "claude", McpFormat::McpServers),
    (".cursor/mcp.json", "cursor", McpFormat::McpServers),
    (".vscode/mcp.json", "copilot", McpFormat::VsCode),
    (".gemini/settings.json", "gemini", McpFormat::McpServers),
    ("opencode.json", "opencode", McpFormat::OpenCode),
    ("opencode.jsonc", "opencode", McpFormat::OpenCode),
    (".codex/config.toml", "codex", McpFormat::CodexToml),
    (".roo/mcp.json", "roo", McpFormat::McpServers),
];

/// Remove // and /* */ comments and trailing commas (JSONC, as VS Code and opencode allow).
fn strip_jsonc(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        let c = b[i] as char;
        if in_str {
            out.push(c);
            if c == '\\' && i + 1 < b.len() {
                out.push(b[i + 1] as char);
                i += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if c == '"' {
            in_str = true;
        } else if c == '/' && b.get(i + 1) == Some(&b'/') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        out.push(c);
        i += 1;
    }
    // Byte-wise copy above is only safe for ASCII; fall back to the original for anything else.
    let out = if s.is_ascii() { out } else { s.to_string() };
    let mut res = String::with_capacity(out.len());
    let chars: Vec<char> = out.chars().collect();
    let mut in_str = false;
    let mut j = 0;
    while j < chars.len() {
        let c = chars[j];
        if in_str {
            res.push(c);
            if c == '\\' && j + 1 < chars.len() {
                res.push(chars[j + 1]);
                j += 2;
                continue;
            }
            if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            res.push(c);
        } else if c == ',' {
            let next = chars[j + 1..].iter().find(|c| !c.is_whitespace());
            if !matches!(next, Some('}') | Some(']')) {
                res.push(c);
            }
        } else {
            res.push(c);
        }
        j += 1;
    }
    res
}

fn secretish_key(k: &str) -> bool {
    let k = k.to_lowercase();
    ["key", "token", "secret", "password", "passwd", "auth", "credential", "bearer"].iter().any(|s| k.contains(s))
}

/// A long opaque token (API keys, PATs) rather than a path, package name or flag.
fn looks_like_token(s: &str) -> bool {
    let known = ["sk-", "sk_", "ghp_", "gho_", "github_pat_", "xox", "glpat-", "AKIA", "AIza", "pk_", "rk_"];
    if known.iter().any(|p| s.starts_with(p)) && s.len() >= 12 {
        return true;
    }
    s.len() >= 24
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && s.chars().any(|c| c.is_ascii_digit())
        && s.chars().any(|c| c.is_ascii_alphabetic())
        && !s.starts_with('-')
}

const REDACTED: &str = "‹redacted›";

fn redact_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut prev_secret = false;
    for a in args {
        let r = if prev_secret && !a.starts_with('-') {
            REDACTED.to_string()
        } else if let Some((k, v)) = a.split_once('=') {
            if (secretish_key(k) && !v.is_empty()) || looks_like_token(v) {
                format!("{k}={REDACTED}")
            } else {
                a.clone()
            }
        } else if looks_like_token(a) {
            REDACTED.to_string()
        } else {
            a.clone()
        };
        prev_secret = a.starts_with('-') && !a.contains('=') && secretish_key(a);
        out.push(r);
    }
    out
}

/// Drop userinfo and query values from a URL.
fn redact_url(u: &str) -> String {
    let (base, query) = match u.split_once('?') {
        Some((b, q)) => (b, Some(q)),
        None => (u, None),
    };
    let base = match base.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, String::new()));
            let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
            format!("{scheme}://{host}{path}")
        }
        None => base.to_string(),
    };
    match query {
        Some(q) => {
            let keys: Vec<String> = q
                .split('&')
                .map(|kv| kv.split_once('=').map(|(k, _)| format!("{k}=…")).unwrap_or_else(|| kv.to_string()))
                .collect();
            format!("{base}?{}", keys.join("&"))
        }
        None => base,
    }
}

fn keys_of(v: Option<&Value>) -> Vec<String> {
    let mut k: Vec<String> = match v {
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    k.sort();
    k
}

fn server_from(name: &str, agent: &str, file: &str, v: &Value) -> McpServer {
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
    let mut cmd: Vec<String> = match v.get("command") {
        Some(Value::String(c)) => vec![c.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    };
    if let Some(Value::Array(a)) = v.get("args") {
        cmd.extend(a.iter().filter_map(|x| x.as_str().map(String::from)));
    }
    let url = s("url").or_else(|| s("httpUrl")).or_else(|| s("serverUrl"));
    let ty = s("type").or_else(|| s("transport")).unwrap_or_default().to_lowercase();
    let transport = if ty == "sse"
        || (ty.is_empty() && url.as_deref().map(|u| u.trim_end_matches('/').ends_with("/sse")).unwrap_or(false))
    {
        "sse"
    } else if url.is_some() || matches!(ty.as_str(), "http" | "remote" | "streamable-http" | "streamablehttp") {
        "http"
    } else {
        "stdio"
    };
    let mut env_keys = keys_of(v.get("env").or_else(|| v.get("environment")));
    env_keys.extend(keys_of(v.get("env_vars")));
    if let Some(e) = s("bearer_token_env_var") {
        env_keys.push(e);
    }
    env_keys.sort();
    env_keys.dedup();
    let header_keys = keys_of(v.get("headers").or_else(|| v.get("http_headers")));
    let disabled = v.get("disabled").and_then(|x| x.as_bool()).unwrap_or(false)
        || v.get("enabled").and_then(|x| x.as_bool()) == Some(false);
    McpServer {
        name: name.to_string(),
        agent: agent.to_string(),
        file: file.to_string(),
        transport: transport.into(),
        command: (!cmd.is_empty()).then(|| redact_args(&cmd).join(" ")),
        url: url.map(|u| redact_url(&u)),
        env_keys,
        header_keys,
        disabled,
    }
}

fn parse_mcp(format: McpFormat, agent: &str, file: &str, text: &str) -> Result<Vec<McpServer>, String> {
    let root: Value = match format {
        McpFormat::CodexToml => {
            let t: toml::Table = toml::from_str(text).map_err(|e| format!("invalid TOML: {}", e.message()))?;
            serde_json::to_value(t).map_err(|e| e.to_string())?
        }
        _ => serde_json::from_str(&strip_jsonc(text)).map_err(|e| format!("invalid JSON: {e}"))?,
    };
    let key = match format {
        McpFormat::McpServers => "mcpServers",
        McpFormat::VsCode => "servers",
        McpFormat::OpenCode => "mcp",
        McpFormat::CodexToml => "mcp_servers",
    };
    let Some(map) = root.get(key).and_then(|v| v.as_object()) else { return Ok(vec![]) };
    Ok(map.iter().filter(|(_, v)| v.is_object()).map(|(name, v)| server_from(name, agent, file, v)).collect())
}

fn server_signature(s: &McpServer) -> String {
    format!("{}|{}|{}", s.transport, s.command.as_deref().unwrap_or(""), s.url.as_deref().unwrap_or(""))
}

pub fn scan_mcp(root: &Path) -> anyhow::Result<McpReport> {
    let root = root.canonicalize()?;
    let mut files = Vec::new();
    let mut servers: Vec<McpServer> = Vec::new();
    for (rel, agent, format) in MCP_FILES {
        let p = root.join(rel);
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        match parse_mcp(*format, agent, rel, &text) {
            Ok(s) => {
                files.push(McpConfigFile {
                    path: rel.to_string(),
                    agents: vec![agent.to_string()],
                    servers: s.len(),
                    error: None,
                });
                servers.extend(s);
            }
            Err(e) => files.push(McpConfigFile {
                path: rel.to_string(),
                agents: vec![agent.to_string()],
                servers: 0,
                error: Some(e),
            }),
        }
    }
    let agents_with_config: Vec<String> =
        AGENTS.iter().map(|a| a.0.to_string()).filter(|a| files.iter().any(|f| f.agents.contains(a))).collect();
    let mut by_name: BTreeMap<String, Vec<&McpServer>> = BTreeMap::new();
    for s in &servers {
        by_name.entry(s.name.clone()).or_default().push(s);
    }
    let mut matrix = Vec::new();
    let mut findings = Vec::new();
    for (name, list_) in &by_name {
        let agents: Vec<String> =
            agents_with_config.iter().filter(|a| list_.iter().any(|s| &s.agent == *a)).cloned().collect();
        let missing_for: Vec<String> = agents_with_config.iter().filter(|a| !agents.contains(a)).cloned().collect();
        let variants = list_.iter().map(|s| server_signature(s)).collect::<BTreeSet<_>>().len();
        if !missing_for.is_empty() {
            let names: Vec<String> = missing_for.iter().map(|a| agent_name(a).to_string()).collect();
            let present: Vec<String> = list_.iter().map(|s| s.file.clone()).collect();
            let mut fd = finding(
                "missing",
                "warning",
                "",
                format!("MCP server `{name}` is missing for {}", list(&names)),
                format!("Configured in {}, but not for every agent that has an MCP config.", list(&present)),
            );
            fd.present_in = present;
            fd.missing_for = missing_for.clone();
            fd.missing_files = MCP_FILES
                .iter()
                .filter(|f| missing_for.iter().any(|a| a == f.1) && files.iter().any(|x| x.path == f.0))
                .map(|f| f.0.to_string())
                .collect();
            findings.push(fd);
        }
        if variants > 1 {
            let mut fd = finding(
                "drift",
                "warning",
                "",
                format!("MCP server `{name}` is defined {variants} different ways"),
                "Agents start a different command or connect to a different URL under the same name.".into(),
            );
            fd.present_in = list_.iter().map(|s| s.file.clone()).collect();
            findings.push(fd);
        }
        matrix.push(McpRow { name: name.clone(), agents, missing_for, variants });
    }
    for f in files.iter().filter(|f| f.error.is_some()) {
        findings.push(finding(
            "config",
            "warning",
            "",
            format!("{} could not be read", f.path),
            f.error.clone().unwrap_or_default(),
        ));
    }
    Ok(McpReport {
        root: root.display().to_string(),
        scanned_at: crate::sysdetect::now_ms(),
        files,
        agents_with_config,
        servers,
        matrix,
        findings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::tests::tmp;

    #[test]
    fn mcp_parsing_never_returns_secret_values() {
        let secret = "sk-live-SUPERSECRET-123456789";
        let claude = format!(
            r#"{{ "mcpServers": {{
                "github": {{ "command": "npx", "args": ["-y", "@modelcontextprotocol/server-github", "--token", "{secret}"], "env": {{ "GITHUB_TOKEN": "{secret}" }} }},
                "linear": {{ "type": "http", "url": "https://user:{secret}@mcp.linear.app/sse?api_key={secret}", "headers": {{ "Authorization": "Bearer {secret}" }} }}
            }} }}"#
        );
        let s = parse_mcp(McpFormat::McpServers, "claude", ".mcp.json", &claude).unwrap();
        let out = serde_json::to_string(&s).unwrap();
        assert!(!out.contains("SUPERSECRET"), "secret leaked: {out}");
        let gh = s.iter().find(|x| x.name == "github").unwrap();
        assert_eq!(gh.transport, "stdio");
        assert_eq!(gh.env_keys, vec!["GITHUB_TOKEN"]);
        assert!(gh.command.as_deref().unwrap().starts_with("npx -y @modelcontextprotocol/server-github --token"));
        let lin = s.iter().find(|x| x.name == "linear").unwrap();
        assert_eq!(lin.transport, "http");
        assert_eq!(lin.header_keys, vec!["Authorization"]);
        assert_eq!(lin.url.as_deref(), Some("https://mcp.linear.app/sse?api_key=…"));

        let vscode = format!(
            "{{\n // comment\n \"servers\": {{ \"github\": {{ \"type\": \"stdio\", \"command\": \"npx\", \"env\": {{ \"API_KEY\": \"{secret}\" }}, }}, }}\n}}"
        );
        let v = parse_mcp(McpFormat::VsCode, "copilot", ".vscode/mcp.json", &vscode).unwrap();
        assert_eq!(v.len(), 1);
        assert!(!serde_json::to_string(&v).unwrap().contains("SUPERSECRET"));

        let codex = format!(
            "model = \"o3\"\n[mcp_servers.github]\ncommand = \"npx\"\nargs = [\"-y\", \"server-github\"]\nenv = {{ GITHUB_TOKEN = \"{secret}\" }}\n"
        );
        let c = parse_mcp(McpFormat::CodexToml, "codex", ".codex/config.toml", &codex).unwrap();
        assert_eq!(c[0].env_keys, vec!["GITHUB_TOKEN"]);
        assert!(!serde_json::to_string(&c).unwrap().contains("SUPERSECRET"));

        let oc = format!(
            r#"{{ "mcp": {{ "db": {{ "type": "local", "command": ["bunx", "db-mcp"], "environment": {{ "DB_PASSWORD": "{secret}" }}, "enabled": false }} }} }}"#
        );
        let o = parse_mcp(McpFormat::OpenCode, "opencode", "opencode.json", &oc).unwrap();
        assert_eq!(o[0].command.as_deref(), Some("bunx db-mcp"));
        assert!(o[0].disabled);
        assert!(!serde_json::to_string(&o).unwrap().contains("SUPERSECRET"));
    }

    #[test]
    fn scan_mcp_reports_servers_missing_for_some_agents() {
        let d = tmp("mcp");
        std::fs::write(d.join(".mcp.json"), r#"{"mcpServers":{"github":{"command":"npx","args":["gh-mcp"],"env":{"T":"secret-value-1"}},"sentry":{"url":"https://mcp.sentry.dev/mcp"}}}"#).unwrap();
        std::fs::create_dir_all(d.join(".cursor")).unwrap();
        std::fs::write(
            d.join(".cursor/mcp.json"),
            r#"{"mcpServers":{"github":{"command":"npx","args":["gh-mcp@2"]}}}"#,
        )
        .unwrap();
        let r = scan_mcp(&d).unwrap();
        assert_eq!(r.agents_with_config, vec!["claude", "cursor"]);
        let sentry = r.matrix.iter().find(|m| m.name == "sentry").unwrap();
        assert_eq!(sentry.missing_for, vec!["cursor"]);
        let gh = r.matrix.iter().find(|m| m.name == "github").unwrap();
        assert_eq!(gh.variants, 2);
        assert!(!serde_json::to_string(&r).unwrap().contains("secret-value-1"));
        std::fs::remove_dir_all(&d).ok();
    }
}
