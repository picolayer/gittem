//! The architecture docs check over a whole project (`gm docs check --all`): references to
//! files, commands and names that no longer exist, and deployable units no doc names.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::code::index_for;
use super::err;
use crate::hub::state::SharedHub;

#[derive(Deserialize)]
pub(super) struct DocsQ {
    project: Option<String>,
}

/// Read-only: the GUI never fixes docs (`gm docs check --fix` does).
pub(super) async fn docs_check(State(hub): State<SharedHub>, Query(q): Query<DocsQ>) -> Response {
    let (p, idx) = match index_for(&hub, q.project.as_deref()) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let r = tokio::task::spawn_blocking(move || {
        let o = crate::docs::Options { change: false, base: None, fix: false, units: true };
        crate::docs::check(&p.path, Some(&idx), &o).map(|r| {
            let problems = r.problems();
            let mut v = serde_json::to_value(&r).unwrap_or_default();
            v["problems"] = json!(problems);
            v
        })
    })
    .await;
    match r {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
