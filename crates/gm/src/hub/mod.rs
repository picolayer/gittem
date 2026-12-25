//! `gm hub`: serves the web GUI, the REST/SSE API, and the node WebSocket.

pub mod agents;
mod api;
pub mod cache;
pub mod conflicts;
pub mod context;
pub mod context_quality;
pub mod cov;
pub mod deps;
pub mod design;
pub mod diag;
pub mod edit;
pub mod ext_hooks;
pub mod feedback;
pub mod fresh;
pub mod helpers;
pub mod inbox;
pub mod keys;
pub mod lifecycle;
pub mod lsp;
pub mod memory;
mod outside;
pub mod procs;
pub mod projects;
pub mod similar;
pub mod state;
pub mod team;
mod team_api;
mod usage;
pub mod watch;
mod watch_tree;
pub mod watches;
pub mod worktrees;

use std::net::SocketAddr;
use std::path::PathBuf;

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rust_embed::RustEmbed;

use crate::sysdetect::gittem_dir;
pub use state::{Hub, SharedHub};

#[derive(RustEmbed)]
#[folder = "../../web/dist"]
#[allow_missing = true]
struct Assets;

pub struct HubArgs {
    pub listen: SocketAddr,
    pub repo: Option<PathBuf>,
    pub token: Option<String>,
    pub name: String,
    /// Where teammates' hubs reach this one (only the signed `/team/*` routes are served there).
    pub team_listen: Option<SocketAddr>,
    /// The URL teammates use, when it differs from http://<team_listen>.
    pub team_url: Option<String>,
    /// Where agents on other machines reach `/mcp`, and nothing else.
    pub mcp_listen: Option<SocketAddr>,
}

pub fn load_or_create_token(explicit: Option<String>) -> anyhow::Result<String> {
    if let Some(t) = explicit.or_else(|| std::env::var("GITTEM_TOKEN").ok()) {
        return Ok(t);
    }
    let dir = gittem_dir();
    let path = dir.join("hub.token");
    if let Ok(t) = std::fs::read_to_string(&path) {
        let t = t.trim().to_string();
        if !t.is_empty() {
            return Ok(t);
        }
    }
    let t = format!("gt_{}", uuid::Uuid::new_v4().simple());
    crate::files::write_private(&path, t.as_bytes())?;
    Ok(t)
}

/// `~/.gittem` holds keys, logs and what agents ran: only its owner reads it. A folder named by
/// `GITTEM_HOME` keeps the permissions its owner gave it.
fn close_home_to_others() {
    #[cfg(unix)]
    if std::env::var_os("GITTEM_HOME").is_none_or(|d| d.is_empty()) {
        let dir = gittem_dir();
        let closed = std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)));
        if let Err(e) = closed {
            tracing::warn!("couldn't make {} readable by you only: {e}", dir.display());
        }
    }
}

/// How the start-up lines show the token: in full on a terminal, and not in a log, which others
/// may read and which outlives the session.
fn shown_token(token: &str, terminal: bool) -> String {
    if terminal { token.to_string() } else { "<token>".into() }
}

/// Report the machine the hub runs on, so it shows on the Nodes page without a `gm node`.
fn spawn_own_machine(hub: SharedHub) {
    let run = move || {
        let hello =
            crate::machine::hello(crate::sysdetect::slug(&crate::sysdetect::host_name()), None, None, Vec::new());
        let Some(mut sampler) = crate::machine::Sampler::new() else { return };
        loop {
            let m = sampler.sample();
            hub.own_machine(&hello, m);
            std::thread::sleep(crate::machine::EVERY);
        }
    };
    std::thread::Builder::new().name("gm-machine".into()).spawn(run).ok();
}

