//! Who is asking: the agent running this command, if any, and the marks on processes gittem
//! starts for agents.

use std::path::PathBuf;

/// The agent running this, if any: set by gm's MCP server (GITTEM_AGENT), by the agent's own
/// environment markers, or seen among the parent processes. Spoofable by a determined program;
/// it decides defaults and policy, the reviewed policy decides what is allowed.
pub fn detect_agent() -> Option<String> {
    if let Ok(a) = std::env::var("GITTEM_AGENT")
        && !a.is_empty()
        && a != "0"
    {
        return Some(a);
    }
    for (var, name) in [
        ("CLAUDECODE", "claude-code"),
        ("CODEX_SANDBOX", "codex"),
        ("CURSOR_AGENT", "cursor"),
        ("GEMINI_CLI", "gemini"),
        ("OPENCODE", "opencode"),
        ("AIDER_MODEL", "aider"),
    ] {
        if std::env::var_os(var).is_some() {
            return Some(name.into());
        }
    }
    agent_ancestor().map(|(name, _)| name)
}

/// The agent among the parent processes: its name, and its process as `pid:start time`.
fn agent_ancestor() -> Option<(String, String)> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new().ok()?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut pid = Some(Pid::from_u32(std::process::id()));
    let marks = agent_marks_dir();
    for _ in 0..12 {
        let p = sys.process(pid?)?;
        let session = format!("{}:{}", p.pid(), p.start_time());
        // A job a gittem node started for an agent.
        if let Ok(a) = std::fs::read_to_string(marks.join(p.pid().as_u32().to_string())) {
            let a = a.trim();
            return Some((if a.is_empty() { "agent".into() } else { a.to_string() }, session));
        }
        let n = p.name().to_string_lossy().to_lowercase();
        if let Some(a) =
            ["claude", "codex", "cursor-agent", "aider", "gemini", "opencode", "goose", "amp"].iter().find(|a| n == **a)
        {
            return Some((a.to_string(), session));
        }
        pid = p.parent();
    }
    None
}

/// The agent process this command belongs to. An approval for a session is for it.
pub(super) fn agent_session() -> Option<String> {
    agent_ancestor().map(|(_, s)| s)
}

fn session_of(pid: sysinfo::Pid) -> Option<String> {
    let mut sys = sysinfo::System::new().ok()?;
    let one = sysinfo::ProcessesToUpdate::Some(&[pid]);
    sys.refresh_processes_specifics(one, true, sysinfo::ProcessRefreshKind::nothing());
    sys.process(pid).map(|p| format!("{}:{}", p.pid(), p.start_time()))
}

/// Whether the process of `session` still runs (a pid alone could be another one by now).
pub(super) fn session_is_live(session: &str) -> bool {
    let pid = session.split(':').next().and_then(|p| p.parse().ok());
    pid.is_some_and(|p| session_of(sysinfo::Pid::from_u32(p)).as_deref() == Some(session))
}

#[cfg(test)]
pub(super) fn session_of_this_process() -> String {
    session_of(sysinfo::Pid::from_u32(std::process::id())).unwrap()
}

fn agent_marks_dir() -> PathBuf {
    crate::sysdetect::gittem_dir().join("agent-processes")
}

/// Mark a process as started for an agent: `detect_agent` in it or anything below it then
/// names that agent. Returns the marker, which the caller removes when the process ends.
pub fn mark_agent_process(pid: u32, agent: &str) -> Option<PathBuf> {
    let d = agent_marks_dir();
    std::fs::create_dir_all(&d).ok()?;
    let f = d.join(pid.to_string());
    std::fs::write(&f, agent).ok()?;
    Some(f)
}

/// Remove markers whose process is gone (left by a node that stopped mid-job). Markers of
/// live processes stay: another node on this machine may own them.
pub fn clear_stale_agent_marks() {
    for e in std::fs::read_dir(agent_marks_dir()).into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        #[cfg(unix)]
        // SAFETY: signal 0 only checks that the process exists.
        let gone =
            unsafe { libc::kill(pid, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        #[cfg(not(unix))]
        let gone = pid < 0;
        if gone {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub(super) fn in_ci() -> bool {
    std::env::var("CI").is_ok_and(|v| v == "true" || v == "1") || std::env::var_os("GITHUB_ACTIONS").is_some()
}
