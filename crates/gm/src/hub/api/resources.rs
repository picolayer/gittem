//! Resources on demand (spec §7.12): what this machine runs for agents (a container engine and
//! the like), who holds a lease on each, and asking for one, as the hooks do before a command
//! that needs it.

use std::time::Duration;

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{err, locate_checkout, request_agent};
use crate::hub::memory::Memory;
use crate::hub::state::SharedHub;
use crate::resources::{Manage, View, Who};

fn ago(ms: u64) -> String {
    let s = crate::sysdetect::now_ms().saturating_sub(ms) / 1000;
    match s {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        _ => format!("{} h ago", s / 3600),
    }
}

fn idle(m: f64) -> String {
    if m.fract() == 0.0 { format!("{m:.0} min") } else { format!("{m} min") }
}

/// The list as the CLI and agents read it.
pub(crate) fn text(list: &[View], config_error: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(e) = config_error {
        out.push_str(&format!("The resources file has an error, so its resources are left out: {e}\n\n"));
    }
    if list.is_empty() {
        out.push_str(
            "No resources on this machine: no container engine is installed, and the resources file adds none.",
        );
        return out;
    }
    for v in list {
        let state = match (v.starting_since, v.running) {
            (Some(s), _) => format!("starting (since {})", ago(s)),
            (None, Some(true)) => match v.started_by_gittem {
                Some(at) => format!("running, started by gittem {}", ago(at)),
                None => "running, started outside gittem: gittem doesn't stop it".into(),
            },
            (None, Some(false)) => "stopped".into(),
            (None, None) => "not checked".into(),
        };
        let how = match v.manage {
            Manage::Auto if v.can_start => format!(
                "gittem starts it when a command needs it, and stops what it started when no session has used it for {}",
                idle(v.idle_minutes)
            ),
            Manage::Auto => "gittem can't start or stop it here".into(),
            Manage::Always => {
                format!("gittem stops it when no session has used it for {}, whoever started it", idle(v.idle_minutes))
            }
            Manage::Never => "gittem doesn't start or stop it (`manage: never`)".into(),
        };
        out.push_str(&format!("{} (`{}`): {state}. {how}.\n", v.title, v.name));
        for l in &v.leases {
            let who = match l.owner.as_str() {
                "cli" => "you (CLI)".to_string(),
                "gui" => "you (GUI)".to_string(),
                o => format!(
                    "{} session {}{}",
                    l.agent.as_deref().unwrap_or("agent"),
                    o.chars().take(8).collect::<String>(),
                    l.project.as_deref().map(|p| format!(" in {p}")).unwrap_or_default()
                ),
            };
            out.push_str(&format!("  - used by {who}, last {}\n", ago(l.last)));
        }
        if !v.kept.is_empty() {
            out.push_str(&format!(
                "  - kept running: {} {} in it that agents' commands didn't start\n",
                v.kept.len(),
                if v.kept.len() == 1 { "thing runs" } else { "things run" }
            ));
        }
    }
    out
}

