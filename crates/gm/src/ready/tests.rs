//! Readiness judged on made-up pull requests: reviews that come and don't, CI, threads, the definition.

use super::*;

const NOW: i64 = 1_800_000_000;

fn pr() -> Facts {
    Facts {
        number: 12,
        url: "https://github.com/acme/app/pull/12".into(),
        author: "dev".into(),
        state: "open".into(),
        base: "develop".into(),
        branch: "feat/x".into(),
        head: "abcdef1234".into(),
        head_at: Some(NOW - 3600),
        ready_at: Some(NOW - 600),
        checks: vec![check("lint", Outcome::Passed), check("test", Outcome::Passed), check("e2e", Outcome::Passed)],
        files: vec!["services/api/handler.py".into()],
        files_complete: true,
        checks_complete: true,
        ..Default::default()
    }
}

fn check(name: &str, outcome: Outcome) -> Check {
    Check { name: name.into(), outcome, required: false }
}

fn bot() -> Definition {
    parse("ready:\n  reviewers:\n    - login: claude[bot]\n      base: [develop]\n      paths: ['services/**']\n      within: 15m\n")
        .unwrap()
        .unwrap()
}

fn thread(by: &str, replies: &[&str]) -> Thread {
    let mut comments = vec![Comment {
        login: by.into(),
        body: "\nUse the retry helper here.\nMore.".into(),
        at: NOW - 60,
        url: "u".into(),
    }];
    comments.extend(replies.iter().map(|r| Comment { login: r.to_string(), ..Default::default() }));
    Thread { path: "services/api/handler.py".into(), line: Some(40), comments, ..Default::default() }
}

#[test]
fn waits_for_a_review_that_will_come_and_not_for_one_that_wont() {
    let d = bot();
    // CI passed, the bot's review is due in 5 minutes.
    let v = judge(&d, &pr(), "", NOW);
    assert_eq!(v.state, State::Waiting, "{v:?}");
    assert!(v.waiting[0].starts_with("claude[bot]'s review (due by"), "{v:?}");
    assert_eq!(v.recheck_at, Some(NOW - 600 + 900));

    // GraphQL writes the bot's login without `[bot]`.
    let mut f = pr();
    f.reviews.push(Review { login: "claude".into(), state: "COMMENTED".into(), at: NOW - 100, commit: f.head.clone() });
    assert_eq!(judge(&d, &f, "", NOW).state, State::Ready);

    // Past `within` with no review: not waited for.
    let v = judge(&d, &pr(), "", NOW + 3600);
    assert_eq!(v.state, State::Ready, "{v:?}");
    assert!(v.skipped[0].contains("no review in the 15m"), "{v:?}");

    // Into another base, or touching none of its paths: it won't come.
    let mut f = pr();
    f.base = "main".into();
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Ready);
    assert!(v.skipped[0].contains("not `main`"), "{v:?}");
    let mut f = pr();
    f.files = vec!["docs/readme.md".into()];
    assert!(judge(&d, &f, "", NOW).skipped[0].contains("touches none of services/**"));

    // A draft: it doesn't review those, and the author has to mark it ready.
    let mut f = pr();
    f.state = "draft".into();
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Blocked);
    assert!(v.blockers[0].contains("gh pr ready 12") && v.skipped[0].contains("drafts"), "{v:?}");
}

#[test]
fn blocks_on_what_needs_the_author() {
    let d = Definition::default();
    let mut f = pr();
    f.checks[0].outcome = Outcome::Failed;
    f.checks[2].outcome = Outcome::Running;
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Blocked);
    assert_eq!(v.blockers, vec!["CI failed on `abcdef1`: `lint`".to_string()]);

    let mut f = pr();
    f.checks[2].outcome = Outcome::Running;
    f.review_decision = "REVIEW_REQUIRED".into();
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Waiting);
    assert!(
        v.title().contains("CI (`e2e` running, of 3 checks), the approving review GitHub requires"),
        "{}",
        v.title()
    );

    // With checks branch protection requires, only those count; a cancelled one that isn't
    // required, or that ran again, doesn't block.
    let mut f = pr();
    f.checks[1].required = true;
    f.checks[0].outcome = Outcome::Failed;
    f.checks.push(check("wake", Outcome::Cancelled));
    f.checks.push(check("wake", Outcome::Cancelled));
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Ready, "{v:?}");
    assert!(v.done[0].contains("(1 required checks)"), "{v:?}");
    assert!(v.skipped.iter().any(|s| s.contains("`lint` failed")), "{v:?}");
    let all = parse("ready:\n  checks: all\n").unwrap().unwrap();
    let v = judge(&all, &f, "", NOW);
    assert_eq!(v.blockers, vec!["CI failed on `abcdef1`: `lint`".to_string()]);
    assert!(v.skipped.contains(&"cancelled checks: `wake` ×2".to_string()), "{v:?}");
    f.checks[1].outcome = Outcome::Cancelled;
    assert!(judge(&d, &f, "", NOW).blockers[0].starts_with("required checks were cancelled"));

    // More checks than were read: GitHub's summary of all of them decides.
    let mut f = pr();
    f.checks_complete = false;
    f.checks_rollup = "FAILURE".into();
    assert!(judge(&d, &f, "", NOW).blockers[0].contains("past the 3 read failed"));
    f.checks_rollup = "PENDING".into();
    assert_eq!(judge(&d, &f, "", NOW).state, State::Waiting);

    // Threads: answered by a reply, outdated, resolved or the author's own don't count.
    let mut f = pr();
    f.threads = vec![
        thread("claude", &[]),
        thread("claude", &["dev"]),
        thread("dev", &[]),
        Thread { resolved: true, ..thread("claude", &[]) },
        Thread { outdated: true, ..thread("claude", &[]) },
    ];
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Blocked);
    assert_eq!(v.threads.len(), 1);
    assert_eq!(v.threads[0].text, "Use the retry helper here.");
    assert!(v.detail().contains("`services/api/handler.py:40` (claude): Use the retry helper here."), "{}", v.detail());
    let strict = parse("ready:\n  threads: resolved\n").unwrap().unwrap();
    assert_eq!(judge(&strict, &f, "", NOW).threads.len(), 3);

    // CI not started yet right after a push: wait for it a little.
    let mut f = pr();
    f.checks.clear();
    f.head_at = Some(NOW - 30);
    assert_eq!(judge(&d, &f, "", NOW).state, State::Waiting);
    f.head_at = Some(NOW - 600);
    assert_eq!(judge(&d, &f, "", NOW).state, State::Ready);
}

