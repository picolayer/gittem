//! A repository's extensions: what each is, whether a person trusts it, and calling a tool. The
//! hub runs their processes for the agents and people that use it.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use super::{DiagQuery, err, locate_checkout, no_checkout, request_agent};
use crate::ext::{self, By, Place};
use crate::hub::state::SharedHub;

/// Read or change what is on disk, off the async threads.
async fn on_disk<T: Send + 'static>(
    hub: &SharedHub,
    q: &DiagQuery,
    f: impl FnOnce(&SharedHub, Place) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, Response> {
    let Some((_, root)) = locate_checkout(hub, q.path.as_deref(), q.project.as_deref()) else {
        return Err(no_checkout(hub, q.path.as_deref(), q.project.as_deref()));
    };
    let hub = hub.clone();
    match tokio::task::spawn_blocking(move || f(&hub, Place::of(&root)?)).await {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(e)) => Err(err(StatusCode::CONFLICT, e.to_string())),
        Err(e) => Err(err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
}

pub(super) async fn list(State(hub): State<SharedHub>, Query(q): Query<DiagQuery>) -> Response {
    match on_disk(&hub, &q, |h, p| ext::view(&p, Some(&h.extensions))).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e,
    }
}

#[derive(serde::Deserialize)]
pub(super) struct LogQuery {
    project: Option<String>,
    path: Option<String>,
    extension: Option<String>,
    last: Option<usize>,
}

pub(super) async fn log(State(hub): State<SharedHub>, Query(q): Query<LogQuery>) -> Response {
    let at = DiagQuery { path: q.path, project: q.project, wait: None };
    let (id, last) = (q.extension, q.last.unwrap_or(100).min(1000));
    match on_disk(&hub, &at, move |_, p| Ok(ext::log(&p, id.as_deref(), last))).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => e,
    }
}

#[derive(serde::Deserialize)]
pub(super) struct Trust {
    /// The version the person looked at: another one isn't trusted by mistake.
    hash: String,
}

pub(super) async fn trust(
    State(hub): State<SharedHub>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<DiagQuery>,
    Json(b): Json<Trust>,
) -> Response {
    if let Some(a) = request_agent(&headers) {
        return err(StatusCode::FORBIDDEN, format!("{a} can't trust an extension: a person does"));
    }
    let name = id.clone();
    let place = match on_disk(&hub, &q, move |_, p| ext::trust(&p, &name, &b.hash).map(|()| p)).await {
        Ok(p) => p,
        Err(e) => return e,
    };
    changed(&hub);
    // Started once now, so its tools are known and a broken one shows. Building it can take
    // minutes: the page hears when it's done.
    tokio::spawn(async move {
        let _ = ext::start(&hub.extensions, &place, &id).await;
        let h = hub.clone();
        let _ = tokio::task::spawn_blocking(move || h.hooks.refresh(&h)).await;
        changed(&hub);
    });
    Json(json!({ "ok": true })).into_response()
}

pub(super) async fn untrust(
    State(hub): State<SharedHub>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<DiagQuery>,
) -> Response {
    if let Some(a) = request_agent(&headers) {
        return err(StatusCode::FORBIDDEN, format!("{a} can't change trust in an extension: a person does"));
    }
    match on_disk(&hub, &q, move |_, p| ext::untrust(&p, &id)).await {
        Ok(had) => {
            hub.extensions.tidy();
            changed(&hub);
            Json(json!({ "ok": had })).into_response()
        }
        Err(e) => e,
    }
}

#[derive(serde::Deserialize)]
pub(super) struct Call {
    /// The checkout the call is made from.
    path: String,
    tool: String,
    #[serde(default)]
    args: Value,
}

