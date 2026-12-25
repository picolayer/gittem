//! Who is already on an issue, and the issues and pull requests like a text. What GitHub has is
//! read once per repository and brought up to date when someone asks; it leaves memory again when
//! nobody does.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::context::canon;
use super::projects::Project;
use super::state::Hub;
use crate::similar::{Corpus, Kind, closes, numbers, on_branch, read};
use crate::sysdetect::now_ms;

/// What was read this long ago is asked for again.
const FRESH_MS: u64 = 120_000;
/// GitHub said no: not again before this.
const RETRY: Duration = Duration::from_secs(60);
const UNUSED: Duration = Duration::from_secs(600);
/// A session that hasn't been heard from for this long isn't on anything.
const SESSION_MS: u64 = 2 * 3_600_000;

#[derive(Default, Clone)]
pub struct Similar(Arc<Inner>);

#[derive(Default)]
struct Inner {
    slots: Mutex<HashMap<String, Slot>>,
    done: Condvar,
}

#[derive(Default)]
struct Slot {
    corpus: Option<Arc<Corpus>>,
    reading: bool,
    tried: Option<Instant>,
    asked: Option<Instant>,
    error: Option<String>,
}

/// What there is of a project's issues and pull requests.
#[derive(Clone, Default)]
pub struct Read {
    pub corpus: Option<Arc<Corpus>>,
    pub reading: bool,
    pub error: Option<String>,
}

impl Similar {
    /// What was read of the project, brought up to date first if that takes no longer than `wait`.
    /// It goes on in the background otherwise.
    pub fn get(&self, p: &Project, wait: Duration) -> Read {
        let until = Instant::now() + wait;
        if self.0.slots.lock().unwrap().get(&p.id).is_none_or(|s| s.corpus.is_none() && !s.reading) {
            let kept = read::kept(&p.path).map(Arc::new);
            let mut slots = self.0.slots.lock().unwrap();
            let s = slots.entry(p.id.clone()).or_default();
            s.corpus = s.corpus.take().or(kept);
        }
        let mut slots = self.0.slots.lock().unwrap();
        let s = slots.entry(p.id.clone()).or_default();
        s.asked = Some(Instant::now());
        let old = s.corpus.as_ref().is_none_or(|c| c.read_at + FRESH_MS < now_ms());
        let refused = s.error.is_some() && s.tried.is_some_and(|t| t.elapsed() < RETRY);
        if old
            && !s.reading
            && !refused
            && !crate::deps::offline()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            (s.reading, s.tried) = (true, Some(Instant::now()));
            let (me, id, path, was) = (self.clone(), p.id.clone(), p.path.clone(), s.corpus.clone());
            rt.spawn(async move {
                let r = read::read(&path, was.as_deref()).await;
                let mut slots = me.0.slots.lock().unwrap();
                let s = slots.entry(id).or_default();
                s.reading = false;
                match r {
                    Ok(c) => (s.corpus, s.error) = (Some(Arc::new(c)), None),
                    Err(e) => s.error = Some(e),
                }
                me.0.done.notify_all();
            });
        }
        while slots.get(&p.id).is_some_and(|s| s.reading) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            slots = self.0.done.wait_timeout(slots, left).unwrap().0;
        }
        slots.get(&p.id).map_or_else(Read::default, |s| Read {
            corpus: s.corpus.clone(),
            reading: s.reading,
            error: s.error.clone(),
        })
    }

    /// Let go of what nobody asked for lately: it's on disk.
    pub fn trim(&self) {
        let lately = |s: &Slot| s.reading || s.asked.is_some_and(|t| t.elapsed() < UNUSED);
        self.0.slots.lock().unwrap().retain(|_, s| lately(s));
    }

    #[cfg(test)]
    pub fn put(&self, project: &str, c: Corpus) {
        self.0.slots.lock().unwrap().entry(project.into()).or_default().corpus = Some(Arc::new(c));
    }
}

/// Someone on an issue already.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct On {
    /// pull_request, session, worktree, task, teammate or assignee.
    pub kind: &'static str,
    /// Who or what, as a phrase: `pull request #420 "Fix login" by ann (open)`.
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Its checkout, when it's on this machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// Who asks: their own work isn't someone else's.
#[derive(Default, Clone, Copy)]
pub struct Me<'a> {
    pub session: Option<&'a str>,
    pub root: Option<&'a Path>,
}

/// Whether a session last heard from at `seen` was done when another began (both ms). One that's
/// followed at once can end in the millisecond the next begins.
fn quiet_before(seen: u64, began: u64) -> bool {
    seen <= began
}

