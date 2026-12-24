//! Database migrations in flight that want the same place (G9): two pieces of work that each add
//! one after the same parent, or one whose target got another there first. The reading and the
//! comparing are in [`crate::migrations`]; this runs them over the work in flight.

use std::collections::HashMap;
use std::path::Path;

use serde::Serialize;

use super::breaks::Conflict;
use super::{ConflictReport, Diff};
use crate::git;
use crate::migrations::{self, Change, Fork, Migration};

#[derive(Debug, Clone, Serialize)]
pub struct Clash {
    /// The piece of work whose migration it is.
    pub a: String,
    /// The other piece of work; none when the other migration is in the target already.
    pub b: Option<String>,
    /// The branch they merge into.
    pub target: String,
    /// As `a` sees it, with what to change in its migration, and as `b` does.
    pub for_a: Fork,
    pub for_b: Option<Fork>,
}

impl Clash {
    /// The fork as the work `id` sees it, and the other piece of work (none: the target).
    pub fn seen_by(&self, is: &dyn Fn(&str) -> bool) -> Option<(&Fork, Option<&str>)> {
        if is(&self.a) {
            return Some((&self.for_a, self.b.as_deref()));
        }
        let (b, f) = (self.b.as_deref()?, self.for_b.as_ref()?);
        is(b).then_some((f, Some(self.a.as_str())))
    }
}

/// What a piece of work does to migrations: from its commit, or as its files are on disk.
pub(super) fn read(dir: &Path, commit: Option<&str>, mb: Option<&str>, added: &HashMap<String, u64>) -> Change {
    let mut paths: Vec<&str> = added.keys().map(String::as_str).filter(|p| migrations::candidate(p)).collect();
    let Some(mb) = mb.filter(|_| !paths.is_empty()) else { return Change::default() };
    paths.sort_unstable();
    let new = match commit {
        Some(c) => migrations::added(dir, c, &paths, |p| git::read(dir, &["show", &format!("{c}:{p}")])),
        None => migrations::added_on_disk(dir, &paths),
    };
    Change::new(dir, mb, commit, new)
}

pub(super) fn find(root: &Path, ids: &[&str], diffs: &[Diff], target_sha: &HashMap<String, String>) -> Vec<Clash> {
    let mut out = Vec::new();
    for (i, a) in diffs.iter().enumerate().filter(|(_, d)| !d.migrations.added.is_empty()) {
        let Some(target) = a.target.as_ref() else { continue };
        let at = target_sha.get(target).unwrap_or(target);
        for (history, mine) in migrations::by_history(&a.migrations.added) {
            let base = migrations::at(root, at, mine[0]);
            out.extend(migrations::after_base(&mine, &a.migrations.left_of(&base)).into_iter().map(|f| Clash {
                a: ids[i].to_string(),
                b: None,
                target: target.clone(),
                for_a: f,
                for_b: None,
            }));
            for (j, b) in diffs.iter().enumerate().skip(i + 1).filter(|(_, b)| a.target == b.target) {
                let theirs: Vec<&Migration> = b.migrations.added.iter().filter(|m| m.history == history).collect();
                if theirs.is_empty() {
                    continue;
                }
                out.extend(migrations::between(&mine, &theirs, &base).into_iter().map(|(f, g)| Clash {
                    a: ids[i].to_string(),
                    b: Some(ids[j].to_string()),
                    target: target.clone(),
                    for_a: f,
                    for_b: Some(g),
                }));
            }
        }
    }
    out.truncate(100);
    out
}

/// Each clash as a watch's conflict, by key.
pub fn events(rep: &ConflictReport) -> Vec<(String, Conflict)> {
    let work = |id: &str| rep.work.iter().find(|w| w.id == id);
    let label = |id: &str| work(id).map_or_else(|| id.to_string(), |w| w.label.clone());
    rep.migrations
        .iter()
        .map(|c| {
            let both: Vec<&String> = [Some(&c.a), c.b.as_ref()].into_iter().flatten().collect();
            let mut involves: Vec<String> = both.iter().map(|s| s.to_string()).collect();
            involves.extend(both.iter().filter_map(|id| work(id)?.branch.clone()));
            let f = &c.for_a;
            let other = c.b.as_deref().map_or_else(|| c.target.clone(), label);
            let title = match f.kind {
                "late" => format!("{}'s migration comes before one {other} already has", label(&c.a)),
                "number" => format!("{} and {other} each have a migration {}", label(&c.a), f.parent),
                _ => format!("{} and {other} each have a migration after `{}`", label(&c.a), f.parent),
            };
            let detail = match &c.for_b {
                Some(g) => format!("whichever merges second: {}; or {}", f.fix, g.fix),
                None => f.fix.clone(),
            };
            // Which is `a` depends on who wrote last.
            let mut two = [
                format!("{}|{}", c.a, f.mine),
                format!("{}|{}", c.b.as_ref().unwrap_or(&c.target), c.for_b.as_ref().map_or("", |g| g.mine.as_str())),
            ];
            two.sort();
            (format!("migration|{}", two.join("|")), (involves, title, detail))
        })
        .collect()
}
