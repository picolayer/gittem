//! The code index: its summary, files, symbols, references, map, AST search, graph, deployable
//! units, and a change's impact. Answers carry what the index may be missing in a header.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::json;

use super::{ProjQ, checkout_for, err, project_err};
use crate::hub::projects::Project;
use crate::hub::state::SharedHub;

/// Resolve `?project=` (default project when absent) to its code index.
pub(super) fn index_for(
    hub: &SharedHub,
    project: Option<&str>,
) -> Result<(std::sync::Arc<Project>, std::sync::Arc<crate::index::CodeIndex>), Response> {
    let p = hub.project(project).map_err(project_err)?;
    match p.index() {
        Some(i) => Ok((p, i)),
        None => Err(err(StatusCode::SERVICE_UNAVAILABLE, format!("code index for `{}` is not ready yet", p.name))),
    }
}

macro_rules! with_index {
    ($hub:expr, $project:expr) => {
        match index_for(&$hub, $project.as_deref()) {
            Ok((_, i)) => i,
            Err(r) => return r,
        }
    };
}

/// The project and its index: `(project, index)`.
macro_rules! with_project_index {
    ($hub:expr, $project:expr) => {
        match index_for(&$hub, $project.as_deref()) {
            Ok(x) => x,
            Err(r) => return r,
        }
    };
}

/// An answer from the index, with what it may be missing in the `x-gittem-index` header
/// (`hub/fresh.rs`). `scope`: the folder the answer covers.
fn answered(p: &Project, idx: &crate::index::CodeIndex, v: serde_json::Value, scope: Option<&str>) -> Response {
    let f = crate::hub::fresh::report(p, idx, &v, scope);
    with_index_header(Json(v).into_response(), &f)
}

fn with_index_header(mut r: Response, report: &serde_json::Value) -> Response {
    if let Ok(h) = axum::http::HeaderValue::from_str(&crate::hub::fresh::header_value(report)) {
        r.headers_mut().insert("x-gittem-index", h);
    }
    r
}

pub(super) async fn code_summary(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let idx = with_index!(hub, q.project);
    Json(idx.summary()).into_response()
}

#[derive(Deserialize)]
pub(super) struct FilesQuery {
    project: Option<String>,
    /// `false` leaves test files out.
    tests: Option<bool>,
}

pub(super) async fn code_files(State(hub): State<SharedHub>, Query(q): Query<FilesQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    Json(idx.file_rows(q.tests.unwrap_or(true))).into_response()
}

#[derive(Deserialize)]
pub(super) struct FileQuery {
    path: String,
    project: Option<String>,
}

pub(super) async fn code_file(State(hub): State<SharedHub>, Query(q): Query<FileQuery>) -> Response {
    let (p, idx) = with_project_index!(hub, q.project);
    match idx.file(&q.path) {
        Some((f, syms)) => {
            let v = json!({ "path": f.path, "lang": f.lang.name(), "content": &*f.text(), "symbols": syms });
            answered(&p, &idx, v, None)
        }
        None => err(StatusCode::NOT_FOUND, crate::index::why_not_indexed(&idx.root, &q.path)),
    }
}

#[derive(Deserialize)]
pub(super) struct SymQuery {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
    project: Option<String>,
    tests: Option<bool>,
}

pub(super) async fn code_symbols(State(hub): State<SharedHub>, Query(q): Query<SymQuery>) -> Response {
    let (p, idx) = with_project_index!(hub, q.project);
    let limit = q.limit.unwrap_or(50).min(500);
    let found = idx.search_in(&q.q, limit, q.tests.unwrap_or(true));
    // Words, not a name: the best symbols of a full-text search instead of nothing.
    if found.is_empty() && q.q.split_whitespace().count() > 1 {
        let tests = q.tests.unwrap_or(false);
        let ix = idx.clone();
        return match tokio::task::spawn_blocking(move || {
            let r = ix.explore(&q.q, &crate::index::ExploreOptions { limit: limit.min(50), budget: 0, tests });
            let mut out = Vec::new();
            for f in &r.files {
                for s in f.symbols.iter().take(3) {
                    if let Some(i) = ix.symbol_by_id(&s.id) {
                        out.push(ix.sym(i).to_symbol());
                    }
                }
            }
            out.truncate(limit);
            out
        })
        .await
        {
            Ok(v) => answered(&p, &idx, json!(v), None),
            Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        };
    }
    // A name nothing indexed defines: generated code (`*.pb.go`), read now, marked as such.
    if !found.iter().any(|s| s.name == q.q) {
        let (ix, name) = (idx.clone(), q.q.clone());
        if let Ok(made) = tokio::task::spawn_blocking(move || ix.generated_defs(&name, 20)).await
            && !made.is_empty()
        {
            let mut out: Vec<serde_json::Value> = found.iter().map(|s| json!(s)).collect();
            for s in made {
                let mut v = json!(s);
                v["generated"] = json!(true);
                out.push(v);
            }
            return answered(&p, &idx, json!(out), None);
        }
    }
    answered(&p, &idx, json!(found), None)
}

