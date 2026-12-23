//! The client against a GitHub of our own: what it asks again, and as whom.

use std::sync::Mutex;

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

use super::*;

type Calls = Arc<Mutex<Vec<String>>>;

/// A GitHub: `/same` has an ETag, `/gone` isn't there for apps, and `app1` has no requests left.
async fn github() -> (String, Calls) {
    async fn answer(State(calls): State<Calls>, rq: Request) -> Response {
        let h = |k: &str| rq.headers().get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        let who = h("authorization").trim_start_matches("Bearer ").to_string();
        let path = rq.uri().path().trim_start_matches("/repos/o/r").to_string();
        calls
            .lock()
            .unwrap()
            .push(format!("{who} {path}{}", if h("if-none-match").is_empty() { "" } else { " if changed" }));
        let reset = (now_ms() / 1000 + 600).to_string();
        let left = if who == "app1" { "0" } else { "4000" };
        let limits = [("x-ratelimit-limit", "5000"), ("x-ratelimit-remaining", left), ("x-ratelimit-reset", &reset)];
        if who == "app1" {
            let body = axum::Json(json!({ "message": "API rate limit exceeded for installation ID 1." }));
            return (StatusCode::FORBIDDEN, limits, body).into_response();
        }
        if path == "/gone" && who.starts_with("app") {
            return (StatusCode::NOT_FOUND, limits, axum::Json(json!({ "message": "Not Found" }))).into_response();
        }
        if h("if-none-match") == "\"v1\"" {
            return (StatusCode::NOT_MODIFIED, limits).into_response();
        }
        (limits, [("etag", "\"v1\"")], axum::Json(json!({ "who": who }))).into_response()
    }
    let calls = Calls::default();
    let app = axum::Router::new().fallback(answer).with_state(calls.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, calls)
}

#[tokio::test]
async fn an_unchanged_answer_is_not_read_again() {
    let (url, calls) = github().await;
    let g = GitHub::test(&url, &[("me", Kind::Person)], Need::Now);
    let first = g.get("/same").await.unwrap();
    assert_eq!(g.get("/same").await.unwrap(), first);
    g.get_fixed("/run", 1).await.unwrap();
    g.get_fixed("/run", 1).await.unwrap();
    g.get_fixed("/run", 2).await.unwrap();
    assert_eq!(*calls.lock().unwrap(), ["me /same", "me /same if changed", "me /run", "me /run"]);
    let u = &g.0.meter.usage(now_ms())[0];
    assert_eq!((u.requests, u.unchanged, u.from_cache), (4, 1, 1));
    assert_eq!(u.limits["core"].remaining, 4000);
}

#[tokio::test]
async fn a_used_up_app_passes_to_the_next_and_never_to_the_person() {
    let (url, calls) = github().await;
    let two = GitHub::test(&url, &[("app1", Kind::App), ("app2", Kind::App), ("me", Kind::Person)], Need::Now);
    assert_eq!(two.get("/x").await.unwrap()["who"], "app2");
    assert_eq!(two.get("/y").await.unwrap()["who"], "app2");
    assert_eq!(*calls.lock().unwrap(), ["app1 /x", "app2 /x", "app2 /y"], "app1 isn't asked until its reset");
    let one = GitHub::test(&url, &[("app1", Kind::App), ("me", Kind::Person)], Need::Now);
    let e = one.get("/x").await.unwrap_err();
    assert_eq!(e, "GitHub's request limit is reached; gittem asks again in 10 min");
    assert!(one.whole().is_err() && two.whole().is_ok(), "a report made with it isn't whole");
}

#[tokio::test]
async fn the_person_reads_what_an_app_cannot_see() {
    let (url, _) = github().await;
    let g = GitHub::test(&url, &[("app2", Kind::App), ("me", Kind::Person)], Need::Now);
    assert_eq!(g.get("/gone").await.unwrap()["who"], "me");
    let g = GitHub::test(&url, &[("app2", Kind::App)], Need::Now);
    assert_eq!(g.get("/gone").await.unwrap_err(), "GitHub: Not Found");
}

#[test]
fn a_missing_pull_request_is_not_a_repository_an_app_cannot_see() {
    let error =
        |kind: &str, path: Value| json!({ "errors": [{ "type": kind, "path": path, "message": kind }], "data": {} });
    assert_eq!(denied(&error("NOT_FOUND", json!(["repository"]))), Some("NOT_FOUND"));
    assert_eq!(denied(&error("NOT_FOUND", json!(["repository", "p7"]))), None);
    assert_eq!(denied(&error("FORBIDDEN", json!(["repository", "projectsV2"]))), Some("FORBIDDEN"));
    assert_eq!(denied(&json!({ "data": {} })), None);
}

#[test]
fn keeps_what_is_read_and_drops_the_links() {
    let mut v = json!({ "workflow_runs": [{
        "id": 7, "html_url": "h", "jobs_url": "x", "node_id": "n", "head_commit": { "message": "m" },
        "head_repository": { "full_name": "o/r", "keys_url": "x", "owner": { "login": "o" }, "description": "d" },
        "pull_requests": [{ "number": 3, "url": "u", "head": { "sha": "s", "repo": { "id": 1, "url": "u" } } }],
    }] });
    super::slim(&mut v);
    assert_eq!(
        v,
        json!({ "workflow_runs": [{
            "id": 7, "html_url": "h", "head_commit": { "message": "m" },
            "head_repository": { "full_name": "o/r" },
            "pull_requests": [{ "number": 3, "url": "u", "head": { "sha": "s", "repo": { "id": 1 } } }],
        }] })
    );
}
