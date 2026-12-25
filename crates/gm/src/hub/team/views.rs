//! Views of the team for the GUI, the API and agents: the overview, messages and what has been
//! read, the board, and who else is on a set of paths.

use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::WorkItem;
use super::board::{addressed, board, leases, path_matches};
use super::sync::my_presence;
use super::{Peer, Team, TeamEvent, write_private};
use crate::hub::state::Hub;
use crate::sysdetect::now_ms;

pub fn overview(hub: &Hub) -> Value {
    let t = &hub.team;
    let now = now_ms();
    let presence = t.presence.lock().unwrap().clone();
    // A copy: naming who introduced a peer takes the same lock again.
    let known = t.peers.lock().unwrap().clone();
    let peers: Vec<Value> = known
        .iter()
        .map(|p| {
            let online = p.last_seen.is_some_and(|s| now - s < 15_000) && p.last_error.is_none();
            json!({ "id": p.id, "short": &p.id[..8], "user": p.user, "hub_name": p.hub_name, "url": p.url, "kind": kind_of(p), "online": online, "last_seen": p.last_seen, "error": p.last_error, "trust_builds": p.trust_builds, "introduced_by": p.introduced_by.as_ref().map(|i| t.user_of(i)), "work": presence.get(&p.id).map(|x| x.work.clone()).unwrap_or_default() })
        })
        .collect();
    let me = my_presence(hub);
    json!({
        "me": { "id": t.me.id, "short": t.me.short(), "user": t.me.user, "hub_name": hub.name, "url": t.url.read().unwrap().clone(), "work": me.work },
        "peers": peers,
        "settings": *t.settings.lock().unwrap(),
        "version": t.version.load(Ordering::Relaxed),
    })
}

fn event_view(t: &Team, e: &TeamEvent) -> Value {
    json!({ "id": e.id, "kind": e.kind, "at": e.at, "user": t.user_of(&e.author), "mine": e.author == t.me.id, "from": e.from, "to": e.to, "re": e.re, "title": e.title, "text": e.text, "status": e.status, "paths": e.paths, "repo": e.repo, "source": source(t, &e.author) })
}

/// Where an author's events come from. `kind`: `team` (a teammate's hub on another machine),
/// `local` (a hub on this machine: a test or a demo, not a colleague), `demo` (a hub that says
/// it is a demo), `me`, or `unknown` (not a teammate this hub knows). `hub`: its team URL.
pub fn source(t: &Team, author: &str) -> Value {
    if author == t.me.id {
        return json!({ "kind": "me" });
    }
    match t.peer(author) {
        Some(p) => json!({ "kind": kind_of(&p), "hub": p.url, "hub_name": p.hub_name }),
        None => json!({ "kind": "unknown" }),
    }
}

fn kind_of(p: &Peer) -> &'static str {
    if p.demo {
        "demo"
    } else if on_this_machine(&p.url) {
        "local"
    } else {
        "team"
    }
}

/// Whether a URL's host is this machine: loopback, `localhost`, or one of its own addresses.
pub fn on_this_machine(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host_port.strip_prefix('[') {
        Some(h) => h.split(']').next().unwrap_or(""),
        None => host_port.rsplit_once(':').map_or(host_port, |(h, _)| h),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    // Binding works only to an address this machine has.
    host.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified() || std::net::UdpSocket::bind((ip, 0)).is_ok())
}

/// Whether an event belongs in a view of `repo`. An event names the repository it is about; one
/// that names none shows under every project only when it comes from the person or a teammate
/// elsewhere, so a demo or a test hub's made-up work never shows as a real project's.
fn in_view(t: &Team, repo: Option<&str>, of: Option<&str>, author: &str) -> bool {
    match (repo, of) {
        (None, _) => true,
        (Some(r), Some(x)) => r == x,
        (Some(_), None) => author == t.me.id || t.peer(author).is_some_and(|p| kind_of(&p) == "team"),
    }
}

