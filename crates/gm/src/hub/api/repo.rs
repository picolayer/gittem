//! The repository for nodes without a checkout of the project: a whole snapshot, or an
//! incremental sync of the files that differ.

use axum::{
    Json,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

use super::{ProjQ, err, project_err};
use crate::hub::state::SharedHub;
use crate::index::skip_dir;

pub(super) async fn repo_snapshot(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let repo = match hub.project(q.project.as_deref()) {
        Ok(p) => p.path.clone(),
        Err(e) => return project_err(e),
    };
    let built = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<u8>> {
        let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(enc);
        let walker = ignore::WalkBuilder::new(&repo)
            .hidden(false)
            .filter_entry(|e| !e.file_name().to_str().map(skip_dir).unwrap_or(false))
            .build();
        for entry in walker.flatten() {
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            if entry.metadata().map(|m| m.len() > 20_000_000).unwrap_or(true) {
                continue;
            }
            let rel = entry.path().strip_prefix(&repo)?;
            tar.append_path_with_name(entry.path(), rel)?;
        }
        Ok(tar.into_inner()?.finish()?)
    })
    .await;
    match built {
        Ok(Ok(bytes)) => ([(header::CONTENT_TYPE, "application/gzip")], bytes).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Incremental sync: only files that differ from what the node has, plus deletes (see `crate::sync`).
pub(super) async fn repo_sync(
    State(hub): State<SharedHub>,
    Query(q): Query<ProjQ>,
    Json(req): Json<crate::sync::SyncRequest>,
) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let h = hub.clone();
    let built = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<(String, Vec<u8>)>> {
        match h.sync.diff(&p.id, &p.path, &req)? {
            crate::sync::Diff::UnknownBase => Ok(None),
            crate::sync::Diff::Ok { manifest, changed, deleted, full } => {
                let bytes = crate::sync::build_archive(&p.path, &manifest, &changed, deleted, full)?;
                Ok(Some((manifest.id.clone(), bytes)))
            }
        }
    })
    .await;
    match built {
        Ok(Ok(Some((id, bytes)))) => {
            ([(header::CONTENT_TYPE, "application/gzip".to_string()), (header::ETAG, format!("\"{id}\""))], bytes)
                .into_response()
        }
        Ok(Ok(None)) => {
            (StatusCode::CONFLICT, Json(json!({ "error": "unknown base manifest", "need": "have" }))).into_response()
        }
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
