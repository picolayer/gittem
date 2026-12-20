//! The built-in resources: the container engine the Docker CLI points at (or the first one
//! installed), and Podman's machine on macOS.

use std::path::{Path, PathBuf};

use super::{Def, Manage};

/// Programs whose commands need each built-in resource.
pub const COMMANDS: &[(&str, &[&str])] = &[
    (
        "docker",
        &["docker", "docker-compose", "kind", "k3d", "tilt", "act", "devcontainer", "earthly", "dagger", "skaffold"],
    ),
    ("podman", &["podman", "podman-compose"]),
];

/// A container engine that serves the Docker API.
pub struct Engine {
    pub id: &'static str,
    pub title: &'static str,
    start: &'static str,
    stop: &'static str,
    /// Parts of its socket's path, to tell which engine the Docker CLI points at.
    markers: &'static [&'static str],
}

pub const ENGINES: &[Engine] = &[
    Engine { id: "orbstack", title: "OrbStack", start: "orb start", stop: "orb stop", markers: &["/.orbstack/"] },
    Engine {
        id: "docker-desktop",
        title: "Docker Desktop",
        start: if cfg!(target_os = "macos") { "open -g -a Docker" } else { "systemctl --user start docker-desktop" },
        stop: if cfg!(target_os = "macos") {
            "osascript -e 'quit app \"Docker\"'"
        } else {
            "systemctl --user stop docker-desktop"
        },
        markers: &["/.docker/run/", "/.docker/desktop/", "docker.raw.sock"],
    },
    Engine { id: "colima", title: "Colima", start: "colima start", stop: "colima stop", markers: &["/.colima/"] },
    Engine {
        id: "rancher-desktop",
        title: "Rancher Desktop",
        start: "rdctl start",
        stop: "rdctl shutdown",
        markers: &["/.rd/"],
    },
];

fn app(name: &str) -> bool {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    cfg!(target_os = "macos")
        && [Path::new("/Applications").join(format!("{name}.app")), home.join(format!("Applications/{name}.app"))]
            .iter()
            .any(|p| p.exists())
}

pub fn installed(e: &Engine) -> bool {
    use crate::sysdetect::on_path;
    match e.id {
        "orbstack" => app("OrbStack") || on_path("orb"),
        "docker-desktop" => app("Docker") || (cfg!(target_os = "linux") && Path::new("/opt/docker-desktop").exists()),
        "colima" => on_path("colima"),
        "rancher-desktop" => app("Rancher Desktop") || on_path("rdctl"),
        _ => false,
    }
}

/// Where the Docker CLI connects: `DOCKER_HOST`, else its current context's endpoint, with
/// `/var/run/docker.sock` followed to the engine's own socket.
fn docker_endpoint() -> Option<String> {
    let host = match std::env::var("DOCKER_HOST").ok().filter(|h| !h.is_empty()) {
        Some(h) => h,
        None => {
            let out = std::process::Command::new("docker")
                .args(["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"])
                .env("PATH", super::manager::path_env())
                .stderr(std::process::Stdio::null())
                .output()
                .ok()?;
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        }
    };
    let path = host.strip_prefix("unix://").unwrap_or(&host).to_string();
    Some(std::fs::read_link(&path).map(|t| t.to_string_lossy().into_owned()).unwrap_or(path))
}

/// The engine whose socket `endpoint` is.
pub fn engine_at(endpoint: &str) -> Option<&'static Engine> {
    ENGINES.iter().find(|e| e.markers.iter().any(|m| endpoint.contains(m)))
}

/// The built-in resources this machine has. `docker` is the engine the Docker CLI points at, if
/// installed, else `prefer`, else the first installed. Without one, a `docker` on PATH is a Docker
/// Engine gittem doesn't start or stop (a system service on Linux).
pub fn builtin(prefer: Option<&str>) -> Vec<Def> {
    let mut out = Vec::new();
    let installed: Vec<&Engine> = ENGINES.iter().filter(|e| installed(e)).collect();
    let pointed = if installed.is_empty() { None } else { docker_endpoint().and_then(|p| engine_at(&p)) };
    let engine = pointed
        .filter(|e| installed.iter().any(|i| i.id == e.id))
        .or_else(|| prefer.and_then(|p| installed.iter().copied().find(|e| e.id == p)))
        .or_else(|| installed.first().copied());
    let docker = |title: String, start: &str, stop: &str, manage: Manage| Def {
        name: "docker".into(),
        title,
        start: start.into(),
        stop: stop.into(),
        ready: "docker version --format '{{.Server.Version}}'".into(),
        list: Some("docker ps --no-trunc --format '{{.ID}} {{.CreatedAt}}'".into()),
        commands: COMMANDS[0].1.iter().map(|c| c.to_string()).collect(),
        idle_ms: 0,
        manage,
        start_timeout_ms: 180_000,
    };
    match engine {
        Some(e) => out.push(docker(format!("Docker ({})", e.title), e.start, e.stop, Manage::Auto)),
        None if crate::sysdetect::on_path("docker") => out.push(docker("Docker Engine".into(), "", "", Manage::Never)),
        None => {}
    }
    if cfg!(target_os = "macos") && crate::sysdetect::on_path("podman") {
        out.push(Def {
            name: "podman".into(),
            title: "Podman machine".into(),
            start: "podman machine start".into(),
            stop: "podman machine stop".into(),
            ready: "podman info --format '{{.Host.Hostname}}'".into(),
            list: Some("podman ps --no-trunc --format '{{.ID}} {{.CreatedAt}}'".into()),
            commands: COMMANDS[1].1.iter().map(|c| c.to_string()).collect(),
            idle_ms: 0,
            manage: Manage::Auto,
            start_timeout_ms: 180_000,
        });
    }
    out
}
