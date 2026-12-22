//! Making an app and reading as it, against a GitHub of our own.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};

use super::*;

fn pem() -> String {
    // A key made for this test, which opens nothing.
    format!("-----BEGIN RSA PRIVATE KEY-----\n{}-----END RSA PRIVATE KEY-----\n", include_str!("test-key.txt"))
}

/// Whether the request carries a token signed with the app's key, for app 7.
fn signed(h: &HeaderMap) -> bool {
    let t = h["authorization"].to_str().unwrap().trim_start_matches("Bearer ").to_string();
    let (text, sig) = t.rsplit_once('.').unwrap();
    let claims: Value =
        serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(text.split_once('.').unwrap().1).unwrap()).unwrap();
    let key = signer(&pem()).unwrap();
    let public = ring::signature::UnparsedPublicKey::new(&ring::signature::RSA_PKCS1_2048_8192_SHA256, key.public());
    claims["iss"] == "7" && public.verify(text.as_bytes(), &BASE64_URL_SAFE_NO_PAD.decode(sig).unwrap()).is_ok()
}

type Asked = Arc<Mutex<u32>>;

async fn github() -> (String, Asked) {
    async fn convert(Path(code): Path<String>) -> (StatusCode, axum::Json<Value>) {
        if code != "good" {
            return (StatusCode::NOT_FOUND, axum::Json(json!({ "message": "Not Found" })));
        }
        let app = json!({ "id": 7, "slug": "gittem-acme", "name": "gittem acme", "pem": pem(), "webhook_secret": "w",
            "client_secret": "c", "owner": { "login": "acme" }, "html_url": "https://github.com/apps/gittem-acme" });
        (StatusCode::CREATED, axum::Json(app))
    }
    async fn installation(Path((_, repo)): Path<(String, String)>, h: HeaderMap) -> (StatusCode, axum::Json<Value>) {
        assert!(signed(&h));
        if repo == "shop" {
            (StatusCode::OK, axum::Json(json!({ "id": 42 })))
        } else {
            (StatusCode::NOT_FOUND, axum::Json(json!({})))
        }
    }
    async fn token(State(asked): State<Asked>, Path(id): Path<u64>, h: HeaderMap) -> axum::Json<Value> {
        assert!(signed(&h) && id == 42);
        *asked.lock().unwrap() += 1;
        let ends = crate::cireport::timestamp((crate::sysdetect::now_ms() / 1000) as i64 + 3600);
        axum::Json(json!({ "token": "installation-token", "expires_at": ends }))
    }
    let asked = Asked::default();
    let app = axum::Router::new()
        .route("/app-manifests/{code}/conversions", post(convert))
        .route("/repos/{owner}/{repo}/installation", get(installation))
        .route("/app/installations/{id}/access_tokens", post(token))
        .with_state(asked.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, asked)
}

fn acme(extra: bool) -> Wanted {
    Wanted {
        host: "github.com".into(),
        owner: "acme".into(),
        personal: false,
        origin: "http://127.0.0.1:7420".into(),
        extra,
    }
}

#[tokio::test]
async fn an_app_is_made_once_per_link_and_reads_where_it_is_installed() {
    let (url, asked) = github().await;
    let dir = std::env::temp_dir().join(format!("gm-apps-{}", uuid::Uuid::new_v4()));
    let apps = Apps::new(dir.clone(), Some(url));
    let state = apps.begin(acme(false)).unwrap();
    let (action, manifest) = apps.form(&state).unwrap();
    assert_eq!(action, format!("https://github.com/organizations/acme/settings/apps/new?state={state}"));
    assert_eq!(manifest["redirect_url"], "http://127.0.0.1:7420/github-app/created");
    let grants = manifest["default_permissions"].as_object().unwrap();
    assert!(grants.values().all(|v| v == "read"), "{grants:?}");

    assert!(apps.created("another", "good").await.is_err(), "a state nobody asked for");
    let app = apps.created(&state, "good").await.unwrap();
    assert!(apps.created(&state, "good").await.is_err(), "a link works once");
    assert_eq!((app.id, apps.list().len()), (7, 1));
    let kept = std::fs::read_to_string(dir.join("apps.json")).unwrap();
    assert!(!kept.contains("PRIVATE") && !kept.contains("secret"), "{kept}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(apps.key_file(&app)).unwrap().permissions().mode() & 0o777, 0o600);
    }

    let repo = |name: &str| crate::forge::parse_remote(&format!("https://github.com/acme/{name}")).unwrap();
    for _ in 0..2 {
        let on = apps.on(&repo("shop")).await;
        assert_eq!((on.len(), on[0].1, on[0].2.as_str()), (1, 42, "installation-token"));
    }
    assert_eq!(*asked.lock().unwrap(), 1, "a token is used until it ends");
    assert!(apps.on(&repo("other")).await.is_empty(), "not installed there");

    let e = apps.begin(acme(false)).unwrap_err().to_string();
    assert!(e.contains("already has the app gittem acme") && e.contains("terms"), "{e}");
    let second = apps.begin(acme(true)).unwrap();
    assert_eq!(apps.form(&second).unwrap().1["name"], "gittem acme 2");

    apps.remove(7).unwrap();
    assert!(!apps.key_file(&app).exists() && apps.on(&repo("shop")).await.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn only_accounts_and_addresses_reach_the_form() {
    let apps = Apps::new(std::env::temp_dir().join(format!("gm-apps-{}", uuid::Uuid::new_v4())), None);
    assert!(apps.begin(Wanted { owner: "a/../b".into(), ..acme(false) }).is_err());
    assert!(apps.begin(Wanted { host: "evil.example/x".into(), ..acme(false) }).is_err());
    assert!(apps.begin(Wanted { origin: "javascript:alert(1)".into(), ..acme(false) }).is_err());
    let long = apps.begin(Wanted { owner: "a".repeat(39), personal: true, ..acme(false) }).unwrap();
    let (action, manifest) = apps.form(&long).unwrap();
    assert!(action.starts_with("https://github.com/settings/apps/new?"));
    assert_eq!(manifest["name"].as_str().unwrap().len(), NAME_MOST);
}
