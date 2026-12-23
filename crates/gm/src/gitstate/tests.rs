//! Kept answers against what git itself says, after every kind of change.

use super::*;

/// A repository with a few files, watched by nothing: each test tells what was written.
struct Repo(PathBuf);

impl Repo {
    fn new() -> Repo {
        let root = std::env::temp_dir().join(format!("gm-gitstate-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let r = Repo(root.canonicalize().unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        for f in ["shop/cart.py", "shop/till.py", "README.md"] {
            r.write(f, "one\ntwo\nthree\n");
        }
        r.write(".gitignore", "*.log\n");
        r.commit("init");
        r
    }

    fn git(&self, args: &[&str]) -> String {
        let id = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        let o = std::process::Command::new("git").arg("-C").arg(&self.0).args(id).args(args).output().unwrap();
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    }

    fn commit(&self, what: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", what]);
        touched_git(&self.0, true);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.0.join(rel);
        let made = !p.exists();
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
        touched(&p, if made { Change::Made } else { Change::Content });
    }

    fn remove(&self, rel: &str) {
        std::fs::remove_file(self.0.join(rel)).unwrap();
        touched(&self.0.join(rel), Change::Made);
    }

    /// The kept answers are what git says now.
    fn agrees(&self, when: &str) {
        let sorted = |s: &str| {
            let mut v: Vec<String> = entries(s).iter().map(|e| format!("{} {} {:?}", e.code, e.path, e.old)).collect();
            v.sort();
            v
        };
        let git = self.git(STATUS);
        assert_eq!(sorted(&status(&self.0).unwrap()), sorted(&git), "{when}");
        let mut git = nul_list(&self.git(&["ls-files", "-z", "--others", "--exclude-standard"]));
        git.sort();
        assert_eq!(*files(&self.0, || panic!("the status has them")).unwrap(), git, "{when}");
        assert_eq!(head(&self.0).unwrap(), self.git(&["rev-parse", "HEAD"]).trim(), "{when}");
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        unwatched(&self.0);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn keeps_the_list_until_the_watcher_sees_a_change() {
    let root = std::env::temp_dir().join(format!("gm-untracked-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    let calls = std::cell::Cell::new(0);
    let list = || {
        calls.set(calls.get() + 1);
        Some(vec![format!("new-{}.txt", calls.get())])
    };
    // Not watched: listed every time.
    files(&root, list);
    files(&root, list);
    assert_eq!(calls.get(), 2);
    watching(&root);
    let a = files(&root, list).unwrap();
    let b = files(&root, list).unwrap();
    assert_eq!((calls.get(), &a, &b), (3, &a, &a), "kept while nothing changed");
    touched(&root.join("src/other.rs"), Change::Made);
    assert_eq!(files(&root, list).unwrap()[0], "new-4.txt", "listed again after a change");
    touched(Path::new("/somewhere/else.rs"), Change::Made);
    files(&root, list);
    assert_eq!(calls.get(), 4, "a change elsewhere doesn't count");
    touched_all();
    files(&root, list);
    assert_eq!(calls.get(), 5);
    unwatched(&root);
    files(&root, list);
    files(&root, list);
    assert_eq!(calls.get(), 7);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_status_is_kept_until_something_is_written() {
    let r = Repo::new();
    watching(&r.0);
    // More than once: the watcher's own test may be running, and slow, or tell all to ask again.
    let shared = || Arc::ptr_eq(&status(&r.0).unwrap(), &status(&r.0).unwrap());
    assert!((0..200).any(|_| shared()));
    r.write("README.md", "changed\n");
    r.agrees("after the edit");
    assert_eq!(&*status(&r.0).unwrap(), " M README.md\0");
}

#[test]
fn what_is_kept_follows_every_kind_of_change() {
    let r = Repo::new();
    watching(&r.0);
    r.agrees("at first");
    r.write("README.md", "changed\n");
    r.agrees("an edit");
    r.write("shop/cart.py", "one\n");
    r.agrees("a second edit");
    r.write("README.md", "one\ntwo\nthree\n");
    r.agrees("an edit taken back");
    r.write("shop/new.py", "new\n");
    r.agrees("a new file");
    r.write("notes.md", "new\n");
    r.agrees("a new file at the top");
    r.remove("shop/new.py");
    r.agrees("a new file gone again");
    r.write("shop/new.py", "new\n");
    r.write("shop/toys/robot.py", "new\n");
    r.agrees("a new folder in one git knows");
    r.write("shop/toys/bear.py", "new\n");
    r.agrees("another file in it");
    r.write("stock/shelf.py", "new\n");
    r.write("stock/deep/box.py", "new\n");
    r.agrees("a new folder");
    r.remove("stock/shelf.py");
    r.remove("stock/deep/box.py");
    r.agrees("a new folder emptied");
    r.write("shop/debug.log", "x\n");
    r.agrees("an ignored file");
    r.remove("shop/till.py");
    r.agrees("a deletion");
    std::fs::rename(r.0.join("shop"), r.0.join("store")).unwrap();
    touched(&r.0.join("shop"), Change::Made);
    touched(&r.0.join("store"), Change::Made);
    r.agrees("a folder renamed");
    r.git(&["add", "-A"]);
    touched_git(&r.0, false);
    r.agrees("staged, with renames");
    r.write("store/cart.py", "again\n");
    r.agrees("staged, then edited");
    r.commit("all of it");
    r.agrees("a commit");
    r.write(".gitignore", "*.txt\n");
    touched(&r.0.join(".gitignore"), Change::Ignores);
    r.agrees("other ignore rules");
    r.git(&["stash", "-q", "-u"]);
    r.git(&["switch", "-qc", "other"]);
    touched_git(&r.0, true);
    touched(&r.0.join(".gitignore"), Change::Ignores);
    r.agrees("another branch");
}

#[test]
fn the_changes_since_a_commit_are_what_git_diff_lists() {
    let r = Repo::new();
    let base = r.git(&["rev-parse", "HEAD"]).trim().to_string();
    watching(&r.0);
    let same = |when: &str, names: &[&str]| {
        let mut git = nul_list(&r.git(&["diff", "--name-only", "--no-renames", "-z", &base]));
        git.sort();
        assert_eq!(changed_since(&r.0, &base).unwrap(), git, "{when}");
        assert_eq!(git, names, "{when}");
    };
    same("nothing", &[]);
    r.write("README.md", "changed\n");
    r.write("shop/new.py", "new\n");
    same("an edit; new files aren't in it", &["README.md"]);
    r.commit("first");
    r.write("shop/cart.py", "one\n");
    same("committed and not", &["README.md", "shop/cart.py", "shop/new.py"]);
    r.write("README.md", "one\ntwo\nthree\n");
    same("taken back since the commit", &["shop/cart.py", "shop/new.py"]);
    std::fs::rename(r.0.join("shop/till.py"), r.0.join("shop/desk.py")).unwrap();
    r.git(&["add", "-A"]);
    touched_git(&r.0, false);
    same("a staged rename", &["shop/cart.py", "shop/desk.py", "shop/new.py", "shop/till.py"]);
}

#[test]
fn dirty_names_each_new_file_and_both_names_of_a_renamed_one() {
    let r = Repo::new();
    watching(&r.0);
    r.write("stock/a.py", "a\n");
    r.write("stock/b.py", "b\n");
    r.git(&["mv", "shop/till.py", "shop/desk.py"]);
    touched_git(&r.0, false);
    let mut d = dirty(&r.0).unwrap();
    d.sort();
    assert_eq!(d, ["shop/desk.py", "shop/till.py", "stock/a.py", "stock/b.py"]);
}

#[test]
fn an_answer_about_refs_is_kept_until_one_moves() {
    let r = Repo::new();
    let n = std::cell::Cell::new(0);
    let ask = || {
        by_refs(&r.0, "tip", || {
            n.set(n.get() + 1);
            Some(n.get().to_string())
        })
    };
    assert_eq!((ask(), ask()), (Some("1".into()), Some("2".into())), "not watched");
    watching(&r.0);
    // Other tests move refs too: more than once is possible, never kept past a move.
    let a = ask().unwrap();
    refs_touched();
    assert_ne!(ask().unwrap(), a);
}
