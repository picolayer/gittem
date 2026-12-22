//! At `stop`: a fix that was hard to find, or that follows a revert, is worth a lesson for
//! whoever comes next. Offered once a session, and never written without the agent.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::{Item, list};
use crate::history::History;
use crate::index::{Lang, is_test_path};
use crate::testruns::{Run, flaky_in, passed_in};

/// Different states of the code a test must have failed on before it passed.
const ATTEMPTS: usize = 3;
/// How long after a revert a change to the same code is taken to be about it.
const REVERT_DAYS: i64 = 14;

/// The test that took the most attempts in this session and passes now: (test, attempts).
fn hard_won(runs: &[Run], since: u64) -> Option<(String, usize)> {
    let mine: Vec<&Run> = runs.iter().filter(|r| r.at >= since).collect();
    let flaky: HashSet<String> = flaky_in(runs).into_iter().map(|f| f.id).collect();
    let mut failed: HashMap<&str, HashSet<&str>> = HashMap::new();
    for r in &mine {
        for t in r.failed.iter().filter(|t| !flaky.contains(*t) && !r.environment.contains_key(*t)) {
            failed.entry(t).or_default().insert(&r.tree);
        }
    }
    failed
        .into_iter()
        .filter(|(_, trees)| trees.len() >= ATTEMPTS)
        // Its last word is a pass.
        .filter(|(t, _)| {
            mine.iter().rev().find_map(|r| {
                if r.failed.iter().any(|f| f == t) { Some(false) } else { passed_in(r, t).then_some(true) }
            }) == Some(true)
        })
        .map(|(t, trees)| (t.to_string(), trees.len()))
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
}

pub(super) fn offer(
    root: &Path,
    history: Option<&History>,
    edited: &HashMap<PathBuf, u64>,
    since: u64,
    items: &mut Vec<Item>,
) {
    let mut code: Vec<(String, u64)> = edited
        .iter()
        .filter_map(|(f, t)| Some((f.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/"), *t)))
        .filter(|(f, _)| Lang::from_path(Path::new(f)).is_some() && !is_test_path(f) && root.join(f).is_file())
        .collect();
    code.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let files: Vec<String> = code.into_iter().map(|x| x.0).collect();
    let Some(first) = files.first() else { return };
    // A lesson written since the session started, by hand or with the tool, is the one.
    let written = std::fs::read_dir(root.join(crate::notes::DIR)).into_iter().flatten().flatten().any(|e| {
        let at = e.metadata().and_then(|m| m.modified()).ok();
        at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).is_some_and(|d| d.as_millis() as u64 >= since)
    });
    if written {
        return;
    }
    let (anchor, why) = if let Some((test, n)) = hard_won(&crate::testruns::runs(root), since) {
        (first.clone(), format!("`{test}` failed on {n} versions of the code before it passed"))
    } else {
        let recent = history.into_iter().flat_map(|h| h.recent_reverts(REVERT_DAYS));
        let hit = recent.filter_map(|r| Some((r, files.iter().find(|f| r.funcs.iter().any(|(x, _)| x == *f))?))).next();
        let Some((r, f)) = hit else { return };
        let what = r.reverted.as_deref().unwrap_or(&r.subject);
        (
            f.clone(),
            format!("you changed {}, where \"{what}\" was reverted on {}", list(std::slice::from_ref(f), 1), r.date),
        )
    };
    items.push(Item {
        // One key whatever the reason: it's offered once.
        key: "lesson-offer".into(),
        kind: "lesson",
        text: format!(
            "{}{}. If the next person here could make the same mistake, leave a lesson: \
             `gm notes add {anchor} --kind lesson -m \"<title>\"` or the `notes` tool, in four short sentences: the \
             symptom, the cause, the fix, and what to do differently (start the cause with `Cause:` on its own line). \
             If it teaches nothing, leave it",
            why[..1].to_uppercase(),
            &why[1..]
        ),
        reason: "offered once; the note starts as proposed, and a person accepts it".into(),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(at: u64, tree: &str, failed: &[&str], passed: &[&str]) -> Run {
        let v = serde_json::json!({ "at": at, "tree": tree, "head": "h", "cmd": "pytest", "source": "agent",
            "runner": "pytest", "failed": failed, "passed": passed });
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn only_a_test_that_took_several_attempts_and_passes() {
        let t = "test_a.py::test_x";
        let tries = |n: u64| (0..n).map(|i| run(10 + i, &format!("t{i}"), &[t], &[])).collect::<Vec<_>>();
        let with = |mut v: Vec<Run>, last: Run| {
            v.push(last);
            v
        };
        let won = with(tries(3), run(20, "done", &[], &[t]));
        assert_eq!(hard_won(&won, 0), Some((t.to_string(), 3)));
        assert_eq!(hard_won(&won, 12), None, "earlier attempts are another session's");
        assert_eq!(hard_won(&tries(4), 0), None, "still failing");
        assert_eq!(hard_won(&with(tries(2), run(20, "done", &[], &[t])), 0), None, "two attempts are ordinary");
        let same = vec![run(1, "a", &[t], &[]), run(2, "a", &[t], &[]), run(3, "a", &[t], &[]), run(4, "b", &[], &[t])];
        assert_eq!(hard_won(&same, 0), None, "running it again isn't an attempt");
        let flaky = with(with(tries(3), run(19, "t1", &[], &[t])), run(20, "done", &[], &[t]));
        assert_eq!(hard_won(&flaky, 0), None, "a flaky test's failures say nothing about the fix");
    }
}
