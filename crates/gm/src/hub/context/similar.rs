//! Work that is already being done: when a session starts on an issue, who else is on it; before a
//! command files an issue or opens a pull request, the one that is there already.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{Hub, Item, Project, Request};
use crate::hub::similar::{Me, on_it};
use crate::similar::{Hit, Kind, Opening, Query, closes, numbers, on_branch, opening};
use crate::sysdetect::now_ms;
use crate::text::hash;

/// A prompt that names more issues than this is about the list, not one of them.
const MOST: usize = 3;

/// An issue a session works on, and where.
#[derive(Clone, Debug)]
pub(super) struct Working {
    project: String,
    root: PathBuf,
    branch: Option<String>,
    agent: Option<String>,
}

pub(super) type WorksOn = HashMap<u64, Working>;

/// Another session on an issue.
pub struct SessionOn {
    pub root: PathBuf,
    pub branch: Option<String>,
    pub agent: Option<String>,
    pub seen_at: u64,
}

impl super::Engine {
    /// The other sessions on issue `n` of a project heard from since `since` (ms), the latest first.
    pub fn sessions_on(&self, project: &str, n: u64, but: Option<&str>, since: u64) -> Vec<SessionOn> {
        let sessions = self.sessions.lock().unwrap();
        let mut out: Vec<SessionOn> = sessions
            .iter()
            .filter(|(id, s)| Some(id.as_str()) != but && s.seen_at >= since)
            .filter_map(|(_, s)| Some((s, s.works_on.get(&n).filter(|w| w.project == project)?)))
            .map(|(s, w)| SessionOn {
                root: w.root.clone(),
                branch: w.branch.clone(),
                agent: w.agent.clone(),
                seen_at: s.seen_at,
            })
            .collect();
        out.sort_by_key(|s| std::cmp::Reverse(s.seen_at));
        out
    }
}

/// The issues this session starts on, by its branch or the prompt: who is on them already.
pub(super) fn starting(hub: &Hub, p: &Project, root: &Path, req: &Request, prompt: &str, items: &mut Vec<Item>) {
    if !super::settings(root).similar {
        return;
    }
    let branch = crate::git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let mut on = numbers(prompt);
    if on.len() > MOST {
        on.clear();
    }
    on.extend(branch.as_deref().and_then(on_branch).filter(|n| !on.contains(n)));
    // Read ahead at the session's start: before the first `gh issue create`, there's no time to.
    let wait = if on.is_empty() { Duration::ZERO } else { Duration::from_millis(1500) };
    if on.is_empty() && req.moment != "session_start" {
        return;
    }
    let read = hub.similar.get(p, wait);
    let corpus = read.corpus.as_deref();
    for n in on {
        let known = corpus.and_then(|c| c.get(n));
        if known.is_some_and(|d| d.kind == Kind::PullRequest) {
            continue;
        }
        let me = Me { session: req.session.as_deref(), root: Some(root) };
        let who: Vec<String> = on_it(hub, p, corpus, n, me).into_iter().map(|o| o.text).collect();
        if let Some(s) = req.session.as_deref().filter(|s| !s.is_empty()) {
            let w = Working {
                project: p.id.clone(),
                root: root.to_path_buf(),
                branch: branch.clone(),
                agent: req.agent.clone(),
            };
            hub.context.sessions.lock().unwrap().entry(s.to_string()).or_default().works_on.insert(n, w);
        }
        if !who.is_empty() {
            let title = known.map(|d| format!(" \"{}\"", d.title)).unwrap_or_default();
            let more = who.len().saturating_sub(4);
            let more = if more > 0 { format!("; and {more} more") } else { String::new() };
            items.push(Item {
                key: format!("on-it:{n}"),
                kind: "on-it",
                text: format!("Issue #{n}{title} has someone on it already: {}{more}.", who[..who.len().min(4)].join("; ")),
                reason: "look at their work before you change anything, and tell the person: it may be done, or yours to join".into(),
            });
        }
    }
}

