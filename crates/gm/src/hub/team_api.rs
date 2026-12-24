//! HTTP for teams: `/team/*` for teammates' hubs (signed, on the team listener) and
//! `/api/team/*` for this hub's own GUI, CLI and agents (token, on localhost).

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, Method, StatusCode, Uri},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::SharedHub;
use super::team;

fn err(code: StatusCode, msg: impl Into<String>) -> Response {
    (code, Json(json!({ "error": msg.into() }))).into_response()
}

fn pq(uri: &Uri) -> String {
    uri.path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| uri.path().to_string())
}

// ---------- peers ----------

pub fn peer_router() -> Router<SharedHub> {
    Router::new()
        .route("/team/pair", post(pair))
        .route("/team/hello", post(hello))
        .route("/team/feed", get(feed))
        .route("/team/nudge", post(nudge))
        .route("/team/parse/{repo}", get(parse_pack))
        .route("/team/cas/{hash}", get(cas_get))
        .route("/team/ac/{key}", get(ac_get))
}

async fn pair(State(hub): State<SharedHub>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let signer = match team::check_signed(&hub.team, method.as_str(), &pq(&uri), &headers, &body, false) {
        Ok(s) => s,
        Err(e) => return err(StatusCode::UNAUTHORIZED, e),
    };
    let Ok(req) = serde_json::from_slice::<team::PairReq>(&body) else {
        return err(StatusCode::BAD_REQUEST, "bad pairing request");
    };
    match team::accept_pair(&hub, &signer, req) {
        Ok(r) => Json(r).into_response(),
        Err(e) => err(StatusCode::FORBIDDEN, e),
    }
}

async fn hello(State(hub): State<SharedHub>, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let signer = match team::check_signed(&hub.team, method.as_str(), &pq(&uri), &headers, &body, false) {
        Ok(s) => s,
        Err(e) => return err(StatusCode::UNAUTHORIZED, e),
    };
    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
    match team::accept_hello(&hub, &signer, &v) {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => err(StatusCode::FORBIDDEN, e),
    }
}

/// Every other peer route: a teammate's signed request.
fn peer_auth(hub: &SharedHub, method: &Method, uri: &Uri, headers: &HeaderMap) -> Result<String, Response> {
    team::check_signed(&hub.team, method.as_str(), &pq(uri), headers, &[], true)
        .map_err(|e| err(StatusCode::UNAUTHORIZED, e))
}

#[derive(Deserialize)]
struct Since {
    #[serde(default)]
    since: u64,
}

async fn feed(
    State(hub): State<SharedHub>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Query(q): Query<Since>,
) -> Response {
    if let Err(r) = peer_auth(&hub, &method, &uri, &headers) {
        return r;
    }
    Json(team::feed(&hub, q.since)).into_response()
}

async fn nudge(State(hub): State<SharedHub>, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if let Err(r) = peer_auth(&hub, &method, &uri, &headers) {
        return r;
    }
    team::nudge(&hub);
    Json(json!({ "ok": true })).into_response()
}

/// A repo's parse pack (`repo` = blake3 prefix of the repo id, as in the pack's file name).
async fn parse_pack(
    State(hub): State<SharedHub>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(repo): Path<String>,
) -> Response {
    if let Err(r) = peer_auth(&hub, &method, &uri, &headers) {
        return r;
    }
    if repo.len() != 20 || !repo.bytes().all(|b| b.is_ascii_hexdigit()) {
        return err(StatusCode::BAD_REQUEST, "bad repo");
    }
    let path = crate::sysdetect::gittem_dir().join("cache").join("parse").join(format!("{repo}.pack"));
    match tokio::fs::read(&path).await {
        Ok(b) => Response::builder().header("content-type", "application/octet-stream").body(Body::from(b)).unwrap(),
        Err(_) => err(StatusCode::NOT_FOUND, "no parse cache for that repo"),
    }
}

async fn cas_get(
    State(hub): State<SharedHub>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(hash): Path<String>,
) -> Response {
    if let Err(r) = peer_auth(&hub, &method, &uri, &headers) {
        return r;
    }
    match hub.cache.cas_read_local(&hash).await {
        Some(b) => Response::builder().header("content-type", "application/octet-stream").body(Body::from(b)).unwrap(),
        None => err(StatusCode::NOT_FOUND, "not here"),
    }
}

async fn ac_get(
    State(hub): State<SharedHub>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(key): Path<String>,
) -> Response {
    if let Err(r) = peer_auth(&hub, &method, &uri, &headers) {
        return r;
    }
    match hub.cache.ac_read_local(&key) {
        Some(e) => Json(e).into_response(),
        None => err(StatusCode::NOT_FOUND, "not here"),
    }
}

// ---------- local ----------

pub fn local_router() -> Router<SharedHub> {
    Router::new()
        .route("/team", get(overview))
        .route("/team/invite", post(invite))
        .route("/team/join", post(join))
        .route("/team/peers/{id}", delete(remove_peer).patch(patch_peer))
        .route("/team/settings", post(settings))
        .route("/team/events", post(post_event))
        .route("/team/messages", get(messages))
        .route("/team/read", post(read))
        .route("/team/board", get(board))
        .route("/team/who", get(who))
}

