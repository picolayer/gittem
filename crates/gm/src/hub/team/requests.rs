//! Signed requests between teammates' hubs: sending one with this hub's key, and checking one
//! against the sender's.

use super::{Team, verify};
use crate::sysdetect::now_ms;

const MAX_CLOCK_SKEW_MS: u64 = 5 * 60 * 1000;

/// What a request's signature covers: also whom it is for, so it can't be sent on to another hub,
/// and a nonce, so it is answered once.
fn request_bytes(to: &str, method: &str, path: &str, ts: u64, nonce: &str, body: &[u8]) -> Vec<u8> {
    format!("{to}\n{method}\n{path}\n{ts}\n{nonce}\n{}", blake3::hash(body).to_hex()).into_bytes()
}

/// A request to the teammate's hub `to` (its id) at `base`, signed with this hub's key.
pub async fn signed(
    t: &Team,
    method: reqwest::Method,
    to: &str,
    base: &str,
    path: &str,
    body: Option<Vec<u8>>,
) -> anyhow::Result<reqwest::Response> {
    let ts = now_ms();
    let nonce = uuid::Uuid::new_v4().simple().to_string();
    let b = body.unwrap_or_default();
    let sig = t.me.sign(&request_bytes(to, method.as_str(), path, ts, &nonce, &b));
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut rq = t
        .http
        .request(method, url)
        .header("x-gittem-id", &t.me.id)
        .header("x-gittem-ts", ts.to_string())
        .header("x-gittem-nonce", nonce)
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
    let (id, ts, nonce, sig) = (h("x-gittem-id"), h("x-gittem-ts"), h("x-gittem-nonce"), h("x-gittem-sig"));
    let ts: u64 = ts.parse().map_err(|_| "missing signature".to_string())?;
    if now_ms().abs_diff(ts) > MAX_CLOCK_SKEW_MS {
        return Err("request too old (check the clocks)".into());
    }
    if nonce.is_empty() {
        return Err("sent by an earlier gittem: teammates' hubs need the same version, so update it".into());
    }
    if !verify(&id, &request_bytes(&t.me.id, method, path_and_query, ts, &nonce, body), &sig) {
        return Err("bad signature".into());
    }
    // Pairing and hello come from hubs not known yet: an invite works once, and a hello again
    // changes nothing.
    if must_be_peer {
        if !t.is_peer(&id) {
            return Err("not a teammate of this hub".into());
        }
        let mut answered = t.answered.lock().unwrap();
        let oldest = now_ms().saturating_sub(MAX_CLOCK_SKEW_MS);
        answered.retain(|_, at| *at >= oldest);
        if answered.insert((id.clone(), nonce), ts).is_some() {
            return Err("this request was answered before".into());
        }
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::team::Identity;

    #[test]
    fn a_request_is_for_one_hub_and_answered_once() {
        let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
        let (t, ann) = (&hub.team, Identity::for_test(41));
        let send = |to: &str, ts: u64, nonce: &str| {
            let mut h = axum::http::HeaderMap::new();
            let sig = ann.sign(&request_bytes(to, "GET", "/team/feed", ts, nonce, b""));
            let all =
                [("x-gittem-id", ann.id.clone()), ("x-gittem-ts", ts.to_string()), ("x-gittem-nonce", nonce.into())];
            for (k, v) in all.into_iter().chain([("x-gittem-sig", sig)]) {
                h.insert(k, v.parse().unwrap());
            }
            check_signed(t, "GET", "/team/feed", &h, b"", true)
        };
        let me = t.me.id.clone();
        assert!(send(&me, now_ms(), "n0").unwrap_err().contains("not a teammate"));
        t.peers.lock().unwrap().push(crate::hub::team::tests::peer(&ann.id, "ann", None));
        let ts = now_ms();
        assert_eq!(send(&me, ts, "n1").unwrap(), ann.id);
        assert!(send(&me, ts, "n1").unwrap_err().contains("answered before"));
        assert!(send(&me, ts, "n2").is_ok());
        assert_eq!(send(&"c".repeat(64), ts, "n3").unwrap_err(), "bad signature", "it was for another hub");
        assert!(send(&me, ts - 2 * MAX_CLOCK_SKEW_MS, "n4").unwrap_err().contains("too old"));
        assert!(send(&me, ts, "").unwrap_err().contains("earlier gittem"));
    }
}
