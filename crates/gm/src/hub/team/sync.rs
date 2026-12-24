//! Presence and sync: what this hub is working on, the feed teammates pull, and the loop that
//! pulls theirs and wakes the agents their events are for.

use std::collections::HashSet;

use serde_json::{Value, json};

use super::board::{addressed, board, local_to};
use super::{Peer, Presence, TeamEvent, WorkItem, signed};
use crate::hub::projects::Project;
use crate::hub::state::{Hub, SharedHub};
use crate::sysdetect::now_ms;

const PULL_EVERY_MS: u64 = 3000;

pub fn my_presence(hub: &Hub) -> Presence {
    let t = &hub.team;
    let share_paths = t.settings.lock().unwrap().share_paths;
    let private: HashSet<String> = t.settings.lock().unwrap().private_repos.iter().cloned().collect();
    let mut work = Vec::new();
    for p in hub.projects() {
        let Some(repo) = t.repo_of(&p) else { continue };
        if private.contains(&repo) {
            continue;
        }
        let wts = hub.worktrees.lock().unwrap().get(&p.id).cloned().unwrap_or_default();
        for w in wts {
            // Work in flight: something changed or committed ahead of the base.
            if w.changed == 0 && w.ahead == 0 {
                continue;
            }
            if w.pr.as_ref().is_some_and(|pr| pr.state == "merged" || pr.state == "closed") && w.changed == 0 {
                continue;
            }
            work.push(WorkItem {
                repo: repo.clone(),
                project: p.name.clone(),
                branch: w.branch.clone(),
                pr: w.pr.as_ref().map(|x| x.number),
                agent: w.agent.clone(),
                active: w.active,
                ahead: w.ahead,
                changed: w.changed,
                paths: if share_paths { shared_paths(&w) } else { vec![] },
                last_activity: w.last_activity,
            });
        }
    }
    work.sort_by_key(|w| std::cmp::Reverse(w.last_activity.unwrap_or(0)));
    Presence { id: t.me.id.clone(), user: t.me.user.clone(), hub_name: hub.name.clone(), at: now_ms(), work }
}

/// The paths a worktree changes: its uncommitted ones first, then what its commits hold. A change
/// doesn't stop being in flight when it's committed or its pull request opens.
pub(super) fn shared_paths(w: &crate::hub::worktrees::Worktree) -> Vec<String> {
    let mut seen = HashSet::new();
    let all = w.files.iter().map(|f| &f.path).chain(&w.committed);
    all.filter(|p| seen.insert(p.as_str())).take(200).cloned().collect()
}

/// What a teammate gets when they pull: our presence and our own events after `since`.
pub fn feed(hub: &Hub, since: u64) -> Value {
    let t = &hub.team;
    json!({ "presence": my_presence(hub), "events": t.own_since(since, 500), "head": t.head(&t.me.id) })
}

async fn pull_one(hub: &SharedHub, peer: &Peer) -> anyhow::Result<usize> {
    let t = &hub.team;
    let since = t.head(&peer.id);
    let r = signed(t, reqwest::Method::GET, &peer.id, &peer.url, &format!("/team/feed?since={since}"), None).await?;
    let v: Value = r.json().await?;
    let presence: Presence = serde_json::from_value(v["presence"].clone()).unwrap_or_default();
    anyhow::ensure!(presence.id == peer.id, "the hub at {} answered with another identity", peer.url);
    // Presence counts as a change when their work changed (not just its timestamp).
    let moved = {
        let mut m = t.presence.lock().unwrap();
        let before = m.get(&peer.id).map(|p| serde_json::to_string(&p.work).unwrap_or_default());
        let after = serde_json::to_string(&presence.work).unwrap_or_default();
        m.insert(peer.id.clone(), presence);
        before.as_deref() != Some(after.as_str())
    };
    let events: Vec<TeamEvent> = serde_json::from_value(v["events"].clone()).unwrap_or_default();
    let added = t.ingest(&peer.id, events);
    for e in &added {
        wake(hub, e);
    }
    Ok(added.len() + usize::from(moved))
}

