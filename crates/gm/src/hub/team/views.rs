//! Views of the team for the GUI, the API and agents: the overview, messages and what has been
//! read, the board, and who else is on a set of paths.

use std::sync::atomic::Ordering;

use serde_json::{Value, json};

use super::board::{addressed, board, leases, path_matches};
use super::sync::my_presence;
use super::{Team, TeamEvent, write_private};
use crate::hub::state::Hub;
use crate::sysdetect::now_ms;

pub fn overview(hub: &Hub) -> Value {
    let t = &hub.team;
    let now = now_ms();
    let presence = t.presence.lock().unwrap().clone();
    let peers: Vec<Value> = t
        .peers
        .lock()
        .unwrap()
        .iter()
        .map(|p| {
            let online = p.last_seen.is_some_and(|s| now - s < 15_000) && p.last_error.is_none();
            json!({ "id": p.id, "short": &p.id[..8], "user": p.user, "hub_name": p.hub_name, "url": p.url, "online": online, "last_seen": p.last_seen, "error": p.last_error, "trust_builds": p.trust_builds, "introduced_by": p.introduced_by.as_ref().map(|i| t.user_of(i)), "work": presence.get(&p.id).map(|x| x.work.clone()).unwrap_or_default() })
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
    json!({ "id": e.id, "kind": e.kind, "at": e.at, "user": t.user_of(&e.author), "mine": e.author == t.me.id, "from": e.from, "to": e.to, "re": e.re, "title": e.title, "text": e.text, "status": e.status, "paths": e.paths, "repo": e.repo })
}

/// Messages, newest last. `reader`: `me` (the person) or `branch:<name>` (one agent's branch).
pub fn messages(hub: &Hub, repo: Option<&str>, reader: Option<&str>, since: Option<u64>, limit: usize) -> Value {
    let t = &hub.team;
    let branches: Vec<String> =
        reader.and_then(|r| r.strip_prefix("branch:")).map(|b| vec![b.to_string()]).unwrap_or_default();
    let all = t.all_events();
    let msgs: Vec<(usize, &TeamEvent)> = all
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == "msg")
        .filter(|(_, e)| repo.is_none() || e.repo.is_none() || e.repo.as_deref() == repo)
        .filter(|(_, e)| reader.is_none() || addressed(e, &t.me, &branches))
        .collect();
    let read_key = reader.unwrap_or("me").to_string();
    let read_upto = t.read.lock().unwrap().get(&read_key).copied().unwrap_or(0);
    let acked = t.acked.lock().unwrap().get(&read_key).cloned().unwrap_or_default();
    let is_unread = |i: usize, e: &TeamEvent| i as u64 + 1 > read_upto && e.author != t.me.id && !acked.contains(&e.id);
    let unread = msgs.iter().filter(|(i, e)| is_unread(*i, e)).count();
    let after: Vec<&(usize, &TeamEvent)> =
        msgs.iter().filter(|(i, _)| since.is_none_or(|s| *i as u64 + 1 > s)).collect();
    let shown: Vec<Value> = after[after.len().saturating_sub(limit)..]
        .iter()
        .map(|(i, e)| {
            let mut v = event_view(t, e);
            v["n"] = json!(*i as u64 + 1);
            v["unread"] = json!(is_unread(*i, e));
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
        mark_read(hub, reader, u);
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

pub fn mark_read(hub: &Hub, reader: &str, upto: u64) {
    let t = &hub.team;
    {
        let mut r = t.read.lock().unwrap();
        let e = r.entry(reader.to_string()).or_default();
        *e = (*e).max(upto);
        write_private(&t.dir.join("read.json"), &serde_json::to_vec(&*r).unwrap_or_default());
    }
    t.bump();
    hub.emit("team", &json!({ "read": reader }));
}

pub fn board_view(hub: &Hub, repo: Option<&str>) -> Value {
    let t = &hub.team;
    let all = t.all_events();
    let tasks: Vec<Value> = board(&all)
        .into_iter()
        .filter(|x| repo.is_none() || x.repo.is_none() || x.repo.as_deref() == repo)
        .map(|x| {
            let mut v = serde_json::to_value(&x).unwrap_or_default();
            v["by_user"] = json!(t.user_of(&x.by_hub));
            v["mine"] = json!(x.claimed_hub.as_deref() == Some(t.me.id.as_str()));
            v
        })
        .collect();
    let now = now_ms();
    let ls: Vec<Value> = leases(&all, &t.me.id, now)
        .into_iter()
        .filter(|l| repo.is_none() || l.repo.is_none() || l.repo.as_deref() == repo)
        .map(|l| serde_json::to_value(l).unwrap_or_default())
        .collect();
    json!({ "tasks": tasks, "leases": ls })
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
                if w.paths.iter().any(|x| path_matches(path, x) || path_matches(x, path)) {
                    work.push(json!({ "user": t.user_of(id), "branch": w.branch, "pr": w.pr, "agent": w.agent, "active": w.active }));
                }
            }
        }
        let held: Vec<Value> = ls
            .iter()
            .filter(|l| !l.mine && (repo.is_none() || l.repo.is_none() || l.repo.as_deref() == repo))
            .filter(|l| l.paths.iter().any(|p| path_matches(p, path) || path_matches(path, p)))
            .map(|l| json!({ "user": l.by.user, "agent": l.by.agent, "branch": l.by.branch, "note": l.text, "until": l.expires_at, "lease": l.id }))
            .collect();
        if !work.is_empty() || !held.is_empty() {
            out.push(json!({ "path": path, "teammates_changing": work, "leased_by": held }));
        }
    }
    json!({ "paths": out })
}
