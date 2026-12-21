//! The side-effect ledger (AS20): what agents did outside their repositories, open or undone,
//! with the hub's own watches and jobs they started; and marking one done.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::err;
use crate::hub::state::SharedHub;

#[derive(Deserialize, Default)]
pub(super) struct EffectsQ {
    project: Option<String>,
    session: Option<String>,
    /// Undone ones too.
    #[serde(default)]
    all: bool,
    limit: Option<usize>,
}

pub(super) async fn effects(State(hub): State<SharedHub>, Query(q): Query<EffectsQ>) -> Response {
    let project = q.project.as_deref().filter(|p| !p.is_empty());
    let session = q.session.as_deref().filter(|s| !s.is_empty());
    hub.effects.close_exited();
    let mut list = hub.effects.list(|e| {
        (q.all || e.open())
            && project.is_none_or(|p| e.project.as_deref() == Some(p))
            && session.is_none_or(|s| e.session.as_deref() == Some(s))
    });
    let since = match session {
        Some(s) => hub.context.started(s).unwrap_or(u64::MAX),
        None => 0,
    };
    list.extend(crate::hub::context::live_effects(&hub, project, since));
    list.sort_by_key(|e| std::cmp::Reverse(e.at));
    let total = list.len();
    list.truncate(q.limit.unwrap_or(50).clamp(1, 500));
    let mut text = String::new();
    for (open, head) in [(true, "Still there:"), (false, "Undone or handled:")] {
        let part: Vec<_> = list.iter().filter(|e| e.open() == open).collect();
        if part.is_empty() {
            continue;
        }
        text.push_str(head);
        text.push('\n');
        for e in part {
            let by = e.closed_by.as_deref().map(|b| format!(" (by `{b}`)")).unwrap_or_default();
            text.push_str(&format!("- [{}] {}{by}\n", e.id, crate::hub::context::effect_line(e)));
        }
    }
    if text.is_empty() {
        text = "Nothing recorded outside the repository.".into();
    } else if total > list.len() {
        text.push_str(&format!("({} more: pass a larger limit)\n", total - list.len()));
    }
    let effects: Vec<_> = list
        .iter()
        .map(|e| {
            let mut v = json!(e);
            v["open"] = json!(e.open());
            v
        })
        .collect();
    Json(json!({ "effects": effects, "total": total, "text": text.trim_end() })).into_response()
}

/// Mark one handled. A watch is removed and a job cancelled, since they're the hub's own.
pub(super) async fn effect_done(State(hub): State<SharedHub>, Path(id): Path<String>) -> Response {
    if id.starts_with("w-") {
        return if hub.watches.remove(&id) {
            hub.emit("watch_removed", &json!({ "id": id }));
            Json(json!({ "closed": id, "text": format!("removed watch `{id}`") })).into_response()
        } else {
            err(StatusCode::NOT_FOUND, format!("no watch `{id}`"))
        };
    }
    if id.starts_with("job-") {
        return match hub.cancel_job(&id) {
            Some(j) => {
                Json(json!({ "closed": id, "text": format!("cancelled job `{id}` ({})", j.status) })).into_response()
            }
            None => err(StatusCode::NOT_FOUND, format!("no job `{id}`")),
        };
    }
    match hub.effects.close(&id, "marked done") {
        Some(e) => {
            hub.emit("effects", &json!({ "project": e.project }));
            Json(json!({ "closed": id, "text": format!("marked done: {}", e.effect.what) })).into_response()
        }
        None => err(StatusCode::NOT_FOUND, format!("no effect `{id}`")),
    }
}
