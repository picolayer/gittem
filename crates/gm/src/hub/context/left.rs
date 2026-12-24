//! What a session leaves outside the repository (AS20). The side effects its hooks report are
//! recorded as they happen, and closed when a later command undoes them. The hub's own watches
//! and jobs an agent started count too, read live. A stop lists what's still there, once.

use std::path::Path;

use super::{Hub, Item, Request};
use crate::effects::{Effect, Entry, Who};

/// Record what the hook's command did, and close what it undid. Every moment notes when the
/// session was first seen: what it left is what came after.
pub(super) fn record(hub: &Hub, req: &Request, project: Option<&str>) {
    let session = req.session.clone().filter(|s| !s.is_empty());
    if let Some(s) = &session {
        super::heard_of(&mut hub.context.sessions.lock().unwrap(), s);
    }
    if req.effects.is_empty() && req.command.is_none() {
        return;
    }
    let who = Who {
        session,
        agent: req.agent.clone(),
        subagent: req.agent_id.clone(),
        project: project.map(String::from),
        cwd: req.cwd.clone(),
    };
    // First what it undid, among what was there before: `dropdb x; createdb x` leaves one.
    let undid = req.command.as_deref().filter(|_| matches!(req.moment.as_str(), "did" | "tested"));
    let mut changed = undid.is_some_and(|c| hub.effects.undone_by(&who, c) > 0);
    changed |= !hub.effects.record(&who, req.effects.clone()).is_empty();
    if changed {
        hub.emit("effects", &serde_json::json!({ "project": project }));
    }
}

/// The hub's watches and jobs that agents started and that still run, as ledger entries:
/// in `project` (all without one), started at `since` or later, and for watches, those `mine`
/// accepts.
pub(super) fn live(
    hub: &Hub,
    project: Option<&str>,
    since: u64,
    mine: &dyn Fn(&crate::hub::watches::Watch) -> bool,
) -> Vec<Entry> {
    let entry = |id: &str, at: u64, project: &str, agent: Option<String>, effect: Effect| Entry {
        id: id.into(),
        at,
        session: None,
        agent,
        subagent: None,
        project: Some(project.into()),
        cwd: None,
        effect,
        closed_at: None,
        closed_by: None,
        told: false,
    };
    let mut out = Vec::new();
    // `gm wait` removes its own watch when it ends.
    for w in hub
        .watches
        .list(project)
        .into_iter()
        .filter(|w| w.agent.is_some() && w.created_at >= since && w.label.as_deref() != Some("gm wait") && mine(w))
    {
        let on = match (w.pr, &w.branch) {
            (Some(n), _) => format!("pull request #{n}"),
            (None, Some(b)) => format!("`{b}`"),
            (None, None) => match &w.worktree {
                Some(wt) => format!("the checkout `{wt}`"),
                None => "the project".into(),
            },
        };
        let effect = Effect {
            kind: "watch".into(),
            what: format!(
                "hub watch `{}` on {on} ({}){}",
                w.id,
                w.events.join(", "),
                if w.wake.is_some() { ", with a wake command" } else { "" }
            ),
            undo: Some(format!("gm tool watch remove={}", w.id)),
            ..Default::default()
        };
        out.push(entry(&w.id, w.created_at, &w.project, w.agent.clone(), effect));
    }
    for j in hub.jobs().into_iter().filter(|j| {
        j.agent.is_some()
            && j.created_at >= since
            && matches!(j.status.as_str(), "queued" | "running")
            && project.is_none_or(|p| j.project.as_deref() == Some(p))
    }) {
        let cmd: String = j.command.chars().take(80).collect();
        let effect = Effect {
            kind: "job".into(),
            what: format!("job `{}` still {} on {}: `{cmd}`", j.id, j.status, j.node_name),
            undo: Some(format!("gm tool run_job cancel={}", j.id)),
            ..Default::default()
        };
        out.push(entry(&j.id, j.created_at, j.project.as_deref().unwrap_or(""), j.agent.clone(), effect));
    }
    out
}

/// One line: what, where to see it, how to undo it.
pub fn line(e: &Entry) -> String {
    let url =
        e.effect.url.as_deref().filter(|u| !e.effect.what.contains(u)).map(|u| format!(" ({u})")).unwrap_or_default();
    match &e.effect.undo {
        Some(u) => {
            let at = e.folder().filter(|_| e.effect.here).map(|c| format!(" in `{c}`")).unwrap_or_default();
            format!("{}{url}: undo with `{u}`{at}", e.effect.what)
        }
        None => format!("{}{url}", e.effect.what),
    }
}

/// At a stop: what this session left that is usually only for a session (a container, a watch, a
/// job) and that it wasn't told of before, whatever happened to its context or the hub since. The
/// rest is only counted: there is nothing new to do about it.
pub(super) fn stop(hub: &Hub, req: &Request, project: &str, root: &Path, items: &mut Vec<Item>) {
    let Some(session) = req.session.as_deref().filter(|s| !s.is_empty()) else { return };
    let since = {
        let sessions = hub.context.sessions.lock().unwrap();
        let Some(ss) = sessions.get(session) else { return };
        ss.started_at
    };
    hub.effects.close_exited();
    hub.effects.close_gone(Some(session), std::time::Duration::ZERO);
    let mut left: Vec<Entry> = hub.effects.list(|e| e.open() && e.session.as_deref() == Some(session));
    let branch = crate::git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let pr = branch.as_deref().and_then(|b| {
        hub.forge.peek(project).and_then(|v| v.open_pulls.iter().find(|c| c.branch == b).map(|c| c.number))
    });
    let root_s = root.display().to_string();
    let mine = |w: &crate::hub::watches::Watch| {
        w.worktree.as_deref() == Some(root_s.as_str())
            || (w.branch.is_some() && w.branch == branch)
            || (w.pr.is_some() && w.pr == pr)
    };
    left.extend(live(hub, Some(project), since.max(1), &mine));
    let new: Vec<Entry> = {
        let mut sessions = hub.context.sessions.lock().unwrap();
        let Some(ss) = sessions.get_mut(session) else { return };
        // The hub's own watches and jobs aren't in the ledger, which keeps who was told.
        let mut new: Vec<Entry> = left
            .iter()
            .filter(|e| crate::effects::leftover(&e.effect.kind) && !e.told && !ss.left_told.contains(&e.id))
            .filter(|e| !others(req, e))
            .cloned()
            .collect();
        new.sort_by_key(|e| e.at);
        new.truncate(12);
        ss.left_told.extend(new.iter().filter(|e| e.session.is_none()).map(|e| e.id.clone()));
        new
    };
    let Some(first) = new.first() else { return };
    hub.effects.told(&new.iter().map(|e| e.id.as_str()).collect::<Vec<_>>());
    for e in &new {
        items.push(Item {
            key: format!("left:{}", e.id),
            kind: "left",
            text: line(e),
            reason: if hub.effects.unsure(e) { "couldn't check whether it's still there" } else { "still there" }
                .into(),
        });
    }
    let more = left.len() - new.len();
    if more > 0 {
        items.push(Item {
            key: format!("left:more:{}", first.id),
            kind: "left",
            text: format!("{more} more, told before or meant to last"),
            reason: "made by this session".into(),
        });
    }
}

/// Whether a process belongs to a subagent of the session that may still use it. An agent that
/// says what still runs has no subagent left when it stops (the hook asks nothing before that).
fn others(req: &Request, e: &Entry) -> bool {
    e.effect.kind == "background" && e.subagent.is_some() && e.subagent != req.agent_id && !req.all_done
}
