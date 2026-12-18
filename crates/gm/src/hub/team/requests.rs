//! Signed requests between teammates' hubs: sending one with this hub's key, and checking one
//! against the sender's.

use super::{Team, verify};
use crate::sysdetect::now_ms;

const MAX_CLOCK_SKEW_MS: u64 = 5 * 60 * 1000;

fn request_bytes(method: &str, path: &str, ts: u64, body: &[u8]) -> Vec<u8> {
    format!("{method}\n{path}\n{ts}\n{}", blake3::hash(body).to_hex()).into_bytes()
}

/// A request to a teammate's hub, signed with this hub's key.
pub async fn signed(
    t: &Team,
    method: reqwest::Method,
    base: &str,
    path: &str,
    body: Option<Vec<u8>>,
) -> anyhow::Result<reqwest::Response> {
    let ts = now_ms();
    let b = body.unwrap_or_default();
    let sig = t.me.sign(&request_bytes(method.as_str(), path, ts, &b));
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut rq = t
        .http
        .request(method, url)
        .header("x-gittem-id", &t.me.id)
        .header("x-gittem-ts", ts.to_string())
        .header("x-gittem-sig", sig);
    if !b.is_empty() {
        rq = rq.header("content-type", "application/json").body(b);
    }
    let r = rq.send().await?;
    anyhow::ensure!(
        r.status().is_success(),
        "{} {}",
        r.status(),
        r.text().await.unwrap_or_default().chars().take(200).collect::<String>()
    );
    Ok(r)
}

/// Checks a teammate's signed request; returns their id.
pub fn check_signed(
    t: &Team,
    method: &str,
    path_and_query: &str,
    headers: &axum::http::HeaderMap,
    body: &[u8],
    must_be_peer: bool,
) -> Result<String, String> {
    let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let (id, ts, sig) = (h("x-gittem-id"), h("x-gittem-ts"), h("x-gittem-sig"));
    let ts: u64 = ts.parse().map_err(|_| "missing signature".to_string())?;
    if now_ms().abs_diff(ts) > MAX_CLOCK_SKEW_MS {
        return Err("request too old (check the clocks)".into());
    }
    if !verify(&id, &request_bytes(method, path_and_query, ts, body), &sig) {
        return Err("bad signature".into());
    }
    if must_be_peer && !t.is_peer(&id) {
        return Err("not a teammate of this hub".into());
    }
    Ok(id)
}
