//! Detect facts about the machine a node runs on.

use std::path::Path;

pub const TOOLS: &[&str] = &["git", "cargo", "rustc", "node", "pnpm", "npm", "bun", "python3", "uv", "go", "docker"];
pub const AGENTS: &[&str] = &["claude", "codex", "opencode", "gemini", "amp", "cursor-agent", "goose", "aider"];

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

/// The git binary to run. On macOS `/usr/bin/git` is a shim that asks xcrun where the developer
/// tools are on every call: ~7 ms each time, more than most git commands take themselves. This
/// finds the binary the shim would start, once, without starting a process (`DEVELOPER_DIR`, else
/// the folder `xcode-select` points to). Any other git found first on `PATH` is used as is.
pub fn git() -> &'static Path {
    static GIT: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    GIT.get_or_init(|| {
        let on_path = std::env::var_os("PATH").and_then(|path| {
            std::env::split_paths(&path).map(|d| d.join("git")).find(|p| p.is_file() && is_executable(p))
        });
        if cfg!(target_os = "macos") && on_path.as_deref().is_none_or(|p| p == Path::new("/usr/bin/git")) {
            let dev = std::env::var_os("DEVELOPER_DIR")
                .filter(|d| !d.is_empty())
                .map(std::path::PathBuf::from)
                .or_else(|| std::fs::read_link("/var/db/xcode_select_link").ok())
                .unwrap_or_else(|| "/Library/Developer/CommandLineTools".into());
            for d in [dev.join("Contents/Developer"), dev] {
                let g = d.join("usr/bin/git");
                if g.is_file() && is_executable(&g) {
                    return g;
                }
            }
        }
        on_path.unwrap_or_else(|| "git".into())
    })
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
    if cfg!(target_os = "macos") {
        let model = std::process::Command::new("sysctl").args(["-n", "hw.model"]).output();
        let laptop = model.is_ok_and(|out| String::from_utf8_lossy(&out.stdout).to_lowercase().contains("book"));
        return if laptop { "laptop" } else { "desktop" }.into();
    }
    "server".into()
}

pub fn os_name() -> String {
    sysinfo::System::long_os_version()
        .ok()
        .or_else(|| sysinfo::System::name().ok())
        .unwrap_or_else(|| std::env::consts::OS.to_string())
}

pub fn host_name() -> String {
    sysinfo::System::host_name().ok().unwrap_or_else(|| "unknown".into())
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
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// gittem's data dir: `$GITTEM_HOME`, or `~/.gittem`. Tests get a directory of their own, so
/// they never read or change the team, identity or read state of the person running them.
pub fn gittem_dir() -> std::path::PathBuf {
    if let Some(d) = std::env::var_os("GITTEM_HOME").filter(|d| !d.is_empty()) {
        return d.into();
    }
    if cfg!(test) {
        return std::env::temp_dir().join(format!("gm-test-home-{}", std::process::id()));
    }
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| ".".into());
    home.join(".gittem")
}

/// `YYYY-MM-DD HH:MM` (UTC) for a ms timestamp.
pub fn fmt_ms_date(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}