#[test]
fn says_what_github_says_and_why_the_verdict_differs() {
    let d = Definition::default();
    // No required checks: GitHub would merge with `lint` failing; ready doesn't, and says why.
    let mut f = pr();
    f.checks[0].outcome = Outcome::Failed;
    f.merge_state = "UNSTABLE".into();
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Blocked);
    assert_eq!(
        v.blockers[0],
        "CI failed on `abcdef1`: `lint`. GitHub would still merge it (`UNSTABLE`): `develop` requires no checks, so ready counts every check"
    );
    let g = v.github.as_ref().unwrap();
    assert!(g.can_merge, "{g:?}");
    assert!(
        g.meaning.contains("with `lint` failing or running, because branch protection on `develop` requires no checks"),
        "{g:?}"
    );
    assert!(v.detail().contains("- GitHub says `UNSTABLE`: it would merge it with `lint`"), "{}", v.detail());

    // With a required check that passed, the others don't count for either.
    f.checks[1].required = true;
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Ready, "{v:?}");
    assert!(v.github.unwrap().meaning.contains("`lint` failing or running aren't required"));

    // A required check failing: GitHub blocks too, and names it.
    let mut f = pr();
    f.checks[1].required = true;
    f.checks[1].outcome = Outcome::Failed;
    f.merge_state = "BLOCKED".into();
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.blockers, vec!["CI failed on `abcdef1`: `test`".to_string()]);
    let g = v.github.unwrap();
    assert!(!g.can_merge && g.meaning.contains("required checks `test` haven't passed"), "{g:?}");

    f.checks[1].outcome = Outcome::Passed;
    f.review_decision = "REVIEW_REQUIRED".into();
    assert!(judge(&d, &f, "", NOW).github.unwrap().meaning.ends_with("requires an approving review"));

    // Behind a base that must be up to date: a blocker of its own.
    let mut f = pr();
    f.merge_state = "BEHIND".into();
    let v = judge(&d, &f, "", NOW);
    assert_eq!(v.state, State::Blocked);
    assert!(v.blockers[0].starts_with("it's behind `develop`"), "{v:?}");

    // Nothing from GitHub (an older answer): no line.
    assert!(judge(&d, &pr(), "", NOW).github.is_none());
}

#[test]
fn reads_the_definition_and_says_what_is_wrong_with_it() {
    assert!(parse("branches:\n  default: main\n").unwrap().is_none());
    let e = parse("ready:\n  reviewers:\n    - login: x\n      within: soon\n").unwrap_err();
    assert!(e.contains("within: soon"), "{e}");
    assert!(parse("ready:\n  reviewer: []\n").is_err(), "a misspelled key is an error");
    assert_eq!(seconds("1h30m"), Some(5400));
    assert_eq!(seconds("20"), Some(1200));
    assert!(same_login("Claude[bot]", "claude"));
}

/// The base branch's rules about what a change comes with are part of ready: an `error` holds it
/// up, a `warn` is a note, and what can't be told for sure from here never blocks.
#[test]
fn what_the_rules_still_ask_for() {
    use crate::checks::together::Touched;
    let d = std::env::temp_dir().join(format!("gm-ready-owed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join(".gittem")).unwrap();
    let git = |a: &[&str]| crate::git::read(&d, &[&["-c", "user.name=t", "-c", "user.email=t@t"], a].concat()).unwrap();
    git(&["init", "-q", "-b", "develop"]);
    std::fs::write(
        d.join(".gittem/checks.yaml"),
        "checks:\n  - id: rollback\n    kind: change_together\n    when: { added: 'db/*.sql' }\n    require: 'db/undo/{name}'\n  - id: billing\n    kind: change_together\n    when: { any: 'db/**' }\n    require_section: Billing\n    severity: warn\n",
    )
    .unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "init"]);
    let mut f = pr();
    f.head = git(&["rev-parse", "HEAD"]).trim().to_string();
    f.changes = vec![Touched { path: "db/1.sql".into(), old: None, how: 'A' }];
    let judged = |mut f: Facts| {
        obligations(&d, &mut f);
        judge(&Definition::default(), &f, "", NOW)
    };
    let v = judged(f.clone());
    assert_eq!((v.state, v.blockers.len(), v.notes.len()), (State::Blocked, 1, 1), "{v:?}");
    assert!(v.blockers[0].starts_with("`rollback`: `db/1.sql`: added without a change to `db/undo/1.sql`"));
    f.body = "## Billing\nNone.\n".into();
    let far = Facts { head: "0123456789012345678901234567890123456789".into(), ..f.clone() };
    let v = judged(far);
    assert_eq!((v.state, v.notes.len()), (State::Ready, 1), "{v:?}");
    f.changes.push(Touched { path: "db/undo/1.sql".into(), old: None, how: 'A' });
    let v = judged(f);
    assert_eq!((v.state, v.notes.len()), (State::Ready, 0), "{v:?}");
    let _ = std::fs::remove_dir_all(&d);
}
