//! A run counts for the checkout its tests ran in, whichever one the session is in.

use super::super::{Hub, answer};
use super::*;
use crate::testruns;

#[test]
fn a_run_in_another_worktree_says_nothing_about_this_one() {
    let top = std::env::temp_dir().join(format!("gm-worktrees-{}", uuid::Uuid::new_v4()));
    let (base, change) = (top.join("shop"), top.join("change"));
    std::fs::create_dir_all(&base).unwrap();
    std::fs::write(base.join("test_old.py"), "def test_old():\n    assert True\n").unwrap();
    let git = |d: &Path, args: &[&str]| {
        let mut all = vec!["-c", "user.name=t", "-c", "user.email=t@localhost"];
        all.extend(args);
        crate::git::run(d, &all).unwrap();
    };
    git(&base, &["init", "-q", "-b", "main"]);
    git(&base, &["add", "-A"]);
    git(&base, &["commit", "-qm", "init"]);
    git(&base, &["remote", "add", "origin", base.to_str().unwrap()]);
    git(&base, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(&base, &["worktree", "add", "-q", "-b", "change", change.to_str().unwrap()]);
    std::fs::write(change.join("test_new.py"), "def test_new():\n    assert False\n").unwrap();

    let hub = Hub::new("t".into(), "tok".into(), None);
    let p = hub.add_project(base.to_str().unwrap(), None, true).unwrap();
    hub.reindex_project(&p).unwrap();
    for l in crate::hub::worktrees::list(&base) {
        hub.upsert_worktree(&p.id, crate::hub::worktrees::inspect(&l, None, None));
    }
    let ask = |session: &str, cwd: &Path, command: String, failing: &[&str]| {
        let failed: String = failing.iter().map(|t| format!("FAILED {t} - assert False\n")).collect();
        let req = Request {
            moment: "tested".into(),
            session: Some(session.into()),
            cwd: Some(cwd.to_string_lossy().into()),
            command: Some(command),
            output: Some(format!("{failed}{} failed in 0.10s\n", failing.len())),
            failed: Some(true),
            ..Default::default()
        };
        answer(&hub, &req).text
    };
    let clean = |r: &Run| r.tree == testruns::clean_tree_id(&r.head);
    let (new, old) = ("test_new.py::test_new", "test_old.py::test_old");
    let there = |d: &Path| format!("cd {} && pytest -q", d.display());

    // From the base checkout, the tests of the change: evidence about the change only.
    let said = ask("a", &base, there(&change), &[new, old]);
    assert!(!said.contains("fails on the base too") && !said.contains("flaky:"), "{said}");
    let runs = testruns::runs(&base);
    assert_eq!((runs.len(), clean(&runs[0])), (1, false), "{runs:?}");
    assert_eq!((runs[0].cmd.as_str(), runs[0].cwd.as_str()), ("pytest -q", ""), "runs again from its own folder");
    // Where it ran can't be told: no run is kept.
    ask("a", &base, "cd $CHANGE && pytest -q".into(), &[new]);
    assert_eq!(testruns::runs(&base).len(), 1);

    // A run an older gittem kept for the wrong checkout doesn't count.
    let head = crate::git::read_trimmed(&base, &["rev-parse", "HEAD"]).unwrap();
    let wrong = Run { v: 0, tree: testruns::clean_tree_id(&head), head, failed: vec![old.into()], ..runs[0].clone() };
    testruns::append(&base, &wrong);
    let said = ask("b", &change, "pytest -q".into(), &[new, old]);
    assert!(!said.contains("fails on the base too"), "{said}");

    // The other way round, from the change, the tests of the base: these do say something about
    // it, but never that a test it doesn't have fails there.
    ask("b", &change, there(&base), &[new, old]);
    let runs = testruns::runs(&base);
    assert!(clean(runs.last().unwrap()), "{runs:?}");
    let said = ask("c", &change, "pytest -q".into(), &[new, old]);
    assert!(said.contains(&format!("`{old}`: fails on the base too")), "{said}");
    assert!(said.contains(&format!("`{new}`: this change's")), "{said}");
    std::fs::remove_dir_all(&top).unwrap();
}
