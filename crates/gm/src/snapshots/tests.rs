//! Snapshots against real git repositories: each command that throws work away, then back.

use std::process::Command;

use super::risky::{Kind, of as risky};
use super::*;

fn sh(dir: &Path, cmd: &str) -> String {
    let o = Command::new("sh")
        .args(["-c", cmd])
        .current_dir(dir)
        .envs([("GIT_AUTHOR_NAME", "t"), ("GIT_AUTHOR_EMAIL", "t@t")])
        .envs([("GIT_COMMITTER_NAME", "t"), ("GIT_COMMITTER_EMAIL", "t@t"), ("GIT_EDITOR", "true")])
        .output()
        .unwrap();
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Two commits, and on top of them every kind of change that isn't committed.
fn repo() -> Repo {
    let dir = std::env::temp_dir().join(format!("gm-snap-test-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(dir.join("src/deep")).unwrap();
    let dir = dir.canonicalize().unwrap();
    sh(
        &dir,
        "git init -q -b main && printf '*.txt text eol=crlf\n' > .gitattributes && printf 'target/\n*.log\n' > .gitignore",
    );
    for f in ["a", "b", "c", "d", "e", "src/x", "src/deep/y", "src/z"] {
        std::fs::write(dir.join(f), format!("{f} 1\n")).unwrap();
    }
    std::fs::write(dir.join("dos.txt"), "one\r\ntwo\r\n").unwrap();
    sh(&dir, "git add . && git commit -qm one && echo more >> b && git commit -qam two");
    sh(&dir, "echo staged >> a && git add a && echo unstaged >> a && echo unstaged >> b");
    sh(&dir, "echo only-staged >> c && git add c && rm d && git rm -q e && echo new > new && git add new");
    sh(&dir, "echo untracked > 'un tracked' && mkdir -p src/fresh && echo f > src/fresh/f && echo x2 >> src/x");
    sh(&dir, "ln -s a link && printf '#!/bin/sh\n' > run.sh && chmod +x run.sh && chmod +x src/z");
    // Mixed line ends, which git's own filters wouldn't give back.
    std::fs::write(dir.join("dos.txt"), "one\ntwo\r\nthree\n").unwrap();
    sh(&dir, "echo later > later && git add -N later && mkdir target && echo built > target/o && echo l > x.log");
    Repo(dir)
}

/// A file's path, whether it can be run, and its bytes.
type Seen = (String, u32, Vec<u8>);

/// Everything a person could tell apart: the files, the index, HEAD.
fn look(dir: &Path) -> (Vec<Seen>, String, String) {
    use std::os::unix::fs::PermissionsExt;
    let mut files = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let (p, m) = (e.path(), e.path().symlink_metadata().unwrap());
            if e.file_name() == ".git" {
                continue;
            }
            if m.is_dir() {
                dirs.push(p);
                continue;
            }
            let body = match m.is_symlink() {
                true => std::fs::read_link(&p).unwrap().to_string_lossy().into_owned().into_bytes(),
                false => std::fs::read(&p).unwrap(),
            };
            let rel = p.strip_prefix(dir).unwrap().to_string_lossy().into_owned();
            files.push((rel, m.permissions().mode() & 0o111, body));
        }
    }
    files.sort();
    let index = sh(dir, "git ls-files -s; git diff --cached --name-status; git status --porcelain=v1 -uall");
    (files, index, sh(dir, "git rev-parse HEAD; git symbolic-ref HEAD"))
}

fn before(dir: &Path, cmd: &str) -> Vec<Snapshot> {
    take_before(cmd, dir, Some("s1"), "claude")
}

fn undo(dir: &Path, id: &str) -> super::back::Back {
    back(dir, id, &[], Why::default()).unwrap()
}

#[test]
fn each_command_can_be_undone_to_the_same_bytes_and_index() {
    for cmd in [
        "git reset --hard",
        "git reset -q --hard HEAD~1",
        "git checkout -- .",
        "git checkout .",
        "git checkout HEAD~1 -- b src",
        "git checkout -f",
        "git restore .",
        "git restore --staged --worktree .",
        "git clean -fdq",
        "git clean -fdxq",
        "rm -r src",
        "rm -rf src/*",
        "git rm -rfq src",
        "git reset --hard && git clean -fd",
        "cd src && git checkout . && rm -r fresh",
        "bash -c 'git reset --hard'",
        "git reset -q later && git stash -u && git stash drop",
        "git reset -q later && git stash -u && git rebase -q --onto HEAD~1 HEAD && git stash drop",
    ] {
        let r = repo();
        let was = look(&r.0);
        let refs = sh(&r.0, "git for-each-ref refs/heads refs/tags; git stash list; git log --oneline");
        let taken = before(&r.0, cmd);
        assert_eq!(taken.len(), 1, "{cmd}");
        assert_eq!(look(&r.0), was, "{cmd}: taking one changes nothing");
        assert_eq!(sh(&r.0, "git for-each-ref refs/heads refs/tags; git stash list; git log --oneline"), refs);
        sh(&r.0, cmd);
        let after = look(&r.0);
        assert_ne!(after, was, "{cmd} did nothing");
        let notes = notes_after(cmd, &r.0, Some("s1"));
        assert_eq!(notes.len(), 1, "{cmd}: {notes:?}");
        assert!(notes[0].contains(&taken[0].id) && notes[0].contains("threw away"), "{cmd}: {notes:?}");
        // What git ignores isn't in a snapshot: gone with `clean -x`, and otherwise still there.
        if cmd.contains("fdx") {
            std::fs::create_dir(r.0.join("target")).unwrap();
            sh(&r.0, "echo built > target/o && echo l > x.log");
        }
        let b = undo(&r.0, &taken[0].id);
        assert_eq!(look(&r.0), was, "{cmd}: {:?}", b.notes);
        // And that can be undone too.
        undo(&r.0, &b.undo);
        if !cmd.contains("fdx") {
            assert_eq!(look(&r.0), after, "{cmd}, again");
        }
    }
}

#[test]
fn a_dropped_stash_comes_back() {
    let r = repo();
    sh(&r.0, "git reset -q later && git stash -u && echo other >> b && git stash");
    let list = sh(&r.0, "git stash list --format='%H %gs'");
    for cmd in ["git stash drop", "git stash clear"] {
        let taken = before(&r.0, cmd);
        sh(&r.0, cmd);
        let notes = notes_after(cmd, &r.0, Some("s1"));
        assert!(notes[0].contains(if cmd.ends_with("drop") { "1 stash (" } else { "2 stashes (" }), "{notes:?}");
        // Nothing else of the repository may keep them: git collects what it can.
        sh(&r.0, "git reflog expire --expire=now HEAD main && git gc -q --prune=now");
        undo(&r.0, &taken[0].id);
        assert_eq!(sh(&r.0, "git stash list --format='%H %gs'"), list, "{cmd}");
    }
}

#[test]
fn a_conflict_comes_back_with_its_sides_and_the_merge() {
    let r = repo();
    sh(&r.0, "git reset -q --hard && git clean -fdq && git switch -qc side && echo s > a && git commit -qam side");
    sh(&r.0, "git switch -q main && echo m > a && git commit -qam main && git merge side; echo half > a");
    let was = look(&r.0);
    let merge = std::fs::read_to_string(r.0.join(".git/MERGE_HEAD")).unwrap();
    let taken = before(&r.0, "git merge --abort");
    sh(&r.0, "git merge --abort");
    assert!(notes_after("git merge --abort", &r.0, Some("s1")).is_empty(), "it was asked for");
    sh(&r.0, "git reflog expire --expire=now --all && git gc -q --prune=now");
    undo(&r.0, &taken[0].id);
    assert_eq!(look(&r.0), was);
    assert_eq!(std::fs::read_to_string(r.0.join(".git/MERGE_HEAD")).unwrap(), merge);
}

#[test]
fn one_file_comes_back_and_the_rest_stays() {
    let r = repo();
    let taken = before(&r.0, "git reset --hard");
    sh(&r.0, "git reset -q --hard && git clean -fdq && git commit -q --allow-empty -m three && git switch -qc other");
    let was = look(&r.0);
    let b = back(&r.0, &taken[0].id, &["b".into(), "src/fresh".into()], Why::default()).unwrap();
    assert_eq!((b.written, b.removed), (2, 0));
    assert_eq!(std::fs::read_to_string(r.0.join("b")).unwrap(), "b 1\nmore\nunstaged\n");
    assert_eq!(std::fs::read_to_string(r.0.join("src/fresh/f")).unwrap(), "f\n");
    assert_eq!(look(&r.0).2, was.2);
    // The whole is of another branch, and says how.
    let e = back(&r.0, &taken[0].id, &[], Why::default()).unwrap_err().to_string();
    assert!(e.contains("git switch main"), "{e}");
}

#[test]
fn nothing_to_lose_and_the_same_again_take_none() {
    let r = repo();
    let why = || Why { kind: "turn".into(), ..Default::default() };
    let first = take(&r.0, why(), When::Changed, false).unwrap().unwrap();
    assert_eq!(take(&r.0, why(), When::Changed, false).unwrap().unwrap().id, first.id);
    // A command finds the same state: the same snapshot, now with the command.
    assert_eq!(before(&r.0, "git reset --hard")[0].id, first.id);
    let all = of(&r.0);
    assert_eq!((all.len(), all[0].reason()), (1, "before `git reset --hard`".into()));
    assert!(before(&r.0, "rm -rf target x.log").is_empty(), "ignored");
    assert!(before(&r.0, "rm a.tmp /tmp/gm-nothing-here").is_empty());
    sh(&r.0, "git reset -q --hard && git clean -fdq");
    assert!(before(&r.0, "git checkout -- . && git clean -fd && rm -r src").is_empty(), "all committed");
    assert!(notes_after("git checkout -- .", &r.0, Some("s1")).is_empty());
}

#[test]
fn large_files_are_left_out_named_and_never_touched() {
    let r = repo();
    let big = vec![7u8; (FILE_MAX + 1) as usize];
    std::fs::write(r.0.join("big.bin"), &big).unwrap();
    sh(&r.0, "git init -q nested && echo n > nested/n");
    let taken = before(&r.0, "git reset --hard");
    let left: Vec<&str> = taken[0].left_out().iter().map(|l| l.path.as_str()).collect();
    assert_eq!(left, ["big.bin", "nested/"]);
    sh(&r.0, "git reset -q --hard");
    assert!(notes_after("git reset --hard", &r.0, Some("s1"))[0].contains("Not in it: `big.bin`, `nested/`"));
    undo(&r.0, &taken[0].id);
    assert_eq!(std::fs::read(r.0.join("big.bin")).unwrap().len(), big.len());
    assert!(r.0.join("nested/n").exists());
}

#[test]
fn a_file_ignored_now_is_kept_before_it_is_written_over() {
    let r = repo();
    let taken = before(&r.0, "git reset --hard");
    sh(&r.0, "git reset -q --hard && echo 'un tracked' >> .git/info/exclude && echo precious > 'un tracked'");
    let b = undo(&r.0, &taken[0].id);
    assert_eq!(std::fs::read_to_string(r.0.join("un tracked")).unwrap(), "untracked\n");
    back(&r.0, &b.undo, &["un tracked".into()], Why::default()).unwrap();
    assert_eq!(std::fs::read_to_string(r.0.join("un tracked")).unwrap(), "precious\n");
}

#[test]
fn it_never_writes_through_a_link_out_of_the_checkout() {
    let r = repo();
    let out = Repo(r.0.with_extension("outside"));
    std::fs::create_dir_all(&out.0).unwrap();
    let taken = before(&r.0, "git reset --hard");
    sh(&r.0, "rm -r src && echo src >> .git/info/exclude");
    std::os::unix::fs::symlink(&out.0, r.0.join("src")).unwrap();
    let b = undo(&r.0, &taken[0].id);
    assert_eq!(std::fs::read_dir(&out.0).unwrap().count(), 0, "{:?}", b.notes);
}

#[test]
fn a_push_of_branches_and_tags_sends_none() {
    let r = repo();
    before(&r.0, "git reset --hard");
    let to = Repo(r.0.with_extension("git"));
    sh(&r.0, &format!("git init -q --bare {0} && git remote add o {0} && git tag t", to.0.display()));
    sh(&r.0, "git push -q o --all && git push -q o --tags && git push -q o main");
    assert_eq!(sh(&to.0, "git for-each-ref --format='%(refname)'"), "refs/heads/main\nrefs/tags/t\n");
}

#[test]
fn old_ones_and_too_much_of_them_go() {
    let r = repo();
    for i in 0..4 {
        std::fs::write(r.0.join("data"), vec![b'0' + i; 1 << 20]).unwrap();
        before(&r.0, "git reset --hard");
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    assert_eq!(of(&r.0).len(), 4);
    drop_old(&r.0, 3, 2).unwrap();
    assert!((1..=2).contains(&of(&r.0).len()), "2 MB of 4");
    std::thread::sleep(std::time::Duration::from_millis(3));
    drop_old(&r.0, 0, 500).unwrap();
    assert!(of(&r.0).is_empty());
    std::fs::write(r.0.join("gittem.toml"), "[worktrees]\nsnapshot_days = 0\n").unwrap();
    assert!(before(&r.0, "git reset --hard").is_empty(), "turned off");
}

#[test]
fn the_list_says_what_going_back_would_do() {
    let r = repo();
    before(&r.0, "git reset --hard HEAD~1");
    sh(&r.0, "git reset -q --hard HEAD~1 && echo extra > extra");
    let objects = sh(&r.0, "git count-objects");
    let all = compared(&r.0).unwrap();
    assert_eq!(sh(&r.0, "git count-objects"), objects, "a look writes nothing");
    let how = |p: &str| all[0].differs.iter().find(|d| d.path == p).map(|d| d.how);
    assert_eq!(
        (how("a"), how("new"), how("extra"), how("d")),
        (Some("changes"), Some("returns"), Some("goes"), Some("goes"))
    );
    assert!(all[0].head_moved);
    let text = print(&all);
    assert!(text.contains("before `git reset --hard HEAD~1`  (claude s1)") && text.contains("main was at"), "{text}");
}

#[test]
fn reads_which_commands_throw_work_away() {
    let r = repo();
    let kinds = |c: &str| risky(c, &r.0).iter().map(|x| x.kind).collect::<Vec<_>>();
    for safe in [
        "git reset HEAD a",
        "git checkout main",
        "git checkout -b a",
        "git switch other",
        "git clean -nd",
        "git stash",
        "git stash pop",
        "git rebase --continue",
        "git rm --cached -f a",
        "echo 'git reset --hard'",
        "git commit -m 'reset --hard and rm -r src'",
        "git log -- a",
        "docker run --rm x",
        "npm run clean",
    ] {
        assert_eq!(kinds(safe), [], "{safe}");
    }
    assert_eq!(kinds("git -c x=y -C src checkout x"), [Kind::Files]);
    assert_eq!(kinds("git ls-files -m | xargs git checkout --"), [Kind::Files]);
    assert_eq!(kinds("sudo rm -rf src"), [Kind::Files]);
    assert_eq!(kinds("find src -name '*.bak' -delete"), [Kind::Files]);
    assert_eq!(kinds("git pull --rebase"), [Kind::Rebase]);
    assert_eq!(kinds("git stash && git rebase main && git stash drop"), [Kind::Rebase, Kind::Stash]);
    let secret = format!("git reset --hard ghp{}{}", "_", "Zk3vQ9xLw2RtYb7NsHd5Gf8JmPc4Xa6WeUq1");
    assert_eq!(risky(&secret, &r.0)[0].what, "git reset");
}