/// A command is about to file an issue or open a pull request.
pub(super) fn filing(hub: &Hub, p: &Project, root: &Path, req: &Request, items: &mut Vec<Item>) {
    let cwd = req.cwd.as_deref().map_or_else(|| root.to_path_buf(), PathBuf::from);
    let Some(o) = req.command.as_deref().and_then(|c| opening(c, &cwd)) else { return };
    if !super::settings(root).similar || o.repo.as_deref().is_some_and(|r| !is_repo(root, r)) {
        return;
    }
    let read = hub.similar.get(p, Duration::from_millis(2000));
    let Some(c) = read.corpus else { return };
    match o.kind {
        Kind::Issue => {
            let q = Query { title: o.title, body: o.body, ..Default::default() };
            let Some(h) = c.similar(&q, now_ms(), 1).into_iter().find(|h| h.strong) else { return };
            let n = h.number;
            let then = if h.kind == Kind::Issue {
                format!(
                    "If it's the same, add what's new there (`gh issue comment {n}`) and close yours: `gh issue close NUMBER --reason \"not planned\" --comment \"Duplicate of #{n}\"`."
                )
            } else {
                "If it's the same, close yours and say so there.".into()
            };
            items.push(item(&h, "issue you're filing", &then));
        }
        Kind::PullRequest => pull(hub, p, root, &c, o, items),
    }
}

fn pull(hub: &Hub, p: &Project, root: &Path, c: &crate::similar::Corpus, o: Opening, items: &mut Vec<Item>) {
    let branch = o.head.or_else(|| crate::git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]));
    let mut about = closes(&format!("{}\n{}", o.title, o.body));
    about.extend(branch.as_deref().and_then(on_branch).filter(|n| !about.contains(n)));
    let began = fork_ms(root);
    for n in about {
        let theirs = |d: &&crate::similar::Doc| {
            d.kind == Kind::PullRequest && d.about.contains(&n) && d.branch.as_deref() != branch.as_deref()
        };
        let merged = c.docs.iter().filter(theirs).find(|d| d.state == "merged" && d.closed_at > began);
        let me = Me { session: None, root: Some(root) };
        let open: Vec<String> =
            on_it(hub, p, Some(c), n, me).into_iter().filter(|x| x.kind == "pull_request").map(|x| x.text).collect();
        let text = if let Some(d) = merged {
            format!(
                "Issue #{n} is closed since you began: pull request #{} \"{}\" by {} was merged for it ({}).",
                d.number, d.title, d.author, d.url
            )
        } else if !open.is_empty() {
            format!("Issue #{n} already has {}.", open.join("; "))
        } else {
            continue;
        };
        items.push(Item {
            key: format!("similar:pr:{n}"),
            kind: "similar",
            text,
            reason: "your pull request is for the same issue: compare them, and close yours if it adds nothing".into(),
        });
    }
    if !items.is_empty() {
        return;
    }
    let title = if o.title.is_empty() {
        crate::git::read_trimmed(root, &["log", "-1", "--format=%s"]).unwrap_or_default()
    } else {
        o.title
    };
    let q = Query { title, body: o.body, number: None, only: Some(Kind::PullRequest), before: None };
    let own = |h: &Hit| c.get(h.number).is_some_and(|d| d.branch.is_some() && d.branch == branch);
    let near = c.similar(&q, now_ms(), 1).into_iter().find(|h| h.strong && !own(h));
    // One that was merged before the work began, or given up, isn't the same work.
    let counts = |h: &Hit| match h.state.as_str() {
        "open" | "draft" => true,
        "merged" => c.get(h.number).is_some_and(|d| d.closed_at > began),
        _ => false,
    };
    if let Some(h) = near.filter(counts) {
        items.push(item(&h, "pull request you're opening", "If it's the same work, close yours and join that one."));
    }
}

/// When the branch left its base, ms.
fn fork_ms(root: &Path) -> Option<u64> {
    let base = crate::checks::resolve_base(root, None, None).base?;
    let at = crate::git::read_trimmed(root, &["merge-base", &base, "HEAD"])?;
    crate::git::read_trimmed(root, &["log", "-1", "--format=%ct", &at])?.parse::<u64>().ok().map(|s| s * 1000)
}

fn item(h: &Hit, yours: &str, then: &str) -> Item {
    let kind = if h.kind == Kind::Issue { "Issue" } else { "Pull request" };
    let shares = if h.shares.is_empty() {
        String::new()
    } else {
        let w: Vec<String> = h.shares.iter().map(|w| format!("`{w}`")).collect();
        format!(" Both name {}.", w.join(", "))
    };
    let text =
        format!("{kind} #{} \"{}\" ({}) looks like the {yours}: {}.{shares} {then}", h.number, h.title, h.state, h.url);
    Item {
        key: format!("similar:{}:{:x}", h.number, hash(yours)),
        kind: "similar",
        text,
        reason: "by the words they share, no more: read it first; `gm similar` lists others".into(),
    }
}

