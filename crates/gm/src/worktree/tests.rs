//! Tests of worktree creation, setup, removal and templates, against real git repositories.
use super::*;

fn sh(dir: &Path, args: &[&str]) -> String {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

/// origin + a clone with a setup step that records each time it runs.
fn fixture(tag: &str) -> (PathBuf, Repo) {
    let base = std::env::temp_dir().join(format!("gm-wt-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (origin, work) = (base.join("origin.git"), base.join("app"));
    std::fs::create_dir_all(&work).unwrap();
    sh(&base, &["init", "-q", "--bare", origin.to_str().unwrap()]);
    sh(&work, &["init", "-q"]);
    std::fs::create_dir_all(work.join(".gittem")).unwrap();
    std::fs::write(
        work.join(".gittem/worktrees.yaml"),
        "steps:\n  - name: deps\n    run: mkdir -p deps && cp lock.txt deps/ && echo ran >> \"$GITTEM_MAIN_CHECKOUT/../runs.log\"\n    inputs: [lock.txt]\n    outputs: [deps]\nteardown:\n  - echo down >> \"$GITTEM_MAIN_CHECKOUT/../teardown.log\"\n",
    )
    .unwrap();
    std::fs::write(work.join("lock.txt"), "v1").unwrap();
    std::fs::write(work.join(".gitignore"), "deps/\n.env\n").unwrap();
    for n in 0..30 {
        std::fs::write(work.join(format!("f{n}.txt")), format!("{n}")).unwrap();
    }
    sh(&work, &["add", "."]);
    sh(&work, &["commit", "-qm", "init"]);
    sh(&work, &["remote", "add", "origin", origin.to_str().unwrap()]);
    sh(&work, &["push", "-q", "origin", "main"]);
    sh(&work, &["fetch", "-q", "origin"]);
    sh(&work, &["remote", "set-head", "origin", "main"]);
    std::fs::write(work.join(".env"), "LOCAL=1").unwrap();
    let mut repo = Repo::discover(&work).unwrap();
    repo.state = base.join("state");
    (base, repo)
}

fn runs(base: &Path) -> usize {
    std::fs::read_to_string(base.join("runs.log")).unwrap_or_default().lines().count()
}

/// Whether copy-on-write copies work where the tests make their repositories. They don't on ext4
/// or tmpfs (most Linux machines and CI runners): there `new` checks out instead, which
/// `new_checks_out_when_the_template_cant_be_copied` covers, and the tests of copies say they
/// were skipped. Point `TMPDIR` at btrfs or XFS to run them on Linux.
fn copies_work(base: &Path) -> bool {
    let (src, dst) = (base.join("cow-probe"), base.join("cow-probe-copy"));
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("f"), "x").unwrap();
    let ok = cow::copy(&src, &dst);
    let _ = std::fs::remove_dir_all(&src);
    let _ = std::fs::remove_dir_all(&dst);
    if let Err(e) = &ok {
        eprintln!("skipped: no copy-on-write copies in {}: {e}", base.display());
    }
    ok.is_ok()
}

#[test]
fn new_copies_the_template_and_reruns_only_what_changed() {
    let (base, repo) = fixture("new");
    if !copies_work(&base) {
        return;
    }
    let nolog = |_: &str| {};
    let c = new(&repo, &NewOpts { branch: "feat/a".into(), ..Default::default() }, &nolog).unwrap();
    // The template ran the step once; the copy didn't need to.
    assert_eq!(runs(&base), 1);
    let t = repo.template().unwrap();
    assert!(!Path::new(&t.root).join(".git").is_dir(), "the template's .git is a file");
    assert!(
        !sh(&repo.main, &["worktree", "list"]).contains("template"),
        "the template is hidden from git worktree list"
    );
    let p = PathBuf::from(&c.path);
    assert_eq!(c.path, repo.root(&Config::default()).join("feat-a").to_string_lossy());
    assert_eq!(sh(&p, &["symbolic-ref", "--short", "HEAD"]).trim(), "feat/a");
    assert_eq!(sh(&p, &["status", "--porcelain"]), "", "nothing looks changed");
    assert_eq!(std::fs::read_to_string(p.join("deps/lock.txt")).unwrap(), "v1");
    assert_eq!(std::fs::read_to_string(p.join(".env")).unwrap(), "LOCAL=1", "local env file copied");
    if c.how == "copy" {
        assert!(c.notes.iter().any(|n| n.starts_with("index carried over (33/33")), "{:?}", c.notes);
    }
    assert_eq!(c.port_offset, 10);
    // A branch that changes the step's input reruns it.
    sh(&p, &["commit", "-qm", "x", "--allow-empty"]);
    std::fs::write(repo.main.join("lock.txt"), "v2").unwrap();
    sh(&repo.main, &["commit", "-qam", "lock v2"]);
    sh(&repo.main, &["branch", "lock-v2"]);
    let c2 = new(&repo, &NewOpts { branch: "lock-v2".into(), ..Default::default() }, &nolog).unwrap();
    assert_eq!(c2.steps.len(), 1);
    assert_eq!(c2.steps[0].why, "inputs changed");
    assert_eq!(std::fs::read_to_string(Path::new(&c2.path).join("deps/lock.txt")).unwrap(), "v2");
    assert_eq!(runs(&base), 2);
    assert_eq!(c2.port_offset, 20);
    // The branch can't be checked out twice.
    assert!(new(&repo, &NewOpts { branch: "feat/a".into(), ..Default::default() }, &nolog).is_err());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn new_checks_out_when_the_template_cant_be_copied() {
    let (base, repo) = fixture("plain");
    NO_COPIES.with(|c| c.set(true));
    let nolog = |_: &str| {};
    build_template(&repo, &repo.config(false).unwrap().0, &nolog).unwrap();
    assert_eq!(runs(&base), 1);
    let hook = repo.common.join("hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        format!("#!/bin/sh\necho \"$3 $(git symbolic-ref --short HEAD)\" >> {}\n", base.join("hook.log").display()),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let c = new(&repo, &NewOpts { branch: "feat/plain".into(), ..Default::default() }, &nolog).unwrap();
    assert_eq!(c.how, "checkout");
    assert!(c.notes.iter().any(|n| n.starts_with("plain checkout: copies are off")), "says why: {:?}", c.notes);
    let p = PathBuf::from(&c.path);
    assert_eq!(sh(&p, &["symbolic-ref", "--short", "HEAD"]).trim(), "feat/plain");
    assert_eq!(sh(&p, &["status", "--porcelain"]), "", "nothing looks changed");
    assert_eq!(std::fs::read_to_string(p.join("deps/lock.txt")).unwrap(), "v1", "the step ran in the worktree");
    assert_eq!(c.steps.len(), 1);
    assert_eq!(runs(&base), 2);
    assert_eq!(std::fs::read_to_string(p.join(".env")).unwrap(), "LOCAL=1", "local env file copied");
    assert_eq!(std::fs::read_to_string(base.join("hook.log")).unwrap().trim(), "1 feat/plain", "git ran the hook once");
    NO_COPIES.with(|c| c.set(false));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn post_checkout_hook_runs_without_a_checkout() {
    let (base, repo) = fixture("hook");
    if !copies_work(&base) {
        return;
    }
    let nolog = |_: &str| {};
    build_template(&repo, &repo.config(false).unwrap().0, &nolog).unwrap();
    let hook = repo.common.join("hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(
        &hook,
        format!(
            "#!/bin/sh\necho \"$1 $2 $3 $(git symbolic-ref --short HEAD)\" >> {}\n",
            base.join("hook.log").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let c = new(&repo, &NewOpts { branch: "hooked".into(), ..Default::default() }, &nolog).unwrap();
    let at = sh(&repo.main, &["rev-parse", "origin/main"]).trim().to_string();
    assert_eq!(
        std::fs::read_to_string(base.join("hook.log")).unwrap().trim(),
        format!("{at} {at} 1 hooked"),
        "run once, as git checkout runs it, on the new branch"
    );
    assert!(!c.notes.iter().any(|n| n.contains("hook failed")), "{:?}", c.notes);
    // A failing hook is reported; the worktree stays.
    std::fs::write(&hook, "#!/bin/sh\necho nope >&2\nexit 3\n").unwrap();
    let c = new(&repo, &NewOpts { branch: "hooked-2".into(), ..Default::default() }, &nolog).unwrap();
    assert!(c.notes.iter().any(|n| n.starts_with("the post-checkout hook failed")), "{:?}", c.notes);
    assert_eq!(sh(Path::new(&c.path), &["symbolic-ref", "--short", "HEAD"]).trim(), "hooked-2");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn remove_restore_and_trash() {
    let (base, repo) = fixture("rm");
    let nolog = |_: &str| {};
    let c =
        new(&repo, &NewOpts { branch: "work".into(), by: Some("test".into()), ..Default::default() }, &nolog).unwrap();
    let p = PathBuf::from(&c.path);
    std::fs::write(p.join("f1.txt"), "edited").unwrap();
    let err = remove(&repo, &p, &RemoveOpts::default(), &nolog).unwrap_err().to_string();
    assert!(err.contains("1 uncommitted"), "{err}");
    let r = remove(&repo, &p, &RemoveOpts { force: true, delete_branch: true, ..Default::default() }, &nolog).unwrap();
    assert!(!p.exists());
    assert_eq!(std::fs::read_to_string(base.join("teardown.log")).unwrap().trim(), "down");
    assert!(!sh(&repo.main, &["worktree", "list"]).contains("work"));
    assert!(r.branch_deleted, "no commits of its own: nothing lost");
    let id = r.trash.unwrap();
    assert_eq!(trash(&repo).len(), 1);
    let back = restore(&repo, &id).unwrap();
    assert_eq!((back.path, back.notes), (c.path.clone(), Vec::<String>::new()));
    assert_eq!(std::fs::read_to_string(p.join("f1.txt")).unwrap(), "edited", "uncommitted change back");
    assert_eq!(sh(&p, &["symbolic-ref", "--short", "HEAD"]).trim(), "work", "branch recreated");
    assert!(sh(&repo.main, &["worktree", "list"]).contains("work"));
    assert!(trash(&repo).is_empty());
    assert!(repo.slot_peek(&p).is_some_and(|s| s > 0), "its services get ports of their own again");
    assert!(repo.meta_for(&p).is_some_and(|m| m.by.as_deref() == Some("test")), "who made it comes back too");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn a_name_never_means_the_worktree_around_a_folder() {
    let (base, repo) = fixture("names");
    let add = |branch: &str, dir: &str| {
        let p = base.join(dir);
        sh(&repo.main, &["worktree", "add", "-q", "-b", branch, p.to_str().unwrap()]);
        p.canonicalize().unwrap()
    };
    let (here, docs) = (add("checkout", "wt/checkout"), add("docs", "wt/docs"));
    for d in [&here, &repo.main] {
        std::fs::create_dir_all(d.join("docs/deep")).unwrap();
        assert_eq!(resolve(&repo, d, "docs").unwrap(), docs, "from {}", d.display());
    }
    let err = |cwd: &Path, t: &str| resolve(&repo, cwd, t).unwrap_err().to_string();
    assert!(err(&here, "./docs").contains("it's a folder in"), "{}", err(&here, "./docs"));
    assert!(err(&here, "docs/deep").contains("no worktree named docs/deep"));
    assert!(err(&here, "nothing").contains("no worktree named nothing"));
    // By path, and the one around when that's what was asked for.
    assert_eq!(resolve(&repo, &here, "../docs").unwrap(), docs);
    assert_eq!(resolve(&repo, &repo.main, docs.to_str().unwrap()).unwrap(), docs);
    assert_eq!(resolve(&repo, &here.join("docs/deep"), ".").unwrap(), here);
    // One worktree's branch is another's folder.
    let other = add("feat", "wt/web");
    let web = add("web", "wt/feat-web");
    let e = err(&repo.main, "web");
    assert!(e.contains(other.to_str().unwrap()) && e.contains(web.to_str().unwrap()), "{e}");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn restore_after_the_branch_moved() {
    let (base, repo) = fixture("moved");
    let nolog = |_: &str| {};
    let c = new(&repo, &NewOpts { branch: "fix".into(), no_setup: true, ..Default::default() }, &nolog).unwrap();
    let p = PathBuf::from(&c.path);
    let commit_elsewhere = |file: &str| {
        sh(&repo.main, &["checkout", "-q", "fix"]);
        std::fs::write(repo.main.join(file), "x").unwrap();
        sh(&repo.main, &["add", file]);
        sh(&repo.main, &["commit", "-qm", file]);
        sh(&repo.main, &["checkout", "-q", "main"]);
    };
    // Nothing uncommitted: the branch as it is now.
    let id = remove(&repo, &p, &RemoveOpts::default(), &nolog).unwrap().trash.unwrap();
    commit_elsewhere("one.txt");
    let r = restore(&repo, &id).unwrap();
    assert_eq!(sh(&p, &["status", "--porcelain"]), "");
    assert_eq!(sh(&p, &["symbolic-ref", "--short", "HEAD"]).trim(), "fix");
    assert!(p.join("one.txt").is_file() && r.notes[0].starts_with("fix has moved from "), "{:?}", r.notes);
    // With changes: on the commit they were made on, and the commands it names bring them over.
    std::fs::write(p.join("f1.txt"), "edited").unwrap();
    std::fs::write(p.join("new.txt"), "new").unwrap();
    let was = sh(&p, &["rev-parse", "HEAD"]);
    let force = RemoveOpts { force: true, ..Default::default() };
    let id = remove(&repo, &p, &force, &nolog).unwrap().trash.unwrap();
    commit_elsewhere("two.txt");
    let r = restore(&repo, &id).unwrap();
    assert_eq!(sh(&p, &["status", "--porcelain"]), " M f1.txt\n?? new.txt\n");
    assert_eq!(sh(&p, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(), "HEAD", "on no branch");
    assert_eq!(sh(&p, &["rev-parse", "HEAD"]), was);
    let how = r.notes[0].split("run there: ").nth(1).unwrap();
    for c in how.split(" && ") {
        sh(&p, &c.split(' ').skip(1).collect::<Vec<_>>());
    }
    assert_eq!(sh(&p, &["status", "--porcelain"]), " M f1.txt\n?? new.txt\n");
    assert!(p.join("two.txt").is_file());
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn remove_refuses_when_git_cannot_say_what_changed() {
    let (base, repo) = fixture("rm-status");
    let nolog = |_: &str| {};
    let c = new(&repo, &NewOpts { branch: "work".into(), ..Default::default() }, &nolog).unwrap();
    let p = PathBuf::from(&c.path);
    std::fs::write(p.join("f1.txt"), "edited").unwrap();
    let index = sh(&p, &["rev-parse", "--path-format=absolute", "--git-path", "index"]);
    std::fs::write(index.trim(), "not an index").unwrap();
    let err = remove(&repo, &p, &RemoveOpts { purge: true, ..Default::default() }, &nolog).unwrap_err().to_string();
    assert!(err.contains("may have uncommitted changes: git status fails there"), "{err}");
    assert_eq!(std::fs::read_to_string(p.join("f1.txt")).unwrap(), "edited");
    remove(&repo, &p, &RemoveOpts { force: true, ..Default::default() }, &nolog).unwrap();
    assert!(!p.exists() && trash(&repo).len() == 1);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn setup_adopts_a_plain_worktree() {
    let (base, repo) = fixture("adopt");
    if !copies_work(&base) {
        return;
    }
    let nolog = |_: &str| {};
    build_template(&repo, &repo.config(false).unwrap().0, &nolog).unwrap();
    assert_eq!(runs(&base), 1);
    let plain = base.join("plain");
    sh(&repo.main, &["worktree", "add", "-q", "-b", "other", plain.to_str().unwrap()]);
    let c = setup_in(&repo, &plain.canonicalize().unwrap(), Some("orca".into()), false, &nolog).unwrap();
    assert!(plain.join("deps/lock.txt").is_file(), "installed folder copied: {:?}", c.notes);
    assert!(c.steps.is_empty(), "nothing left to run: {:?}", c.steps);
    assert_eq!(runs(&base), 1);
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn landed_needs_commits() {
    let (base, repo) = fixture("landed");
    let nolog = |_: &str| {};
    let c = new(&repo, &NewOpts { branch: "done".into(), no_setup: true, ..Default::default() }, &nolog).unwrap();
    let p = PathBuf::from(&c.path);
    assert!(landed(&repo, &[]).is_empty(), "fresh branch hasn't landed anything");
    // The base moves, and the branch with it.
    for (n, update) in [["merge", "-q", "origin/main"], ["rebase", "-q", "origin/main"]].iter().enumerate() {
        std::fs::write(repo.main.join("lock.txt"), format!("{n}")).unwrap();
        sh(&repo.main, &["commit", "-qam", "base"]);
        sh(&repo.main, &["push", "-q", "origin", "main"]);
        let before = sh(&p, &["rev-parse", "HEAD"]);
        sh(&p, update);
        assert_ne!(sh(&p, &["rev-parse", "HEAD"]), before);
        assert!(landed(&repo, &[]).is_empty(), "{update:?} is no commit of its own");
    }
    std::fs::write(p.join("new.txt"), "x").unwrap();
    sh(&p, &["add", "."]);
    sh(&p, &["commit", "-qm", "feature"]);
    sh(&p, &["push", "-q", "origin", "done:main"]);
    sh(&repo.main, &["fetch", "-q", "origin"]);
    let l = landed(&repo, &[]);
    assert_eq!(l.len(), 1);
    assert_eq!(l[0].2, "merged into origin/main");
    assert_eq!(landed(&repo, &["done".into()])[0].2, "pull request merged");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn branch_names_follow_git() {
    for ok in ["feature/login", "fix-1", "a.b", "user/x@y", "v1.2"] {
        assert!(super::valid_branch_name(ok), "{ok}");
        assert!(
            std::process::Command::new(crate::sysdetect::git())
                .args(["check-ref-format", "--branch", ok])
                .output()
                .unwrap()
                .status
                .success(),
            "git rejects {ok}"
        );
    }
    for bad in [
        "",
        "-x",
        "a..b",
        "a b",
        "a~1",
        "a^",
        "a:b",
        "a?",
        "a*",
        "a[b",
        "a\\b",
        "/a",
        "a/",
        "a//b",
        ".a",
        "a/.b",
        "a.lock",
        "a/b.lock/c",
        "a.",
        "a@{1}",
        "@",
        "a\u{7f}",
    ] {
        assert!(!super::valid_branch_name(bad), "{bad:?}");
        // `--branch` reads "@" as the current branch; as a new branch's name it's refused.
        assert!(
            bad == "@"
                || !std::process::Command::new(crate::sysdetect::git())
                    .args(["check-ref-format", "--branch", bad])
                    .output()
                    .unwrap()
                    .status
                    .success(),
            "git accepts {bad:?}"
        );
    }
}

/// Detaches every volume mounted under `base` when dropped, so a failing test leaves none behind.
#[cfg(target_os = "macos")]
struct Unmount(PathBuf);

#[cfg(target_os = "macos")]
impl Drop for Unmount {
    fn drop(&mut self) {
        let base = self.0.canonicalize().unwrap_or_else(|_| self.0.clone());
        let out = Command::new("/sbin/mount")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        for l in out.lines() {
            if let Some((_, rest)) = l.split_once(" on ")
                && let Some((m, _)) = rest.rsplit_once(" (")
                && Path::new(m).starts_with(&base)
            {
                let _ = image::detach(Path::new(m), true);
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn worktrees_on_a_disk_image() {
    image::IN_TESTS.with(|c| c.set(true));
    let (base, repo) = fixture("image");
    let _cleanup = Unmount(base.clone());
    let nolog = |_: &str| {};
    // A checkout this small gets a folder unless it asks for an image.
    assert!(!image::wanted(None, &repo.main));
    let yaml = repo.main.join(".gittem/worktrees.yaml");
    std::fs::write(&yaml, std::fs::read_to_string(&yaml).unwrap() + "store: image\n").unwrap();
    let t = build_template(&repo, &repo.config(false).unwrap().0, &nolog).unwrap();
    let timg = PathBuf::from(t.image.clone().expect("the template is a disk image"));
    assert!(timg.is_file());
    assert!(!image::is_mounted(Path::new(&t.root)), "detached once built");
    assert_eq!(runs(&base), 1);
    assert!(std::fs::read_to_string(repo.common.join("info/exclude")).unwrap().contains("/.metadata_never_index"));

    // A new worktree is the image's copy, mounted at its path, on its branch, with nothing changed.
    let c = new(&repo, &NewOpts { branch: "feat/img".into(), ..Default::default() }, &nolog).unwrap();
    let p = PathBuf::from(&c.path);
    assert!(image::is_mounted(&p), "{:?}", c.notes);
    assert!(c.notes.iter().any(|n| n == "index carried over with the image"), "{:?}", c.notes);
    assert_eq!(sh(&p, &["symbolic-ref", "--short", "HEAD"]).trim(), "feat/img");
    assert_eq!(sh(&p, &["status", "--porcelain"]), "", "nothing looks changed");
    assert_eq!(std::fs::read_to_string(p.join("deps/lock.txt")).unwrap(), "v1", "installed folder came with the image");
    assert_eq!(std::fs::read_to_string(p.join(".env")).unwrap(), "LOCAL=1");
    assert!(c.steps.is_empty(), "nothing to rerun: {:?}", c.steps);
    assert_eq!(runs(&base), 1);
    let m = repo.meta_for(&p).unwrap();
    let img = PathBuf::from(m.image.clone().unwrap());
    assert!(img.is_file());
    // `git worktree prune` keeps it while it's unmounted (after a restart).
    assert!(sh(&repo.main, &["worktree", "list", "--porcelain"]).contains("locked"));
    image::detach(&p, true).unwrap();
    sh(&repo.main, &["worktree", "prune"]);
    assert!(sh(&repo.main, &["worktree", "list"]).contains("feat-img"), "kept while unmounted");
    let (mounted, errors) = mount_all(&repo);
    assert_eq!((mounted, errors), (vec![p.clone()], Vec::<String>::new()));
    assert_eq!(sh(&p, &["status", "--porcelain"]), "");

    // Removed while unmounted: mounted again first, so its changes count and go to the trash with
    // its image; restored: mounted again with them.
    std::fs::write(p.join("f1.txt"), "edited").unwrap();
    image::detach(&p, true).unwrap();
    let err = remove(&repo, &p, &RemoveOpts::default(), &nolog).unwrap_err().to_string();
    assert!(err.contains("1 uncommitted"), "{err}");
    let r = remove(&repo, &p, &RemoveOpts { force: true, ..Default::default() }, &nolog).unwrap();
    assert!(!image::is_mounted(&p) && !p.exists(), "detached and gone");
    assert!(!img.exists(), "the image moved to the trash");
    let back = PathBuf::from(restore(&repo, &r.trash.unwrap()).unwrap().path);
    assert!(image::is_mounted(&back));
    assert_eq!(std::fs::read_to_string(back.join("f1.txt")).unwrap(), "edited", "uncommitted change back");
    assert_eq!(sh(&back, &["symbolic-ref", "--short", "HEAD"]).trim(), "feat/img");

    // The next generation starts from a copy of this one's image.
    std::fs::write(repo.main.join("lock.txt"), "v2").unwrap();
    sh(&repo.main, &["commit", "-qam", "lock v2"]);
    sh(&repo.main, &["push", "-q", "origin", "main"]);
    sh(&repo.main, &["fetch", "-q", "origin"]);
    let t2 = build_template(&repo, &repo.config(false).unwrap().0, &nolog).unwrap();
    assert_eq!((t2.generation, t2.how.as_str()), (2, "copy"));
    assert!(t2.image.as_deref().is_some_and(|i| Path::new(i).is_file()));
    assert!(!timg.exists(), "the old generation's image is deleted");
    let c2 = new(&repo, &NewOpts { branch: "v2".into(), ..Default::default() }, &nolog).unwrap();
    assert_eq!(std::fs::read_to_string(Path::new(&c2.path).join("deps/lock.txt")).unwrap(), "v2");
    assert_eq!(sh(Path::new(&c2.path), &["status", "--porcelain"]), "");

    // Purged: detached and its image deleted.
    let img2 = PathBuf::from(repo.meta_for(Path::new(&c2.path)).unwrap().image.unwrap());
    remove(&repo, Path::new(&c2.path), &RemoveOpts { purge: true, ..Default::default() }, &nolog).unwrap();
    assert!(!img2.exists() && !Path::new(&c2.path).exists());
    remove(&repo, &back, &RemoveOpts { force: true, purge: true, ..Default::default() }, &nolog).unwrap();
}

#[test]
fn build_tools_are_detected_once_per_tree() {
    let base = std::env::temp_dir().join(format!("gm-wt-kinds-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    for f in [
        "Cargo.lock",
        "Cargo.toml",
        "fuzz/Cargo.lock",
        "vendor/x/Cargo.lock",
        "svc/go.sum",
        "svc/go.mod",
        "svc/tools/go.sum",
        "testdata/m/go.sum",
        "web/Gemfile.lock",
        "android/gradlew",
        "android/settings.gradle.kts",
        "examples/js/package-lock.json",
        "uv.lock",
    ] {
        let p = base.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "x").unwrap();
    }
    sh(&base, &["init", "-q"]);
    sh(&base, &["add", "."]);
    let st = steps::steps(&base, &Config::default());
    let names: Vec<&str> = st.iter().map(|s| s.name.as_str()).collect();
    // Node and Python as before (an example's lockfile included); one of each build tool, at
    // the top of its tree and outside vendored and test folders.
    assert_eq!(names, vec!["cargo", "gradle android", "npm examples/js", "go svc", "uv", "bundler web"]);
    let cargo = &st[0];
    assert_eq!(
        (cargo.run.as_str(), cargo.outputs.clone(), cargo.inputs.clone()),
        ("cargo fetch --locked", vec!["target".to_string()], vec!["Cargo.lock".to_string(), "Cargo.toml".to_string()])
    );
    assert!(cargo.warm.as_deref().is_some_and(|w| w.starts_with("cargo build")));
    assert!(st.iter().find(|s| s.name == "bundler web").unwrap().warm.is_none());
    // A step of your own can warm too, and `skip` drops a detected one.
    let cfg = steps::parse(
        "skip: [gradle android]\nsteps:\n  - name: cargo\n    run: cargo fetch\n    warm: cargo build --release\n",
    )
    .unwrap();
    let st = steps::steps(&base, &cfg);
    assert!(!st.iter().any(|s| s.name == "gradle android"));
    assert_eq!(st.iter().find(|s| s.name == "cargo").unwrap().warm.as_deref(), Some("cargo build --release"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn warm_runs_in_template_builds_but_not_the_first_one_or_worktrees() {
    let (base, repo) = fixture("warm");
    if !copies_work(&base) {
        return;
    }
    std::fs::write(
        repo.main.join(".gittem/worktrees.yaml"),
        "steps:\n  - name: deps\n    run: mkdir -p deps && cp lock.txt deps/\n    inputs: [lock.txt]\n    outputs: [deps]\n    warm: echo warm >> \"$GITTEM_MAIN_CHECKOUT/../warm.log\" && echo built > deps/cache\n",
    )
    .unwrap();
    let warms = || std::fs::read_to_string(base.join("warm.log")).unwrap_or_default().lines().count();
    let nolog = |_: &str| {};
    let cfg = repo.config(false).unwrap().0;
    // The first `new` builds the template without warming, and says so.
    let c = new(&repo, &NewOpts { branch: "a".into(), ..Default::default() }, &nolog).unwrap();
    assert_eq!(warms(), 0);
    assert!(repo.template().unwrap().unwarmed);
    assert!(!Path::new(&c.path).join("deps/cache").exists());
    // The hub's rebuild warms it, and copies inherit what it built.
    let t = build_template(&repo, &cfg, &nolog).unwrap();
    assert_eq!(warms(), 1);
    assert!(!t.unwarmed && t.steps.iter().any(|r| r.name == "deps (warm)" && r.ok));
    let c2 = new(&repo, &NewOpts { branch: "b".into(), ..Default::default() }, &nolog).unwrap();
    assert_eq!(std::fs::read_to_string(Path::new(&c2.path).join("deps/cache")).unwrap().trim(), "built");
    assert_eq!(warms(), 1, "a worktree never warms");
    // A failing warm changes nothing else.
    std::fs::write(repo.main.join(".gittem/worktrees.yaml"), "steps:\n  - name: deps\n    run: mkdir -p deps && cp lock.txt deps/\n    inputs: [lock.txt]\n    outputs: [deps]\n    warm: exit 3\n").unwrap();
    sh(&repo.main, &["commit", "-qam", "warm fails"]);
    sh(&repo.main, &["push", "-q", "origin", "main"]);
    sh(&repo.main, &["fetch", "-q", "origin"]);
    let cfg = repo.config(false).unwrap().0;
    let t = build_template(&repo, &cfg, &nolog).unwrap();
    assert!(t.steps.iter().any(|r| r.name == "deps (warm)" && !r.ok));
    assert!(t.hashes.contains_key("deps"));
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn ignored_generated_files_come_with_a_worktree() {
    let (base, repo) = fixture("generated");
    let nolog = |_: &str| {};
    std::fs::create_dir_all(repo.main.join(".gittem")).unwrap();
    std::fs::create_dir_all(repo.main.join("api")).unwrap();
    let write = |f: &str, t: &str| std::fs::write(repo.main.join(f), t).unwrap();
    write("api/books.txt", "isbn\n");
    let ignore = std::fs::read_to_string(repo.main.join(".gitignore")).unwrap_or_default();
    write(".gitignore", &format!("{ignore}\ngen/\napi/titles.txt\n"));
    // Declared before the one it reads; `committed` comes with the checkout, so it is no step.
    write(
        ".gittem/generate.yaml",
        "generators:
  - {name: client, run: mkdir -p gen && cp api/titles.txt gen/client.txt, inputs: [api/titles.txt], outputs: [gen]}
  - {name: titles, run: cp books.txt titles.txt, dir: api, inputs: ['*.txt'], outputs: [titles.txt]}
  - {name: committed, run: exit 1, inputs: [api/books.txt], outputs: [docs.md]}
",
    );
    sh(&repo.main, &["add", "-A"]);
    sh(&repo.main, &["commit", "-qm", "generators"]);
    sh(&repo.main, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let (cfg, _) = repo.config(true).unwrap();
    let names: Vec<&str> = cfg.steps.iter().map(|s| s.name.as_str()).filter(|n| n.starts_with("generate")).collect();
    assert_eq!(names, ["generate titles", "generate client"]);
    build_template(&repo, &cfg, &nolog).unwrap();
    let of = |c: &Created| std::fs::read_to_string(Path::new(&c.path).join("gen/client.txt")).unwrap();
    let c = new(&repo, &NewOpts { branch: "same".into(), ..Default::default() }, &nolog).unwrap();
    assert_eq!(of(&c), "isbn\n");
    if c.how == "copy" {
        assert!(c.steps.is_empty(), "the template's are current: {:?}", c.steps);
    }
    // A branch with other inputs gets its own.
    sh(&repo.main, &["checkout", "-qb", "other"]);
    write("api/books.txt", "title\n");
    sh(&repo.main, &["commit", "-qam", "title"]);
    sh(&repo.main, &["checkout", "-q", "main"]);
    let c = new(&repo, &NewOpts { branch: "other".into(), ..Default::default() }, &nolog).unwrap();
    assert_eq!(of(&c), "title\n");
    let _ = std::fs::remove_dir_all(&base);
}