pub async fn run(args: HubArgs) -> anyhow::Result<()> {
    close_home_to_others();
    let from_file = args.token.is_none() && std::env::var_os("GITTEM_TOKEN").is_none();
    let token = load_or_create_token(args.token)?;
    let hub = Hub::new(args.name, token.clone(), Some(gittem_dir().join("hub-projects.json")));
    hub.load_projects();
    hub.load_state();
    // `--repo` makes sure that repo is a project, and the default one.
    let repo = match args.repo {
        Some(p) => {
            let abs = if p.is_absolute() { p } else { std::env::current_dir()?.join(p) };
            let proj =
                hub.add_project(&abs.to_string_lossy(), None, true).map_err(|e| anyhow::anyhow!("--repo: {e}"))?;
            hub.set_default_project(&proj.id);
            Some(proj.path.clone())
        }
        None => None,
    };
    // Default project first, so the GUI's first screen is ready soonest.
    let mut order = hub.projects();
    let default = hub.default_project_id();
    order.sort_by_key(|p| Some(&p.id) != default.as_ref());
    hub.spawn_index(order);

    // Teams: advertise where teammates reach us, pull their parse caches before the first index.
    if let Some(u) = args.team_url.clone().or_else(|| args.team_listen.map(|a| format!("http://{a}"))) {
        *hub.team.url.write().unwrap() = Some(u);
    }
    team::spawn(hub.clone());
    cache::pull_parse_packs(&hub, std::time::Duration::from_secs(20)).await;
    let app = served(&hub)
        .merge(api::github::app_pages())
        .merge(crate::mcp::http::router())
        .fallback(static_files)
        .with_state(hub.clone());

    // Read each project's forge (GitHub PRs, runs, issues) in the background, so the page is instant.
    for p in hub.projects.read().unwrap().iter() {
        hub.forge.spawn_refresh(&p.id, &p.path);
    }
    // Watch projects and their worktrees: reindex on change, keep worktree status current.
    let _ = diag::HUB_PORT.set(args.listen.port());
    let _ = hub.keys.api.set(args.listen);
    watch::spawn(hub.clone());
    // Predict conflicts between in-flight work; turn PR, CI, conflict and job changes into events.
    watches::spawn_conflicts(hub.clone());
    watches::spawn(hub.clone());
    memory::spawn(hub.clone());
    helpers::spawn(hub.clone());
    spawn_own_machine(hub.clone());
    crate::disk::spawn_upkeep();
    crate::branches::spawn(hub.clone());
    lifecycle::spawn_upkeep(hub.clone());
    lifecycle::spawn_auto_setup(hub.clone());
    // Resources on demand: end idle leases, and stop what gittem started and no session uses.
    {
        let h = hub.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(30));
            loop {
                every.tick().await;
                let h2 = h.clone();
                if tokio::task::spawn_blocking(move || h2.resources.tick()).await.unwrap_or(false) {
                    h.emit("resources", &serde_json::json!({}));
                }
            }
        });
    }
    api::secrets::watch_approvals(hub.clone());
    inbox::spawn(hub.clone());
    ext_hooks::spawn(hub.clone());
    // Extensions nobody has called for a while, or trusts any more, stop.
    {
        let h = hub.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(std::time::Duration::from_secs(60));
            loop {
                every.tick().await;
                if h.extensions.tidy() {
                    api::extensions::changed(&h);
                }
                let h2 = h.clone();
                let _ = tokio::task::spawn_blocking(move || h2.hooks.refresh(&h2)).await;
            }
        });
    }
    // Services a person had running when the hub last stopped.
    {
        let h = hub.clone();
        tokio::spawn(async move {
            let started = h.procs.restore(&h).await;
            if !started.is_empty() {
                tracing::info!("started again: {}", started.join(", "));
            }
        });
    }
    if let Some(addr) = args.team_listen {
        let peers = team_api::peer_router().with_state(hub.clone());
        let l = tokio::net::TcpListener::bind(addr).await?;
        println!(
            "  team:   teammates reach this hub at {} (signed requests only)",
            hub.team.url.read().unwrap().clone().unwrap_or_default()
        );
        tokio::spawn(async move {
            if let Err(e) = axum::serve(l, peers).await {
                tracing::error!("the team listener stopped; teammates can't reach this hub: {e}");
            }
        });
    }
    if let Some(addr) = args.mcp_listen {
        let l = tokio::net::TcpListener::bind(addr).await?;
        let addr = l.local_addr()?;
        let _ = hub.keys.listen.set(addr);
        println!("  mcp:    agents elsewhere read code at http://{addr}/mcp, with a key from `gm hub key add`");
        let app = crate::mcp::http::router().with_state(hub.clone());
        tokio::spawn(async move {
            if let Err(e) = axum::serve(l, app).await {
                tracing::error!("the MCP listener stopped; agents elsewhere can't reach this hub: {e}");
            }
        });
    }
    let listener = tokio::net::TcpListener::bind(args.listen).await?;
    let addr = listener.local_addr()?;
    let host = if addr.ip().is_unspecified() { "127.0.0.1".to_string() } else { addr.ip().to_string() };
    println!();
    println!("  gittem hub \"{}\" listening on http://{addr}", hub.name);
    if let Some(r) = &repo {
        println!("  repo:   {}", r.display());
    }
    let others = hub.projects().len() - usize::from(repo.is_some());
    if others > 0 {
        println!("  also:   {others} more project(s) from {}", gittem_dir().join("hub-projects.json").display());
    }
    let terminal = std::io::IsTerminal::is_terminal(&std::io::stdout());
    let shown = shown_token(&token, terminal);
    println!("  GUI:    http://{host}:{}/?token={shown}", addr.port());
    println!("  join:   gm node --hub http://{host}:{} --token {shown}", addr.port());
    if !terminal && from_file {
        println!("  token:  in {}", gittem_dir().join("hub.token").display());
    } else if !terminal {
        println!("  token:  the one it was started with (GITTEM_TOKEN or --token)");
    }
    if !addr.ip().is_loopback() {
        println!("  note:   listening beyond localhost; anyone with the token can run jobs on your nodes");
    }
    println!();
    // Child processes the hub started (component previews) stop with it. Not a graceful
    // shutdown: live event streams never finish, so waiting for connections would hang.
    let on_stop = hub.clone();
    tokio::spawn(async move {
        let term = async {
            #[cfg(unix)]
            if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                s.recv().await;
                return;
            }
            std::future::pending::<()>().await
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term => {}
        }
        on_stop.feedback.close();
        on_stop.previews.stop_all().await;
        on_stop.diag.stop_all();
        on_stop.lsp.stop_all();
        on_stop.procs.stop_all();
        // The guard over each process stops it if this takes too long.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(4), on_stop.extensions.shut_down()).await;
        std::process::exit(0);
    });
    axum::serve(listener, app).await?;
    Ok(())
}

