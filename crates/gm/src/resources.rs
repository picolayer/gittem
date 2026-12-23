//! Resources on demand (spec §7.12): software a machine runs for many projects and sessions, such
//! as a container engine, started when an agent's command needs it and stopped when no session has
//! used it for a while.
//!
//! Each session that runs a command needing a resource holds a lease on it, renewed by everything
//! the session does. When the last lease ends, gittem stops the resource, but only if gittem
//! started it, and only if nothing runs in it that agents' commands didn't start. A session that
//! comes back to a resource gittem stopped gets it started again, and is told so.
//!
//! The built-in catalog knows the container engines (Docker Desktop, OrbStack, Colima, Rancher
//! Desktop) and Podman's machine. `~/.gittem/resources.yaml` changes their defaults and adds
//! resources of its own.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

mod allowance;
mod catalog;
mod manager;
pub(crate) use manager::path_env;
#[cfg(test)]
mod tests;

pub use allowance::{Allowance, set_memory};
pub use manager::{Manager, View, Who};

/// The machine's resources file, in gittem's data dir.
pub const FILE: &str = "resources.yaml";
/// How long a session may go without using a resource before its lease ends.
pub const IDLE_MINUTES: u64 = 15;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Manage {
    /// Start it when a command needs it. Stop it when no session uses it, if gittem started it and
    /// nothing runs in it that agents' commands didn't start.
    #[default]
    Auto,
    /// Also stop it when a person started it, or when something agents didn't start runs in it.
    Always,
    /// Never start or stop it. Its leases are still shown.
    Never,
}

/// One resource, as this machine has it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Def {
    pub name: String,
    pub title: String,
    /// Shell command that starts it. It may return before the resource is ready. Empty: gittem
    /// can't start it.
    pub start: String,
    pub stop: String,
    /// Exits 0 once it's ready.
    pub ready: String,
    /// Prints what runs inside it, one per line: an id, then its creation time (`2026-12-20
    /// 10:15:03 +0100 CET`, RFC 3339, or Unix seconds).
    pub list: Option<String>,
    /// Programs whose commands need it.
    pub commands: Vec<String>,
    pub idle_ms: u64,
    pub manage: Manage,
    /// How long a start may take before it counts as failed.
    pub start_timeout_ms: u64,
}

/// One entry of `resources.yaml`: a built-in resource's changes, or a resource of its own.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub title: Option<String>,
    pub start: Option<String>,
    pub stop: Option<String>,
    pub ready: Option<String>,
    pub list: Option<String>,
    /// Programs whose commands need it, added to the built-in ones.
    #[serde(default)]
    pub commands: Vec<String>,
    pub idle_minutes: Option<f64>,
    pub manage: Option<Manage>,
    /// For `docker`: the engine to start when the Docker CLI points at none that's installed
    /// (`orbstack`, `docker-desktop`, `colima`, `rancher-desktop`).
    pub engine: Option<String>,
    pub start_timeout_s: Option<u64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Minutes a session may go without using a resource before its lease ends (default 15).
    pub idle_minutes: Option<f64>,
    /// How much memory the hub may take: `auto` (default), a size or a part of the machine's.
    pub memory: Option<String>,
    #[serde(default)]
    pub resources: BTreeMap<String, Entry>,
}

/// The machine's resources file; the defaults when there is none.
pub fn load_config(dir: &Path) -> Result<Config, String> {
    match std::fs::read_to_string(dir.join(FILE)) {
        Ok(t) if t.trim().is_empty() => Ok(Config::default()),
        Ok(t) => serde_yaml_ng::from_str(&t).map_err(|e| format!("{FILE}: {e}")),
        Err(_) => Ok(Config::default()),
    }
}

/// The resources this machine has: the built-in ones found installed, changed by the config, and
/// the config's own. A resource of the config's own needs `start`, `stop` and `ready`.
pub fn defs(cfg: &Config) -> Vec<Def> {
    let idle = |e: Option<&Entry>| {
        let m = e.and_then(|e| e.idle_minutes).or(cfg.idle_minutes).unwrap_or(IDLE_MINUTES as f64);
        (m.max(0.0) * 60_000.0) as u64
    };
    let mut out: Vec<Def> = Vec::new();
    for mut d in catalog::builtin(cfg.resources.get("docker").and_then(|e| e.engine.as_deref())) {
        let e = cfg.resources.get(&d.name);
        d.idle_ms = idle(e);
        if let Some(e) = e {
            apply(&mut d, e);
        }
        out.push(d);
    }
    for (name, e) in &cfg.resources {
        if out.iter().any(|d| &d.name == name) {
            continue;
        }
        let (Some(start), Some(stop), Some(ready)) = (&e.start, &e.stop, &e.ready) else { continue };
        let mut d = Def {
            name: name.clone(),
            title: name.clone(),
            start: start.clone(),
            stop: stop.clone(),
            ready: ready.clone(),
            list: None,
            commands: vec![],
            idle_ms: idle(Some(e)),
            manage: Manage::Auto,
            start_timeout_ms: 180_000,
        };
        apply(&mut d, e);
        out.push(d);
    }
    out
}

