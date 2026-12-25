//! Tests of the words of issues, the commands that file them, and which are alike.

use std::collections::HashSet;
use std::path::Path;

use serde_json::{Value, json};

use super::words::{id, terms};
use super::*;

const DAY: u64 = 86_400_000;
/// 2026-06-01, in ms.
const NOW: u64 = 1_780_272_000_000;

fn words(t: &str) -> HashSet<String> {
    let mut all: Vec<&str> = "http server parse config error httpserver parseconfig vite.config.ts vite ts read \
        timeout v2 iphone phone"
        .split_whitespace()
        .collect();
    let has: HashSet<u32> = terms(t, None).0.into_iter().map(|x| x.0).collect();
    all.retain(|w| has.contains(&id(w)));
    all.into_iter().map(String::from).collect()
}

#[test]
fn names_of_code_count_whole_and_in_parts() {
    let set = |s: &str| s.split_whitespace().map(String::from).collect::<HashSet<_>>();
    assert_eq!(words("HTTPServer"), set("http server httpserver"));
    assert_eq!(words("parseConfig() errors"), set("parse config error parseconfig"));
    assert_eq!(words("the reading of vite.config.ts"), set("read vite config ts vite.config.ts"));
    assert_eq!(words("<!-- parse the config --> see https://example.com/http/server"), set(""));
}

#[test]
fn an_issue_is_read_from_a_branch_that_names_one() {
    for (b, n) in [
        ("412-fix-login", 412),
        ("ann/412-fix-login", 412),
        ("fix/issue-412", 412),
        ("gh412", 412),
        ("fix-gh-412-login", 412),
        ("issue_7", 7),
        ("412_login", 412),
    ] {
        assert_eq!(on_branch(b), Some(n), "{b}");
    }
    for b in
        ["main", "node-22", "release-3.0", "3-0-release", "2026-12-25-notes", "fix-utf8", "v2", "412", "bump-axum-0-9"]
    {
        assert_eq!(on_branch(b), None, "{b}");
    }
}

#[test]
fn an_issue_is_read_from_a_text() {
    assert_eq!(numbers("Fix #412 and GH-7, see https://github.com/o/r/issues/9"), [412, 7, 9]);
    assert_eq!(numbers("issue 412 is about color #123abc, a/b#4 and &#39;"), [412]);
    assert_eq!(closes("Fixes #4, resolves: #5. Related to #6. Closes https://github.com/o/r/issues/8"), [4, 5, 8]);
}