/// `served: false`: no project of this hub holds the checkout, so the caller runs it itself.
pub(super) async fn call(
    State(hub): State<SharedHub>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<Call>,
) -> Response {
    let by = request_agent(&headers).map_or(By::You, By::Agent);
    let h = hub.clone();
    let place = tokio::task::spawn_blocking(move || {
        locate_checkout(&h, Some(&b.path), None).and_then(|(_, root)| Place::of(&root).ok())
    });
    let Ok(Some(place)) = place.await else { return Json(json!({ "served": false })).into_response() };
    // On a task of its own: a caller that goes away mid-call still leaves a line in the log.
    let h = hub.clone();
    let done = tokio::spawn(async move { ext::call(&h.extensions, &place, &id, &b.tool, b.args, by).await }).await;
    changed(&hub);
    match done {
        Ok(Ok(result)) => Json(json!({ "result": result })).into_response(),
        Ok(Err(e)) => err(StatusCode::BAD_GATEWAY, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Tell the GUI that a call ended, or that trust or a process changed.
pub(in crate::hub) fn changed(hub: &SharedHub) {
    hub.emit("extensions", &json!({}));
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str =
        "id: bookshop.stock\nversion: 0.1.0\ndescription: Stock\nruntime: { command: [python3, main.py] }\n";
    const PROGRAM: &str = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    r = {}
    if m.get("method") == "tools/list":
        r = {"tools": [{"name": "stock", "inputSchema": {"type": "object"}}]}
    elif m.get("method") == "tools/call":
        r = {"content": [{"type": "text", "text": m["params"]["_meta"]["gittem/caller"]}]}
    if "id" in m:
        print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

    #[tokio::test]
    async fn an_agent_calls_what_a_person_trusted() {
        if !crate::sysdetect::on_path("python3") {
            eprintln!("skipped: no python3");
            return;
        }
        let repo = std::env::temp_dir().join(format!("gm-hub-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        let folder = repo.join(".gittem/extensions/bookshop.stock");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("gittem-extension.yaml"), MANIFEST).unwrap();
        std::fs::write(folder.join("main.py"), PROGRAM).unwrap();
        let git =
            std::process::Command::new(crate::sysdetect::git()).arg("-C").arg(&repo).args(["init", "-q"]).status();
        assert!(git.unwrap().success());
        let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
        hub.add_project(&repo.to_string_lossy(), None, true).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/extensions", listener.local_addr().unwrap());
        let app = super::super::router().with_state(hub.clone());
        tokio::spawn(async move { axum::serve(listener, app).await });

        let http = reqwest::Client::new();
        let post = async |path: &str, agent: bool, body: Value| {
            let mut r = http.post(format!("{url}/bookshop.stock/{path}")).json(&body);
            if agent {
                r = r.header("x-gittem-agent", "test");
            }
            let r = r.send().await.unwrap();
            (r.status().as_u16(), r.json::<Value>().await.unwrap())
        };
        let list = async || http.get(&url).send().await.unwrap().json::<Value>().await.unwrap();

        let first = list().await["extensions"][0].clone();
        assert_eq!((&first["state"], &first["runs"], &first["tools"]), (&json!("new"), &Value::Null, &Value::Null));
        let call = json!({ "path": repo, "tool": "stock", "args": { "title": "Dune" } });
        let (status, v) = post("call", true, call.clone()).await;
        assert!(status == 502 && v["error"].as_str().unwrap().contains("nobody has trusted"), "{v}");
        assert_eq!(post("trust", true, json!({ "hash": first["hash"] })).await.0, 403);
        assert_eq!(post("trust", false, json!({ "hash": "another" })).await.0, 409);
        assert_eq!(post("trust", false, json!({ "hash": first["hash"] })).await.0, 200);
        let (status, v) = post("call", true, call).await;
        assert_eq!((status, &v["result"]["content"][0]["text"]), (200, &json!("agent:test")), "{v}");
        let elsewhere = json!({ "path": std::env::temp_dir(), "tool": "stock" });
        assert_eq!(post("call", true, elsewhere).await.1, json!({ "served": false }));

        let now = list().await["extensions"][0].clone();
        assert_eq!((&now["state"], &now["process"]["state"]), (&json!("trusted"), &json!("running")));
        assert_eq!(now["tools"][0]["name"], "stock");
        let log = http.get(format!("{url}/log")).send().await.unwrap().json::<Value>().await.unwrap();
        assert_eq!((&log[0]["who"], &log[0]["args"]), (&json!("agent:test"), &json!(["title"])));
        assert!(!log.to_string().contains("Dune"));

        let gone = http.delete(format!("{url}/bookshop.stock/trust"));
        let agent = gone.try_clone().unwrap().header("x-gittem-agent", "test").send().await.unwrap();
        assert_eq!(agent.status().as_u16(), 403);
        assert!(gone.send().await.unwrap().status().is_success());
        assert_eq!(list().await["extensions"][0]["runs"], Value::Null);
        hub.extensions.shut_down().await;
        let _ = std::fs::remove_dir_all(&repo);
    }
}
