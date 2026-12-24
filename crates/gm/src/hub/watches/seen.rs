//! What the watch checker last saw, kept beside the watches. After a restart the checker
//! compares against it, so a PR's checks or review that changed while the hub was down, a run
//! that ended, a base that moved or a conflict that began still fires.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Inner, MAX_HOURS, PrSeen};

/// Run ids kept per project: far more than a forge view lists.
const RUNS_KEPT: usize = 500;

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
pub(super) struct Seen {
    prs: Vec<(String, u64, PrSeen)>,
    runs: Vec<(String, u64)>,
    base_heads: Vec<(String, String)>,
    /// Each project's conflicts in its last report.
    #[serde(default)]
    conflicts: BTreeMap<String, Vec<String>>,
    /// The newest event's number: the next is higher, whatever the clock says.
    #[serde(default)]
    seq: u64,
}

/// Where it's kept, beside the watches' own file.
pub(super) fn file(watches: &Path) -> PathBuf {
    watches.with_file_name("hub-watches-seen.json")
}

impl Seen {
    pub(super) fn of(g: &Inner) -> Seen {
        let mut prs: Vec<_> = g.prs.iter().map(|((p, n), s)| (p.clone(), *n, s.clone())).collect();
        prs.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
        let mut by: HashMap<&str, Vec<u64>> = HashMap::new();
        for (p, id) in &g.runs {
            by.entry(p).or_default().push(*id);
        }
        let mut runs = Vec::new();
        for (p, mut ids) in by {
            // Run ids grow: the newest are the ones a forge view still lists.
            ids.sort_unstable_by(|a, b| b.cmp(a));
            ids.truncate(RUNS_KEPT);
            runs.extend(ids.into_iter().map(|i| (p.to_string(), i)));
        }
        runs.sort();
        let mut base_heads: Vec<_> = g.base_heads.iter().map(|(a, b)| (a.clone(), b.clone())).collect();
        base_heads.sort();
        let conflicts = g.conflicts.iter().map(|(p, keys)| {
            let mut keys: Vec<_> = keys.iter().cloned().collect();
            keys.sort();
            (p.clone(), keys)
        });
        Seen { prs, runs, base_heads, conflicts: conflicts.collect(), seq: g.seq }
    }

    /// What was saved before the restart, unless it's older than any watch lives.
    pub(super) fn load(f: &Path) -> Option<Seen> {
        let age = f.metadata().ok()?.modified().ok()?.elapsed().ok()?;
        if age.as_secs() > MAX_HOURS * 3600 {
            return None;
        }
        serde_json::from_slice(&std::fs::read(f).ok()?).ok()
    }

    pub(super) fn restore(self, g: &mut Inner) {
        for (p, n, s) in self.prs {
            g.prs.insert((p, n), s);
        }
        for (p, id) in self.runs {
            // A project with runs seen before: the ones that end from now on are news.
            g.runs_ready.insert(p.clone());
            g.runs.insert((p, id));
        }
        g.base_heads.extend(self.base_heads);
        g.conflicts.extend(self.conflicts.into_iter().map(|(p, keys)| (p, keys.into_iter().collect())));
        g.seq = self.seq;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_newest_runs_and_round_trips() {
        let mut g = Inner::default();
        g.prs.insert(("p".into(), 7), ("open".into(), "pending".into(), String::new(), "t".into(), "abc".into()));
        for id in 0..(RUNS_KEPT as u64 + 20) {
            g.runs.insert(("p".into(), id));
        }
        g.base_heads.insert("p".into(), "def".into());
        g.conflicts.insert("p".into(), ["/wt/a|/wt/b|app.py".to_string()].into());
        g.seq = 9;
        let s = Seen::of(&g);
        assert_eq!(s.runs.len(), RUNS_KEPT);
        assert!(s.runs.iter().all(|(_, id)| *id >= 20), "the oldest runs are dropped");
        let back: Seen = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        let mut fresh = Inner::default();
        back.restore(&mut fresh);
        assert_eq!(fresh.prs[&("p".to_string(), 7)].1, "pending");
        assert!(fresh.runs_ready.contains("p") && fresh.runs.contains(&("p".into(), 519)));
        assert_eq!((fresh.base_heads["p"].as_str(), fresh.seq), ("def", 9));
        assert_eq!(fresh.conflicts, g.conflicts);
    }
}