#[derive(Deserialize)]
struct ProjQ {
    project: Option<String>,
    /// Wait up to this many seconds for something new (with `version`).
    wait: Option<u64>,
    version: Option<u64>,
}

fn repo_for(hub: &SharedHub, project: Option<&str>) -> Option<String> {
    // An explicit project scopes to its repo; none means every repo.
    project.and_then(|p| hub.project(Some(p)).ok()).and_then(|p| hub.team.repo_of(&p))
}

async fn long_poll(hub: &SharedHub, version: Option<u64>, wait: Option<u64>) {
    let (Some(v), Some(w)) = (version, wait) else { return };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(w.min(55));
    while hub.team.version.load(std::sync::atomic::Ordering::Relaxed) == v {
        let n = hub.team.notify.notified();
        if tokio::time::timeout_at(deadline, n).await.is_err() {
            break;
        }
    }
}

async fn overview(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Json<Value> {
    long_poll(&hub, q.version, q.wait).await;
    let mut v = team::overview(&hub);
    v["cache"] = hub.cache.stats();
    Json(v)
}

async fn invite(State(hub): State<SharedHub>) -> Response {
    match team::create_invite(&hub) {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::CONFLICT, e),
    }
}

#[derive(Deserialize)]
struct JoinBody {
    invite: String,
}

async fn join(State(hub): State<SharedHub>, Json(b): Json<JoinBody>) -> Response {
    match team::join(&hub, &b.invite).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, e),
    }
}

async fn remove_peer(State(hub): State<SharedHub>, Path(id): Path<String>) -> Json<Value> {
    Json(json!({ "removed": hub.team.remove_peer(&id) }))
}

#[derive(Deserialize)]
struct PeerPatch {
    trust_builds: bool,
}

async fn patch_peer(State(hub): State<SharedHub>, Path(id): Path<String>, Json(b): Json<PeerPatch>) -> Response {
    if hub.team.set_trust(&id, b.trust_builds) {
        Json(json!({ "ok": true })).into_response()
    } else {
        err(StatusCode::NOT_FOUND, "no such teammate")
    }
}

async fn settings(State(hub): State<SharedHub>, Json(b): Json<team::Settings>) -> Json<Value> {
    *hub.team.settings.lock().unwrap() = b;
    hub.team.save_settings();
    Json(json!({ "ok": true }))
}

