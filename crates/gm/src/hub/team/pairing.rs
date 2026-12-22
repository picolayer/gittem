//! Invites and pairing: making an invite, redeeming one with the inviter's hub, and the
//! introductions that bring a new member to the rest of the team.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Invite, Peer, signed, verify};
use crate::hub::state::{Hub, SharedHub};
use crate::sysdetect::now_ms;
use crate::text::hex;

/// `gittem-invite:<url>#<code>.<inviter id>`
pub fn create_invite(hub: &Hub) -> Result<Value, String> {
    let t = &hub.team;
    let url = t.url.read().unwrap().clone().ok_or("This hub has no team address. Start it with --team-listen <ip:port> (and --team-url if teammates reach it by another name).")?;
    let mut raw = [0u8; 12];
    getrandom::fill(&mut raw).map_err(|e| e.to_string())?;
    let code = hex(&raw);
    let expires_at = now_ms() + 24 * 3600 * 1000;
    {
        let mut inv = t.invites.lock().unwrap();
        inv.retain(|i| i.expires_at > now_ms());
        inv.push(Invite { code: code.clone(), created_at: now_ms(), expires_at });
    }
    Ok(json!({ "invite": format!("gittem-invite:{url}#{code}.{}", t.me.id), "expires_at": expires_at, "url": url }))
}

fn parse_invite(s: &str) -> Option<(String, String, String)> {
    let rest = s.trim().strip_prefix("gittem-invite:")?;
    let (url, tail) = rest.rsplit_once('#')?;
    let (code, id) = tail.split_once('.')?;
    Some((url.to_string(), code.to_string(), id.to_string()))
}

#[derive(Serialize, Deserialize)]
pub struct PairReq {
    pub code: String,
    pub id: String,
    pub user: String,
    pub hub_name: String,
    pub url: String,
    /// The joiner is a demo hub.
    #[serde(default)]
    pub demo: bool,
}

/// The inviter's answer, signed so the joiner knows it came from the key in the invite.
#[derive(Serialize, Deserialize)]
pub struct PairResp {
    pub id: String,
    pub user: String,
    pub hub_name: String,
    pub url: String,
    /// Inviter's signature over `introduce:<joiner id>`, shown to the rest of the team.
    pub intro: String,
    pub team: Vec<Peer>,
    #[serde(default)]
    pub sig: String,
    /// The inviter is a demo hub.
    #[serde(default)]
    pub demo: bool,
}

fn pair_resp_bytes(r: &PairResp) -> Vec<u8> {
    let v = json!({ "id": r.id, "user": r.user, "hub_name": r.hub_name, "url": r.url, "intro": r.intro, "team": r.team.iter().map(|p| json!([p.id, p.user, p.hub_name, p.url])).collect::<Vec<_>>() });
    serde_json::to_vec(&v).unwrap_or_default()
}

