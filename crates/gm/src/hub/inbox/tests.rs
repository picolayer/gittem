//! Tests of the inbox: its items over time, and what makes one.

use std::path::Path;

use super::*;
use crate::forge::{ChangeRequest, ForgeView, PipelineRun};
use crate::hub::worktrees::{Listed, Worktree, inspect};

const P: &str = "bookshop";

fn need(key: &str, kind: Kind, causes: &[&str]) -> Need {
    Need {
        key: key.into(),
        kind,
        priority: Priority::Normal,
        project: Some(P.into()),
        title: format!("about {key}"),
        detail: String::new(),
        link: "/pulls".into(),
        url: None,
        branches: vec![],
        causes: causes.iter().map(|c| c.to_string()).collect(),
    }
}

fn found(needs: Vec<Need>) -> Found {
    Found {
        needs,
        judged: [(Kind::CiFailed, Some(P.to_string())), (Kind::Conflict, Some(P.to_string()))].into(),
        projects: [P.to_string()].into(),
    }
}

fn ci(causes: &[&str]) -> Vec<Need> {
    vec![need("ci:fix", Kind::CiFailed, causes)]
}

fn only(b: &Inbox) -> Item {
    let v = b.list(|_| true);
    assert_eq!(v.len(), 1, "{v:?}");
    v[0].clone()
}

#[test]
fn the_same_cause_is_one_item_and_a_new_one_is_news() {
    let b = Inbox::default();
    assert!(b.update(found(ci(&["c1"])), 1000));
    assert!(!b.update(found(ci(&["c1"])), 2000), "nothing new, nothing to tell or to save");
    let i = only(&b);
    assert_eq!((i.at, i.changed_at, i.read), (1000, 1000, false));

    b.act(std::slice::from_ref(&i.id), Action::Done, None).unwrap();
    b.update(found(ci(&["c1"])), 3000);
    assert_eq!(only(&b).state(), State::Done, "still failing for the commit the person saw");
    assert!(b.update(found(ci(&["c2"])), 4000));
    let i = only(&b);
    assert_eq!((i.state(), i.read, i.at, i.changed_at), (State::Open, false, 1000, 4000));
}

#[test]
fn an_item_closes_with_its_cause_and_remembers_what_was_done() {
    let b = Inbox::default();
    b.update(found(ci(&["c1"])), 1000);
    let id = only(&b).id;
    b.act(std::slice::from_ref(&id), Action::Done, None).unwrap();
    // The checks run again, and fail again.
    assert!(b.update(found(vec![]), 2000));
    assert!(only(&b).closed_at.is_some());
    b.update(found(ci(&["c1"])), 3000);
    let i = only(&b);
    assert!(i.closed_at.is_none() && i.state() == State::Done, "{i:?}");
}

#[test]
fn what_could_not_be_judged_stays() {
    let b = Inbox::default();
    b.update(found(ci(&["c1"])), 1000);
    // After a restart, before GitHub answered.
    let mut f = found(vec![]);
    f.judged.clear();
    assert!(!b.update(f, 2000));
    assert_eq!(only(&b).state(), State::Open);
    // A project the hub no longer serves takes its items along.
    assert!(b.update(Found::default(), 3000));
    assert_eq!(only(&b).state(), State::Done);
}

#[test]
fn a_snoozed_item_comes_back_unread() {
    let b = Inbox::default();
    let now = now_ms();
    b.update(found(ci(&["c1"])), now);
    let id = [only(&b).id];
    assert!(b.act(&id, Action::Snooze, None).is_err());
    assert!(b.act(&id, Action::Snooze, Some(now - 1)).is_err());
    let until = b.act(&id, Action::Snooze, Some(now + 400 * DAY)).unwrap()[0].snoozed_until.unwrap();
    assert!(until <= now_ms() + SNOOZE_MAX);
    // News doesn't end it: the person chose the time.
    b.update(found(ci(&["c2"])), now + 1);
    assert_eq!(only(&b).state(), State::Snoozed);
    assert!(b.update(found(ci(&["c2"])), until));
    let i = only(&b);
    assert_eq!((i.state(), i.read), (State::Open, false));
}

