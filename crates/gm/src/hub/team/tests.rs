//! Tests of the team: folding the log into a board and leases, and what an event's signature
//! binds.

use serde_json::{Value, json};

use super::board::{board, leases, path_matches};
use super::*;

fn ev(author: &str, lamport: u64, kind: &str, id: &str, re: Option<&str>, user: &str) -> TeamEvent {
    TeamEvent {
        id: id.into(),
        author: author.into(),
        seq: lamport,
        lamport,
        at: lamport,
        kind: kind.into(),
        repo: None,
        from: Actor { user: user.into(), agent: None, branch: None },
        to: None,
        re: re.map(String::from),
        title: Some("t".into()),
        text: String::new(),
        status: None,
        paths: vec![],
        expires_at: None,
        sig: String::new(),
    }
}

#[test]
fn first_claim_wins_whatever_order_events_arrive_in() {
    let task = ev("aaaa", 1, "task", "aaaa-1", None, "ann");
    let c1 = ev("bbbb", 2, "claim", "bbbb-1", Some("aaaa-1"), "bob");
    let c2 = ev("aaaa", 2, "claim", "aaaa-2", Some("aaaa-1"), "ann");
    // Every hub sorts by (lamport, author) before folding, so both see the same winner.
    let mut x = vec![c1.clone(), task.clone(), c2.clone()];
    let mut y = vec![c2, c1, task];
    for v in [&mut x, &mut y] {
        v.sort_by(|a, b| (a.lamport, &a.author).cmp(&(b.lamport, &b.author)));
    }
    let (bx, by) = (board(&x), board(&y));
    assert_eq!(bx[0].claimed_by.as_ref().unwrap().user, "ann");
    assert_eq!(by[0].claimed_by.as_ref().unwrap().user, "ann");
    assert_eq!(bx[0].lost_claims[0].user, "bob");
}

#[test]
fn only_holder_or_creator_moves_a_task() {
    let mut v =
        vec![ev("aaaa", 1, "task", "aaaa-1", None, "ann"), ev("bbbb", 2, "claim", "bbbb-1", Some("aaaa-1"), "bob")];
    let mut u = ev("cccc", 3, "update", "cccc-1", Some("aaaa-1"), "cat");
    u.status = Some("done".into());
    v.push(u);
    assert_eq!(board(&v)[0].status, "doing");
    let mut u = ev("bbbb", 4, "update", "bbbb-2", Some("aaaa-1"), "bob");
    u.status = Some("done".into());
    v.push(u);
    assert_eq!(board(&v)[0].status, "done");
}

#[test]
fn leases_expire_and_release() {
    let mut l = ev("aaaa", 1, "lease", "aaaa-1", None, "ann");
    l.expires_at = Some(100);
    l.paths = vec!["services/readings/**".into()];
    assert_eq!(leases(std::slice::from_ref(&l), "me", 50).len(), 1);
    assert!(leases(std::slice::from_ref(&l), "me", 150).is_empty());
    let r = ev("aaaa", 2, "release", "aaaa-2", Some("aaaa-1"), "ann");
    assert!(leases(&[l, r], "me", 50).is_empty());
    assert!(path_matches("services/readings/**", "services/readings/rollup/a.sql"));
    assert!(path_matches("services/readings", "services/readings/a.py"));
    assert!(!path_matches("services/read", "services/readings/a.py"));
}

#[test]
fn signatures_bind_the_whole_event() {
    let key = SigningKey::from_bytes(&[7u8; 32]);
    let me = Identity { id: hex(key.verifying_key().as_bytes()), key, user: "ann".into() };
    let mut e = ev(&me.id, 1, "msg", "x", None, "ann");
    e.text = "hello".into();
    e.sig = me.sign(&e.signing_bytes());
    assert!(e.verified());
    e.text = "rm -rf".into();
    assert!(!e.verified(), "an edited event must not verify");
    assert!(!verify(&me.id, b"m", "zz"));
}