#[derive(Deserialize)]
pub(super) struct ExploreBody {
    q: String,
    project: Option<String>,
    limit: Option<usize>,
    /// Characters of code to return with the files.
    budget: Option<usize>,
    tests: Option<bool>,
}

pub(super) async fn code_explore(State(hub): State<SharedHub>, Json(b): Json<ExploreBody>) -> Response {
    let (p, idx) = with_project_index!(hub, b.project);
    let opt = crate::index::ExploreOptions {
        limit: b.limit.unwrap_or(10).clamp(1, 100),
        budget: b.budget.unwrap_or(0).min(100_000),
        tests: b.tests.unwrap_or(false),
    };
    match tokio::task::spawn_blocking(move || {
        let t = std::time::Instant::now();
        let r = idx.explore(&b.q, &opt);
        let mut v = serde_json::to_value(&r).unwrap_or_default();
        v["ms"] = json!(t.elapsed().as_millis() as u64);
        let mut f = crate::hub::fresh::report(&p, &idx, &v, None);
        f["files"] = json!(idx.files.len());
        v["index"] = f;
        v
    })
    .await
    {
        Ok(v) => {
            let f = v["index"].clone();
            with_index_header(Json(v).into_response(), &f)
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn code_symbol(
    State(hub): State<SharedHub>,
    Path(id): Path<String>,
    Query(q): Query<ProjQ>,
) -> Response {
    let (p, idx) = with_project_index!(hub, q.project);
    match idx.symbol_by_id(&id) {
        Some(i) => {
            let ix = idx.clone();
            let found = tokio::task::spawn_blocking(move || {
                let mut v = json!(ix.symbol_detail(i));
                v["elsewhere"] = crate::hub::context::elsewhere::elsewhere(&ix, &ix.sym(i).to_symbol());
                v
            });
            match found.await {
                Ok(v) => answered(&p, &idx, v, None),
                Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
        None => err(StatusCode::NOT_FOUND, "no such symbol"),
    }
}

#[derive(Deserialize)]
pub(super) struct RefQuery {
    project: Option<String>,
    limit: Option<usize>,
    /// Include same-name matches in files that don't import the definition's file.
    all: Option<bool>,
}

pub(super) async fn code_references(
    State(hub): State<SharedHub>,
    Path(id): Path<String>,
    Query(q): Query<RefQuery>,
) -> Response {
    let (p, idx) = with_project_index!(hub, q.project);
    let Some(i) = idx.symbol_by_id(&id) else { return err(StatusCode::NOT_FOUND, "no such symbol") };
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    let all = q.all.unwrap_or(false);
    let ix = idx.clone();
    match tokio::task::spawn_blocking(move || {
        let (refs, total, unlinked) = ix.references(i, limit, all);
        let elsewhere = crate::hub::context::elsewhere::elsewhere(&ix, &ix.sym(i).to_symbol());
        json!({ "symbol": ix.sym(i), "total": total, "unlinked": unlinked, "references": refs, "elsewhere": elsewhere })
    })
    .await
    {
        Ok(v) => answered(&p, &idx, v, None),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct MapQuery {
    project: Option<String>,
    #[serde(default)]
    dir: String,
    budget: Option<usize>,
    tests: Option<bool>,
}

pub(super) async fn code_map(State(hub): State<SharedHub>, Query(q): Query<MapQuery>) -> Response {
    let (p, idx) = with_project_index!(hub, q.project);
    let budget = q.budget.unwrap_or(8000).clamp(500, 200_000);
    let tests = q.tests.unwrap_or(false);
    let (ix, dir) = (idx.clone(), q.dir.clone());
    match tokio::task::spawn_blocking(move || ix.repo_map(&q.dir, budget, tests)).await {
        Ok(map) => answered(&p, &idx, json!({ "map": map }), Some(dir.as_str())),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct AstQuery {
    project: Option<String>,
    pattern: String,
    /// Comma-separated languages; empty: every language the pattern parses in.
    #[serde(default)]
    lang: String,
    #[serde(default)]
    path: String,
    limit: Option<usize>,
    /// Skip this many matches (in file and line order).
    offset: Option<usize>,
    tests: Option<bool>,
}

pub(super) async fn code_ast(State(hub): State<SharedHub>, Query(q): Query<AstQuery>) -> Response {
    let (p, idx) = with_project_index!(hub, q.project);
    let mut langs = Vec::new();
    for l in q.lang.split(',').map(str::trim).filter(|l| !l.is_empty()) {
        match crate::index::Lang::from_name(l) {
            Some(crate::index::Lang::TypeScript) if !q.lang.contains("tsx") => {
                langs.extend([crate::index::Lang::TypeScript, crate::index::Lang::Tsx])
            }
            Some(x) => langs.push(x),
            None => {
                return err(
                    StatusCode::BAD_REQUEST,
                    format!("unknown language `{l}`: use rust, python, typescript, tsx, javascript, go or csharp"),
                );
            }
        }
    }
    if q.pattern.trim().is_empty() {
        return err(StatusCode::BAD_REQUEST, "pass a pattern, like `$A.unwrap()`");
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 10_000);
    let offset = q.offset.unwrap_or(0).min(1_000_000);
    let tests = q.tests.unwrap_or(true);
    let (ix, scope) = (idx.clone(), q.path.clone());
    match tokio::task::spawn_blocking(move || {
        let c = crate::ast::compile(&q.pattern, &langs);
        crate::ast::search(&ix, &c, &q.path, tests, offset, limit)
    })
    .await
    {
        Ok(r) => answered(&p, &idx, json!(r), Some(scope.as_str())),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct GraphQuery {
    project: Option<String>,
    /// Folder to show, one level at a time. Without it: the old file graph (top 300 files).
    dir: Option<String>,
    tests: Option<bool>,
}

pub(super) async fn code_graph(State(hub): State<SharedHub>, Query(q): Query<GraphQuery>) -> Response {
    let idx = with_index!(hub, q.project);
    match q.dir {
        Some(dir) => {
            let tests = q.tests.unwrap_or(true);
            match tokio::task::spawn_blocking(move || idx.module_graph(&dir, tests)).await {
                Ok(g) => Json(g).into_response(),
                Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
            }
        }
        None => Json(idx.graph(300)).into_response(),
    }
}

/// Deployable units (services, apps, lambdas, jobs, infrastructure) and how they connect.
/// Built once per index (about 1.5 s on a 22k-file monorepo), then served from memory.
pub(super) async fn services_topology(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let idx = with_index!(hub, q.project);
    match tokio::task::spawn_blocking(move || serde_json::to_value(idx.topology())).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

pub(super) async fn code_reindex(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Response {
    let p = match hub.listed_project(q.project.as_deref()) {
        Ok(p) => p,
        Err(e) => return project_err(e),
    };
    let h = hub.clone();
    match tokio::task::spawn_blocking(move || h.reindex_project(&p)).await {
        Ok(Ok(idx)) => Json(idx.summary()).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

#[derive(Deserialize)]
pub(super) struct ChangesQ {
    project: Option<String>,
    base: Option<String>,
    rev: Option<String>,
    depth: Option<usize>,
    #[serde(default)]
    sources_only: bool,
    mentions: Option<bool>,
    /// The asker's checkout: a worktree's change is traced in that worktree.
    cwd: Option<String>,
    /// Also the deployables the change ships in.
    #[serde(default)]
    deploys: bool,
}

/// Change impact: changed symbols, impacted files, tests and packages to run (see `crate::impact`).
pub(super) async fn code_changes(State(hub): State<SharedHub>, Query(q): Query<ChangesQ>) -> Response {
    let (id, root) = match checkout_for(&hub, q.project.as_deref(), q.cwd.as_deref()) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let (_, idx) = match index_for(&hub, Some(&id)) {
        Ok(x) => x,
        Err(r) => return r,
    };
    let r = tokio::task::spawn_blocking(move || {
        let req = crate::impact::Request {
            base: q.base.as_deref(),
            configured_base: None,
            rev: q.rev.as_deref(),
            depth: q.depth.unwrap_or(2),
            sources_only: q.sources_only,
            mentions: q.mentions.unwrap_or(true),
            exact_base: false,
            tree_index: true,
        };
        let mut rep = crate::impact::analyze(&root, &idx, &req)?;
        if q.deploys {
            rep.deploys = Some(crate::impact::deploys::of(&root, &idx, &rep));
        }
        anyhow::Ok(rep)
    })
    .await;
    match r {
        Ok(Ok(rep)) => Json(rep).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_REQUEST, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}