/// `/api`, for those with the hub's token.
pub(crate) fn served(hub: &SharedHub) -> Router<SharedHub> {
    let api = api::router()
        .merge(team_api::local_router())
        .merge(team_api::cache_router())
        .layer(middleware::from_fn_with_state(hub.clone(), auth));
    Router::new().nest("/api", api)
}

async fn auth(State(hub): State<SharedHub>, req: Request, next: Next) -> Response {
    match authorized(&req, &hub.token) {
        Ok(()) => {
            hub.usage.asked();
            next.run(req).await
        }
        Err(why) => (StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({ "error": why }))).into_response(),
    }
}

/// Whether a request has the hub's token, in a header. An address ends up in logs, histories and
/// messages, so one with `?token=` opens only a stream: a browser's EventSource and WebSocket
/// can't send a header, and nodes and GUI pages of gm 0.1 connect that way.
fn authorized(req: &Request, token: &str) -> Result<(), &'static str> {
    let bearer = req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok());
    if bearer.and_then(|v| v.strip_prefix("Bearer ")).is_some_and(|t| constant_eq(t, token)) {
        return Ok(());
    }
    let mut query = req.uri().query().unwrap_or("").split('&').filter_map(|kv| kv.split_once('='));
    if !query.any(|(k, v)| k == "token" && constant_eq(v, token)) {
        return Err("missing or invalid token");
    }
    // Without /api where this runs, inside the nested router.
    let path = req.uri().path();
    let path = path.strip_prefix("/api").unwrap_or(path);
    if req.method() == axum::http::Method::GET && matches!(path, "/events" | "/nodes/connect") {
        return Ok(());
    }
    Err(
        "send the token in a header, `Authorization: Bearer <token>`: `?token=` opens only the GUI, /api/events and /api/nodes/connect",
    )
}

fn constant_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