#[test]
fn reading_messages_leaves_them_unread_until_acknowledged() {
    let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
    let peer = "b".repeat(64);
    let reader = format!("branch:ack-{}", uuid::Uuid::new_v4());
    for (n, id) in ["m-1", "m-2"].iter().enumerate() {
        let mut e = ev(&peer, 10 + n as u64, "msg", id, None, "bob");
        e.to = Some("all".into());
        e.text = format!("message {n}");
        hub.team.logs.lock().unwrap().entry(peer.clone()).or_default().push(e);
    }
    let unread = |r: &str| views::messages(&hub, None, Some(r), None, 50)["unread"].as_u64().unwrap();
    assert_eq!(unread(&reader), 2);
    assert_eq!(unread(&reader), 2, "reading twice changes nothing");

    let by = json!({ "agent": "Claude Code", "branch": "feature" });
    let acked = ack(&hub, &reader, None, &["m-1".into(), "nope".into()], &by);
    assert_eq!(acked, ["m-1"], "only messages are acknowledged");
    let v = views::messages(&hub, None, Some(&reader), None, 50);
    assert_eq!(v["unread"], 1);
    assert_eq!(v["messages"].as_array().unwrap().iter().filter(|m| m["unread"] == true).count(), 1);
    assert_eq!(unread("me"), 2, "another reader's acknowledgement is its own");

    // Each acknowledgement is recorded with who made it, and survives a restart.
    let log = std::fs::read_to_string(hub.team.dir.join("acks.jsonl")).unwrap();
    let line = log.lines().find(|l| l.contains(&reader)).unwrap();
    let rec: Value = serde_json::from_str(line).unwrap();
    assert_eq!((rec["ids"].clone(), rec["by"]["branch"].clone()), (json!(["m-1"]), json!("feature")));
    assert!(Team::load().acked.lock().unwrap()[&reader].contains("m-1"));

    let next = v["next"].as_u64().unwrap();
    ack(&hub, &reader, Some(next), &[], &by);
    assert_eq!(unread(&reader), 0);
}

#[test]
fn a_message_that_syncs_late_is_unread() {
    let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
    let (ann, bob) = ("a".repeat(64), "b".repeat(64));
    let reader = format!("branch:late-{}", uuid::Uuid::new_v4());
    let arrives = |author: &str, lamport: u64, id: &str| {
        let mut e = ev(author, lamport, "msg", id, None, "x");
        e.to = Some("all".into());
        hub.team.receive_for_test(e);
    };
    let view = |since: Option<u64>| views::messages(&hub, None, Some(&reader), since, 50);
    arrives(&ann, 20, "ann-20");
    let next = view(None)["next"].as_u64().unwrap();
    // Written before ann's while bob's hub was out of reach; here before the acknowledgement of
    // what was on screen arrives.
    arrives(&bob, 5, "bob-5");
    let late = view(Some(next));
    assert_eq!(late["messages"][0]["id"], "bob-5", "it is new since the last look");
    ack(&hub, &reader, Some(next), &[], &json!({}));
    let v = view(None);
    assert_eq!(v["unread"], 1);
    assert_eq!((&v["messages"][0]["id"], &v["messages"][0]["unread"]), (&json!("bob-5"), &json!(true)));
    ack(&hub, &reader, v["next"].as_u64(), &[], &json!({}));
    assert_eq!(view(None)["unread"], 0);
}

