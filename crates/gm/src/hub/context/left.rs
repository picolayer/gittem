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
        let mut sessions = hub.context.sessions.lock().unwrap();
        let ss = sessions.entry(s.clone()).or_default();
        if ss.started_at == 0 {
            ss.started_at = crate::sysdetect::now_ms();
        }
    }
    if req.effects.is_empty() && req.command.is_none() {
        return;
    }
    let who = Who { session, agent: req.agent.clone(), project: project.map(String::from), cwd: req.cwd.clone() };
    let mut changed = !hub.effects.record(&who, req.effects.clone()).is_empty();
    if let Some(c) = req.command.as_deref().filter(|_| matches!(req.moment.as_str(), "did" | "tested")) {
        changed |= hub.effects.undone_by(&who, c) > 0;
    }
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
        project: Some(project.into()),
        cwd: None,
        effect,
        closed_at: None,
        closed_by: None,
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
            url: None,
            here: false,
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
            url: None,
            here: false,
        };
        out.push(entry(&j.id, j.created_at, j.project.as_deref().unwrap_or(""), j.agent.clone(), effect));
    }
    out
}

/// Whether the process a `pkill -f PATTERN` undo stops has exited: `pgrep` finds nothing. An
/// undo of another shape, or a pattern `pgrep` can't read, says nothing.
fn exited(undo: &str) -> bool {
    let words = crate::text::shell_commands(undo).into_iter().next().map(|c| c.words).unwrap_or_default();
    let [pkill, f, pattern] = words.as_slice() else { return false };
    if pkill != "pkill" || f != "-f" {
        return false;
    }
    // 1: nothing matched. 2 and up: a pattern it can't read, or no pgrep.
    std::process::Command::new("pgrep")
        .args(["-f", pattern])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.code() == Some(1))
}

/// One line: what, where to see it, how to undo it.
pub fn line(e: &Entry) -> String {
    let url =
        e.effect.url.as_deref().filter(|u| !e.effect.what.contains(u)).map(|u| format!(" ({u})")).unwrap_or_default();
    match &e.effect.undo {
        Some(u) => {
            let at = e.cwd.as_deref().filter(|_| e.effect.here).map(|c| format!(" in `{c}`")).unwrap_or_default();
            format!("{}{url}: undo with `{u}`{at}", e.effect.what)
        }
        None => format!("{}{url}", e.effect.what),
    }
}

/// A worktree the session added and then removed some other way is gone, and so is a
/// background process that has exited: close it.
fn gone(hub: &Hub, e: &Entry) -> bool {
    if e.effect.kind == "background" {
        if exited(e.effect.undo.as_deref().unwrap_or("")) {
            hub.effects.close(&e.id, "exited");
            return true;
        }
        return false;
    }
    if e.effect.kind != "worktree" {
        return false;
    }
    let path = e
        .effect
        .undo
        .as_deref()
        .and_then(|u| crate::text::shell_commands(u).into_iter().next())
        .and_then(|c| c.words.last().cloned());
    let (Some(path), Some(cwd)) = (path, e.cwd.as_deref()) else { return false };
    if Path::new(cwd).join(&path).exists() {
        return false;
    }
    hub.effects.close(&e.id, "removed");
    true
}

/// At a stop: what this session left that is usually only for a session (a container, a
/// watch, a job), and with it, everything else it made outside the repository. Nothing when
/// all of the first kind was given before.
pub(super) fn stop(hub: &Hub, req: &Request, project: &str, root: &Path, items: &mut Vec<Item>) {
    let Some(session) = req.session.as_deref().filter(|s| !s.is_empty()) else { return };
    let (since, given) = {
        let sessions = hub.context.sessions.lock().unwrap();
        let Some(ss) = sessions.get(session) else { return };
        (ss.started_at, ss.given.keys().cloned().collect::<std::collections::HashSet<_>>())
    };
    let mut left: Vec<Entry> = hub
        .effects
        .list(|e| e.open() && e.session.as_deref() == Some(session))
        .into_iter()
        .filter(|e| !gone(hub, e))
        .collect();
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
    let key = |e: &Entry| format!("left:{}", e.id);
    if !left.iter().any(|e| crate::effects::leftover(&e.effect.kind) && !given.contains(&key(e))) {
        return;
    }
    // Things to clean up first, then what the work was for.
    left.sort_by_key(|e| (!crate::effects::leftover(&e.effect.kind), e.at));
    for e in left.iter().take(12) {
        items.push(Item {
            key: key(e),
            kind: "left",
            text: line(e),
            reason: if crate::effects::leftover(&e.effect.kind) { "still there" } else { "made by this session" }
                .into(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_background_process_that_is_gone_has_exited() {
        // Made here, so no other command line holds them.
        let n = uuid::Uuid::new_v4().as_u128() % 1_000_000;
        assert!(exited(&format!("pkill -f 'no-such-process-{n}'")));
        // A child is running (pgrep leaves out its own ancestors, so not this test's process).
        let secs = format!("3{n}.25");
        let mut child = std::process::Command::new("sleep").arg(&secs).spawn().unwrap();
        let undo = format!("pkill -f 'sleep {}'", secs.replace('.', "\\."));
        assert!(!exited(&undo));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(exited(&undo));
        // Not a pkill, or a pattern pgrep can't read: nothing is known.
        assert!(!exited("docker rm -f db"));
        assert!(!exited("pkill -f 'to_value('"));
    }
}