async fn static_files(req: Request) -> Response {
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let (file, name) = match Assets::get(path) {
        Some(f) => (f, path),
        None => match Assets::get("index.html") {
            Some(f) => (f, "index.html"),
            None => {
                return (
                    StatusCode::OK,
                    [(header::CONTENT_TYPE, HeaderValue::from_static("text/html"))],
                    "<h1>gittem hub</h1><p>The web GUI is not built. Run <code>pnpm -C web build</code> and rebuild <code>gm</code>.</p>",
                )
                    .into_response();
            }
        },
    };
    let mime = mime_guess::from_path(name).first_or_octet_stream();
    let cache = if name == "index.html" { "no-cache" } else { "public, max-age=31536000, immutable" };
    let accepts_gzip =
        req.headers().get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("gzip"));
    let compressible = matches!(mime.type_(), mime_guess::mime::TEXT)
        || matches!(mime.subtype().as_str(), "javascript" | "json" | "svg+xml" | "wasm");
    let builder = Response::builder()
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::CACHE_CONTROL, cache)
        .header(header::VARY, "accept-encoding")
        // A page that frames the GUI could have a person press Allow without knowing, and a link
        // out of it has no business with the address, which has the token when first opened.
        .header(header::CONTENT_SECURITY_POLICY, "frame-ancestors 'self'")
        .header(header::X_FRAME_OPTIONS, "SAMEORIGIN")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::REFERRER_POLICY, "no-referrer");
    if accepts_gzip && compressible && file.data.len() > 1024 {
        return builder.header(header::CONTENT_ENCODING, "gzip").body(Body::from(gzipped(name, &file.data))).unwrap();
    }
    builder.body(Body::from(file.data.into_owned())).unwrap()
}

/// Embedded assets never change at runtime, so each is compressed once and kept.
fn gzipped(name: &str, data: &[u8]) -> bytes::Bytes {
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, bytes::Bytes>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(b) = cache.lock().unwrap().get(name) {
        return b.clone();
    }
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(data).expect("in-memory write");
    let out = bytes::Bytes::from(enc.finish().expect("in-memory gzip"));
    cache.lock().unwrap().insert(name.to_string(), out.clone());
    out
}

/// The rules report and whole-tree check run for a project, from the index snapshot's cache
/// (computed by the warm-up after each reindex) when there is one.
pub fn context_quality_inputs(
    p: &projects::Project,
) -> anyhow::Result<(serde_json::Value, Option<std::sync::Arc<serde_json::Value>>)> {
    match p.index() {
        Some(idx) => {
            let rules = idx
                .derived("rules", || {
                    crate::rules::scan_with(&p.path, Some(&idx)).ok().and_then(|r| serde_json::to_value(r).ok())
                })
                .ok_or_else(|| anyhow::anyhow!("rules scan failed"))?;
            let checks = idx.derived("checks:tree", || {
                crate::checks::run(&p.path, crate::checks::Mode::Tree, None)
                    .ok()
                    .and_then(|r| serde_json::to_value(&r).ok())
            });
            Ok(((*rules).clone(), checks))
        }
        None => Ok((serde_json::to_value(crate::rules::scan(&p.path)?)?, None)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_token_in_the_address_opens_only_streams() {
        let ask = |method: &str, uri: &str, header: Option<&str>| {
            let mut r = Request::builder().method(method).uri(uri);
            if let Some(h) = header {
                r = r.header("authorization", h);
            }
            authorized(&r.body(Body::empty()).unwrap(), "hub-token")
        };
        for (method, uri) in [("GET", "/projects"), ("POST", "/jobs"), ("POST", "/events"), ("GET", "/events")] {
            assert_eq!(ask(method, uri, Some("Bearer hub-token")), Ok(()), "{method} {uri}");
            assert!(ask(method, uri, Some("Bearer hub-tokem")).is_err() && ask(method, uri, None).is_err());
        }
        for uri in ["/events?token=hub-token", "/nodes/connect?a=b&token=hub-token"] {
            assert_eq!(ask("GET", uri, None), Ok(()), "{uri}");
            assert!(ask("GET", &uri.replace("hub-token", "other"), None).is_err());
        }
        for (method, path) in [
            ("GET", "/projects"),
            ("POST", "/jobs"),
            ("POST", "/events"),
            ("GET", "/events/"),
            ("GET", "/code/file"),
            ("DELETE", "/nodes/connect"),
            ("POST", "/secrets/approvals/1"),
        ] {
            let why = ask(method, &format!("{path}?token=hub-token"), None).unwrap_err();
            assert!(why.contains("Authorization: Bearer"), "{method} {path}: {why}");
        }
    }

    #[tokio::test]
    async fn another_site_cant_frame_the_gui() {
        for path in ["/", "/secrets", "/favicon.svg"] {
            let r = static_files(Request::get(path).body(Body::empty()).unwrap()).await;
            let h = |n: &str| r.headers().get(n).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
            assert_eq!(h("content-security-policy"), "frame-ancestors 'self'", "{path}");
            assert_eq!((h("x-frame-options"), h("referrer-policy")), ("SAMEORIGIN".into(), "no-referrer".into()));
        }
    }
}
