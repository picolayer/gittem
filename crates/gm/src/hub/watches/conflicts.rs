//! Conflicts as watches hear about them: which are new since the last report, also when that
//! was before the hub restarted.

use std::collections::HashSet;

use super::{Inner, event, fire};
use crate::hub::state::SharedHub;

/// Compare the project's conflict report with the last one and fire what is new.
pub(super) fn news(hub: &SharedHub, id: &str) {
    let Some(rep) = hub.conflicts_for(id) else { return };
    let now = found(&rep);
    let mut keys: HashSet<String> = now.iter().flat_map(Found::keys).collect();
    let prev = {
        let mut g = hub.watches.inner.lock().unwrap();
        let prev = g.conflicts.remove(id);
        if let Some(p) = &prev {
            keys.extend(p.iter().filter(|k| unread(&g, id, &rep, k)).cloned());
        }
        g.conflicts.insert(id.to_string(), keys);
        prev
    };
    let Some(prev) = prev else { return };
    for (involves, title, detail) in now.into_iter().filter_map(|f| f.since(&prev)) {
        let mut e = event(id, "conflict", title, detail);
        e.branch = involves.iter().find(|i| !i.starts_with('/') && !i.starts_with("pr:")).cloned();
        e.pr = involves.iter().find_map(|i| i.strip_prefix("pr:").and_then(|n| n.parse().ok()));
        e.involves = involves;
        fire(hub, e);
    }
}

/// Whether a known conflict is missing from the report only because its pull request is: after a
/// start, the first report can come before GitHub's answer.
fn unread(g: &Inner, id: &str, rep: &crate::hub::conflicts::ConflictReport, key: &str) -> bool {
    key.split('|').filter(|w| w.starts_with("pr:")).any(|w| {
        let open = w[3..].parse().ok().and_then(|n| g.prs.get(&(id.to_string(), n)));
        open.is_some_and(|p| matches!(p.0.as_str(), "open" | "draft"))
            && !rep.work.iter().any(|x| x.id == w || x.pr == w[3..].parse().ok())
    })
}

impl super::Watches {
    /// Whether the report lacks a pull request, still open as last seen, with a known conflict.
    pub fn lacks_pulls(&self, id: &str, rep: &crate::hub::conflicts::ConflictReport) -> bool {
        let g = self.inner.lock().unwrap();
        g.conflicts.get(id).is_some_and(|known| known.iter().any(|k| unread(&g, id, rep, k)))
    }
}

/// A conflict as watches hear about it: who it is between, and the files it is in.
pub(in crate::hub) struct Found {
    /// The two pieces of work, in the same order each time, or one and the base.
    pub between: String,
    /// Empty for one that isn't about files (a removed definition still used): it is one thing.
    pub files: Vec<String>,
    pub conflict: crate::hub::conflicts::breaks::Conflict,
}

impl Found {
    /// One key per file, so a conflict that loses a file isn't a new one.
    pub(super) fn keys(&self) -> Vec<String> {
        if self.files.is_empty() {
            return vec![self.between.clone()];
        }
        self.files.iter().map(|f| format!("{}|{f}", self.between)).collect()
    }

    /// What is new since the conflicts in `prev`: None when nothing is, else the conflict with
    /// only its new files named.
    pub(super) fn since(self, prev: &HashSet<String>) -> Option<crate::hub::conflicts::breaks::Conflict> {
        let keys = self.keys();
        if keys.iter().all(|k| prev.contains(k)) {
            return None;
        }
        let (involves, title, detail) = self.conflict;
        let new: Vec<&str> =
            self.files.iter().zip(&keys).filter(|(_, k)| !prev.contains(*k)).map(|(f, _)| f.as_str()).collect();
        let detail = if new.is_empty() { detail } else { new[..new.len().min(5)].join(", ") };
        Some((involves, title, detail))
    }
}

/// The conflicts of a report that watches hear about: overlapping lines between two pieces of
/// work or with the base, and definitions one removes and another uses.
pub(in crate::hub) fn found(rep: &crate::hub::conflicts::ConflictReport) -> Vec<Found> {
    let work = |id: &str| rep.work.iter().find(|w| w.id == id);
    let label = |id: &str| work(id).map_or_else(|| id.to_string(), |w| w.label.clone());
    let mut out = Vec::new();
    for o in rep.overlaps.iter().filter(|o| o.risk == "high") {
        // Which is `a` depends on who wrote last; the conflict is the same one.
        let (a, b) = if o.a <= o.b { (&o.a, &o.b) } else { (&o.b, &o.a) };
        let mut involves = vec![a.clone(), b.clone()];
        involves.extend([a, b].into_iter().filter_map(|id| work(id)?.branch.clone()));
        // Said as it is when images are all they share.
        let whole = o.files.iter().filter(|f| f.conflicts()).all(|f| f.kind == "whole");
        let what = if whole { "a file git can't merge" } else { "the same lines" };
        out.push(Found {
            between: format!("{a}|{b}"),
            files: o.files.iter().filter(|f| f.kind != "file").map(|f| f.path.clone()).collect(),
            conflict: (involves, format!("{} and {} change {what}", label(a), label(b)), String::new()),
        });
    }
    for w in rep.work.iter().filter(|w| !w.base_conflicts.is_empty()) {
        let mut involves = vec![w.id.clone()];
        involves.extend(w.branch.clone());
        out.push(Found {
            between: format!("base|{}", w.id),
            files: w.base_conflicts.clone(),
            conflict: (
                involves,
                format!("{} conflicts with {}", w.label, rep.base.as_deref().unwrap_or("the base")),
                String::new(),
            ),
        });
    }
    let whole =
        crate::hub::conflicts::breaks::events(rep).into_iter().chain(crate::hub::conflicts::migrations::events(rep));
    out.extend(whole.map(|(between, conflict)| Found { between, files: vec![], conflict }));
    out
}
