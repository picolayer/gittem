//! A checkout's changelog: the entries waiting for the next release, and whether its change has
//! the entry it needs (`gm changelog pending` and `check`).

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

use super::{DiagQuery, err, locate_checkout, no_checkout};
use crate::hub::state::SharedHub;

pub(super) async fn changelog(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    let Some((_, root)) = locate_checkout(&hub, q.path.as_deref(), q.project.as_deref()) else {
        return no_checkout(&hub, q.path.as_deref(), q.project.as_deref());
    };
    let answer = tokio::task::spawn_blocking(move || {
        let (es, invalid) = crate::changelog::entries(&root);
        let entry = |e: &crate::changelog::Entry| {
            json!({ "id": e.id, "type": e.kind, "breaking": e.breaking, "scope": e.scope, "text": e.text })
        };
        let pending = json!({
            "entries": es.iter().map(entry).collect::<Vec<_>>(),
            "invalid": invalid,
            "bump": es.iter().map(crate::changelog::Entry::bump).max().unwrap_or_default(),
        });
        let check = crate::changelog::diff(&root, None, None).map(|d| {
            let c = crate::changelog::check(&root, &d);
            json!({
                "ok": c.ok,
                "problems": c.problems,
                "entries": c.entries.iter().map(entry).collect::<Vec<_>>(),
                "draft": c.draft.as_ref().map(entry),
                "bump": d.bump,
                "changes": d.items.len(),
            })
        });
        match check {
            Ok(c) => json!({ "pending": pending, "check": c }),
            Err(e) => json!({ "pending": pending, "check": null, "check_error": e.to_string() }),
        }
    })
    .await;
    match answer {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