#[test]
fn reads_what_a_command_files() {
    let t = std::env::temp_dir().join(format!("gm-similar-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&t).unwrap();
    std::fs::write(t.join("body.md"), "From a file.\n").unwrap();
    let of = |c: &str| opening(c, &t);
    let o = of("cd web && gh issue create -t \"Login fails\" --body 'With a token.' --label bug").unwrap();
    assert_eq!((o.kind, o.title.as_str(), o.body.as_str()), (Kind::Issue, "Login fails", "With a token."));
    let o = of("gh pr create --title=\"fix: login\" -F body.md -H ann:412-login -R o/r").unwrap();
    assert_eq!((o.kind, o.body.as_str()), (Kind::PullRequest, "From a file.\n"));
    assert_eq!((o.head.as_deref(), o.repo.as_deref()), (Some("412-login"), Some("o/r")));
    let heredoc = "gh pr create --title \"fix: login\" --body \"$(cat <<'EOF'\n## What\nFixes #412\nEOF\n)\"";
    assert_eq!(of(heredoc).unwrap().body, "## What\nFixes #412");
    assert_eq!(of("gh issue create -t x -F - <<EOF\nfrom stdin\nEOF").unwrap().body, "from stdin");
    for no in [
        "gh issue list",
        "gh issue view 4",
        "gh pr create --web",
        "echo gh issue create",
        "git commit -m 'gh pr create'",
    ] {
        assert_eq!(of(no), None, "{no}");
    }
    assert_eq!(opening("gh pr create --fill", Path::new("/")).unwrap().title, "");
    std::fs::remove_dir_all(&t).ok();
}

fn day(ago: u64) -> String {
    // Days back from 2026-06-01, within May and April.
    let d = 31 - i64::try_from(ago).unwrap();
    if d > 0 { format!("2026-05-{d:02}T00:00:00Z") } else { format!("2026-04-{:02}T00:00:00Z", d + 30) }
}

fn issue(n: u64, title: &str, body: &str, state: &str) -> Value {
    json!({ "number": n, "title": title, "body": body, "url": format!("https://github.com/o/r/issues/{n}"), "state": state,
        "createdAt": day(40), "updatedAt": day(20), "closedAt": if state == "OPEN" { Value::Null } else { json!(day(20)) },
        "author": { "__typename": "User", "login": "ann" } })
}

pub(crate) fn corpus(nodes: &[(Kind, Value)]) -> Corpus {
    let filler = [
        "Dark mode for the settings page",
        "Export reports as CSV",
        "Crash when the disk is full",
        "Add a Polish translation",
        "Slow start on Windows",
        "Keyboard shortcut to close a tab",
        "Docs: explain the cache",
        "Upgrade to Node 24",
        "Search ignores accents",
        "Tooltip stays open after a click",
        "Images are blurry on Retina screens",
        "Print layout is cut off",
    ];
    let docs = filler
        .iter()
        .enumerate()
        .map(|(i, t)| (Kind::Issue, issue(900 + i as u64, t, "It would help us a lot.", "OPEN")))
        .chain(nodes.iter().cloned())
        .map(|(k, v)| read::doc(k, &v, &HashSet::new()))
        .collect();
    Corpus { read_at: crate::sysdetect::now_ms(), full_at: crate::sysdetect::now_ms(), docs, templates: HashSet::new() }
}

fn ask(c: &Corpus, title: &str, body: &str) -> Vec<Hit> {
    c.similar(&Query { title: title.into(), body: body.into(), ..Default::default() }, NOW, 3)
}

#[test]
fn finds_the_issue_that_is_there_already() {
    let c = corpus(&[(
        Kind::Issue,
        issue(412, "Login fails with an expired refresh token", "`renewSession` raises `TokenExpired`.", "OPEN"),
    )]);
    let h = ask(&c, "Can't log in: refresh token expired", "renewSession() throws TokenExpired after a day");
    assert_eq!(h[0].number, 412);
    assert!(h[0].strong, "{h:?}");
    assert!(h[0].shares.iter().any(|w| w == "renewSession" || w == "TokenExpired"), "{:?}", h[0].shares);
    // Filed twice already: neither is ahead of the other, but the title is the same.
    let twice = |n| (Kind::Issue, issue(n, "Login fails with an expired refresh token", "", "OPEN"));
    let h = ask(&corpus(&[twice(412), twice(413)]), "Login fails: refresh token expired", "");
    assert!(h[0].strong, "{h:?}");
    let h = ask(&c, "Add a login page for guests", "It would help us a lot.");
    assert!(h.iter().all(|h| !h.strong), "{h:?}");
}

#[test]
fn a_duplicate_and_a_pull_request_lead_to_their_issue() {
    let mut dup = issue(420, "Session renewal throws TokenExpired", "", "CLOSED");
    dup["duplicateOf"] = json!({ "number": 412 });
    let mut pr = issue(421, "fix: renew the session before it ends", "", "OPEN");
    pr["closingIssuesReferences"] = json!({ "nodes": [{ "number": 412 }] });
    let nodes =
        [(Kind::Issue, issue(412, "Login fails after a day", "", "OPEN")), (Kind::Issue, dup), (Kind::PullRequest, pr)];
    let c = corpus(&nodes);
    let h = ask(&c, "TokenExpired on session renewal", "");
    assert_eq!(h[0].number, 412);
    assert_eq!(h[0].via[0].number, 420);
    assert!(!h.iter().any(|h| matches!(h.number, 420 | 421)), "{h:?}");
    // What came after the one asked about wasn't there to be found.
    let first = Query { title: "TokenExpired on session renewal".into(), before: Some(420), ..Default::default() };
    assert!(c.similar(&first, NOW, 9).iter().all(|h| h.number < 420 && h.via.is_empty()));
    // Asked about one of them, it isn't its own answer; a pull request is compared with its kind.
    let h = c.similar(&Query { number: Some(420), ..Default::default() }, NOW, 3);
    assert!(h.iter().all(|h| h.number != 420));
    let only =
        Query { title: "Renew the session before it ends".into(), only: Some(Kind::PullRequest), ..Default::default() };
    assert_eq!(c.similar(&only, NOW, 3).iter().map(|h| h.number).collect::<Vec<_>>(), [421]);
}

#[test]
fn what_closed_long_ago_and_bots_are_left_out() {
    let old = issue(412, "Login fails with an expired refresh token", "", "CLOSED");
    let mut bot = issue(413, "Bump refresh-token from 1.2 to 1.3", "", "OPEN");
    bot["author"]["__typename"] = json!("Bot");
    let c = corpus(&[(Kind::Issue, old), (Kind::PullRequest, bot)]);
    let q = Query { title: "Login fails: expired refresh token".into(), ..Default::default() };
    assert_eq!(c.similar(&q, NOW, 1)[0].number, 412);
    let later = c.similar(&q, NOW + 91 * DAY, 5);
    assert!(!later.iter().any(|h| matches!(h.number, 412 | 413)), "{later:?}");
}