/// Joiner: redeem an invite with the inviter's hub, then say hello to the rest of the team.
pub async fn join(hub: &SharedHub, invite: &str) -> Result<Value, String> {
    let t = &hub.team;
    let (url, code, inviter) =
        parse_invite(invite).ok_or("That isn't a gittem invite (it starts with gittem-invite:).")?;
    let my_url = t.url.read().unwrap().clone().unwrap_or_default();
    let req = PairReq {
        code,
        id: t.me.id.clone(),
        user: t.me.user.clone(),
        hub_name: hub.name.clone(),
        url: my_url,
        demo: t.demo,
    };
    let body = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
    let r = signed(t, reqwest::Method::POST, &inviter, &url, "/team/pair", Some(body))
        .await
        .map_err(|e| format!("Couldn't reach {url}: {e}"))?;
    let resp: PairResp = r.json().await.map_err(|e| e.to_string())?;
    if resp.id != inviter || !verify(&inviter, &pair_resp_bytes(&resp), &resp.sig) {
        return Err("The hub that answered isn't the one that made the invite.".into());
    }
    t.forget_removal(&resp.id);
    t.add_peer(Peer {
        id: resp.id.clone(),
        user: resp.user.clone(),
        hub_name: resp.hub_name.clone(),
        url: url.clone(),
        added_at: now_ms(),
        trust_builds: false,
        introduced_by: None,
        last_seen: Some(now_ms()),
        last_error: None,
        demo: resp.demo,
    });
    let mut introduced = 0;
    // Someone removed here stays removed, whoever's team they are in.
    for p in resp.team.into_iter().filter(|p| p.id != t.me.id && t.removed_at(&p.id).is_none()) {
        let hello = json!({ "id": t.me.id, "user": t.me.user, "hub_name": hub.name, "url": t.url.read().unwrap().clone().unwrap_or_default(), "introduced_by": inviter, "intro": resp.intro, "demo": t.demo });
        match signed(
            t,
            reqwest::Method::POST,
            &p.id,
            &p.url,
            "/team/hello",
            Some(serde_json::to_vec(&hello).unwrap_or_default()),
        )
        .await
        {
            Ok(_) => introduced += 1,
            Err(e) => tracing::warn!("team: hello to {} failed: {e}", p.user),
        }
        t.add_peer(Peer {
            introduced_by: Some(inviter.clone()),
            added_at: now_ms(),
            trust_builds: false,
            last_seen: None,
            last_error: None,
            ..p
        });
    }
    Ok(json!({ "joined": resp.user, "hub": resp.hub_name, "introduced_to": introduced }))
}

/// Inviter: a joiner redeemed a code.
pub fn accept_pair(hub: &Hub, signer: &str, req: PairReq) -> Result<PairResp, String> {
    let t = &hub.team;
    if signer != req.id {
        return Err("the pairing request is signed by another key".into());
    }
    {
        let mut inv = t.invites.lock().unwrap();
        let now = now_ms();
        let Some(i) = inv.iter().position(|i| i.code == req.code && i.expires_at > now) else {
            return Err("invite not found or expired".into());
        };
        // An invite they were sent before they were removed doesn't bring them back.
        if t.removed_at(signer).is_some_and(|at| inv[i].created_at <= at) {
            return Err("this hub removed you since that invite was made: ask for a new one".into());
        }
        inv.remove(i);
    }
    t.forget_removal(signer);
    let team = t.peers.lock().unwrap().clone();
    t.add_peer(Peer {
        id: req.id.clone(),
        user: req.user,
        hub_name: req.hub_name,
        url: req.url,
        added_at: now_ms(),
        trust_builds: false,
        introduced_by: None,
        last_seen: Some(now_ms()),
        last_error: None,
        demo: req.demo,
    });
    let mut resp = PairResp {
        id: t.me.id.clone(),
        user: t.me.user.clone(),
        hub_name: hub.name.clone(),
        url: t.url.read().unwrap().clone().unwrap_or_default(),
        intro: t.me.sign(format!("introduce:{}", req.id).as_bytes()),
        team,
        sig: String::new(),
        demo: t.demo,
    };
    resp.sig = t.me.sign(&pair_resp_bytes(&resp));
    Ok(resp)
}

/// A teammate's teammate says hello with an introduction from someone we trust.
pub fn accept_hello(hub: &Hub, signer: &str, v: &Value) -> Result<(), String> {
    let t = &hub.team;
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    if s("id") != signer {
        return Err("hello signed by another key".into());
    }
    // An introduction has no date, so one from before the removal would still be valid.
    if t.removed_at(signer).is_some() {
        return Err("this hub removed you: ask its owner for an invite".into());
    }
    let by = s("introduced_by");
    if !t.is_peer(&by) || !verify(&by, format!("introduce:{signer}").as_bytes(), &s("intro")) {
        return Err("no valid introduction from a teammate".into());
    }
    t.add_peer(Peer {
        id: signer.to_string(),
        user: s("user"),
        hub_name: s("hub_name"),
        url: s("url"),
        added_at: now_ms(),
        trust_builds: false,
        introduced_by: Some(by),
        last_seen: Some(now_ms()),
        last_error: None,
        demo: v["demo"].as_bool().unwrap_or(false),
    });
    Ok(())
}
