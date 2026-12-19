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
fn reads_the_definition_and_says_what_is_wrong_with_it() {
    assert!(parse("branches:\n  default: main\n").unwrap().is_none());
    let e = parse("ready:\n  reviewers:\n    - login: x\n      within: soon\n").unwrap_err();
    assert!(e.contains("within: soon"), "{e}");
    assert!(parse("ready:\n  reviewer: []\n").is_err(), "a misspelled key is an error");
    assert_eq!(seconds("1h30m"), Some(5400));
    assert_eq!(seconds("20"), Some(1200));
    assert!(same_login("Claude[bot]", "claude"));
}