/// Messages, newest last. `reader`: `me` (the person) or `branch:<name>` (one agent's branch).
pub fn messages(hub: &Hub, repo: Option<&str>, reader: Option<&str>, since: Option<u64>, limit: usize) -> Value {
    let t = &hub.team;
    let branches: Vec<String> =
        reader.and_then(|r| r.strip_prefix("branch:")).map(|b| vec![b.to_string()]).unwrap_or_default();
    let all = t.all_events();
    let numbers = t.numbers(&all);
    let msgs: Vec<(u64, &TeamEvent)> = numbers
        .iter()
        .copied()
        .zip(&all)
        .filter(|(_, e)| e.kind == "msg")
        .filter(|(_, e)| in_view(t, repo, e.repo.as_deref(), &e.author))
        .filter(|(_, e)| reader.is_none() || addressed(e, &t.me, &branches))
        .collect();
    let read_key = reader.unwrap_or("me").to_string();
    let read = t.read.lock().unwrap().get(&read_key).cloned().unwrap_or_default();
    let acked = t.acked.lock().unwrap().get(&read_key).cloned().unwrap_or_default();
    let is_unread = |e: &TeamEvent| {
        // The person has seen what this hub wrote; an agent it was sent to may not have.
        let own = e.author == t.me.id && branches.is_empty();
        read.get(&e.author).is_none_or(|seq| e.seq > *seq) && !own && !acked.contains(&e.id)
    };
    let unread = msgs.iter().filter(|(_, e)| is_unread(e)).count();
    let after: Vec<&(u64, &TeamEvent)> = msgs.iter().filter(|(n, _)| since.is_none_or(|s| *n > s)).collect();
    let shown: Vec<Value> = after[after.len().saturating_sub(limit)..]
        .iter()
        .map(|(n, e)| {
            let mut v = event_view(t, e);
            v["n"] = json!(n);
            v["unread"] = json!(is_unread(e));
            v
        })
        .collect();
    json!({ "messages": shown, "unread": unread, "next": all.len(), "reader": read_key })
}

/// Acknowledge messages for a reader: every one up to `upto` (a `next` from `messages`), and
/// these ids. Each acknowledgement is recorded with who made it (`by`: the agent and branch).
/// Returns those of `ids` that are messages.
pub fn ack(hub: &Hub, reader: &str, upto: Option<u64>, ids: &[String], by: &Value) -> Vec<String> {
    let t = &hub.team;
    let known: Vec<String> = {
        let all = t.all_events();
        ids.iter().filter(|id| all.iter().any(|e| e.kind == "msg" && &e.id == *id)).cloned().collect()
    };
    if let Some(u) = upto {
        mark_read(t, reader, u);
    }
    if !known.is_empty() {
        t.acked.lock().unwrap().entry(reader.to_string()).or_default().extend(known.iter().cloned());
    }
    if upto.is_some() || !known.is_empty() {
        use std::io::Write;
        let line = json!({ "at": now_ms(), "reader": reader, "upto": upto, "ids": known, "by": by });
        let path = t.dir.join("acks.jsonl");
        let wrote = std::fs::create_dir_all(&t.dir).and_then(|()| {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
            writeln!(f, "{line}")
        });
        if let Err(e) = wrote {
            tracing::warn!("couldn't record an acknowledgement in {}: {e}", path.display());
        }
        t.bump();
        hub.emit("team", &json!({ "read": reader }));
    }
    known
}

/// Every event numbered up to `upto` is read, for this reader.
fn mark_read(t: &Team, reader: &str, upto: u64) {
    let all = t.all_events();
    let numbers = t.numbers(&all);
    let mut r = t.read.lock().unwrap();
    let read = r.entry(reader.to_string()).or_default();
    for e in numbers.iter().zip(&all).filter(|(n, _)| **n <= upto).map(|(_, e)| e) {
        let seq = read.entry(e.author.clone()).or_default();
        *seq = (*seq).max(e.seq);
    }
    write_private(&t.dir.join("read.json"), &serde_json::to_vec(&*r).unwrap_or_default());
}

