//! Background checks against a type checker made for the test: a script that logs each run with
//! its priority, takes a while when told to, and reports the lines that say `bad`.

use super::*;
use crate::hub::state::Hub;

const CHECKER: &str = r#"#!/bin/sh
echo "$(ps -o nice= -p $$ | tr -d ' ') $PWD" >> LOG
[ -f slow ] && sleep "$(cat slow)"
grep -n bad src/*.py /dev/null | while IFS=: read -r f l rest; do echo "$f:$l:1: error: $rest is bad  [bad]"; done
exit 0
"#;

struct World {
    dir: PathBuf,
    wt: PathBuf,
    hub: SharedHub,
}

impl World {
    fn new() -> World {
        let dir = std::env::temp_dir().join(format!("gm-diag-{}", uuid::Uuid::new_v4().simple()));
        let wt = dir.join("shop");
        for d in ["src", ".gittem", ".venv/bin"] {
            std::fs::create_dir_all(wt.join(d)).unwrap();
        }
        let write = |f: &str, t: &str| std::fs::write(wt.join(f), t).unwrap();
        write(".gittem/project.yaml", "tools:\n  python:\n    typecheck: mypy\n    lint: off\n");
        write("pyproject.toml", "[project]\nname = 'shop'\n");
        write(".gitignore", ".venv/\nslow\n");
        write("src/cart.py", "a = 1\n");
        write(".venv/bin/mypy", &CHECKER.replace("LOG", &dir.join("log").to_string_lossy()));
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(wt.join(".venv/bin/mypy"), std::fs::Permissions::from_mode(0o755)).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["add", "-A"],
            &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "init"],
            &["switch", "-qc", "feat"],
        ] {
            assert!(Command::new("git").arg("-C").arg(&wt).args(args).status().unwrap().success());
        }
        let hub = Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(wt.to_str().unwrap(), Some("shop".into()), true).unwrap();
        hub.reindex_project(&p).unwrap();
        World { dir, wt, hub }
    }

    fn write(&self, rel: &str, text: &str) {
        std::fs::write(self.wt.join(rel), text).unwrap();
    }

    fn edit(&self, text: &str) {
        self.write("src/cart.py", text);
        changed(&self.hub, "shop", &self.wt);
    }

    /// The priority of each run in the worktree so far.
    fn runs(&self) -> Vec<i32> {
        let log = std::fs::read_to_string(self.dir.join("log")).unwrap_or_default();
        let here = |l: &&str| l.ends_with("/shop");
        log.lines().filter(here).map(|l| l.split(' ').next().unwrap().parse().unwrap()).collect()
    }

    fn until(&self, what: &str, done: impl Fn() -> bool) {
        let t = Instant::now();
        while !done() {
            assert!(t.elapsed() < Duration::from_secs(60), "{what}: {:?}", self.hub.diag.get(&self.wt));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn settled(&self) -> Vec<String> {
        self.until("still running", || self.hub.diag.get(&self.wt).is_some_and(|s| !s.running));
        let s = self.hub.diag.get(&self.wt).unwrap();
        s.report.unwrap_or_else(|| panic!("no report: {:?}", s.error)).new.into_iter().map(|d| d.text).collect()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.hub.diag.stop_all();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_check_gives_way_repeats_nothing_and_stops_when_it_is_out_of_date() {
    let w = World::new();
    w.edit("a = 1\nbad = 1\n");
    assert_eq!(w.settled(), ["bad = 1"]);
    let nice = w.runs()[0];
    assert_eq!(nice, 15, "nobody waits for it");
    assert_eq!(w.runs().len(), 1, "{:?}", w.hub.diag.get(&w.wt));

    // Saved again without a change, or changed and taken back before the check starts.
    w.edit("a = 1\nbad = 1\n");
    assert_eq!(w.settled(), ["bad = 1"]);
    assert_eq!(
        w.runs().len(),
        1,
        "the same files aren't checked twice: {:?} {:?}",
        w.hub.diag.get(&w.wt),
        fingerprint(&w.wt)
    );

    // Edited while it runs: that check ends, and the next one sees the edit.
    w.write("slow", "50");
    w.edit("a = 1\nbad = 2\n");
    w.until("the slow check doesn't start", || w.runs().len() == 2);
    w.write("slow", "0");
    let t = Instant::now();
    w.edit("a = 1\nbad = 3\n");
    assert_eq!(w.settled(), ["bad = 3"]);
    assert!(t.elapsed() < Duration::from_secs(45), "it didn't wait for the first one");

    // Someone asks while it runs: they get one at full speed.
    w.write("slow", "50");
    w.edit("a = 1\nbad = 4\n");
    let n = w.runs().len();
    w.until("the slow check doesn't start", || w.runs().len() > n);
    w.write("slow", "0");
    let s = report(&w.hub, "shop", &w.wt, Duration::from_secs(45)).unwrap();
    assert!(!s.running);
    assert_eq!(s.report.unwrap().new[0].text, "bad = 4");
    // The tests themselves may run at a low priority.
    // SAFETY: only reads this process's priority.
    let own = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
    assert_eq!(*w.runs().last().unwrap(), own, "at full speed: {:?}", w.runs());
}

#[test]
fn whoever_edits_without_a_pause_still_gets_reports() {
    let w = World::new();
    w.write("slow", "1");
    let t = Instant::now();
    let mut n = 0;
    while w.hub.diag.get(&w.wt).is_none_or(|s| s.report.is_none()) {
        assert!(t.elapsed() < Duration::from_secs(60), "no report while editing: {:?}", w.hub.diag.get(&w.wt));
        n += 1;
        w.edit(&format!("a = {n}\n"));
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// tsc as far as a check sees it: it reads the config named last, and in watch mode checks once.
const TSC: &str = r#"#!/bin/sh
for c; do :; done
echo "$c $*" >> LOG
case "$*" in *--watch*) echo "1:00:00 PM - Starting compilation in watch mode..." ;; esac
if [ "$c" != tsconfig.json ]; then
  grep -n bad src/*.ts /dev/null | while IFS=: read -r f l rest; do echo "$f($l,1): error TS1: $rest"; done
  echo "$PWD/src/cart.ts"
fi
case "$*" in *--watch*) echo "1:00:00 PM - Found 1 error. Watching for file changes."; exec sleep 60 ;; esac
grep -q bad src/*.ts && exit 2 || exit 0
"#;

#[test]
fn a_config_that_only_refers_to_others_has_them_checked() {
    let w = World::new();
    std::fs::create_dir_all(w.wt.join("node_modules/.bin")).unwrap();
    w.write(".gitignore", ".venv/\nnode_modules/\n");
    w.write("package.json", r#"{ "devDependencies": { "typescript": "7" } }"#);
    w.write(".gittem/project.yaml", "tools:\n  typescript:\n    typecheck: tsc\n    lint: off\n");
    w.write(
        "tsconfig.json",
        r#"{ "files": [], "references": [{ "path": "./tsconfig.app.json" }, { "path": "./tsconfig.node.json" }] }"#,
    );
    w.write("tsconfig.app.json", "{}");
    w.write("tsconfig.node.json", "{}");
    w.write("src/cart.ts", "let a = 1\n");
    w.write("node_modules/.bin/tsc", &TSC.replace("LOG", &w.dir.join("tsc").to_string_lossy()));
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::Permissions::from_mode(0o755);
    std::fs::set_permissions(w.wt.join("node_modules/.bin/tsc"), mode).unwrap();
    for args in [
        &["add", "-A"][..],
        &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "ts"],
        &["branch", "-f", "main"],
    ] {
        assert!(Command::new("git").arg("-C").arg(&w.wt).args(args).status().unwrap().success());
    }
    w.hub.reindex_project(&w.hub.project(Some("shop")).unwrap()).unwrap();
    w.write("src/cart.ts", "let a = 1\nlet bad = 2\n");
    let found = |w: &World| {
        let s = report(&w.hub, "shop", &w.wt, Duration::from_secs(45)).unwrap();
        assert!(!s.running, "{s:?}");
        let r = s.report.unwrap_or_else(|| panic!("{:?}", s.error));
        r.new.into_iter().map(|d| (d.path, d.line)).collect::<Vec<_>>()
    };
    assert_eq!(found(&w), [("src/cart.ts".to_string(), 2)], "once, though both configs have the file");
    let log = std::fs::read_to_string(w.dir.join("tsc")).unwrap();
    assert!(!log.lines().any(|l| l.starts_with("tsconfig.json ")), "{log}");
    assert_eq!(log.lines().filter(|l| l.contains("--watch")).count(), 2, "{log}");

    // A file neither of them has: what they last said holds, without a pass to wait for.
    w.write("extra.json", "{}");
    let t = Instant::now();
    assert_eq!(found(&w).len(), 1);
    assert!(t.elapsed() < Duration::from_secs(20), "{:?}", t.elapsed());
}

#[test]
fn an_edit_outside_what_a_checker_reads_is_waited_for_only_shortly() {
    let soon = SOON.as_millis() as u64;
    let edited = [(PathBuf::from("/shop/a.ts"), 5_000), (PathBuf::from("/shop/new.ts"), 9_000)];
    let files = HashSet::from([PathBuf::from("/shop/a.ts")]);
    assert_eq!(since(&edited, &files, 9_100), 9_000, "it may be new to the project");
    assert_eq!(since(&edited, &files, 9_000 + soon), 5_000, "it isn't part of it");
    assert_eq!(since(&edited, &HashSet::new(), 9_000 + soon), 9_000, "a checker that doesn't say what it reads");
}

#[test]
fn a_deleted_file_was_changed_when_it_was_deleted() {
    let w = World::new();
    std::fs::remove_file(w.wt.join("src/cart.py")).unwrap();
    let first = last_edit_ms(&w.wt);
    std::thread::sleep(Duration::from_millis(30));
    assert!(first > 0 && last_edit_ms(&w.wt) == first, "not anew at each look");
}