async fn post_event(State(hub): State<SharedHub>, Json(b): Json<team::Post>) -> Response {
    match team::post(&hub, b) {
        Ok((e, note)) => {
            let mut v = serde_json::to_value(e).unwrap_or_default();
            if let Some(n) = note {
                v["note"] = json!(n);
            }
            Json(v).into_response()
        }
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct MsgQ {
    project: Option<String>,
    reader: Option<String>,
    since: Option<u64>,
    limit: Option<usize>,
    wait: Option<u64>,
    version: Option<u64>,
}

async fn messages(State(hub): State<SharedHub>, Query(q): Query<MsgQ>) -> Json<Value> {
    long_poll(&hub, q.version, q.wait).await;
    let repo = repo_for(&hub, q.project.as_deref());
    let mut v = team::messages(&hub, repo.as_deref(), q.reader.as_deref(), q.since, q.limit.unwrap_or(200).min(1000));
    v["version"] = json!(hub.team.version.load(std::sync::atomic::Ordering::Relaxed));
    Json(v)
}

#[derive(Deserialize)]
struct ReadBody {
    reader: Option<String>,
    /// Every message up to here (a `next` from /team/messages).
    #[serde(default)]
    upto: Option<u64>,
    /// These messages, by id.
    #[serde(default)]
    ids: Vec<String>,
    /// Who acknowledges them: the agent and branch, recorded with the acknowledgement.
    #[serde(default)]
    by: Value,
}

async fn read(State(hub): State<SharedHub>, Json(b): Json<ReadBody>) -> Response {
    if b.upto.is_none() && b.ids.is_empty() {
        return err(StatusCode::BAD_REQUEST, "pass upto or ids");
    }
    let acked = team::ack(&hub, b.reader.as_deref().unwrap_or("me"), b.upto, &b.ids, &b.by);
    let unknown: Vec<&String> = b.ids.iter().filter(|i| !acked.contains(i)).collect();
    Json(json!({ "ok": unknown.is_empty(), "acked": acked, "unknown": unknown })).into_response()
}

async fn board(State(hub): State<SharedHub>, Query(q): Query<ProjQ>) -> Json<Value> {
    long_poll(&hub, q.version, q.wait).await;
    let repo = repo_for(&hub, q.project.as_deref());
    let mut v = team::board_view(&hub, repo.as_deref());
    v["version"] = json!(hub.team.version.load(std::sync::atomic::Ordering::Relaxed));
    Json(v)
}

#[derive(Deserialize)]
struct WhoQ {
    project: Option<String>,
    paths: String,
}

async fn who(State(hub): State<SharedHub>, Query(q): Query<WhoQ>) -> Json<Value> {
    let repo = repo_for(&hub, q.project.as_deref());
    let paths: Vec<String> = q.paths.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    Json(team::who(&hub, repo.as_deref(), &paths))
}

// ---------- cache (local) ----------

pub fn cache_router() -> Router<SharedHub> {
    use axum::routing::put;
    Router::new()
        .route("/cache/stats", get(cache_stats))
        .route("/cache/cas/{hash}", get(cas_local_get).head(cas_local_head).put(cas_local_put))
        .route("/cache/ac/{key}", get(ac_local_get).put(ac_local_put))
        .route("/cache/kv/{*key}", get(kv_get).head(kv_head).put(kv_put))
        .route("/cache/blob", put(blob_put))
        .layer(axum::extract::DefaultBodyLimit::max(2 << 30))
}

async fn cache_stats(State(hub): State<SharedHub>) -> Json<Value> {
    Json(hub.cache.stats())
}

fn octets(b: Vec<u8>) -> Response {
    Response::builder().header("content-type", "application/octet-stream").body(Body::from(b)).unwrap()
}

async fn cas_local_get(State(hub): State<SharedHub>, Path(h): Path<String>) -> Response {
    match super::cache::cas_get(&hub, &h).await {
        Some(b) => octets(b),
        None => err(StatusCode::NOT_FOUND, "not in the cache"),
    }
}

async fn cas_local_head(State(hub): State<SharedHub>, Path(h): Path<String>) -> StatusCode {
    if hub.cache.cas_has_local(&h) { StatusCode::OK } else { StatusCode::NOT_FOUND }
}

async fn cas_local_put(State(hub): State<SharedHub>, Path(h): Path<String>, body: Bytes) -> Response {
    if blake3::hash(&body).to_hex().as_str() != h {
        return err(StatusCode::BAD_REQUEST, "the body's blake3 hash doesn't match");
    }
    match hub.cache.cas_write(&body).await {
        Ok(h) => Json(json!({ "digest": h })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Upload a blob without knowing its hash first.
async fn blob_put(State(hub): State<SharedHub>, body: Bytes) -> Response {
    match hub.cache.cas_write(&body).await {
        Ok(h) => Json(json!({ "digest": h, "size": body.len() })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn ac_local_get(State(hub): State<SharedHub>, Path(k): Path<String>) -> Response {
    match super::cache::ac_get(&hub, &k).await {
        Some(e) => {
            let mut v = serde_json::to_value(&e).unwrap_or_default();
            v["signer_user"] = json!(if e.signer == hub.team.me.id {
                hub.team.me.user.clone()
            } else {
                hub.team.peer(&e.signer).map(|p| p.user).unwrap_or_default()
            });
            v["mine"] = json!(e.signer == hub.team.me.id);
            Json(v).into_response()
        }
        None => err(StatusCode::NOT_FOUND, "not in the cache"),
    }
}

async fn ac_local_put(
    State(hub): State<SharedHub>,
    Path(k): Path<String>,
    Json(mut e): Json<super::cache::AcEntry>,
) -> Response {
    e.key = k;
    match super::cache::ac_put(&hub, e) {
        Ok(e) => Json(e).into_response(),
        Err(x) => err(StatusCode::BAD_REQUEST, x),
    }
}

/// Plain key/value for other tools' remote caches (ccache, sccache WebDAV, Bazel, Gradle).
async fn kv_get(State(hub): State<SharedHub>, Path(key): Path<String>) -> Response {
    let Some(e) = super::cache::ac_get(&hub, &super::cache::kv_key(&key)).await else {
        return err(StatusCode::NOT_FOUND, "miss");
    };
    let Some(o) = e.outputs.first() else { return err(StatusCode::NOT_FOUND, "miss") };
    match super::cache::cas_get(&hub, &o.digest).await {
        Some(b) => octets(b),
        None => err(StatusCode::NOT_FOUND, "miss"),
    }
}

async fn kv_head(State(hub): State<SharedHub>, Path(key): Path<String>) -> StatusCode {
    // HEAD answers from this hub only; a GET also asks teammates.
    let k = super::cache::kv_key(&key);
    match hub.cache.ac_read_local(&k) {
        Some(e) if e.outputs.iter().all(|o| hub.cache.cas_has_local(&o.digest)) => StatusCode::OK,
        _ => StatusCode::NOT_FOUND,
    }
}

async fn kv_put(State(hub): State<SharedHub>, Path(key): Path<String>, body: Bytes) -> Response {
    let digest = match hub.cache.cas_write(&body).await {
        Ok(h) => h,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    };
    let e = super::cache::AcEntry {
        key: super::cache::kv_key(&key),
        outputs: vec![super::cache::Output { path: "value".into(), digest, size: body.len() as u64, exec: false }],
        meta: json!({ "kv": key }),
        at: 0,
        signer: String::new(),
        sig: String::new(),
    };
    match super::cache::ac_put(&hub, e) {
        Ok(_) => StatusCode::CREATED.into_response(),
        Err(x) => err(StatusCode::BAD_REQUEST, x),
    }
}