#[test]
fn reads_what_earlier_versions_recorded_as_read() {
    let mut sorted = vec![ev("aaaa", 1, "msg", "a-1", None, "ann"), ev("bbbb", 2, "msg", "b-2", None, "bob")];
    sorted.push(ev("aaaa", 3, "msg", "a-3", None, "ann"));
    let acks = "{\"reader\":\"branch:x\",\"upto\":1,\"ids\":[]}\n{\"reader\":\"me\",\"upto\":1}\n";
    let old = read_state(br#"{"me":2}"#, acks, &sorted);
    assert_eq!(old["me"], HashMap::from([("aaaa".to_string(), 1), ("bbbb".to_string(), 2)]));
    assert_eq!(old["branch:x"], HashMap::from([("aaaa".to_string(), 1)]));
    // Once saved in today's form, the old positions no longer count.
    let now = read_state(br#"{"me":{"bbbb":2}}"#, acks, &sorted);
    assert_eq!(now, HashMap::from([("me".to_string(), HashMap::from([("bbbb".to_string(), 2)]))]));
}

#[test]
fn knows_a_hub_on_this_machine() {
    for u in ["http://127.0.0.1:7431", "http://localhost:7421/team", "http://[::1]:7421", "http://0.0.0.0:7421"] {
        assert!(views::on_this_machine(u), "{u}");
    }
    for u in ["http://203.0.113.7:7421", "http://hub.example.com:7421", "", "http://[2001:db8::1]:7421"] {
        assert!(!views::on_this_machine(u), "{u}");
    }
}

#[test]
fn a_remote_added_later_is_seen() {
    let dir = std::env::temp_dir().join(format!("gm-team-remote-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap();
    };
    git(&["init", "-q"]);
    let first = known_repo(&dir, None).unwrap();
    assert!(first.repo.starts_with('/'), "no remote yet: {first:?}");
    assert!(known_repo(&dir, Some(&first)).is_none(), "unchanged config: kept");
    git(&["remote", "add", "origin", "git@github.com:acme/app.git"]);
    let now = known_repo(&dir, Some(&first)).expect("the config changed");
    assert_eq!(now.repo, "github.com/acme/app");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_message_reaches_another_branch_of_the_same_hub() {
    let dir = std::env::temp_dir().join(format!("gm-team-branch-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    crate::git::run(&dir, &["init", "-q", "-b", "blue"]).unwrap();
    let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
    hub.add_project(dir.to_str().unwrap(), Some("fares".into()), true).unwrap();
    // The tests of a run share a folder.
    hub.team.peers.lock().unwrap().clear();
    hub.team.logs.lock().unwrap().clear();
    let wait = |branch: &str| {
        let w = serde_json::json!({ "branch": branch, "events": ["message"], "once": true });
        hub.watches.add("fares", serde_json::from_value(w).unwrap()).unwrap().id
    };
    let (red, blue) = (wait("red"), wait("blue"));
    let send = |to: &str| {
        let p =
            serde_json::json!({ "kind": "msg", "to": to, "text": "I change fare()", "agent": "a", "branch": "red" });
        super::post(&hub, serde_json::from_value(p).unwrap()).unwrap()
    };
    let (e, note) = send("branch:blue");
    assert_eq!(note, None);
    let unread = |reader: &str| messages(&hub, None, Some(reader), None, 50)["unread"].clone();
    assert_eq!((unread("branch:blue"), unread("branch:red"), unread("me")), (1.into(), 0.into(), 0.into()));
    let fired = |id: &str| hub.watches.events(0, Some(id), None, 10).0.len();
    assert_eq!((fired(&blue), fired(&red)), (1, 0), "only the one it is for is woken");
    ack(&hub, "branch:blue", None, &[e.id], &serde_json::Value::Null);
    assert_eq!(unread("branch:blue"), 0);

    send("branch:red");
    assert_eq!((unread("branch:red"), fired(&red)), (0.into(), 0), "to itself");
    assert!(send("branch:bleu").1.unwrap().contains("`bleu`"));
    assert!(send("all").1.is_some(), "no teammates");
    let _ = std::fs::remove_dir_all(&dir);
}

pub(super) fn peer(id: &str, user: &str, introduced_by: Option<&str>) -> Peer {
    Peer {
        id: id.into(),
        user: user.into(),
        hub_name: format!("{user}'s laptop"),
        url: "http://203.0.113.7:7421".into(),
        added_at: 0,
        trust_builds: false,
        introduced_by: introduced_by.map(String::from),
        last_seen: None,
        last_error: None,
        demo: false,
    }
}

#[test]
fn a_team_of_three_hubs_can_be_listed() {
    let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
    let (ann, bob) = ("a".repeat(64), "b".repeat(64));
    *hub.team.peers.lock().unwrap() = vec![peer(&ann, "ann", None), peer(&bob, "bob", Some(&ann))];
    // On a thread: naming who introduced bob while holding the peers' lock never returned.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(overview(&hub)));
    let v = rx.recv_timeout(std::time::Duration::from_secs(20)).expect("the overview answers");
    assert_eq!(v["peers"][1]["introduced_by"], "ann");
}

/// Someone removed comes back with an invite made since, and with nothing they had before.
#[test]
fn a_removed_teammate_needs_a_new_invite() {
    let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
    let t = &hub.team;
    *t.url.write().unwrap() = Some("http://203.0.113.9:7421".into());
    let (ann, bob) = (Identity::for_test(51), Identity::for_test(52));
    t.peers.lock().unwrap().push(peer(&ann.id, "ann", None));
    let hello = serde_json::json!({
        "id": bob.id, "user": "bob", "hub_name": "b", "url": "", "introduced_by": ann.id,
        "intro": ann.sign(format!("introduce:{}", bob.id).as_bytes()),
    });
    let invite = || {
        let v = create_invite(&hub).unwrap()["invite"].as_str().unwrap().to_string();
        v.rsplit_once('#').unwrap().1.split_once('.').unwrap().0.to_string()
    };
    let pair = |code: String| {
        let (id, user) = (bob.id.clone(), "bob".to_string());
        accept_pair(&hub, &bob.id, PairReq { code, id, user, hub_name: "b".into(), url: "".into(), demo: false })
    };
    accept_hello(&hub, &bob.id, &hello).unwrap();
    let old = invite();
    assert!(t.remove_peer(&bob.id));
    assert!(accept_hello(&hub, &bob.id, &hello).unwrap_err().contains("removed you"));
    assert!(pair(old).is_err(), "an invite from before the removal");
    assert!(!t.is_peer(&bob.id));
    assert!(Team::load().removed_at(&bob.id).is_some(), "kept over a restart");
    std::thread::sleep(std::time::Duration::from_millis(5));
    pair(invite()).unwrap();
    assert!(t.is_peer(&bob.id) && t.removed_at(&bob.id).is_none());
    accept_hello(&hub, &bob.id, &hello).unwrap();
}

/// A change stays in flight for teammates once it's committed, and old leftovers don't count.
#[test]
fn committed_paths_are_shared_too() {
    let t = std::env::temp_dir().join(format!("gm-shared-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&t).unwrap();
    let git = |a: &[&str]| {
        let id = ["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false"];
        let out = std::process::Command::new("git").arg("-C").arg(&t).args(id).args(a).output().unwrap();
        assert!(out.status.success(), "git {a:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q", "-b", "main"]);
    std::fs::write(t.join("a.txt"), "1").unwrap();
    std::fs::write(t.join("b.txt"), "1").unwrap();
    git(&["add", "-A"]);
    git(&["commit", "-qm", "init"]);
    git(&["checkout", "-qb", "work"]);
    std::fs::write(t.join("a.txt"), "2").unwrap();
    git(&["commit", "-qam", "a"]);
    std::fs::write(t.join("b.txt"), "2").unwrap();
    let l = crate::hub::worktrees::list(&t).remove(0);
    let w = crate::hub::worktrees::inspect(&l, Some("main"), None);
    assert_eq!(super::sync::shared_paths(&w), ["b.txt", "a.txt"]);
    let _ = std::fs::remove_dir_all(&t);

    let day = 24 * 3600 * 1000;
    let old = WorkItem { last_activity: Some(day), ..Default::default() };
    assert!(super::views::is_current(&old, 2 * day) && !super::views::is_current(&old, 30 * day));
    assert!(super::views::is_current(&WorkItem { pr: Some(1), ..old }, 30 * day));
}
