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
    // Memory is what it is on the machine that runs the tests.
    if crate::hub::helpers::short_of_memory(false).is_some() {
        return;
    }
    let w = World::new();
    w.edit("a = 1\nbad = 1\n");
    assert_eq!(w.settled(), ["bad = 1"]);
    let nice = w.runs()[0];
    assert_eq!(nice, 15, "nobody waits for it");
    assert_eq!(w.runs().len(), 1);

    // Saved again without a change, or changed and taken back before the check starts.
    w.edit("a = 1\nbad = 1\n");
    assert_eq!(w.settled(), ["bad = 1"]);
    assert_eq!(w.runs().len(), 1, "the same files aren't checked twice");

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
    if crate::hub::helpers::short_of_memory(false).is_some() {
        return;
    }
    let w = World::new();
    w.write("slow", "1");
    let t = Instant::now();
    let mut n = 0;
    while w.hub.diag.get(&w.wt).is_none_or(|s| s.report.is_none()) {
        assert!(t.elapsed() < Duration::from_secs(60), "no report while editing");
        n += 1;
        w.edit(&format!("a = {n}\n"));
        std::thread::sleep(Duration::from_millis(300));
    }
}