/// `-R owner/name` names the project's own repository.
fn is_repo(root: &Path, named: &str) -> bool {
    crate::forge::detect(root).is_some_and(|r| {
        let own = format!("{}/{}", r.owner, r.name).to_lowercase();
        let named = named.trim_end_matches('/').trim_end_matches(".git").to_lowercase();
        named == own || named.ends_with(&format!("/{own}"))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::hub::context::answer;
    use crate::hub::state::Hub;
    use crate::similar::tests::corpus;

    #[test]
    fn the_second_session_on_an_issue_is_told_before_it_edits() {
        let t = std::env::temp_dir().join(format!("gm-on-it-{}", uuid::Uuid::new_v4().simple()));
        let (main, other) = (t.join("shop"), t.join("login"));
        std::fs::create_dir_all(&main).unwrap();
        let git = |a: &[&str]| assert!(crate::git::command(&main).args(a).output().unwrap().status.success(), "{a:?}");
        git(&["init", "-q", "-b", "main"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-qm", "init", "--allow-empty"]);
        git(&["worktree", "add", "-q", "-b", "fix-login", other.to_str().unwrap()]);
        let hub = Hub::new("t".into(), "tok".into(), None);
        let p = hub.add_project(main.to_str().unwrap(), None, true).unwrap();
        hub.reindex_project(&p).unwrap();
        let closes = json!({ "nodes": [{ "number": 7 }] });
        let day = "2026-12-01T00:00:00Z";
        let pr = json!({ "number": 8, "title": "fix: search by accent", "state": "OPEN", "headRefName": "accents", "url": "https://github.com/o/r/pull/8",
            "createdAt": day, "updatedAt": day, "author": { "__typename": "User", "login": "ann" }, "closingIssuesReferences": closes });
        hub.similar.put(&p.id, corpus(&[(Kind::PullRequest, pr)]));
        let ask = |moment: &str, session: &str, dir: &Path, text: &str| {
            let r = Request {
                moment: moment.into(),
                session: Some(session.into()),
                agent: Some("Claude Code".into()),
                cwd: Some(dir.to_string_lossy().into()),
                prompt: (moment == "prompt").then(|| text.to_string()),
                command: (moment == "filing").then(|| text.to_string()),
                ..Default::default()
            };
            let items = answer(&hub, &r).items;
            items.into_iter().filter(|i| matches!(i.kind, "on-it" | "similar")).map(|i| i.text).collect::<Vec<_>>()
        };
        // The first is alone on it; the second hears of it with its first prompt, once.
        assert!(ask("prompt", "a", &main, "Fix #412").is_empty());
        let told = ask("prompt", "b", &other, "Please fix #412: login fails");
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("Issue #412 has someone on it already: a Claude Code session in `"), "{told:?}");
        assert!(ask("prompt", "b", &other, "Go on with #412").is_empty());
        // A session that goes on in the checkout of one that ended isn't told of it.
        std::thread::sleep(Duration::from_millis(5));
        assert!(ask("prompt", "c", &main, "Fix #413").is_empty());
        assert!(ask("prompt", "d", &main, "Go on with #413").is_empty());
        // An open pull request that closes it, and one more for the same issue.
        let told = ask("prompt", "e", &main, "Look at issue 7");
        assert!(told[0].contains("pull request #8 \"fix: search by accent\" by ann (open)"), "{told:?}");
        let told = ask("filing", "e", &other, "gh pr create --title 'Fold accents' --body 'Fixes #7'");
        assert!(told[0].starts_with("Issue #7 already has pull request #8"), "{told:?}");
        let told = ask("filing", "e", &main, "gh issue create --title 'Images look blurry on a Retina screen'");
        assert!(
            told[0].starts_with("Issue #910 \"Images are blurry on Retina screens\" (open) looks like"),
            "{told:?}"
        );
        assert!(ask("filing", "e", &main, "gh issue create --title 'Support passkeys'").is_empty());
        // Another repository's.
        assert!(
            ask("filing", "e", &main, "gh issue create -R x/y --title 'Images are blurry on Retina screens'")
                .is_empty()
        );
        std::fs::write(main.join("gittem.toml"), "[context]\nsimilar = false\n").unwrap();
        assert!(ask("prompt", "f", &main, "Look at issue 7").is_empty());
        std::fs::remove_dir_all(&t).ok();
    }
}