pub(super) async fn resources(State(hub): State<SharedHub>) -> Response {
    let h = hub.clone();
    match tokio::task::spawn_blocking(move || (h.resources.view(true), h.resources.config_error())).await {
        Ok((list, error)) => {
            let text = text(&list, error.as_deref());
            let file = crate::sysdetect::gittem_dir().join(crate::resources::FILE);
            Json(json!({ "resources": list, "config_error": error, "config_file": file, "text": text })).into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// What the hub may take of this machine's memory, what it takes, and how it keeps each index.
pub(super) async fn memory(State(hub): State<SharedHub>) -> Response {
    let v = hub.memory.view(&hub.projects());
    let mut out = json!(v);
    out["text"] = Memory::text(&v).into();
    Json(out).into_response()
}

#[derive(Deserialize)]
pub(super) struct MemoryBody {
    memory: String,
}

pub(super) async fn set_memory(
    State(hub): State<SharedHub>,
    headers: HeaderMap,
    Json(b): Json<MemoryBody>,
) -> Response {
    if let Some(a) = request_agent(&headers) {
        return err(StatusCode::FORBIDDEN, format!("how much memory gittem may take is a person's choice ({a} asked)"));
    }
    let setting = b.memory.trim();
    let set = crate::resources::Allowance::parse(setting, crate::hub::memory::machine())
        .and_then(|_| crate::resources::set_memory(&crate::sysdetect::gittem_dir(), setting));
    if let Err(e) = set {
        return err(StatusCode::BAD_REQUEST, e);
    }
    hub.memory.setting_changed();
    hub.emit("resources", &json!({ "memory": setting }));
    memory(State(hub)).await
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
pub(super) struct NeedBody {
    session: Option<String>,
    agent: Option<String>,
    project: Option<String>,
    cwd: Option<String>,
    /// How long to wait for it to be ready, ms (at most 10 min).
    #[serde(default)]
    wait_ms: u64,
    /// false: only hold the lease.
    #[serde(default = "yes")]
    start: bool,
}

pub(super) async fn need(
    State(hub): State<SharedHub>,
    headers: HeaderMap,
    Path(name): Path<String>,
    Json(b): Json<NeedBody>,
) -> Response {
    let project = b.project.clone().or_else(|| locate_checkout(&hub, b.cwd.as_deref(), None).map(|(id, _)| id));
    let who = Who {
        owner: b.session.filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "cli".into()),
        agent: b.agent.or_else(|| request_agent(&headers)),
        project,
        cwd: b.cwd,
    };
    let wait = Duration::from_millis(b.wait_ms.min(600_000));
    let h = hub.clone();
    match tokio::task::spawn_blocking(move || h.resources.need(&name, &who, wait, b.start)).await {
        Ok(r) => {
            if r.started || r.starting {
                hub.emit("resources", &json!({ "name": r.name }));
            }
            Json(r).into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct RanBody {
    session: String,
}

/// A session's command that needed the resource finished: what it started in it is the agents'.
/// Answers at once; the reading happens after.
pub(super) async fn ran(State(hub): State<SharedHub>, Path(name): Path<String>, Json(b): Json<RanBody>) -> Response {
    tokio::task::spawn_blocking(move || hub.resources.ran(&name, &b.session));
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize, Default)]
pub(super) struct ActionBody {
    /// `cli` or `gui` (the default).
    by: Option<String>,
}

/// A person, or an agent through its tools, starts or stops a resource.
pub(super) async fn action(
    State(hub): State<SharedHub>,
    headers: HeaderMap,
    Path((name, action)): Path<(String, String)>,
    body: Option<Json<ActionBody>>,
) -> Response {
    let by = body.and_then(|b| b.0.by).filter(|b| b == "cli").unwrap_or_else(|| "gui".into());
    let agent = request_agent(&headers);
    let who = Who { owner: if agent.is_some() { "cli".into() } else { by }, agent, ..Default::default() };
    let h = hub.clone();
    let res = tokio::task::spawn_blocking(move || match action.as_str() {
        "start" => {
            let r = h.resources.start_now(&name, &who);
            if !r.known {
                Err((StatusCode::NOT_FOUND, format!("no resource `{name}` on this machine")))
            } else if r.ready && !r.started {
                Ok(format!("{} is already running.", r.title))
            } else if r.ready || r.starting {
                Ok(format!("Starting {}. gittem stops it again when no session has used it for a while.", r.title))
            } else {
                Err((StatusCode::CONFLICT, r.text))
            }
        }
        "stop" => h.resources.stop_now(&name, &who).map_err(|e| (StatusCode::CONFLICT, e)),
        a => Err((StatusCode::BAD_REQUEST, format!("unknown action `{a}`: start or stop"))),
    })
    .await;
    match res {
        Ok(Ok(text)) => {
            hub.emit("resources", &json!({}));
            Json(json!({ "text": text })).into_response()
        }
        Ok(Err((code, e))) => err(code, e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
