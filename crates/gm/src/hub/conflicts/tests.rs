//! Predicting conflicts between pieces of work in scratch repositories.

use super::*;

#[test]
fn hunks() {
    let diff = "diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n@@ -10,3 +10,4 @@ def f\n@@ -40,0 +42 @@\ndiff --git a/n.py b/n.py\nnew file mode 100644\n@@ -0,0 +1,3 @@\n";
    let mut d = Diff::default();
    parse_hunks(diff, &mut d);
    assert_eq!(d.files["x.py"].iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(), vec![(10, 12), (40, 40)]);
    assert!(d.added.contains_key("n.py"));
    assert!(near((10, 12, 0), (13, 20, 1)));
    assert!(!near((10, 12, 0), (14, 22, 1)));
}

#[test]
fn shifting() {
    // The target inserted 2 lines after line 5 and replaced lines 20-21 with 1 line.
    let m = vec![(5, 0, 6, 2), (20, 2, 22, 1)];
    assert_eq!(shift(3, &m), 3);
    assert_eq!(shift(10, &m), 12);
    assert_eq!(shift(21, &m), 22);
    assert_eq!(shift(30, &m), 31);
}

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
fn a_default_branch_that_appears_later_is_compared_with() {
    let d = std::env::temp_dir().join(format!("gm-newbase-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    let write = |n: u32| std::fs::write(d.join("app.py"), format!("def rate():\n    return {n}\n")).unwrap();
    git(&d, &["init", "-q", "-b", "main"]);
    write(1);
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "init"]);
    git(&d, &["checkout", "-qb", "feature"]);
    write(2);
    git(&d, &["commit", "-qam", "feature"]);
    let report = || {
        let base = crate::hub::worktrees::default_branch(&d);
        let wts: Vec<Worktree> = crate::hub::worktrees::list(&d)
            .iter()
            .map(|l| crate::hub::worktrees::inspect(l, base.as_deref(), None))
            .collect();
        compute("gm-newbase", &d, base.as_deref(), &wts, &[], &|_| 0)
    };
    let before = report();
    assert_eq!((before.base.as_deref(), before.work[0].base_conflicts.len()), (Some("main"), 0));

    // A remote appears, and its main changed the same line.
    git(&d, &["checkout", "-q", "main"]);
    write(3);
    git(&d, &["commit", "-qam", "theirs"]);
    git(&d, &["remote", "add", "origin", "https://example.com/acme/app.git"]);
    git(&d, &["update-ref", "refs/remotes/origin/main", "main"]);
    git(&d, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
    git(&d, &["reset", "-q", "--hard", "HEAD~1"]);
    git(&d, &["checkout", "-q", "feature"]);
    let after = report();
    assert_eq!(after.base.as_deref(), Some("origin/main"));
    assert_eq!(after.work[0].base_conflicts, ["app.py"]);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn pull_requests_count_whatever_the_remote_is_called() {
    let d = std::env::temp_dir().join(format!("gm-remote-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    git(&d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("app.py"), "a = 1\n").unwrap();
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "init"]);
    git(&d, &["remote", "add", "upstream", "https://example.com/acme/app.git"]);
    git(&d, &["update-ref", "refs/remotes/upstream/main", "main"]);
    git(&d, &["checkout", "-qb", "fix"]);
    std::fs::write(d.join("app.py"), "a = 2\n").unwrap();
    git(&d, &["commit", "-qam", "fix"]);
    git(&d, &["update-ref", "refs/remotes/upstream/fix", "fix"]);
    git(&d, &["checkout", "-q", "main"]);
    git(&d, &["branch", "-qD", "fix"]);
    let pr = ChangeRequest {
        number: 7,
        title: "Fix".into(),
        url: String::new(),
        author: "ann".into(),
        state: "open".into(),
        branch: "fix".into(),
        base: "main".into(),
        created_at: String::new(),
        updated_at: String::new(),
        additions: 1,
        deletions: 1,
        review: "none".into(),
        checks: "none".into(),
        labels: vec![],
        head_sha: String::new(),
    };
    let rep = compute("gm-remote", &d, Some("upstream/main"), &[], &[pr], &|_| 0);
    assert_eq!(
        rep.work.iter().map(|w| (w.id.as_str(), w.target.as_str())).collect::<Vec<_>>(),
        [("pr:7", "upstream/main")]
    );
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn a_new_files_uses_are_read() {
    let d = std::env::temp_dir().join(format!("gm-newfile-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("report.py"),
        "from app.config import load_settings\n\ndef build_report():\n    return load_settings()\n",
    )
    .unwrap();
    std::fs::write(d.join("blob.bin"), b"load_settings\0\x01").unwrap();
    let mut names = breaks::Uses::default();
    read_new_file(&d.join("report.py"), "report.py", &mut names);
    read_new_file(&d.join("blob.bin"), "blob.bin", &mut names);
    names.settle();
    let (file, line) = names.uses("load_settings").expect("the new file uses it");
    assert_eq!((&**file, *line), ("report.py", 1));
    // What it defines isn't a use of something removed elsewhere.
    assert!(names.uses("build_report").is_none());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn hotspot_kinds() {
    assert_eq!(hotspot_kind("web/pnpm-lock.yaml").0, "lockfile");
    assert_eq!(hotspot_kind("app/migrations/0042_x.py").0, "migration");
    assert_eq!(hotspot_kind("CHANGELOG.md").0, "changelog");
    assert_eq!(hotspot_kind("src/nav.ts").0, "registry");
}

/// Two branches add a revision after the same one, a third goes on from another head: the pair is
/// told, with the fix for each, before either merges; when one has, the other is told by its base.
#[test]
fn migrations_on_one_parent_are_caught_in_flight() {
    let d = std::env::temp_dir().join(format!("gm-migrations-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(d.join("db/versions")).unwrap();
    let d = d.canonicalize().unwrap();
    let add = |at: &Path, id: &str, down: &str| {
        std::fs::write(
            at.join(format!("db/versions/{id}.py")),
            format!("revision = \"{id}\"\ndown_revision = {down}\n"),
        )
        .unwrap()
    };
    git(&d, &["init", "-q", "-b", "main"]);
    std::fs::write(d.join("db/env.py"), "").unwrap();
    std::fs::write(d.join(".gitignore"), "wt-*\n").unwrap();
    add(&d, "a1", "None");
    add(&d, "b2", "\"a1\"");
    add(&d, "z1", "None");
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "init"]);
    let wt = |name: &str| {
        let at = d.join(format!("wt-{name}"));
        git(&d, &["worktree", "add", "-q", "-b", name, at.to_str().unwrap()]);
        at
    };
    let (isbn, stock, other) = (wt("isbn"), wt("stock"), wt("other"));
    // One committed, one still untracked.
    add(&isbn, "c3", "\"b2\"");
    git(&isbn, &["add", "-A"]);
    git(&isbn, &["commit", "-qm", "isbn"]);
    add(&stock, "d3", "\"b2\"");
    add(&other, "z2", "\"z1\"");
    let project = format!("gm-migrations-{}", d.display());
    let report = || {
        let base = crate::hub::worktrees::default_branch(&d);
        let wts: Vec<Worktree> = crate::hub::worktrees::list(&d)
            .iter()
            .map(|l| crate::hub::worktrees::inspect(l, base.as_deref(), None))
            .collect();
        compute(&project, &d, base.as_deref(), &wts, &[], &|_| 0)
    };
    let r = report();
    let [c] = r.migrations.as_slice() else { panic!("{:?}", r.migrations) };
    let (f, with) = c.seen_by(&|id| Path::new(id) == isbn).unwrap();
    assert_eq!(with.map(Path::new), Some(stock.as_path()));
    assert_eq!(f.fix, "in `db/versions/c3.py`, set `down_revision = \"d3\"` (it is `\"b2\"`)");
    assert!(c.seen_by(&|id| Path::new(id) == other).is_none());
    let events = migrations::events(&r);
    assert_eq!(events.len(), 1);
    assert!(events[0].1.0.contains(&"stock".to_string()), "both branches hear it: {events:?}");

    git(&d, &["merge", "-q", "isbn"]);
    let r = report();
    let [c] = r.migrations.as_slice() else { panic!("{:?}", r.migrations) };
    assert_eq!((c.b.as_deref(), c.target.as_str()), (None, "main"));
    let said = c.for_a.say("`main`", true);
    assert!(said.contains("`git rebase main`") && said.contains("set `down_revision = \"c3\"`"), "{said}");
    // Rebased and still on its old parent: `gm base` says it, until it's moved.
    git(&stock, &["merge", "-q", "main"]);
    assert_eq!(crate::migrations::against_base(&stock, "main").len(), 1);
    add(&stock, "d3", "\"c3\"");
    assert!(crate::migrations::against_base(&stock, "main").is_empty());
    std::fs::remove_dir_all(&d).ok();
}

#[test]
fn generated_files_are_listed_apart_where_merges_regenerate_them() {
    let d = std::env::temp_dir().join(format!("gm-regenerated-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(d.join(".gittem")).unwrap();
    let d = d.canonicalize().unwrap();
    git(&d, &["init", "-q", "-b", "main"]);
    let yaml =
        "generators: [{name: titles, run: cp books.txt titles.txt, inputs: [books.txt], outputs: [titles.txt]}]\n";
    for (f, t) in [(crate::generate::CONFIG_FILE, yaml), (".gitignore", "wt-*\n"), ("titles.txt", "a\n")] {
        std::fs::write(d.join(f), t).unwrap();
    }
    git(&d, &["add", "-A"]);
    git(&d, &["commit", "-qm", "init"]);
    for name in ["one", "two", "three"] {
        let at = d.join(format!("wt-{name}"));
        git(&d, &["worktree", "add", "-q", "-b", name, at.to_str().unwrap()]);
        std::fs::write(at.join("titles.txt"), name).unwrap();
    }
    let report = |project: &str| {
        let base = crate::hub::worktrees::default_branch(&d);
        let wts: Vec<Worktree> = crate::hub::worktrees::list(&d)
            .iter()
            .map(|l| crate::hub::worktrees::inspect(l, base.as_deref(), None))
            .collect();
        compute(&format!("{project}-{}", d.display()), &d, base.as_deref(), &wts, &[], &|_| 0)
    };
    let r = report("off");
    assert_eq!((r.overlaps.len(), r.regenerated.len()), (3, 0));
    assert!(r.hotspots[0].advice.contains("generator `titles`"), "{}", r.hotspots[0].advice);
    let all = crate::generate::load(&d, &crate::generate::Files::read(&d), false).unwrap().generators;
    crate::generate::merges::on(&d, &all).unwrap();
    let r = report("on");
    assert!(r.overlaps.is_empty() && r.hotspots.is_empty(), "{:?}", r.overlaps);
    assert_eq!((r.regenerated[0].path.as_str(), r.regenerated[0].work.len()), ("titles.txt", 3));
    std::fs::remove_dir_all(&d).ok();
}