/// Who is on issue `n` already: a link that names it, not a guess.
pub fn on_it(hub: &Hub, p: &Project, corpus: Option<&Corpus>, n: u64, me: Me) -> Vec<On> {
    let mut out = Vec::new();
    let branch = me.root.and_then(|r| crate::git::read_trimmed(r, &["rev-parse", "--abbrev-ref", "HEAD"]));
    let mine = |b: Option<&str>| b.is_some() && b == branch.as_deref();
    let known = hub.forge.known_pulls(&p.id);
    for d in corpus.into_iter().flat_map(|c| &c.docs).filter(|d| d.kind == Kind::PullRequest && !d.bot) {
        // The page's list is newer than what was read to compare.
        let state = known.iter().find(|k| k.number == d.number).map_or(d.state.as_str(), |k| k.state.as_str());
        let about = d.about.contains(&n) || d.branch.as_deref().and_then(on_branch) == Some(n);
        if about && matches!(state, "open" | "draft") && !mine(d.branch.as_deref()) {
            out.push(On {
                kind: "pull_request",
                text: format!("pull request #{} \"{}\" by {} ({state})", d.number, d.title, d.author),
                url: Some(d.url.clone()),
                path: None,
            });
        }
    }
    for k in known.iter().filter(|k| matches!(k.state.as_str(), "open" | "draft")) {
        let seen = corpus.is_some_and(|c| c.get(k.number).is_some());
        if !seen && !mine(Some(&k.branch)) && (closes(&k.title).contains(&n) || on_branch(&k.branch) == Some(n)) {
            out.push(On {
                kind: "pull_request",
                text: format!("pull request #{} \"{}\" by {} ({})", k.number, k.title, k.author, k.state),
                url: Some(k.url.clone()),
                path: None,
            });
        }
    }
    let here = me.root.map(canon);
    let mut listed: Vec<std::path::PathBuf> = Vec::new();
    for s in hub.context.sessions_on(&p.id, n, me.session, now_ms().saturating_sub(SESSION_MS)) {
        let same = here.as_ref() == Some(&canon(&s.root));
        // In one checkout, a session that went quiet before this one began is what this one goes on from.
        if same && me.session.and_then(|m| hub.context.started(m)).is_none_or(|t| quiet_before(s.seen_at, t)) {
            continue;
        }
        let on = s.branch.as_ref().map(|b| format!(" on `{b}`")).unwrap_or_default();
        out.push(On {
            kind: "session",
            text: format!(
                "a {} session in `{}`{on}, last active {}",
                s.agent.as_deref().unwrap_or("agent"),
                s.root.display(),
                crate::testruns::ago(s.seen_at)
            ),
            url: None,
            path: Some(s.root.display().to_string()),
        });
        listed.push(canon(&s.root));
    }
    for w in hub.worktrees.lock().unwrap().get(&p.id).into_iter().flatten() {
        let at = canon(Path::new(&w.path));
        let done = w.pr.as_ref().is_some_and(|p| matches!(p.state.as_str(), "merged" | "closed"));
        if w.branch.as_deref().and_then(on_branch) != Some(n) || done || here.as_ref() == Some(&at) {
            continue;
        }
        if !listed.contains(&at) {
            let state = match (w.changed + w.untracked, w.ahead) {
                (0, 0) => "no changes yet".to_string(),
                (0, a) => format!("{a} commit{} ahead", if a == 1 { "" } else { "s" }),
                (c, _) => format!("{c} changed file{}", if c == 1 { "" } else { "s" }),
            };
            out.push(On {
                kind: "worktree",
                text: format!("the worktree `{}` on `{}` ({state})", w.path, w.branch.as_deref().unwrap_or("")),
                url: None,
                path: Some(w.path.clone()),
            });
        }
    }
    if let Some(repo) = hub.team.repo_of(p) {
        for t in super::team::board(&hub.team.all_events()) {
            let Some(by) = t.claimed_by.as_ref().filter(|_| t.status != "done") else { continue };
            if t.repo.as_ref() == Some(&repo)
                && !mine(by.branch.as_deref())
                && numbers(&format!("{}\n{}", t.title, t.text)).contains(&n)
            {
                let who = by.agent.as_ref().map_or(by.user.clone(), |a| format!("{}'s {a}", by.user));
                out.push(On {
                    kind: "task",
                    text: format!("{who}, with the board task `{}` \"{}\"", t.id, t.title),
                    url: None,
                    path: None,
                });
            }
        }
        for (user, w) in super::team::in_flight(hub, &repo) {
            if w.branch.as_deref().and_then(on_branch) == Some(n) && !mine(w.branch.as_deref()) {
                out.push(On {
                    kind: "teammate",
                    text: format!("{user} on their own machine, on `{}`", w.branch.as_deref().unwrap_or("")),
                    url: None,
                    path: None,
                });
            }
        }
    }
    let assigned = hub.forge.with(&p.id, |v| {
        let i = v.issues.iter().find(|i| i.number == n)?;
        // A viewer nobody knows (a GitHub App) can't be told from the assignee.
        let me = v.viewer.as_ref()?;
        let to: Vec<String> = i.assignees.iter().filter(|a| *a != me).cloned().collect();
        (!to.is_empty() && !i.assignees.contains(me)).then(|| (to.join(", "), i.url.clone()))
    });
    if let Some((to, url)) = assigned.flatten() {
        out.push(On { kind: "assignee", text: format!("{to}, whom it's assigned to"), url: Some(url), path: None });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_followed_at_once_is_done() {
        assert!(quiet_before(1000, 1000));
        assert!(quiet_before(999, 1000));
        assert!(!quiet_before(1001, 1000));
    }
}
