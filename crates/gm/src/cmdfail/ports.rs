//! Failures about ports: what holds one that's taken, and which of the repository's services
//! would answer on one nothing listens on.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;

use super::{Failure, Hint, re};

/// Longer than this and the agent goes on without the answer.
const LSOF_LIMIT: Duration = Duration::from_millis(700);

/// The process listening on a port.
#[derive(Debug, PartialEq)]
pub(super) struct Holder {
    pub pid: u32,
    pub name: String,
    pub dir: Option<PathBuf>,
}

/// `lsof` with these arguments: its fields, one a line. None when it isn't there or takes long.
fn lsof(args: &[&str]) -> Option<String> {
    let mut c = Command::new("lsof").args(args).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let until = std::time::Instant::now() + LSOF_LIMIT;
    // A few lines at most: the pipe holds them while it runs.
    while c.try_wait().ok()?.is_none() {
        if std::time::Instant::now() >= until {
            let _ = c.kill();
            let _ = c.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let out = c.wait_with_output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn holder(port: u16) -> Option<Holder> {
    let out = lsof(&["-nP", &format!("-iTCP:{port}"), "-sTCP:LISTEN", "-Fpc"])?;
    let field = |k: char| out.lines().find_map(|l| l.strip_prefix(k));
    let pid: u32 = field('p')?.parse().ok()?;
    let name = field('c').unwrap_or("a process").to_string();
    let cwd = lsof(&["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"]);
    let dir = cwd.and_then(|o| o.lines().find_map(|l| l.strip_prefix('n').map(PathBuf::from)));
    Some(Holder { pid, name, dir: dir.filter(|d| d != Path::new("/")) })
}

/// The port a failure to listen is about: said in the output, or given to the command.
fn taken_port(f: &Failure) -> Option<u16> {
    static SIGN: OnceLock<Regex> = OnceLock::new();
    static NAMED: OnceLock<Regex> = OnceLock::new();
    static ARG: OnceLock<Regex> = OnceLock::new();
    let sign = re(
        &SIGN,
        r"(?i)EADDRINUSE|address already in use|port \d+ is (?:already )?(?:in use|allocated|taken|being used)|port is already (?:allocated|in use)",
    );
    let line = f.lines.iter().find(|l| sign.is_match(l))?;
    let named = re(&NAMED, r"(?i)(?:port |[\w\]*.]:|:::)(\d{2,5})\b");
    let port = |t: &str| named.captures_iter(t).filter_map(|c| c[1].parse::<u16>().ok()).find(|p| *p >= 80);
    port(line).or_else(|| {
        let arg = re(&ARG, r"^(?:--port=|-p=?|(?:[\w.\[\]-]*:))?(\d{4,5})$");
        f.commands.iter().flatten().find_map(|w| arg.captures(w)?[1].parse().ok())
    })
}

pub(super) fn taken(f: &Failure) -> Option<Hint> {
    let port = taken_port(f)?;
    let h = holder(port)?;
    Some(taken_by(f, port, &h))
}

pub(super) fn taken_by(f: &Failure, port: u16, h: &Holder) -> Hint {
    let dir = h.dir.as_ref().map(|d| d.canonicalize().unwrap_or_else(|_| d.clone()));
    let mine = dir.as_ref().is_some_and(|d| d.starts_with(&f.root));
    let at = dir.map(|d| format!(", running in `{}`", d.display())).unwrap_or_default();
    let then = if mine {
        format!("That's this checkout: use it as it is, or `kill {}` if this session started it", h.pid)
    } else {
        "It isn't this checkout's: leave it running and use another port".into()
    };
    let text = format!("Port {port} is held by `{}` (pid {}){at}. {then}.", h.name, h.pid);
    Hint::new("port", &port.to_string(), text, "`lsof` says what listens on it now")
}

/// The published ports of a compose file's services.
fn compose_ports(text: &str) -> Vec<(String, u16)> {
    let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(text).unwrap_or_default();
    let mut out = Vec::new();
    for (name, svc) in v.get("services").and_then(|s| s.as_mapping()).into_iter().flatten() {
        let ports = svc.get("ports").and_then(|p| p.as_sequence()).into_iter().flatten();
        for p in ports {
            let published = match p {
                serde_yaml_ng::Value::String(s) => {
                    let s = s.split('/').next().unwrap_or(s);
                    let mut parts = s.rsplit(':');
                    parts.next();
                    // `${DB_PORT:-5432}:5432`: its default.
                    parts.next().map(|h| h.trim_start_matches('-').trim_end_matches('}').to_string())
                }
                p => {
                    p.get("published").and_then(|x| x.as_u64().map(|n| n.to_string()).or(x.as_str().map(String::from)))
                }
            };
            if let (Some(n), Some(port)) = (name.as_str(), published.and_then(|p| p.parse().ok())) {
                out.push((n.to_string(), port));
            }
        }
    }
    out
}

/// A connection nothing answered, to a port one of the repository's services has.
pub(super) fn unreachable(f: &Failure) -> Option<Hint> {
    static SIGN: OnceLock<Regex> = OnceLock::new();
    static PORT: OnceLock<Regex> = OnceLock::new();
    let sign = re(
        &SIGN,
        r"(?i)connection refused|ECONNREFUSED|could not connect to server|failed to connect to|couldn't connect to server",
    );
    let port = re(
        &PORT,
        r"(?i)(?:localhost|127\.0\.0\.1|0\.0\.0\.0|::1)\S{0,3}?(?:[:\s,)]+(?:port:?\s*)?)(\d{2,5})\b|port:? (\d{2,5})\b",
    );
    let ports: Vec<u16> = f
        .lines
        .iter()
        .filter(|l| sign.is_match(l))
        .flat_map(|l| port.captures_iter(l))
        .filter_map(|c| c.get(1).or(c.get(2))?.as_str().parse().ok())
        .collect();
    if ports.is_empty() {
        return None;
    }
    let services = crate::hub::procs::load(&f.root).unwrap_or_default();
    if let Some((name, p)) = services.iter().find_map(|(n, d)| Some((n, d.port.filter(|p| ports.contains(p))?))) {
        let text = format!("Port {p} is the service `{name}`'s, and it isn't answering: `gm services start {name}`.");
        return Some(Hint::new("service", name, text, "it's in .gittem/services.yaml"));
    }
    for file in ["docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml"] {
        for dir in f.folders_with(file).into_iter().take(10) {
            let rel = Path::new(&dir).join(file).display().to_string();
            let text = std::fs::read_to_string(f.root.join(&rel)).unwrap_or_default();
            let Some((name, p)) = compose_ports(&text).into_iter().find(|(_, p)| ports.contains(p)) else { continue };
            let at = if f.rel(&f.dir) == dir {
                String::new()
            } else {
                format!("-f {} ", crate::impact::shell_quote(&f.root.join(&rel).display().to_string()))
            };
            let text = format!(
                "Port {p} is `{name}`'s in `{rel}`, and nothing answers there: `docker compose {at}up -d {name}`."
            );
            return Some(Hint::new("service", &name, text, "the compose file publishes that port"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ports_a_compose_file_publishes() {
        let y = "services:\n  db:\n    ports: ['5432:5432']\n  cache:\n    ports:\n      - '127.0.0.1:6380:6379/tcp'\n  web:\n    ports: ['${WEB_PORT:-8080}:80']\n  mail:\n    ports:\n      - target: 25\n        published: 2525\n  inner:\n    ports: ['9000']\n";
        let want = [("db", 5432), ("cache", 6380), ("web", 8080), ("mail", 2525)];
        assert_eq!(compose_ports(y), want.map(|(n, p)| (n.to_string(), p)));
    }

    #[test]
    fn finds_what_listens_on_a_port() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        // No lsof, or a slow machine: no answer, which is fine for a hint.
        if let Some(h) = holder(port) {
            assert_eq!(h.pid, std::process::id());
            assert!(h.dir.is_some());
        }
    }
}