/// New events from a teammate: wake the agents they are for.
fn wake(hub: &SharedHub, e: &TeamEvent) {
    let t = &hub.team;
    // The local project for the event's repo (or the default one).
    let project = hub
        .projects()
        .into_iter()
        .find(|p| e.repo.is_some() && t.repo_of(p) == e.repo)
        .or_else(|| hub.project(None).ok());
    let Some(project) = project else { return };
    let who = t.user_of(&e.author);
    let (kind, title) = match e.kind.as_str() {
        "msg" if addressed(e, &t.me, &[]) => {
            ("message", format!("{who}: {}", e.text.lines().next().unwrap_or("").chars().take(120).collect::<String>()))
        }
        "task" => (
            "board",
            format!("{who} added a task: {}", e.title.clone().unwrap_or_else(|| e.text.chars().take(100).collect())),
        ),
        "claim" | "update" => {
            // Only tasks this hub created or holds.
            let mine = board(&t.all_events()).into_iter().any(|x| {
                Some(&x.id) == e.re.as_ref() && (x.by_hub == t.me.id || x.claimed_hub.as_deref() == Some(&t.me.id))
            });
            if !mine {
                return;
            }
            ("board", format!("{who} {} your task", if e.kind == "claim" { "claimed" } else { "updated" }))
        }
        _ => return,
    };
    let mut ev = crate::hub::watches::event(&project.id, kind, title, e.text.chars().take(2000).collect());
    if let Some(b) = e.to.as_deref().and_then(|t| t.strip_prefix("branch:")) {
        ev.branch = Some(b.to_string());
        ev.involves.push(b.to_string());
    }
    ev.url = Some(format!("/team?tab={}&event={}", if kind == "message" { "messages" } else { "board" }, e.id));
    crate::hub::watches::fire(hub, ev);
}

/// A message written on this hub to another branch: wake the agent waiting there.
pub(super) fn wake_here(hub: &SharedHub, project: &Project, e: &TeamEvent) {
    let Some(to) = local_to(e) else { return };
    let from = e.from.branch.as_ref().map_or_else(|| e.from.user.clone(), |b| format!("{} on {b}", e.from.user));
    let line: String = e.text.lines().next().unwrap_or("").chars().take(120).collect();
    let mut ev = crate::hub::watches::event(
        &project.id,
        "message",
        format!("{from}: {line}"),
        e.text.chars().take(2000).collect(),
    );
    ev.branch = Some(to.to_string());
    ev.involves.push(to.to_string());
    ev.url = Some(format!("/team?tab=messages&event={}", e.id));
    crate::hub::watches::fire(hub, ev);
}

/// Why a message may reach nobody: no worktree of the project and no teammate, as far as their
/// hubs say, is on the branch it names, or there are no teammates.
pub(super) fn nobody(hub: &Hub, project: &Project, repo: Option<&str>, to: &str) -> Option<String> {
    let t = &hub.team;
    let Some(b) = to.strip_prefix("branch:") else {
        let alone = to == "all" && t.peers.lock().unwrap().is_empty();
        return alone.then(|| "you have no teammates yet; `branch:<name>` reaches an agent on this machine".into());
    };
    let here = || crate::hub::worktrees::list(&project.path).iter().any(|w| w.branch.as_deref() == Some(b));
    let same = |r: &str| repo.is_none_or(|x| x == r);
    let there = || {
        let known = t.presence.lock().unwrap();
        known.values().flat_map(|p| &p.work).any(|w| same(&w.repo) && w.branch.as_deref() == Some(b))
    };
    let wrote = || {
        let all = t.all_events();
        all.iter().any(|e| e.author != t.me.id && e.from.branch.as_deref() == Some(b))
    };
    (!here() && !there() && !wrote())
        .then(|| format!("no worktree here and no teammate's work is on `{b}`; an agent that starts there gets it"))
}

pub fn spawn(hub: SharedHub) {
    tokio::spawn(async move {
        loop {
            let peers = hub.team.peers.lock().unwrap().clone();
            let mut changed = false;
            let results = futures_util::future::join_all(peers.iter().map(|p| {
                let hub = hub.clone();
                async move { (p.id.clone(), pull_one(&hub, p).await) }
            }))
            .await;
            {
                let mut ps = hub.team.peers.lock().unwrap();
                for (id, r) in results {
                    let Some(p) = ps.iter_mut().find(|p| p.id == id) else { continue };
                    match r {
                        Ok(n) => {
                            changed |=
                                n > 0 || p.last_error.is_some() || p.last_seen.is_none_or(|s| now_ms() - s > 15_000);
                            p.last_seen = Some(now_ms());
                            p.last_error = None;
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            changed |= p.last_error.as_deref() != Some(msg.as_str());
                            p.last_error = Some(msg);
                        }
                    }
                }
            }
            if changed {
                hub.team.bump();
                hub.emit("team", &json!({}));
            }
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_millis(PULL_EVERY_MS)) => {}
                _ = hub.team.pull_now.notified() => {}
            }
        }
    });
}

pub fn nudge(hub: &Hub) {
    hub.team.pull_now.notify_waiters();
}
