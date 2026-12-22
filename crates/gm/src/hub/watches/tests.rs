//! What watches fire, for whom, and the commands they hand back.

use super::*;

#[test]
fn resume_commands_quote_what_they_name() {
    let c = resume_command("/wt/it's here", "abc-1");
    assert!(c.starts_with("cd '/wt/it'\\''s here' && claude -p \""), "{c}");
    assert!(c.ends_with("--resume 'abc-1'"), "{c}");
    // The event reaches it through the environment only.
    assert!(c.contains("$GITTEM_EVENT_KIND") && !c.contains("GITTEM_EVENT_TITLE"));
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "claude() {{ printf '%s|' \"$PWD\" \"$@\"; }}; cd /; GITTEM_EVENT_KIND=ci_failed GITTEM_PR=7 eval {}",
            crate::impact::shell_quote(&c.replacen("cd '/wt/it'\\''s here'", "cd /", 1))
        ))
        .output()
        .unwrap();
    let got = String::from_utf8_lossy(&out.stdout);
    assert!(got.contains("gittem woke you: ci_failed on PR #7.") && got.ends_with("--resume|abc-1|"), "{got}");
}

#[test]
fn a_wait_lives_as_long_as_it_waits_and_hears_what_already_happened() {
    let hub = crate::hub::state::Hub::new("t".into(), "tok".into(), None);
    let new = |v: serde_json::Value| serde_json::from_value::<NewWatch>(v).unwrap();
    let a = hub
        .watches
        .add("p", new(serde_json::json!({ "pr": 7, "events": ["merged"], "once": true, "seconds": 120 })))
        .unwrap();
    let b = hub.watches.add("p", new(serde_json::json!({ "pr": 7, "events": ["merged"], "once": true }))).unwrap();
    assert_eq!((a.expires_at - a.created_at, b.expires_at - b.created_at), (120_000, 24 * 3_600_000));
    // A long-poll keeps it alive; touching never shortens a watch.
    hub.watches.touch(&a.id, 600_000);
    hub.watches.touch(&b.id, 1_000);
    let expiry = |id: &str| hub.watches.list(None).into_iter().find(|w| w.id == id).map(|w| w.expires_at);
    assert!(expiry(&a.id).unwrap() >= a.created_at + 599_000);
    assert_eq!(expiry(&b.id), Some(b.expires_at));
    // What had already happened goes to the new wait only.
    let mut e = event("p", "merged", "#7 merged".into(), "already merged into main".into());
    e.pr = Some(7);
    fire_to(&hub, e, &a.id);
    assert_eq!(hub.watches.events(0, Some(&a.id), None, 10).0.len(), 1);
    assert!(hub.watches.events(0, Some(&b.id), None, 10).0.is_empty());
    assert_eq!((expiry(&a.id), expiry(&b.id).is_some()), (None, true), "a fired wait is done");
    let (events, _, alive) = hub.watches.poll(0, Some(&a.id), None, 10);
    assert_eq!((events.len(), alive), (1, false));

    // Whoever polls while it fires sees the watch, or its event: never neither.
    for n in 0..200 {
        let w = hub.watches.add("p", new(serde_json::json!({ "pr": 9, "events": ["merged"], "once": true }))).unwrap();
        let since = hub.watches.poll(0, None, None, 1).1;
        std::thread::scope(|s| {
            s.spawn(|| {
                let mut e = event("p", "merged", "#9 merged".into(), String::new());
                e.pr = Some(9);
                fire(&hub, e);
            });
            loop {
                let (events, _, alive) = hub.watches.poll(since, Some(&w.id), None, 10);
                assert!(alive || !events.is_empty(), "round {n}");
                if !events.is_empty() {
                    break;
                }
            }
        });
    }
}

#[test]
fn a_conflict_that_loses_a_file_is_not_a_new_one() {
    let conflict = |files: &[&str]| Found {
        between: "/wt/a|/wt/b".into(),
        files: files.iter().map(|f| f.to_string()).collect(),
        conflict: (vec!["/wt/a".into()], "a and b change the same lines".into(), String::new()),
    };
    let both: HashSet<String> = conflict(&["app.py", "test_app.py"]).keys().into_iter().collect();
    assert!(conflict(&["app.py"]).since(&both).is_none());
    let (_, _, detail) = conflict(&["app.py", "db.py"]).since(&both).unwrap();
    assert_eq!(detail, "db.py", "only what is new is named");
    let gone = Found { files: vec![], ..conflict(&[]) };
    let known: HashSet<String> = gone.keys().into_iter().collect();
    assert!(conflict(&[]).since(&known).is_none() && gone.since(&HashSet::new()).is_some());
}

#[test]
fn b64() {
    assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
    assert_eq!(base64_encode(b"hi!"), "aGkh");
}

#[test]
fn matching() {
    let w = Watch {
        id: "w".into(),
        project: "p".into(),
        label: None,
        pr: Some(7),
        branch: None,
        worktree: None,
        events: vec!["merged".into()],
        wake: None,
        node: None,
        agent: None,
        once: true,
        created_at: 0,
        expires_at: u64::MAX,
        fired: 0,
        last_fired_at: None,
    };
    let mut e = event("p", "merged", "x".into(), String::new());
    e.pr = Some(7);
    assert!(matches(&w, &e));
    e.kind = "ci_failed".into();
    assert!(!matches(&w, &e));
    let mut w2 = w.clone();
    w2.pr = None;
    w2.worktree = Some("/wt/a".into());
    w2.events = vec!["any".into()];
    let mut c = event("p", "conflict", "x".into(), String::new());
    c.involves = vec!["/wt/a".into(), "/wt/b".into()];
    assert!(matches(&w2, &c));

    // A base move: worktree a was told what it means for it; b wasn't assessed.
    let watch = |wt: Option<&str>, branch: Option<&str>| Watch {
        pr: None,
        worktree: wt.map(String::from),
        branch: branch.map(String::from),
        events: vec!["base_moved".into()],
        ..w.clone()
    };
    let (on_a, on_b, any, by_branch) =
        (watch(Some("/wt/a"), None), watch(Some("/wt/b"), None), watch(None, None), watch(None, Some("fix-a")));
    let mut mine = event("p", "base_moved", "main moved: nothing reaches".into(), String::new());
    mine.involves = vec!["/wt/a".into(), "fix-a".into()];
    mine.branch = Some("fix-a".into());
    let mut moved = event("p", "base_moved", "main moved".into(), String::new());
    moved.branch = Some("main".into());
    moved.involves = vec!["origin/main".into(), "assessed:/wt/a".into(), "assessed:fix-a".into()];
    assert!(matches(&on_a, &mine) && matches(&by_branch, &mine));
    assert!(!matches(&on_b, &mine) && !matches(&any, &mine));
    assert!(!matches(&on_a, &moved) && !matches(&by_branch, &moved));
    assert!(matches(&on_b, &moved) && matches(&any, &moved));
    // Only a worktree someone watches is worth tracing.
    let ws = [on_b, any, by_branch];
    assert!(asks_about(&ws, "p", "/wt/b", None) && asks_about(&ws, "p", "/wt/x", Some("fix-a")));
    assert!(!asks_about(&ws, "p", "/wt/a", Some("other")) && !asks_about(&ws, "q", "/wt/b", None));
}