fn apply(d: &mut Def, e: &Entry) {
    for (field, v) in
        [(&mut d.title, &e.title), (&mut d.start, &e.start), (&mut d.stop, &e.stop), (&mut d.ready, &e.ready)]
    {
        if let Some(v) = v {
            *field = v.clone();
        }
    }
    if e.list.is_some() {
        d.list = e.list.clone();
    }
    for c in &e.commands {
        if !d.commands.contains(c) {
            d.commands.push(c.clone());
        }
    }
    if let Some(m) = e.manage {
        d.manage = m;
    }
    if let Some(s) = e.start_timeout_s {
        d.start_timeout_ms = s * 1000;
    }
}

/// A resource a command needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub name: String,
    /// Wait for it before the command runs. `gm resources need` waits itself.
    pub wait: bool,
}

/// Arguments that only ask a program about itself: no engine is needed for them. The short ones
/// only alone (`psql -h host` names a host).
const ABOUT_ITSELF: &[&str] = &["--version", "--help", "help", "version", "completion"];
const ABOUT_ITSELF_ALONE: &[&str] = &["-v", "-V", "-h"];

/// What a command line needs, by the programs its commands run: the built-in ones (`docker`,
/// `docker compose`, `kind`… need the container engine), and those the config adds. Wrappers
/// (`sudo`, `timeout 60`, `env A=1`) and `sh -c '…'` are read through.
pub fn needs(command: &str, cfg: &Config) -> Vec<Need> {
    let mut out: Vec<Need> = Vec::new();
    let mut push = |name: &str, wait: bool| {
        if !out.iter().any(|n| n.name == name) {
            out.push(Need { name: name.to_string(), wait });
        }
    };
    let mut lines = vec![command.to_string()];
    let mut depth = 0;
    while let Some(line) = lines.pop() {
        for c in crate::text::shell_commands(&line) {
            let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
            let p = crate::text::peel(&words, c.background);
            let Some((prog, args)) = p.rest.split_first() else { continue };
            let prog = prog.rsplit('/').next().unwrap_or(prog);
            if matches!(prog, "sh" | "bash" | "zsh") && depth < 3 {
                if let Some(i) = args.iter().position(|a| a.starts_with('-') && a.contains('c'))
                    && let Some(inner) = args.get(i + 1)
                {
                    lines.push(inner.to_string());
                }
                continue;
            }
            if matches!(prog, "gm" | "gittem") && args.first() == Some(&"resources") && args.get(1) == Some(&"need") {
                if let Some(n) = args.get(2).filter(|n| !n.starts_with('-')) {
                    push(n, false);
                }
                continue;
            }
            if args.first().is_some_and(|a| ABOUT_ITSELF.contains(a))
                || (args.len() == 1 && ABOUT_ITSELF_ALONE.contains(&args[0]))
            {
                continue;
            }
            if prog == "docker" && args.first().is_some_and(|a| matches!(*a, "context" | "login" | "logout")) {
                continue;
            }
            for (name, programs) in catalog::COMMANDS {
                if programs.contains(&prog) {
                    push(name, true);
                }
            }
            for (name, e) in &cfg.resources {
                if e.commands.iter().any(|c| c == prog) {
                    push(name, true);
                }
            }
        }
        depth += 1;
    }
    out
}

/// A creation time as `docker ps` and `podman ps` print it (`2026-12-20 10:15:03 +0100 CET`, with
/// or without fractions of a second), as RFC 3339, or as Unix seconds; in ms.
pub fn created_ms(s: &str) -> Option<u64> {
    let s = s.trim();
    if let Ok(n) = s.parse::<u64>() {
        return Some(n * 1000);
    }
    let num = |a: usize, b: usize| s.get(a..b).and_then(|t| t.parse::<i64>().ok());
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let rest = s.get(19..)?.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit()).trim_start();
    let offset = match rest.chars().next() {
        Some('Z') | None => 0,
        Some(sign @ ('+' | '-')) => {
            let digits: String = rest[1..].chars().filter(char::is_ascii_digit).take(4).collect();
            let (oh, om) =
                (digits.get(0..2)?.parse::<i64>().ok()?, digits.get(2..4).unwrap_or("0").parse::<i64>().ok()?);
            let o = oh * 3600 + om * 60;
            if sign == '-' { -o } else { o }
        }
        _ => 0,
    };
    // Days since 1970-01-01 of a civil date (H. Hinnant's algorithm).
    let (yy, m) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * m + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400 + h * 3600 + mi * 60 + se - offset;
    u64::try_from(secs).ok().map(|s| s * 1000)
}
