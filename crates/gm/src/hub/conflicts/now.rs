//! One file, just edited, against the other work in flight on it.
//!
//! The conflict report is made in the background, so it doesn't know an edit made a moment ago.
//! The other work's changed lines are at hand from its last run; reading this checkout's side of
//! one file takes two git commands, which a hook can wait for.

use std::collections::HashMap;
use std::path::Path;

use super::{CACHE, Range, overlap_ranges, parse_hunks};
use crate::git;

/// How an edit relates to one other piece of work on the same file.
#[derive(Debug, Clone, PartialEq)]
pub enum Now {
    /// Both change these lines: [mine from, to, theirs from, to], numbered as where both started.
    Lines([u32; 4]),
    /// Different lines, which git merges on its own.
    Apart,
}

/// `rel` in the checkout at `root`, as it is now, against each of `others` (ids from the report).
/// Work that isn't in the answer couldn't be compared: it started from another commit, it adds or
/// renames the file, or no report knows it yet.
pub fn compare(project: &str, root: &Path, rel: &str, others: &[&str]) -> HashMap<String, Now> {
    // Theirs, by the commit they started from.
    let theirs: Vec<(String, String, Vec<Range>)> = {
        let cache = CACHE.lock().unwrap();
        let Some(mine) = cache.as_ref().and_then(|c| c.get(project)) else { return HashMap::new() };
        others
            .iter()
            .filter_map(|id| {
                let (_, d) = mine.get(*id)?;
                let ranges = d.files.get(rel).filter(|r| !r.is_empty())?;
                Some((id.to_string(), d.merge_base.clone()?, ranges.clone()))
            })
            .collect()
    };
    let mut out = HashMap::new();
    let mut started: Vec<&String> = theirs.iter().map(|(_, mb, _)| mb).collect();
    started.sort();
    started.dedup();
    // Usually one: branches made around the same time.
    for mb in started.into_iter().take(3) {
        // From a commit this checkout doesn't have, or one before its own start, a diff would
        // count the base's changes as this checkout's.
        let own: Vec<String> = git::read(root, &["rev-list", "--first-parent", "-n", "200", "HEAD"])
            .map(|o| o.lines().map(String::from).collect())
            .unwrap_or_default();
        let Some(at) = own.iter().position(|c| c == mb) else { continue };
        if at > 0 && !started_at(project, root, mb) {
            continue;
        }
        let args = ["diff", "-U0", "--no-color", "--no-ext-diff", "--no-renames", mb, "--", rel];
        let Some(diff) = git::read(root, &args) else { continue };
        let mut d = super::Diff::default();
        parse_hunks(&diff, &mut d);
        let ours = d.files.get(rel).map_or(&[][..], |v| &v[..]);
        for (id, from, ranges) in &theirs {
            if from != mb {
                continue;
            }
            let now = overlap_ranges(ours, ranges).first().map_or(Now::Apart, |r| Now::Lines(*r));
            out.insert(id.clone(), now);
        }
    }
    out
}

/// Whether the checkout's own commits start at `mb`: the last report says so, or no long-lived
/// branch has come further.
fn started_at(project: &str, root: &Path, mb: &str) -> bool {
    let id = root.to_string_lossy();
    let known = CACHE
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|c| c.get(project))
        .and_then(|c| c.get(id.as_ref()))
        .and_then(|(_, d)| d.merge_base.clone());
    match known {
        Some(k) => k == mb,
        None => crate::branches::base(root)
            .and_then(|b| git::read_trimmed(root, &["merge-base", "HEAD", &b.name]))
            .is_some_and(|k| k == mb),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    #[test]
    fn an_edit_is_compared_before_the_next_report() {
        let d = std::env::temp_dir().join(format!("gm-now-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        let d = d.canonicalize().unwrap();
        let text = |at: usize, new: &str| {
            (1..=20).map(|n| if n == at { format!("{new}\n") } else { format!("x{n} = {n}\n") }).collect::<String>()
        };
        std::fs::write(d.join("app.py"), text(0, "")).unwrap();
        git(&d, &["init", "-q", "-b", "main"]);
        git(&d, &["add", "-A"]);
        git(&d, &["commit", "-qm", "init"]);
        let (other, mine) = (d.join("wt-other"), d.join("wt-mine"));
        git(&d, &["worktree", "add", "-q", "-b", "other", other.to_str().unwrap()]);
        git(&d, &["worktree", "add", "-q", "-b", "mine", mine.to_str().unwrap()]);
        std::fs::write(other.join("app.py"), text(5, "x5 = 50")).unwrap();
        git(&other, &["commit", "-qam", "theirs"]);
        let base = crate::hub::worktrees::default_branch(&d);
        let wts: Vec<_> = crate::hub::worktrees::list(&d)
            .iter()
            .map(|l| crate::hub::worktrees::inspect(l, base.as_deref(), None))
            .collect();
        let project = format!("gm-now-{}", d.display());
        let report = super::super::compute(&project, &d, base.as_deref(), &wts, &[], &|_| 0);
        assert!(report.overlaps.is_empty(), "only the other one has changed anything");
        let them = report.work.iter().find(|w| w.label == "other").unwrap().id.clone();
        let ask = || compare(&project, &mine, "app.py", &[&them]).remove(&them);

        std::fs::write(mine.join("app.py"), text(5, "x5 = 55")).unwrap();
        assert_eq!(ask(), Some(Now::Lines([5, 5, 5, 5])));
        std::fs::write(mine.join("app.py"), text(15, "x15 = 0")).unwrap();
        assert_eq!(ask(), Some(Now::Apart));
        // Committed since: still this checkout's change, from the same start.
        std::fs::write(mine.join("app.py"), text(6, "x6 = 0")).unwrap();
        git(&mine, &["commit", "-qam", "mine"]);
        assert!(matches!(ask(), Some(Now::Lines(_))), "touching lines conflict");
        // Another start: not compared, rather than guessed.
        git(&d, &["commit", "-q", "--allow-empty", "-m", "later"]);
        git(&mine, &["reset", "-q", "--hard", "main"]);
        std::fs::write(mine.join("app.py"), text(5, "x5 = 55")).unwrap();
        assert_eq!(ask(), None);
        std::fs::remove_dir_all(&d).ok();
    }
}