#[test]
fn an_approval_is_answered_and_not_put_away() {
    let b = Inbox::default();
    b.update(found(vec![need("secret:a1", Kind::SecretApproval, &["a1"])]), 1000);
    let id = [only(&b).id];
    assert!(b.act(&id, Action::Done, None).unwrap_err().contains("gm secrets approve"));
    assert!(b.act(&id, Action::Snooze, Some(now_ms() + 1000)).is_err());
    assert!(b.act(&id, Action::Read, None).unwrap()[0].read);
    assert!(b.act(&["nope".into()], Action::Read, None).unwrap_err().starts_with("no inbox item"));
}

#[test]
fn it_survives_a_restart_and_stays_small() {
    let dir = std::env::temp_dir().join(format!("gm-inbox-{}", uuid::Uuid::new_v4()));
    let file = dir.join("hub-inbox.json");
    let b = Inbox::open(Some(file.clone()));
    let many = |n: usize| {
        let long = "x".repeat(5000);
        (0..n)
            .map(|k| Need {
                title: long.clone(),
                detail: long.clone(),
                ..need(&format!("k{k}"), Kind::Conflict, &["c"])
            })
            .collect::<Vec<_>>()
    };
    b.update(found(many(KEEP_OPEN + 50)), 1000);
    let id = b.list(|_| true)[0].id.clone();
    b.act(std::slice::from_ref(&id), Action::Done, None).unwrap();
    let again = Inbox::open(Some(file.clone()));
    assert_eq!(again.list(|_| true).len(), KEEP_OPEN);
    assert_eq!(again.list(|i| i.state() == State::Done)[0].id, id);
    assert!(std::fs::metadata(&file).unwrap().len() < 1_000_000);
    again.update(found(vec![]), 2000);
    assert_eq!(again.list(|_| true).len(), KEEP_CLOSED);
    again.update(found(vec![]), 3000 + CLOSED_FOR);
    assert!(again.list(|_| true).is_empty());
    // A damaged file is an empty inbox, not a hub that doesn't start.
    std::fs::write(&file, "{").unwrap();
    assert!(Inbox::open(Some(file)).list(|_| true).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- from what the hub knows ----

fn tree(path: &str, branch: &str) -> Worktree {
    let l = Listed {
        path: path.into(),
        head: "a".repeat(40),
        branch: Some(branch.into()),
        detached: false,
        locked: false,
        prunable: true,
        main: false,
        admin: None,
    };
    Worktree { last_activity: Some(now_ms()), ..inspect(&l, None, None) }
}

fn pull(number: u64, author: &str, branch: &str, checks: &str, review: &str) -> ChangeRequest {
    ChangeRequest {
        number,
        title: format!("Change {number}"),
        url: format!("https://example.com/pull/{number}"),
        author: author.into(),
        state: "open".into(),
        branch: branch.into(),
        base: "main".into(),
        created_at: String::new(),
        updated_at: String::new(),
        additions: 1,
        deletions: 0,
        review: review.into(),
        checks: checks.into(),
        labels: vec![],
        head_sha: format!("{number:0>40}"),
    }
}

fn run(id: u64, workflow: &str, branch: &str, sha: &str, actor: &str, conclusion: &str) -> PipelineRun {
    PipelineRun {
        id,
        workflow: workflow.into(),
        title: String::new(),
        url: format!("https://example.com/runs/{id}"),
        branch: branch.into(),
        event: "push".into(),
        status: "completed".into(),
        conclusion: Some(conclusion.into()),
        no_runner: false,
        actor: actor.into(),
        sha: sha.into(),
        started_at: String::new(),
        updated_at: String::new(),
        number: id,
    }
}

fn hub_with_project() -> (SharedHub, String, std::path::PathBuf) {
    let d = std::env::temp_dir().join(format!("gm-inbox-hub-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
    let p = hub.add_project(d.to_str().unwrap(), Some(P.into()), false).unwrap();
    let id = p.id.clone();
    (hub, id, d)
}

fn titles(hub: &SharedHub) -> Vec<String> {
    let mut t: Vec<String> = collect::collect(hub, now_ms()).needs.into_iter().map(|n| n.title).collect();
    t.sort();
    t
}

#[test]
fn github_makes_items_of_your_pull_requests_only() {
    let (hub, p, d) = hub_with_project();
    assert!(!collect::collect(&hub, now_ms()).judged.contains(&(Kind::CiFailed, Some(p.clone()))), "nothing read yet");
    let sha = "0000007";
    let mut v = ForgeView {
        read: true,
        viewer: Some("Robin".into()),
        open_pulls: vec![
            pull(1, "robin", "covers", "success", "approved"),
            pull(2, "robin", "prices", "success", "review_required"),
            pull(3, "robin", "search", "success", "changes_requested"),
            pull(4, "sam", "stock", "failure", "none"),
            ChangeRequest {
                head_sha: format!("{sha}{}", "0".repeat(33)),
                ..pull(7, "robin", "tax", "failure", "none")
            },
        ],
        runs: (1..=20).map(|n| run(n, &format!("job{n}"), "tax", sha, "robin", "failure")).collect(),
        ..Default::default()
    };
    // main, broken by you and by someone else; and a branch whose newest commit passes.
    v.runs.push(run(30, "build", "main", "bbb", "robin", "failure"));
    v.runs.push(run(31, "lint", "main", "bbb", "sam", "failure"));
    v.runs.push(run(32, "build", "fonts", "new", "robin", "success"));
    v.runs.push(run(33, "lint", "fonts", "old", "robin", "failure"));
    hub.forge.put(&p, v);
    assert_eq!(
        titles(&hub),
        [
            "#1 is ready to merge: Change 1",
            "CI failed on #7: Change 7",
            "CI failed on main",
            "Changes requested on #3: Change 3",
        ]
    );
    let f = collect::collect(&hub, now_ms());
    let ci = f.needs.iter().find(|n| n.key == format!("ci:{p}:tax")).unwrap();
    assert_eq!(ci.detail, "job1, job2, job3 and 17 more failed for commit 0000007");
    assert_eq!(ci.causes.len(), 1, "twenty failed checks are one item with one cause");
    // No runner for one of two failed runs is still a failure; for the only one, it isn't.
    let mut v = hub.forge.peek(&p).unwrap();
    v.runs.iter_mut().find(|r| r.id == 1).unwrap().no_runner = true;
    v.runs.iter_mut().find(|r| r.id == 30).unwrap().no_runner = true;
    hub.forge.put(&p, v);
    let titles = titles(&hub);
    assert!(titles.contains(&"CI failed on #7: Change 7".into()), "{titles:?}");
    assert!(titles.contains(&"CI found no runner on main".into()), "{titles:?}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn without_a_login_yours_is_what_is_checked_out_here() {
    let (hub, p, d) = hub_with_project();
    hub.worktrees.lock().unwrap().insert(p.clone(), vec![tree("/work/stock", "stock")]);
    let open_pulls = vec![pull(1, "robin", "covers", "failure", "none"), pull(4, "bot", "stock", "failure", "none")];
    let runs = vec![run(1, "build", "main", "bbb", "robin", "failure")];
    hub.forge.put(&p, ForgeView { read: true, open_pulls, runs, ..Default::default() });
    assert_eq!(titles(&hub), ["CI failed on #4: Change 4"]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn open_threads_wait_for_an_answer_until_the_next_push() {
    let (hub, p, d) = hub_with_project();
    let pr = pull(5, "robin", "covers", "success", "approved");
    let v = Verdict {
        state: Ready::Blocked,
        pr: 5,
        url: pr.url.clone(),
        branch: pr.branch.clone(),
        head: pr.head_sha.clone(),
        done: vec![],
        waiting: vec![],
        blockers: vec!["1 thread".into()],
        threads: vec![crate::ready::OpenThread {
            path: "shop/cart.py".into(),
            line: Some(3),
            author: "sam".into(),
            text: "What if the cart is empty?".into(),
            url: "https://example.com/t/1".into(),
        }],
        skipped: vec![],
        notes: vec![],
        recheck_at: None,
        definition: String::new(),
        github: None,
    };
    hub.inbox.judged(&p, &v);
    let view = |pr: ChangeRequest| ForgeView {
        read: true,
        viewer: Some("robin".into()),
        open_pulls: vec![pr],
        ..Default::default()
    };
    hub.forge.put(&p, view(pr.clone()));
    let f = collect::collect(&hub, now_ms());
    assert_eq!(f.needs.len(), 1, "approved and green, and not ready: {:?}", f.needs);
    assert_eq!(f.needs[0].title, "Answer the review of #5: Change 5");
    assert_eq!(f.needs[0].detail, "1 thread waits for your answer. sam in shop/cart.py: What if the cart is empty?");
    hub.forge.put(&p, view(ChangeRequest { head_sha: "f".repeat(40), ..pr }));
    assert_eq!(titles(&hub), ["#5 is ready to merge: Change 5"]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn conflicts_are_one_item_for_each_piece_of_your_work() {
    use crate::hub::conflicts::{ConflictReport, FileOverlap, Overlap, Work};
    let (hub, p, d) = hub_with_project();
    hub.worktrees.lock().unwrap().insert(p.clone(), vec![tree("/work/a", "covers"), tree("/work/b", "prices")]);
    let work = |id: &str, kind, branch: &str, pr| Work {
        id: id.into(),
        kind,
        branch: Some(branch.into()),
        label: branch.into(),
        pr,
        ..Default::default()
    };
    let over = |a: &str, b: &str| Overlap {
        a: a.into(),
        b: b.into(),
        risk: "high",
        files: vec![FileOverlap { path: "shop/cart.py".into(), kind: "lines", ranges: vec![] }],
    };
    let rep = ConflictReport {
        work: vec![
            work("/work/a", "worktree", "covers", None),
            work("/work/b", "worktree", "prices", None),
            work("pr:8", "pull_request", "stock", Some(8)),
            work("pr:9", "pull_request", "tax", Some(9)),
        ],
        overlaps: vec![over("/work/a", "/work/b"), over("pr:8", "/work/a"), over("pr:8", "pr:9")],
        ..Default::default()
    };
    let swapped =
        ConflictReport { overlaps: vec![over("/work/b", "/work/a")], work: rep.work.clone(), ..Default::default() };
    hub.set_conflicts(&p, rep);
    let f = collect::collect(&hub, now_ms());
    assert_eq!(f.needs.len(), 1, "two other people's pull requests aren't yours: {:?}", f.needs);
    assert_eq!(f.needs[0].title, "covers has 2 predicted conflicts");
    assert_eq!(f.needs[0].branches, ["covers", "prices"]);
    hub.set_conflicts(&p, swapped);
    let again = collect::collect(&hub, now_ms()).needs;
    assert_eq!((again.len(), &again[0].key), (1, &f.needs[0].key), "the same item, whichever wrote last");
    assert!(again[0].causes.is_subset(&f.needs[0].causes), "{:?} {:?}", again[0].causes, f.needs[0].causes);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn leftovers_wait_until_the_session_is_silent() {
    let (hub, p, d) = hub_with_project();
    let who = crate::effects::Who { session: Some("s1".into()), project: Some(p.clone()), ..Default::default() };
    let effect = |kind: &str| crate::effects::Effect { kind: kind.into(), what: "x".into(), ..Default::default() };
    hub.effects.record(&who, vec![effect("container"), effect("database"), effect("pull_request")]);
    let at = |ms: u64| collect::collect(&hub, now_ms() + ms).needs;
    assert!(at(0).is_empty());
    let later = at(3600 * 1000);
    assert_eq!(later.len(), 1);
    assert_eq!(
        (later[0].title.as_str(), later[0].detail.as_str()),
        ("Agents left 2 things running", "container, database")
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_node_is_offline_after_a_while_and_its_disk_counts_once() {
    let (hub, _, d) = hub_with_project();
    let now = hub.started_at + 3600 * 1000;
    let node = |name: &str, host: &str, workdir: &str| {
        let hello = serde_json::from_value(json!({
            "name": name, "kind": "desktop", "hostname": host, "os": "linux", "arch": "x86_64", "cpus": 8,
            "mem_total_mb": 1000, "tools": [], "agents": [], "labels": [], "workdir": workdir, "version": "0",
        }));
        hub.node_connected(hello.unwrap(), tokio::sync::mpsc::unbounded_channel().0)
    };
    let (a, _) = node("attic", "attic", "/a");
    let (b, _) = node("attic two", "attic", "/b");
    let (c, conn) = node("cellar", "cellar", "/c");
    for id in [&a, &b] {
        let m = json!({ "cpu_usage": 1.0, "mem_used_mb": 1, "load": 0.1, "disk_total_mb": 500_000, "disk_used_mb": 497_000, "gittem_used_mb": 1 });
        hub.node_heartbeat(id, serde_json::from_value(m).unwrap());
    }
    hub.node_disconnected(&c, conn);
    assert!(collect::collect(&hub, hub.started_at + 1000).needs.is_empty(), "nodes reconnect after a restart");
    let f = collect::collect(&hub, now).needs;
    let got: Vec<(&str, Priority)> = f.iter().map(|n| (n.title.as_str(), n.priority)).collect();
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[0].0.ends_with("is almost out of disk space") && got[0].1 == Priority::Urgent);
    assert_eq!(got[1], ("cellar is offline", Priority::Normal));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_refresh_tells_the_gui_only_what_changed() {
    let (hub, p, d) = hub_with_project();
    refresh(&hub);
    let mut events = hub.events.subscribe();
    let mut told = || std::iter::from_fn(|| events.try_recv().ok()).filter(|e| e.name == "inbox").count();
    refresh(&hub);
    assert_eq!(told(), 0);
    let open_pulls = vec![pull(1, "robin", "covers", "failure", "none")];
    hub.forge.put(&p, ForgeView { read: true, viewer: Some("robin".into()), open_pulls, ..Default::default() });
    refresh(&hub);
    refresh(&hub);
    assert_eq!(told(), 1);
    assert_eq!(hub.inbox.counts()["unread"], 1);
    assert!(Path::new(&d).exists());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn what_was_resolved_and_comes_back_is_news() {
    let conflict = |causes: &[&str]| found(vec![need("conflict:red", Kind::Conflict, causes)]);
    let done = |b: &Inbox| b.act(&[only(b).id], Action::Done, None).map(|_| ()).unwrap();
    let b = Inbox::default();
    b.update(conflict(&["blue|red"]), 1000);
    done(&b);
    b.update(conflict(&["blue|red"]), 2000);
    assert_eq!(only(&b).state(), State::Done, "the one the person knows about");
    b.update(found(vec![]), 3000);
    assert!(b.update(conflict(&["blue|red"]), 4000));
    let i = only(&b);
    assert_eq!((i.state(), i.read, i.at), (State::Open, false, 4000));

    // One of two is resolved and comes back.
    b.update(conflict(&["blue|red", "green|red"]), 5000);
    done(&b);
    b.update(conflict(&["green|red"]), 6000);
    assert_eq!(only(&b).state(), State::Done);
    b.update(conflict(&["blue|red", "green|red"]), 7000);
    assert_eq!(only(&b).state(), State::Open);

    let b = Inbox::default();
    let review = |causes: &[&str]| found(vec![need("review:7", Kind::Review, causes)]);
    b.update(review(&[CHANGES, "thread-1"]), 1000);
    done(&b);
    b.update(review(&["thread-1"]), 2000);
    b.update(review(&[CHANGES, "thread-1"]), 3000);
    assert_eq!(only(&b).state(), State::Open);

    let b = Inbox::default();
    let disk = |level: &str| found(vec![need("disk:here", Kind::Disk, &[level])]);
    for level in ["low", "nearly"] {
        b.update(disk(level), 1000);
        assert_eq!(only(&b).state(), State::Open);
        done(&b);
    }
    b.update(disk("low"), 2000);
    assert_eq!(only(&b).state(), State::Done, "more room than before");
}

#[test]
fn a_pushed_credential_asks_to_be_revoked() {
    let (hub, p, d) = hub_with_project();
    let leak = crate::credentials::Found {
        path: "shop/mail.py".into(),
        line: None,
        what: "a SendGrid key".into(),
        starts: Some("SG.x".into()),
        sure: true,
        commit: Some("c1".into()),
        pushed: Some("origin/mail".into()),
    };
    let w = Worktree { leaked: vec![leak], ..tree("/work/a", "mail") };
    hub.worktrees.lock().unwrap().insert(p, vec![w, tree("/work/b", "prices")]);
    let f = collect::collect(&hub, now_ms()).needs;
    assert_eq!((f.len(), f[0].priority, &f[0].branches[..]), (1, Priority::Urgent, &["mail".to_string()][..]));
    assert_eq!(f[0].title, "Revoke a credential that was pushed to origin/mail");
    assert!(f[0].detail.starts_with("a SendGrid key (SG.x…) in shop/mail.py"), "{}", f[0].detail);
    let _ = std::fs::remove_dir_all(&d);
}
