//! The inbox: what needs the person, over all projects, as one list with the most urgent first.
//!
//! [`collect`] reads the needs from what the hub already holds. This module keeps an item for
//! each, by a stable key, with what the person did about it: read, done, or snoozed until a time.
//! An item's causes tell news from repetition: twenty failed checks of one commit are one cause,
//! and a new commit that fails is another, which brings back an item marked done. An item closes
//! by itself when nothing causes it any more.
//!
//! Kept in `hub-inbox.json` beside the hub's projects file, bounded in number and size.

mod collect;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::SharedHub;
use crate::ready::{State as Ready, Verdict};
use crate::sysdetect::now_ms;

const DAY: u64 = 24 * 3600 * 1000;
/// Items kept at most: open ones, and closed ones, which remember what was done about them.
const KEEP_OPEN: usize = 500;
const KEEP_CLOSED: usize = 200;
const CLOSED_FOR: u64 = 7 * DAY;
/// Causes kept per item, and characters per text.
const CAUSES: usize = 100;
const TITLE: usize = 160;
/// The cause of a review that asks for changes.
const CHANGES: &str = "changes requested";
const DETAIL: usize = 400;
/// The longest an item can be snoozed.
pub const SNOOZE_MAX: u64 = 30 * DAY;

/// Most urgent first: something waits for the person, something is wrong, something can wait.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Urgent,
    Normal,
    Low,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    SecretApproval,
    ServiceDied,
    Disk,
    CiFailed,
    Review,
    Conflict,
    ReadyToMerge,
    NodeOffline,
    Message,
    LeftBehind,
    Credential,
    Feedback,
}

/// Something that needs the person now.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Need {
    /// The same for the same thing each time it is found.
    pub key: String,
    pub kind: Kind,
    pub priority: Priority,
    /// None for what isn't one project's: a node, a message.
    pub project: Option<String>,
    pub title: String,
    pub detail: String,
    /// The GUI page that handles it.
    pub link: String,
    /// Where it is on GitHub.
    pub url: Option<String>,
    /// The branches it is about: the agents on them may read it.
    pub branches: Vec<String>,
    /// What brought it about. A cause that wasn't there before is news.
    pub causes: BTreeSet<String>,
}

/// What the collector found, and which kinds it could judge: an item of any other kind stays as
/// it is (GitHub hasn't answered yet, conflicts aren't computed yet).
#[derive(Default)]
pub struct Found {
    pub needs: Vec<Need>,
    pub judged: HashSet<(Kind, Option<String>)>,
    pub projects: HashSet<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub id: String,
    /// When it first came up, and when it last had news, ms.
    pub at: u64,
    pub changed_at: u64,
    #[serde(flatten)]
    pub need: Need,
    pub read: bool,
    pub done_at: Option<u64>,
    pub snoozed_until: Option<u64>,
    /// When its cause was gone.
    pub closed_at: Option<u64>,
    /// The causes the person has seen.
    handled: BTreeSet<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    Open,
    Snoozed,
    Done,
}

impl Item {
    pub fn state(&self) -> State {
        match (self.done_at.or(self.closed_at), self.snoozed_until) {
            (Some(_), _) => State::Done,
            (None, Some(_)) => State::Snoozed,
            (None, None) => State::Open,
        }
    }

    fn see(&mut self) {
        self.read = true;
        if self.handled.len() + self.need.causes.len() > 2 * CAUSES {
            self.handled.clear();
        }
        self.handled.extend(self.need.causes.iter().cloned());
    }

    /// A cause that names one event (a commit, a thread) is the same when it returns. The others
    /// only say what holds now: once gone, the next one like it is another. `back`: the whole
    /// item had closed.
    fn forget_resolved(&mut self, back: bool) {
        let kind = self.need.kind;
        let again = |c: &String| match kind {
            Kind::Conflict => true,
            Kind::Review => c == CHANGES,
            // `nearly` full to `low` is no news.
            Kind::Disk => back,
            _ => false,
        };
        if back {
            self.need.causes.retain(|c| !again(c));
        }
        let now = &self.need.causes;
        self.handled.retain(|c| !again(c) || now.contains(c));
    }

    fn news(&mut self, now: u64) {
        self.read = false;
        self.done_at = None;
        self.changed_at = now;
    }

    /// The item as the API gives it: without the causes, which name folders and commits.
    pub fn view(&self) -> Value {
        let n = &self.need;
        json!({
            "id": self.id, "kind": n.kind, "priority": n.priority, "project": n.project, "title": n.title,
            "detail": n.detail, "link": n.link, "url": n.url, "branches": n.branches, "at": self.at,
            "changed_at": self.changed_at, "read": self.read, "snoozed_until": self.snoozed_until,
            "done_at": self.done_at, "closed_at": self.closed_at,
            "state": match self.state() { State::Open => "open", State::Snoozed => "snoozed", State::Done => "done" },
        })
    }
}

