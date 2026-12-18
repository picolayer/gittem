//! The base moved: does it matter to this change? (L6 in the change-to-merge spec.)
//!
//! When the default branch moves, each worktree with a change of its own is told whether what a
//! rebase would bring in reaches that change. The incoming change (everything the base gained
//! since the worktree's merge base) and the worktree's change are both traced through the code
//! index to the test files they reach. When the two sets are disjoint and no file is changed on
//! both sides, the change's tests can't see the difference: a verified result for its commit
//! still holds after a rebase. Otherwise only the test files in the overlap need to run again,
//! and the agent is told to rebase early, before conflicts pile up.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;

use crate::impact::{self, Request};
use crate::index::CodeIndex;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BaseImpact {
    pub worktree: String,
    pub branch: Option<String>,
    pub base: String,
    /// Commits the base gained since the worktree's merge base.
    pub commits: usize,
    /// Files those commits changed.
    pub incoming: Vec<String>,
    /// Files changed on both sides: a rebase may conflict.
    pub same_files: Vec<String>,
    /// Test files both the incoming change and this change reach: run them again after a rebase.
    pub tests: Vec<String>,
    /// Test files this change reaches.
    pub ours_tests: usize,
    /// The incoming change can affect every test (dependencies, test config), and why.
    pub everything: Option<String>,
    /// A verified result (`gm verify --record`) for the worktree's commit, and whether it holds
    /// after a rebase.
    pub verified: Option<(String, bool)>,
    /// `disjoint`, `tests`, `same-files` or `everything`.
    pub verdict: &'static str,
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// What `base` (a commit) brings to the worktree at `wt`; None when it brings nothing, or the
/// worktree has no change of its own.
pub fn assess(wt: &Path, idx: &CodeIndex, base_name: &str, base: &str) -> Option<BaseImpact> {
    let head = git(wt, &["rev-parse", "HEAD"])?;
    let mb = git(wt, &["merge-base", &head, base])?;
    if mb == base {
        return None;
    }
    fn req<'a>(base: Option<&'a str>, rev: Option<&'a str>) -> Request<'a> {
        Request { base, configured_base: None, rev, depth: 2, sources_only: false, mentions: false, exact_base: false }
    }
    let ours = impact::analyze(wt, idx, &req(Some(&mb), None)).ok()?;
    if ours.changed.is_empty() {
        return None;
    }
    let range = format!("{mb}..{base}");
    let theirs = impact::analyze(wt, idx, &req(None, Some(&range))).ok()?;
    let commits = git(wt, &["rev-list", "--count", &range]).and_then(|n| n.parse().ok()).unwrap_or(0);
    let incoming: Vec<String> = theirs.changed.iter().map(|c| c.path.clone()).collect();
    let ours_files: BTreeSet<&str> = ours.changed.iter().map(|c| c.path.as_str()).collect();
    let same_files: Vec<String> = incoming.iter().filter(|f| ours_files.contains(f.as_str())).cloned().collect();
    // When this change can affect every test, every test the incoming change reaches counts.
    let ours_tests: BTreeSet<&str> = ours.tests.iter().map(String::as_str).collect();
    let tests: Vec<String> =
        theirs.tests.iter().filter(|t| ours.full_suite.is_some() || ours_tests.contains(t.as_str())).cloned().collect();
    let everything = theirs.full_suite.clone();
    let verdict = if everything.is_some() {
        "everything"
    } else if !same_files.is_empty() {
        "same-files"
    } else if !tests.is_empty() {
        "tests"
    } else {
        "disjoint"
    };
    let verified = crate::verified::load(&head).filter(|r| r.ok).map(|r| (r.commit, verdict == "disjoint"));
    Some(BaseImpact {
        worktree: wt.to_string_lossy().into_owned(),
        branch: git(wt, &["symbolic-ref", "--quiet", "--short", "HEAD"]),
        base: base_name.to_string(),
        commits,
        incoming,
        same_files,
        tests,
        ours_tests: ours.tests.len(),
        everything,
        verified,
        verdict,
    })
}

fn list(xs: &[String], n: usize) -> String {
    let mut s = xs.iter().take(n).map(|x| format!("`{x}`")).collect::<Vec<_>>().join(", ");
    if xs.len() > n {
        s.push_str(&format!(" and {} more", xs.len() - n));
    }
    s
}

/// The event's title and detail.
pub fn describe(b: &BaseImpact) -> (String, String) {
    let moved = format!(
        "{} moved ({} commit{}, {} file{})",
        b.base,
        b.commits,
        if b.commits == 1 { "" } else { "s" },
        b.incoming.len(),
        if b.incoming.len() == 1 { "" } else { "s" }
    );
    let title = match b.verdict {
        "disjoint" => format!("{moved}: nothing it changed reaches your change or its tests"),
        "tests" => {
            format!("{moved}: it reaches {} of the {} test files your change reaches", b.tests.len(), b.ours_tests)
        }
        "same-files" => format!(
            "{moved}: it changed {} file{} you changed too",
            b.same_files.len(),
            if b.same_files.len() == 1 { "" } else { "s" }
        ),
        _ => format!("{moved}: it can affect every test"),
    };
    let mut d = match b.verdict {
        "disjoint" => "A rebase brings in nothing your change's tests can see.".to_string(),
        "tests" => {
            format!("After a rebase, run these again: {}. Rebase early, before more piles up.", list(&b.tests, 12))
        }
        "same-files" => {
            format!("Both sides changed {}. Rebase now, while the difference is small.", list(&b.same_files, 8))
        }
        _ => format!(
            "{}. Rebase and run the full suite.",
            b.everything.as_deref().unwrap_or("It changes what every test depends on")
        ),
    };
    if !b.tests.is_empty() && b.verdict != "tests" && b.verdict != "everything" {
        d.push_str(&format!(" Test files both changes reach: {}.", list(&b.tests, 12)));
    }
    if let Some((commit, holds)) = &b.verified {
        d.push_str(&if *holds {
            format!(" The verified result for {} still holds after a rebase.", &commit[..12.min(commit.len())])
        } else {
            format!(
                " The verified result for {} doesn't carry over: verify again after the rebase.",
                &commit[..12.min(commit.len())]
            )
        });
    }
    (title, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@e")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@e")
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    fn write(dir: &Path, p: &str, s: &str) {
        let f = dir.join(p);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, s).unwrap();
    }

    #[test]
    fn a_base_move_is_traced_to_the_tests_both_changes_reach() {
        let tmp = std::env::temp_dir().join(format!("gm-basemove-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let main = tmp.join("main");
        std::fs::create_dir_all(&main).unwrap();
        write(&main, "app/billing.py", "def total(xs):\n    return sum(xs)\n");
        write(&main, "app/users.py", "def name(u):\n    return u['name']\n");
        write(&main, "app/report.py", "from app.billing import total\n\ndef report(xs):\n    return f'{total(xs)}'\n");
        write(
            &main,
            "tests/test_billing.py",
            "from app.billing import total\n\ndef test_total():\n    assert total([1, 2]) == 3\n",
        );
        write(
            &main,
            "tests/test_users.py",
            "from app.users import name\n\ndef test_name():\n    assert name({'name': 'a'}) == 'a'\n",
        );
        write(
            &main,
            "tests/test_report.py",
            "from app.report import report\n\ndef test_report():\n    assert report([1]) == '1'\n",
        );
        sh(&main, &["init", "-q", "-b", "main"]);
        sh(&main, &["add", "-A"]);
        sh(&main, &["commit", "-qm", "init"]);
        // A worktree that changes billing.
        let wt = tmp.join("wt");
        sh(&main, &["worktree", "add", "-q", "-b", "feature", wt.to_str().unwrap()]);
        write(&wt, "app/billing.py", "def total(xs):\n    return sum(x for x in xs if x)\n");
        sh(&wt, &["commit", "-qam", "skip zeros"]);
        let idx = CodeIndex::build(&wt).unwrap();
        let head = |d: &Path| git(d, &["rev-parse", "HEAD"]).unwrap();

        // The base changes users: nothing the feature's tests reach.
        write(&main, "app/users.py", "def name(u):\n    return u.get('name', '')\n");
        sh(&main, &["commit", "-qam", "users"]);
        let b = assess(&wt, &idx, "main", &head(&main)).unwrap();
        assert_eq!(b.verdict, "disjoint", "{b:?}");
        // The hub traces with the main checkout's index, not the worktree's.
        let main_idx = CodeIndex::build(&main).unwrap();
        assert_eq!(assess(&wt, &main_idx, "main", &head(&main)).map(|b| b.verdict), Some("disjoint"));
        assert_eq!((b.commits, b.incoming.clone()), (1, vec!["app/users.py".to_string()]));
        assert!(describe(&b).0.contains("nothing it changed reaches your change"));

        // The base changes report, which uses billing: test_report is reached by both.
        write(
            &main,
            "app/report.py",
            "from app.billing import total\n\ndef report(xs):\n    return f'total: {total(xs)}'\n",
        );
        sh(&main, &["commit", "-qam", "report"]);
        let b = assess(&wt, &idx, "main", &head(&main)).unwrap();
        assert_eq!(b.verdict, "tests", "{b:?}");
        assert!(b.tests.iter().any(|t| t == "tests/test_report.py"), "{b:?}");
        assert!(!b.tests.iter().any(|t| t == "tests/test_users.py"), "{b:?}");

        // The base changes billing too: same file.
        write(&main, "app/billing.py", "def total(xs):\n    return sum(xs) or 0\n");
        sh(&main, &["commit", "-qam", "billing"]);
        let b = assess(&wt, &idx, "main", &head(&main)).unwrap();
        assert_eq!(b.verdict, "same-files", "{b:?}");
        assert_eq!(b.same_files, vec!["app/billing.py".to_string()]);

        // Up to date with the base: nothing to say.
        assert!(assess(&main, &idx, "main", &head(&main)).is_none());
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
