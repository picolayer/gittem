//! The project's contracts, and what each checkout's change does to them.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use super::{ProjQ, err, project_err};
use crate::breaking;
use crate::hub::state::SharedHub;

/// One checkout's change, when it touches a contract.
fn work(w: &crate::hub::worktrees::Listed) -> Option<Value> {
    let configured = crate::checks::load(&w.path).base;
    let base = crate::checks::resolve_base(&w.path, None, configured.as_deref());
    let sha = base.base_sha.as_ref()?;
    let changed = crate::checks::changed_files(&w.path, &base)?;
    if !changed.iter().any(|p| breaking::may_hold(p)) {
        return None;
    }
    let found = breaking::changes(&w.path, sha, &changed, true);
    if found.changes.is_empty() && found.notes.is_empty() {
        return None;
    }
    let folder = w.path.file_name().map(|n| n.to_string_lossy().into_owned());
    Some(json!({
        "path": w.path,
        "label": w.branch.clone().or(folder),
        "main": w.main,
        "base": base.base,
        "changes": found.changes,
        "notes": found.notes,
    }))
}

pub(super) async fn contracts(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let id = p.id.clone();
    let r = tokio::task::spawn_blocking(move || {
        let files = breaking::inventory(&p.path);
        let trees = crate::hub::worktrees::list(&p.path);
        let work: Vec<Value> = trees.iter().filter(|w| !w.prunable).filter_map(work).collect();
        json!({ "project": id, "contracts": files, "work": work })
    });
    match r.await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
