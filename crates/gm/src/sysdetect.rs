//! Detect facts about the machine a node runs on.

use std::path::Path;

pub const TOOLS: &[&str] = &[
    "git", "cargo", "rustc", "node", "pnpm", "npm", "bun", "python3", "uv", "go", "docker",
];
pub const AGENTS: &[&str] = &[
    "claude", "codex", "opencode", "gemini", "amp", "cursor-agent", "goose", "aider",
];

pub fn on_path(bin: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).any(|dir| {
        let p = dir.join(bin);
        p.is_file() && is_executable(&p)
    })
}

#[cfg(unix)]
fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().map(|m| m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}
#[cfg(not(unix))]
fn is_executable(_p: &Path) -> bool {
    true
}

pub fn detect(list: &[&str]) -> Vec<String> {
    list.iter().filter(|b| on_path(b)).map(|b| b.to_string()).collect()
}

pub fn in_container() -> bool {
    Path::new("/.dockerenv").exists() || std::env::var_os("GITTEM_CLOUD").is_some()
}

/// Best-effort guess of the machine kind.
pub fn guess_kind() -> String {
    if in_container() {
        return "cloud".into();
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(out) = std::process::Command::new("sysctl").args(["-n", "hw.model"]).output() {
            let model = String::from_utf8_lossy(&out.stdout).to_lowercase();
            if model.contains("book") {
                return "laptop".into();
            }
        }
        return "desktop".into();
    }
    #[allow(unreachable_code)]
    "server".into()
}

pub fn os_name() -> String {
    sysinfo::System::long_os_version()
        .ok()
        .or_else(|| sysinfo::System::name().ok())
        .map(|s| s.to_string())
        .unwrap_or_else(|| std::env::consts::OS.to_string())
}

pub fn host_name() -> String {
    sysinfo::System::host_name().ok().map(|s| s.to_string()).unwrap_or_else(|| "unknown".into())
}

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// gittem's data dir: `$GITTEM_HOME`, or `~/.gittem`.
pub fn gittem_dir() -> std::path::PathBuf {
    if let Some(d) = std::env::var_os("GITTEM_HOME").filter(|d| !d.is_empty()) {
        return d.into();
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| ".".into());
    home.join(".gittem")
}