/// What a person does with items.
#[derive(Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Read,
    Done,
    Snooze,
    /// Take back `done` or `snooze`.
    Reopen,
}

/// What `gm ready` or a ready watch last said about a pull request.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Judged {
    at: u64,
    head: String,
    ready: bool,
    /// Threads that wait for an answer: their links, and the first one's words.
    threads: Vec<String>,
    first: String,
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    items: BTreeMap<String, Item>,
    judged: BTreeMap<String, Judged>,
}

#[derive(Default)]
pub struct Inbox {
    file: Option<PathBuf>,
    inner: Mutex<Saved>,
    /// Something was learned outside the events the collector listens to.
    poke: tokio::sync::Notify,
}

fn id_of(key: &str) -> String {
    blake3::hash(key.as_bytes()).to_hex()[..8].to_string()
}

fn cut(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max { s } else { s.chars().take(max - 1).chain(['…']).collect() }
}

impl Inbox {
    pub fn open(file: Option<PathBuf>) -> Inbox {
        let saved = file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default();
        Inbox { file, inner: Mutex::new(saved), poke: Default::default() }
    }

    fn save(&self, s: &Saved) {
        if let (Some(f), Ok(t)) = (&self.file, serde_json::to_vec(s))
            && let Err(e) = crate::files::write_private(f, &t)
        {
            tracing::warn!("couldn't save the inbox in {}: {e}", f.display());
        }
    }

    /// Keep what a check of a pull request found: its open threads aren't in the list of pull
    /// requests the hub reads.
    pub fn judged(&self, project: &str, v: &Verdict) {
        let first = v.threads.first().map(|t| format!("{} in {}: {}", t.author, t.path, t.text));
        let mut threads: Vec<String> = v.threads.iter().map(|t| t.url.clone()).collect();
        threads.truncate(CAUSES);
        let j = Judged {
            at: now_ms(),
            head: v.head.clone(),
            ready: v.state == Ready::Ready,
            threads,
            first: cut(&first.unwrap_or_default(), DETAIL),
        };
        let mut g = self.inner.lock().unwrap();
        g.judged.retain(|_, j| now_ms() < j.at + DAY);
        g.judged.insert(format!("{project}#{}", v.pr), j);
        drop(g);
        self.poke.notify_one();
    }

    fn verdict(&self, project: &str, pr: u64, head: &str) -> Option<Judged> {
        let g = self.inner.lock().unwrap();
        g.judged.get(&format!("{project}#{pr}")).filter(|j| j.head == head && now_ms() < j.at + DAY).cloned()
    }

    fn is_open(&self, key: &str) -> bool {
        self.inner.lock().unwrap().items.get(&id_of(key)).is_some_and(|i| i.closed_at.is_none())
    }

    /// Bring the items in line with what was found. True when anything a person sees changed.
    fn update(&self, found: Found, now: u64) -> bool {
        let mut g = self.inner.lock().unwrap();
        let mut changed = false;
        let mut there = HashSet::new();
        for mut n in found.needs {
            n.title = cut(&n.title, TITLE);
            n.detail = cut(&n.detail, DETAIL);
            while n.causes.len() > CAUSES {
                n.causes.pop_last();
            }
            let id = id_of(&n.key);
            there.insert(id.clone());
            let Some(i) = g.items.get_mut(&id) else {
                let item = Item {
                    id: id.clone(),
                    at: now,
                    changed_at: now,
                    need: n,
                    read: false,
                    done_at: None,
                    snoozed_until: None,
                    closed_at: None,
                    handled: BTreeSet::new(),
                };
                g.items.insert(id, item);
                changed = true;
                continue;
            };
            let back = i.closed_at.take().is_some();
            i.forget_resolved(back);
            let news = n.causes.iter().any(|c| !i.need.causes.contains(c) && !i.handled.contains(c));
            let same = !back && !news && serde_json::to_value(&i.need).ok() == serde_json::to_value(&n).ok();
            if back && news {
                i.at = now;
            }
            i.need = n;
            if news {
                i.news(now);
            }
            changed |= !same;
        }
        for i in g.items.values_mut().filter(|i| i.closed_at.is_none()) {
            let gone = i.need.project.as_ref().is_some_and(|p| !found.projects.contains(p));
            let judged = found.judged.contains(&(i.need.kind, i.need.project.clone()));
            if gone || (judged && !there.contains(&i.id)) {
                i.closed_at = Some(now);
                changed = true;
            }
            if i.snoozed_until.is_some_and(|t| t <= now) {
                i.snoozed_until = None;
                i.news(now);
                changed = true;
            }
        }
        changed |= trim(&mut g.items, now);
        if changed {
            self.save(&g);
        }
        changed
    }

