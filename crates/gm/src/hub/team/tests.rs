//! Tests of the team: folding the log into a board and leases, and what an event's signature
//! binds.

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
