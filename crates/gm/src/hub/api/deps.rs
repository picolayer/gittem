//! The project's dependencies: the inventory, one package, and an SBOM.

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{err, project_err};
use crate::hub::state::SharedHub;

#[derive(Deserialize)]
pub(super) struct DepsQ {
    project: Option<String>,
    #[serde(default)]
    rescan: bool,
    purl: Option<String>,
    format: Option<String>,
}

pub(super) async fn deps_inventory(State(hub): State<SharedHub>, Query(q): Query<DepsQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    match crate::hub::deps::inventory(&hub, &p, q.rescan).await {
        Ok(inv) => Json(&*inv).into_response(),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

pub(super) async fn deps_package(State(hub): State<SharedHub>, Query(q): Query<DepsQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let Some(purl) = q.purl.as_deref() else { return err(StatusCode::BAD_REQUEST, "purl is required") };
    let inv = match crate::hub::deps::inventory(&hub, &p, false).await {
        Ok(i) => i,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let Some(c) = inv.components.iter().find(|c| c.purl == purl) else {
        return err(StatusCode::NOT_FOUND, "no such package in this project");
    };
    let findings: Vec<_> = inv.findings.iter().filter(|f| f.purl == c.purl).collect();
    // Other versions of the same package pinned elsewhere in the project.
    let others: Vec<&str> = inv
        .components
        .iter()
        .filter(|o| o.name == c.name && o.ecosystem == c.ecosystem && o.purl != c.purl)
        .map(|o| o.version.as_str())
        .collect();
    let versions = if c.public { crate::hub::deps::versions(&hub, c.ecosystem, &c.name).await } else { Value::Null };
    Json(json!({
        "component": c,
        "class_label": c.license_class.label(),
        "findings": findings,
        "other_versions": others,
        "releases": versions,
        "project_license": inv.project.spdx,
    }))
    .into_response()
}

pub(super) async fn deps_sbom(State(hub): State<SharedHub>, Query(q): Query<DepsQ>) -> Response {
    let p = match hub.project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let inv = match crate::hub::deps::inventory(&hub, &p, false).await {
        Ok(i) => i,
        Err(e) => return err(StatusCode::BAD_REQUEST, e.to_string()),
    };
    let (doc, suffix) = match q.format.as_deref().unwrap_or("cyclonedx") {
        "cyclonedx" | "cdx" => (crate::deps::cyclonedx(&inv, &p.name), "cdx"),
        "spdx" => (crate::deps::spdx(&inv, &p.name), "spdx"),
        f => return err(StatusCode::BAD_REQUEST, format!("unknown format `{f}`: use cyclonedx or spdx")),
    };
    let name: String =
        p.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    (
        [
            (axum::http::header::CONTENT_TYPE, "application/json".to_string()),
            (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.{suffix}.json\"")),
        ],
        serde_json::to_string_pretty(&doc).unwrap_or_default(),
    )
        .into_response()
}