    /// Do `action` to the items `ids`, all or none.
    pub fn act(&self, ids: &[String], action: Action, until: Option<u64>) -> Result<Vec<Item>, String> {
        let now = now_ms();
        let mut g = self.inner.lock().unwrap();
        for id in ids {
            let i = g.items.get(id).ok_or_else(|| format!("no inbox item `{id}`"))?;
            if i.need.kind == Kind::SecretApproval && matches!(action, Action::Done | Action::Snooze) {
                return Err(
                    "an agent waits for this answer: allow or refuse it in the GUI, or with `gm secrets approve`"
                        .into(),
                );
            }
        }
        let until = match (action, until) {
            (Action::Snooze, Some(t)) if t > now => Some(t.min(now + SNOOZE_MAX)),
            (Action::Snooze, _) => return Err("say until when to snooze it: a time to come".into()),
            _ => None,
        };
        let mut out = Vec::new();
        for id in ids {
            let i = g.items.get_mut(id).expect("checked above");
            match action {
                Action::Read => i.see(),
                Action::Done => {
                    i.see();
                    i.done_at = Some(now);
                    i.snoozed_until = None;
                }
                Action::Snooze => {
                    i.see();
                    i.done_at = None;
                    i.snoozed_until = until;
                }
                Action::Reopen => {
                    i.done_at = None;
                    i.snoozed_until = None;
                }
            }
            out.push(i.clone());
        }
        self.save(&g);
        Ok(out)
    }

    /// The items `keep` accepts, most urgent first, then the newest news.
    pub fn list(&self, keep: impl Fn(&Item) -> bool) -> Vec<Item> {
        let mut v: Vec<Item> = self.inner.lock().unwrap().items.values().filter(|i| keep(i)).cloned().collect();
        v.sort_by_key(|i| (i.need.priority, std::cmp::Reverse(i.changed_at)));
        v
    }

    pub fn counts(&self) -> Value {
        let g = self.inner.lock().unwrap();
        let open = || g.items.values().filter(|i| i.state() == State::Open);
        json!({
            "open": open().count(),
            "unread": open().filter(|i| !i.read).count(),
            "urgent": open().filter(|i| i.need.priority == Priority::Urgent).count(),
            "snoozed": g.items.values().filter(|i| i.state() == State::Snoozed).count(),
        })
    }
}

/// Forget the closed items that are old or too many, and open ones past the limit, the least
/// urgent and oldest first.
fn trim(items: &mut BTreeMap<String, Item>, now: u64) -> bool {
    let before = items.len();
    items.retain(|_, i| i.closed_at.is_none_or(|t| now < t + CLOSED_FOR));
    let mut drop_over = |closed: bool, keep: usize| {
        let mut v: Vec<(Priority, std::cmp::Reverse<u64>, String)> = items
            .values()
            .filter(|i| i.closed_at.is_some() == closed)
            .map(|i| {
                let p = if closed { Priority::Low } else { i.need.priority };
                (p, std::cmp::Reverse(i.closed_at.unwrap_or(i.changed_at)), i.id.clone())
            })
            .collect();
        v.sort();
        for (_, _, id) in v.into_iter().skip(keep) {
            items.remove(&id);
        }
    };
    drop_over(false, KEEP_OPEN);
    drop_over(true, KEEP_CLOSED);
    items.len() != before
}

/// Look again, and tell the GUI when something changed.
pub fn refresh(hub: &SharedHub) {
    let now = now_ms();
    if hub.inbox.update(collect::collect(hub, now), now) {
        hub.emit("inbox", &hub.inbox.counts());
    }
}

/// The events after which the inbox may differ. Pull requests, runs and heartbeats have none of
/// their own that says so: the loop below looks every 20 s too, at what is in memory.
const EVENTS: &[&str] = &[
    "approvals",
    "conflicts",
    "effects",
    "feedback",
    "local_service",
    "project",
    "project_removed",
    "team",
    "watch_event",
    "worktree_removed",
];

pub fn spawn(hub: SharedHub) {
    tokio::spawn(async move {
        let mut events = hub.events.subscribe();
        loop {
            let news = async {
                loop {
                    match events.recv().await {
                        Ok(e) if !EVENTS.contains(&e.name) => {}
                        // An event, or too many to have read them all.
                        _ => return,
                    }
                }
            };
            tokio::select! {
                _ = news => {}
                _ = hub.inbox.poke.notified() => {}
                _ = tokio::time::sleep(Duration::from_secs(20)) => {}
            }
            // What comes in a burst (a push starting ten checks) is looked at once.
            tokio::time::sleep(Duration::from_millis(300)).await;
            let h = hub.clone();
            let _ = tokio::task::spawn_blocking(move || refresh(&h)).await;
        }
    });
}