pub fn board_view(hub: &Hub, repo: Option<&str>) -> Value {
    let t = &hub.team;
    let all = t.all_events();
    let tasks: Vec<Value> = board(&all)
        .into_iter()
        .filter(|x| in_view(t, repo, x.repo.as_deref(), &x.by_hub))
        .map(|x| {
            let mut v = serde_json::to_value(&x).unwrap_or_default();
            v["by_user"] = json!(t.user_of(&x.by_hub));
            v["source"] = source(t, &x.by_hub);
            v["mine"] = json!(x.claimed_hub.as_deref() == Some(t.me.id.as_str()));
            v
        })
        .collect();
    let now = now_ms();
    let ls: Vec<Value> = leases(&all, &t.me.id, now)
        .into_iter()
        .filter(|l| in_view(t, repo, l.repo.as_deref(), &l.hub))
        .map(|l| {
            let mut v = serde_json::to_value(&l).unwrap_or_default();
            v["source"] = source(t, &l.hub);
            v
        })
        .collect();
    json!({ "tasks": tasks, "leases": ls })
}

/// Work a teammate left alone this long, without a pull request, isn't worth telling an agent about.
const STALE_MS: u64 = 7 * 24 * 3600 * 1000;

/// Teammates' work in flight on `path`, for an agent about to change it or that just did: who, and what they do.
pub fn changing(hub: &Hub, repo: &str, path: &str) -> Vec<(String, WorkItem)> {
    let t = &hub.team;
    let presence = t.presence.lock().unwrap();
    let mut out: Vec<(String, WorkItem)> = presence
        .iter()
        .flat_map(|(id, p)| p.work.iter().map(move |w| (id, w)))
        .filter(|(_, w)| w.repo == repo && on_path(w, path) && is_current(w, now_ms()))
        .map(|(id, w)| (t.user_of(id), w.clone()))
        .collect();
    out.sort_by(|a, b| (&a.0, &a.1.branch).cmp(&(&b.0, &b.1.branch)));
    out
}

/// Teammates' current work on a repository: (who, what).
pub fn in_flight(hub: &Hub, repo: &str) -> Vec<(String, WorkItem)> {
    let t = &hub.team;
    let presence = t.presence.lock().unwrap();
    let work = presence.iter().flat_map(|(id, p)| p.work.iter().map(move |w| (id, w)));
    let now = now_ms();
    work.filter(|(_, w)| w.repo == repo && is_current(w, now)).map(|(id, w)| (t.user_of(id), w.clone())).collect()
}

fn on_path(w: &WorkItem, path: &str) -> bool {
    w.paths.iter().any(|x| path_matches(path, x) || path_matches(x, path))
}

pub(super) fn is_current(w: &WorkItem, now: u64) -> bool {
    w.active || w.pr.is_some() || w.last_activity.is_some_and(|at| now.saturating_sub(at) < STALE_MS)
}

/// Who else is on these paths: teammates' in-flight work that changes them, and leases on them.
pub fn who(hub: &Hub, repo: Option<&str>, paths: &[String]) -> Value {
    let t = &hub.team;
    let presence = t.presence.lock().unwrap().clone();
    let now = now_ms();
    let all = t.all_events();
    let ls = leases(&all, &t.me.id, now);
    let mut out = Vec::new();
    for path in paths {
        let mut work = Vec::new();
        for (id, pr) in &presence {
            for w in &pr.work {
                if repo.is_some_and(|r| r != w.repo) {
                    continue;
                }
                if on_path(w, path) {
                    work.push(json!({ "user": t.user_of(id), "branch": w.branch, "pr": w.pr, "agent": w.agent, "active": w.active }));
                }
            }
        }
        let held: Vec<Value> = ls
            .iter()
            .filter(|l| !l.mine && in_view(t, repo, l.repo.as_deref(), &l.hub))
            .filter(|l| l.paths.iter().any(|p| path_matches(p, path) || path_matches(path, p)))
            .map(|l| json!({ "user": l.by.user, "agent": l.by.agent, "branch": l.by.branch, "note": l.text, "until": l.expires_at, "lease": l.id }))
            .collect();
        if !work.is_empty() || !held.is_empty() {
            out.push(json!({ "path": path, "teammates_changing": work, "leased_by": held }));
        }
    }
    json!({ "paths": out })
}
