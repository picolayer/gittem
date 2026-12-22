//! Watches: an agent asks to be woken when something happens to its work.
//!
//! The hub already sees pull requests and CI runs (GitHub), conflicts between pieces of in-flight
//! work, the default branch moving, and its own jobs finishing. This module turns changes in
//! those into events, matches them against watches (a PR, a branch or a worktree, and the event
//! kinds wanted), and wakes the watcher in one of three ways:
//!
//! - long-poll: `GET /api/watch/events?watch=…&wait=…` (the MCP tool `wait_for`, `gm wait`)
//!   returns as soon as a matching event happens. An agent runs `gm wait` as a background command
//!   and is resumed by its harness when the command exits;
//! - a wake command: run as a gittem job, with the event in `GITTEM_EVENT_*` variables (never
//!   pasted into the command line, so a PR title can't inject shell);
//! - the event stream (SSE `watch_event`) for the GUI.
//!
//! Event kinds: merged, closed, reopened, ci_failed, ci_passed, approved, changes_requested,
//! conflict, base_moved, job_failed, job_succeeded.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::SharedHub;
use crate::sysdetect::now_ms;
use past_list::{Asked, due};

mod already;
mod past_list;
pub mod ready;
mod seen;
pub use already::already;

pub const KINDS: &[&str] = &[
    "merged",
    "closed",
    "reopened",
    "ci_failed",
    "ci_passed",
    "approved",
    "changes_requested",
    "conflict",
    "base_moved",
    "job_failed",
    "job_succeeded",
    "message",
    "board",
    "diagnostics",
    "ready",
    "not_ready",
];
/// What a watch listens for when it doesn't say.
pub const DEFAULT_KINDS: &[&str] =
    &["merged", "closed", "ci_failed", "ci_passed", "approved", "changes_requested", "conflict", "message"];
const KEEP_EVENTS: usize = 1000;
const MAX_HOURS: u64 = 24 * 7;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Watch {
    pub id: String,
    pub project: String,
    /// Who asked: an agent or session name, free text.
    pub label: Option<String>,
    pub pr: Option<u64>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub events: Vec<String>,
    /// Run as a job when the watch fires.
    pub wake: Option<String>,
    pub node: Option<String>,
    /// The agent that set it up: its wake job runs under agent rules.
    #[serde(default)]
    pub agent: Option<String>,
    /// Remove after the first event (the default for waits).
    pub once: bool,
    pub created_at: u64,
    pub expires_at: u64,
    pub fired: u32,
    pub last_fired_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewWatch {
    pub project: Option<String>,
    pub label: Option<String>,
    pub pr: Option<u64>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub events: Option<Vec<String>>,
    pub wake: Option<String>,
    pub node: Option<String>,
    pub once: Option<bool>,
    pub hours: Option<u64>,
    /// Expire after this many seconds instead (60 at least): a wait's watch lives as long as the
    /// wait, and its long-poll keeps it alive.
    #[serde(default)]
    pub seconds: Option<u64>,
    /// The commit checked out where the watch was asked for, and its branch: what already
    /// happened to that commit (its CI finished) answers a wait at once.
    #[serde(default)]
    pub head: Option<String>,
    #[serde(default)]
    pub head_branch: Option<String>,
    /// Resume the agent session last seen in `worktree` when it fires (Claude Code), instead of
    /// a `wake` command.
    #[serde(default)]
    pub resume: bool,
    /// Set by the hub from the request, never from the body.
    #[serde(skip)]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub seq: u64,
    pub at: u64,
    pub project: String,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub pr: Option<u64>,
    pub branch: Option<String>,
    pub url: Option<String>,
    /// Worktrees and branches the event concerns (a conflict involves two).
    pub involves: Vec<String>,
    /// Watches it woke.
    pub watches: Vec<String>,
    /// The wake job started for it, if any.
    pub jobs: Vec<String>,
    /// For `ci_failed`: the failing tests and the log lines around them, when they could be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<String>,
}

/// A PR as last seen: state, checks, review, updated_at and head commit.
type PrSeen = (String, String, String, String, String);

#[derive(Default)]
struct Inner {
    watches: Vec<Watch>,
    events: VecDeque<Event>,
    seq: u64,
    // Last seen state, to turn snapshots into transitions.
    prs: HashMap<(String, u64), PrSeen>,
    runs: HashSet<(String, u64)>,
    runs_ready: HashSet<String>,
    conflicts: HashMap<String, HashSet<String>>,
    base_heads: HashMap<String, String>,
    /// Projects whose base this hub process has looked at (for coverage), saved or not.
    base_checked: HashSet<String>,
}

pub struct Watches {
    inner: Mutex<Inner>,
    pub notify: tokio::sync::Notify,
    file: Option<PathBuf>,
    /// Set when a watch is added: the checker runs now instead of at its next tick.
    poke: std::sync::atomic::AtomicBool,
    /// What `save_seen` last wrote.
    seen_saved: Mutex<String>,
    /// When each `ready` watch is judged next.
    pub ready: ready::Due,
}

impl Watches {
    pub fn new(file: Option<PathBuf>) -> Self {
        let mut inner = Inner::default();
        if let Some(saved) = file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .and_then(|t| serde_json::from_str::<Vec<Watch>>(&t).ok())
        {
            let now = now_ms();
            inner.watches = saved.into_iter().filter(|w| w.expires_at > now).collect();
        }
        if let Some(s) = file.as_deref().and_then(|f| seen::Seen::load(&seen::file(f))) {
            s.restore(&mut inner);
        }
        Watches {
            inner: Mutex::new(inner),
            notify: tokio::sync::Notify::new(),
            file,
            poke: Default::default(),
            seen_saved: Default::default(),
            ready: Default::default(),
        }
    }

    /// Keep what the checker last saw, when it changed: after a restart it is compared with.
    fn save_seen(&self) {
        let Some(f) = &self.file else { return };
        let Ok(t) = serde_json::to_string(&seen::Seen::of(&self.inner.lock().unwrap())) else { return };
        let mut last = self.seen_saved.lock().unwrap();
        if *last != t {
            crate::files::save(&seen::file(f), t.clone());
            *last = t;
        }
    }

    /// Run the checker now instead of at its next tick (a watch was added, a branch was fetched).
    pub fn poke(&self) {
        self.poke.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn save(&self, watches: &[Watch]) {
        if let Some(f) = &self.file
            && let Ok(t) = serde_json::to_string_pretty(watches)
        {
            crate::files::save(f, t);
        }
    }

    pub fn list(&self, project: Option<&str>) -> Vec<Watch> {
        let now = now_ms();
        let mut g = self.inner.lock().unwrap();
        g.watches.retain(|w| w.expires_at > now);
        g.watches.iter().filter(|w| project.is_none_or(|p| w.project == p)).cloned().collect()
    }

    pub fn add(&self, project: &str, n: NewWatch) -> Result<Watch, String> {
        let events: Vec<String> = match n.events {
            Some(e) if !e.is_empty() => e,
            _ => DEFAULT_KINDS.iter().map(|s| s.to_string()).collect(),
        };
        if let Some(bad) = events.iter().find(|e| *e != "any" && !KINDS.contains(&e.as_str())) {
            return Err(format!("unknown event `{bad}`; one of {} or any", KINDS.join(", ")));
        }
        if n.pr.is_none()
            && n.branch.is_none()
            && n.worktree.is_none()
            && !events.iter().any(|e| {
                matches!(e.as_str(), "base_moved" | "any" | "job_failed" | "job_succeeded" | "ci_failed" | "ci_passed")
            })
        {
            return Err("say what to watch: pr, branch or worktree".into());
        }
        let now = now_ms();
        let life_ms = match n.seconds {
            Some(s) => s.clamp(60, MAX_HOURS * 3600) * 1000,
            None => n.hours.unwrap_or(24).clamp(1, MAX_HOURS) * 3_600_000,
        };
        let w = Watch {
            id: format!("w-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]),
            project: project.to_string(),
            label: n.label.filter(|s| !s.trim().is_empty()),
            pr: n.pr,
            branch: n.branch.filter(|s| !s.trim().is_empty()),
            worktree: n.worktree.filter(|s| !s.trim().is_empty()),
            events,
            wake: n.wake.filter(|s| !s.trim().is_empty()),
            node: n.node,
            agent: n.agent,
            once: n.once.unwrap_or(false),
            created_at: now,
            expires_at: now + life_ms,
            fired: 0,
            last_fired_at: None,
        };
        let mut g = self.inner.lock().unwrap();
        g.watches.push(w.clone());
        self.save(&g.watches);
        self.poke.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(w)
    }

    /// Keep a watch someone is waiting on alive for `ms` more, at least: a wait whose process
    /// was killed leaves a watch that expires soon after.
    pub fn touch(&self, id: &str, ms: u64) {
        let until = now_ms() + ms;
        let mut g = self.inner.lock().unwrap();
        if let Some(w) = g.watches.iter_mut().find(|w| w.id == id && w.expires_at < until) {
            w.expires_at = until;
            let ws = g.watches.clone();
            self.save(&ws);
        }
    }

    pub fn remove(&self, id: &str) -> bool {
        let mut g = self.inner.lock().unwrap();
        let n = g.watches.len();
        g.watches.retain(|w| w.id != id);
        let removed = g.watches.len() != n;
        if removed {
            self.save(&g.watches);
        }
        removed
    }

    /// Events after `since`, for a watch (the events it fired) or a project.
    pub fn events(&self, since: u64, watch: Option<&str>, project: Option<&str>, limit: usize) -> (Vec<Event>, u64) {
        let (events, seq, _) = self.poll(since, watch, project, limit);
        (events, seq)
    }

    /// The events since `since`, the newest event's number, and whether `watch` is still there
    /// (true without one). Read together: a watch that fires once leaves as its event arrives.
    pub fn poll(
        &self,
        since: u64,
        watch: Option<&str>,
        project: Option<&str>,
        limit: usize,
    ) -> (Vec<Event>, u64, bool) {
        let g = self.inner.lock().unwrap();
        let now = now_ms();
        let alive = watch.is_none_or(|id| g.watches.iter().any(|w| w.id == id && w.expires_at > now));
        let ev: Vec<Event> = g
            .events
            .iter()
            .filter(|e| e.seq > since)
            .filter(|e| watch.is_none_or(|w| e.watches.iter().any(|x| x == w)))
            .filter(|e| project.is_none_or(|p| e.project == p))
            .take(limit)
            .cloned()
            .collect();
        (ev, g.seq, alive)
    }

    pub fn watched_projects(&self) -> HashSet<String> {
        self.inner.lock().unwrap().watches.iter().map(|w| w.project.clone()).collect()
    }

    pub fn watched_prs(&self, project: &str) -> Vec<(u64, Option<String>)> {
        self.inner
            .lock()
            .unwrap()
            .watches
            .iter()
            .filter(|w| w.project == project)
            .filter_map(|w| w.pr.map(|p| (p, w.branch.clone())))
            .collect()
    }
}

fn matches(w: &Watch, e: &Event) -> bool {
    if w.project != e.project || !(w.events.iter().any(|k| k == "any" || *k == e.kind)) {
        return false;
    }
    // Project-wide events (jobs, the target branch moving) reach every watch that names them.
    // So are teammates' messages to the person (not to one branch) and board changes.
    let personal = matches!(e.kind.as_str(), "message" | "board") && e.branch.is_none();
    if (personal || matches!(e.kind.as_str(), "job_failed" | "job_succeeded")) && w.events.contains(&e.kind) {
        return true;
    }
    if e.kind == "base_moved" {
        let targets: Vec<&str> = w.branch.iter().chain(w.worktree.iter()).map(String::as_str).collect();
        if !e.involves.iter().any(|i| i.starts_with('/')) {
            // The move itself: every watch that asked, except one whose worktree was told
            // what the move means for it.
            return !e
                .involves
                .iter()
                .filter_map(|i| i.strip_prefix("assessed:"))
                .any(|a| targets.iter().any(|t| *t == a || t.starts_with(&format!("{a}/"))));
        }
        // What the move means for one worktree: only to watches on it.
        if targets.is_empty() {
            return false;
        }
    }
    let mut targeted = false;
    if let Some(p) = w.pr {
        targeted = true;
        if e.pr == Some(p) {
            return true;
        }
    }
    if let Some(b) = &w.branch {
        targeted = true;
        if e.branch.as_ref() == Some(b) || e.involves.iter().any(|i| i == b) {
            return true;
        }
    }
    if let Some(t) = &w.worktree {
        targeted = true;
        if e.involves.iter().any(|i| i == t || t.starts_with(&format!("{i}/"))) {
            return true;
        }
    }
    // No target: project-wide (base moves, jobs, CI on any branch).
    !targeted
}

/// Record an event, wake matching watches, start wake jobs.
pub fn fire(hub: &super::state::Hub, e: Event) {
    fire_inner(hub, e, None)
}

/// Fire `e` to one watch only: what had already happened when it was set up.
pub fn fire_to(hub: &super::state::Hub, e: Event, watch: &str) {
    fire_inner(hub, e, Some(watch))
}

fn fire_inner(hub: &super::state::Hub, mut e: Event, only: Option<&str>) {
    let (event, wakes) = {
        let mut g = hub.watches.inner.lock().unwrap();
        g.seq += 1;
        e.seq = g.seq;
        e.at = now_ms();
        let now = e.at;
        let mut wakes = Vec::new();
        for w in g.watches.iter_mut().filter(|w| w.expires_at > now) {
            if only.map_or_else(|| matches(w, &e), |id| w.id == id) {
                w.fired += 1;
                w.last_fired_at = Some(now);
                e.watches.push(w.id.clone());
                if let Some(cmd) = &w.wake {
                    wakes.push((w.agent.clone(), cmd.clone(), w.node.clone().unwrap_or_else(|| "auto".into())));
                }
            }
        }
        let fired: HashSet<&String> = e.watches.iter().collect();
        let before = g.watches.len();
        g.watches.retain(|w| !(w.once && fired.contains(&w.id)));
        if g.watches.len() != before || !e.watches.is_empty() {
            let ws = g.watches.clone();
            hub.watches.save(&ws);
        }
        // Recorded where the watches it ends are removed, so a wait sees both or neither.
        g.events.push_back(e.clone());
        while g.events.len() > KEEP_EVENTS {
            g.events.pop_front();
        }
        (e, wakes)
    };
    let mut event = event;
    for (agent, cmd, node) in wakes {
        // The event goes in environment variables; the command itself is the watcher's own.
        let b64 = base64_encode(serde_json::to_string(&event).unwrap_or_default().as_bytes());
        let pr = event.pr.map(|p| p.to_string()).unwrap_or_default();
        let full = format!(
            "export GITTEM_EVENT_KIND={} GITTEM_PR={} GITTEM_EVENT_SEQ={} GITTEM_EVENT_B64={}; {}",
            event.kind, pr, event.seq, b64, cmd
        );
        match hub.create_job(full, &node, None, Some(&event.project), None, super::state::JobWho { agent, stage: None })
        {
            Ok(j) => event.jobs.push(j.id),
            Err(err) => tracing::warn!("watch wake job failed to start: {err}"),
        }
    }
    if !event.jobs.is_empty()
        && let Some(e) = hub.watches.inner.lock().unwrap().events.iter_mut().find(|e| e.seq == event.seq)
    {
        e.jobs.clone_from(&event.jobs);
    }
    tracing::info!("event {} in {}: {}", event.kind, event.project, event.title);
    hub.emit("watch_event", &event);
    hub.watches.notify.notify_waiters();
}

/// Fire `e`, a `ci_failed` event, once why run `run` failed has been read: 30 s at most, then
/// without it.
fn fire_with_failure(hub: &SharedHub, path: std::path::PathBuf, run: u64, mut e: Event) {
    let hub = hub.clone();
    std::thread::spawn(move || {
        if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build()
            && let Ok(f) = rt.block_on(async {
                tokio::time::timeout(Duration::from_secs(30), crate::forge::run_failure(&path, run)).await
            })
            && f.error.is_none()
        {
            let tests: Vec<String> = f.jobs.iter().flat_map(|j| j.summary.tests.iter().cloned()).collect();
            e.failure = Some(
                f.render() + &crate::cireport::flaky_note(&path, &tests) + &crate::quarantine::note_for(&path, &tests),
            );
        }
        fire(&hub, e);
    });
}

fn base64_encode(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// Events a parked change wakes its agent for: something to fix.
pub const PARK_KINDS: &[&str] = &["ci_failed", "changes_requested", "conflict"];

/// The wake command that resumes a Claude Code session in its worktree. The event reaches it
/// through the environment (kind and PR number), never pasted into the command.
pub fn resume_command(worktree: &str, session: &str) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let prompt = "gittem woke you: $GITTEM_EVENT_KIND${GITTEM_PR:+ on PR #$GITTEM_PR}. The event is base64 JSON in \\$GITTEM_EVENT_B64. Find out what happened with the gittem tools (ci_failure for CI, conflicts for a conflict, github for reviews), fix it, verify, push, and park again with watch {resume: true}.";
    format!("cd {} && claude -p \"{prompt}\" --resume {}", q(worktree), q(session))
}

pub fn event(project: &str, kind: &str, title: String, detail: String) -> Event {
    Event {
        seq: 0,
        at: 0,
        project: project.to_string(),
        kind: kind.to_string(),
        title,
        detail,
        pr: None,
        branch: None,
        url: None,
        involves: vec![],
        watches: vec![],
        jobs: vec![],
        failure: None,
    }
}

/// A job finished: tell watches.
pub fn job_finished(hub: &super::state::Hub, job: &super::state::JobView) {
    let Some(project) = job.project.clone() else { return };
    let kind = match job.status.as_str() {
        "succeeded" => "job_succeeded",
        "failed" => "job_failed",
        _ => return,
    };
    // A wake job finishing doesn't wake anyone (no loops).
    if job.command.starts_with("export GITTEM_EVENT_KIND=") {
        return;
    }
    let mut e = event(
        &project,
        kind,
        format!("Job {} on {}", if kind == "job_failed" { "failed" } else { "succeeded" }, job.node_name),
        job.command.chars().take(200).collect(),
    );
    e.involves.push(job.id.clone());
    fire(hub, e);
}

// ---------------------------------------------------------------------------------------------
// Detection

fn pr_event(project: &str, kind: &str, p: &crate::forge::ChangeRequest, detail: String) -> Event {
    let verb = match kind {
        "merged" => "merged",
        "closed" => "closed without merging",
        "reopened" => "reopened",
        "ci_failed" => "checks failed",
        "ci_passed" => "checks passed",
        "approved" => "approved",
        "changes_requested" => "changes requested",
        _ => kind,
    };
    let mut e = event(project, kind, format!("#{} {}: {}", p.number, verb, p.title), detail);
    e.pr = Some(p.number);
    e.branch = Some(p.branch.clone());
    e.url = Some(p.url.clone());
    e.involves.push(p.branch.clone());
    e
}

fn pr_transitions(hub: &SharedHub, project: &str, p: &crate::forge::ChangeRequest) {
    let key = (project.to_string(), p.number);
    let now = (p.state.clone(), p.checks.clone(), p.review.clone(), p.updated_at.clone(), p.head_sha.clone());
    let prev = hub.watches.inner.lock().unwrap().prs.insert(key, now.clone());
    let Some(prev) = prev else { return };
    // A new commit whose checks finished between two looks is news too, even when they end as
    // the last commit's did.
    let new_head = !prev.4.is_empty() && prev.4 != now.4;
    if prev.0 != now.0 {
        match now.0.as_str() {
            "merged" => fire(hub, pr_event(project, "merged", p, format!("into {}", p.base))),
            "closed" => fire(hub, pr_event(project, "closed", p, String::new())),
            "open" | "draft" if matches!(prev.0.as_str(), "closed" | "merged") => {
                fire(hub, pr_event(project, "reopened", p, String::new()))
            }
            _ => {}
        }
    }
    if prev.1 != now.1 || new_head {
        match now.1.as_str() {
            "failure" => {
                let e = pr_event(project, "ci_failed", p, "the last commit's checks failed".into());
                // The newest failed run on the PR's branch says why.
                let run = hub.forge.peek(project).and_then(|v| {
                    v.runs
                        .iter()
                        .find(|r| {
                            r.branch == p.branch && matches!(r.conclusion.as_deref(), Some("failure" | "timed_out"))
                        })
                        .map(|r| r.id)
                });
                let path = hub.projects().into_iter().find(|x| x.id == project).map(|x| x.path.clone());
                match (run, path) {
                    (Some(run), Some(path)) => fire_with_failure(hub, path, run, e),
                    _ => fire(hub, e),
                }
            }
            "success" => fire(hub, pr_event(project, "ci_passed", p, "all checks on the last commit passed".into())),
            _ => {}
        }
    }
    if prev.2 != now.2 {
        match now.2.as_str() {
            "approved" => fire(hub, pr_event(project, "approved", p, String::new())),
            "changes_requested" => fire(hub, pr_event(project, "changes_requested", p, String::new())),
            _ => {}
        }
    }
}

fn tick(
    hub: &SharedHub,
    rt: &tokio::runtime::Handle,
    last_fetch: &mut HashMap<String, std::time::Instant>,
    asked: &mut Asked,
) {
    let watched = hub.watches.watched_projects();
    for p in hub.projects() {
        let id = p.id.clone();
        let view = hub.forge.peek(&id);
        // Watched projects poll GitHub every 30 s; others use whatever the GUI last fetched.
        if watched.contains(&id) && last_fetch.get(&id).is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
            last_fetch.insert(id.clone(), std::time::Instant::now());
            let (hub2, path, id2) = (hub.clone(), p.path.clone(), id.clone());
            rt.spawn(async move {
                hub2.forge.spawn_refresh(&id2, &path);
            });
        }
        if let Some(v) = &view {
            let open: HashSet<u64> = v.open_pulls.iter().map(|p| p.number).collect();
            for pr in &v.open_pulls {
                pr_transitions(hub, &id, pr);
            }
            // PRs we knew open that left the open list, or watched ones not seen yet: ask GitHub.
            let gone: Vec<(u64, String)> = {
                let g = hub.watches.inner.lock().unwrap();
                g.prs
                    .iter()
                    .filter(|((proj, n), s)| {
                        *proj == id && !open.contains(n) && matches!(s.0.as_str(), "open" | "draft")
                    })
                    .map(|((_, n), _)| (*n, String::new()))
                    .collect()
            };
            let mut ask: Vec<u64> = gone.into_iter().map(|(n, _)| n).collect();
            for (n, _) in hub.watches.watched_prs(&id) {
                let seen = hub.watches.inner.lock().unwrap().prs.contains_key(&(id.clone(), n));
                if !seen && !open.contains(&n) {
                    ask.push(n);
                }
            }
            ask.sort_unstable();
            ask.dedup();
            let watched: HashSet<u64> = hub.watches.watched_prs(&id).into_iter().map(|(n, _)| n).collect();
            let ask = due(&id, ask, &watched, asked, std::time::Instant::now());
            if !ask.is_empty() {
                for (n, pr) in rt.block_on(crate::forge::pulls_by_number(&p.path, &ask)).unwrap_or_default() {
                    let key = (id.clone(), n);
                    let first = !hub.watches.inner.lock().unwrap().prs.contains_key(&key);
                    if first {
                        // Watched before we ever saw it: record it, and if it already reached the
                        // state the watch waits for, say so now.
                        hub.watches.inner.lock().unwrap().prs.insert(
                            key,
                            (
                                pr.state.clone(),
                                pr.checks.clone(),
                                pr.review.clone(),
                                pr.updated_at.clone(),
                                pr.head_sha.clone(),
                            ),
                        );
                        match pr.state.as_str() {
                            "merged" => {
                                fire(hub, pr_event(&id, "merged", &pr, format!("already merged into {}", pr.base)))
                            }
                            "closed" => fire(hub, pr_event(&id, "closed", &pr, "already closed".into())),
                            _ => {}
                        }
                    } else {
                        pr_transitions(hub, &id, &pr);
                    }
                }
            }
            // CI runs: each completed run once (the first pass only takes note).
            let ready = hub.watches.inner.lock().unwrap().runs_ready.contains(&id);
            for r in &v.runs {
                let Some(c) = r.conclusion.as_deref() else { continue };
                let new = hub.watches.inner.lock().unwrap().runs.insert((id.clone(), r.id));
                if !new || !ready {
                    continue;
                }
                let kind = match c {
                    "failure" | "timed_out" | "startup_failure" => "ci_failed",
                    "success" => "ci_passed",
                    _ => continue,
                };
                let mut e = event(
                    &id,
                    kind,
                    format!("{} {} on {}", r.workflow, if kind == "ci_failed" { "failed" } else { "passed" }, r.branch),
                    format!("{} · {}", r.title, r.sha.chars().take(8).collect::<String>()),
                );
                e.branch = Some(r.branch.clone());
                e.url = Some(r.url.clone());
                e.involves.push(r.branch.clone());
                // Link to the open PR for this branch, so PR watches hear about it.
                e.pr = v.open_pulls.iter().find(|p| p.branch == r.branch).map(|p| p.number);
                if kind == "ci_failed" {
                    fire_with_failure(hub, p.path.clone(), r.id, e);
                } else {
                    fire(hub, e);
                }
            }
            if !v.runs.is_empty() {
                hub.watches.inner.lock().unwrap().runs_ready.insert(id.clone());
            }
        }

        // Conflicts: new overlapping lines between two pieces of work, or with the base.
        if let Some(rep) = hub.conflicts_for(&id) {
            let now = found(&rep);
            let keys = now.iter().flat_map(Found::keys).collect();
            let prev = hub.watches.inner.lock().unwrap().conflicts.insert(id.clone(), keys);
            if let Some(prev) = prev {
                for (involves, title, detail) in now.into_iter().filter_map(|f| f.since(&prev)) {
                    let mut e = event(&id, "conflict", title, detail);
                    e.branch = involves.iter().find(|i| !i.starts_with('/') && !i.starts_with("pr:")).cloned();
                    e.pr = involves.iter().find_map(|i| i.strip_prefix("pr:").and_then(|n| n.parse().ok()));
                    e.involves = involves;
                    fire(hub, e);
                }
            }
        }

        // The default branch moved (fetched, or merged into locally).
        if let Some(base) = super::worktrees::default_branch(&p.path)
            && let Some(head) = super::worktrees::rev(&p.path, &base)
        {
            let (prev, first) = {
                let mut g = hub.watches.inner.lock().unwrap();
                (g.base_heads.insert(id.clone(), head.clone()), g.base_checked.insert(id.clone()))
            };
            if first || prev.as_ref() != Some(&head) {
                super::cov::base_moved(hub, &id, &p.path, &head);
            }
            if prev.as_ref().is_some_and(|x| *x != head) {
                // Each worktree with a change of its own is told what a rebase would bring
                // in; the move itself goes to the other watches. Tracing takes a moment.
                let (hub, p, id) = (hub.clone(), p.clone(), id);
                std::thread::spawn(move || base_moved(&hub, &id, &p.path, p.index().as_deref(), &base, &head));
            }
        }
    }
}

/// A conflict as watches hear about it: who it is between, and the files it is in.
struct Found {
    /// The two pieces of work, or one and the base.
    between: String,
    /// Empty for one that isn't about files (a removed definition still used): it is one thing.
    files: Vec<String>,
    conflict: super::conflicts::breaks::Conflict,
}

impl Found {
    /// One key per file, so a conflict that loses a file isn't a new one.
    fn keys(&self) -> Vec<String> {
        if self.files.is_empty() {
            return vec![self.between.clone()];
        }
        self.files.iter().map(|f| format!("{}|{f}", self.between)).collect()
    }

    /// What is new since the conflicts in `prev`: None when nothing is, else the conflict with
    /// only its new files named.
    fn since(self, prev: &HashSet<String>) -> Option<super::conflicts::breaks::Conflict> {
        let keys = self.keys();
        if keys.iter().all(|k| prev.contains(k)) {
            return None;
        }
        let (involves, title, detail) = self.conflict;
        let new: Vec<&str> =
            self.files.iter().zip(&keys).filter(|(_, k)| !prev.contains(*k)).map(|(f, _)| f.as_str()).collect();
        let detail = if new.is_empty() { detail } else { new[..new.len().min(5)].join(", ") };
        Some((involves, title, detail))
    }
}

/// The conflicts of a report that watches hear about: overlapping lines between two pieces of
/// work or with the base, and definitions one removes and another uses.
fn found(rep: &super::conflicts::ConflictReport) -> Vec<Found> {
    let work = |id: &str| rep.work.iter().find(|w| w.id == id);
    let label = |id: &str| work(id).map_or_else(|| id.to_string(), |w| w.label.clone());
    let mut out = Vec::new();
    for o in rep.overlaps.iter().filter(|o| o.risk == "high") {
        let mut involves = vec![o.a.clone(), o.b.clone()];
        involves.extend([&o.a, &o.b].into_iter().filter_map(|id| work(id)?.branch.clone()));
        out.push(Found {
            between: format!("{}|{}", o.a, o.b),
            files: o.files.iter().filter(|f| f.kind != "file").map(|f| f.path.clone()).collect(),
            conflict: (involves, format!("{} and {} change the same lines", label(&o.a), label(&o.b)), String::new()),
        });
    }
    for w in rep.work.iter().filter(|w| !w.base_conflicts.is_empty()) {
        let mut involves = vec![w.id.clone()];
        involves.extend(w.branch.clone());
        out.push(Found {
            between: format!("base|{}", w.id),
            files: w.base_conflicts.clone(),
            conflict: (
                involves,
                format!("{} conflicts with {}", w.label, rep.base.as_deref().unwrap_or("the base")),
                String::new(),
            ),
        });
    }
    out.extend(super::conflicts::breaks::events(rep).into_iter().map(|(between, conflict)| Found {
        between,
        files: vec![],
        conflict,
    }));
    out
}

/// The default branch moved to `head`: one event per worktree that has a change (does the move
/// reach it?), then the move itself for every other watch that asked for `base_moved`.
fn base_moved(
    hub: &SharedHub,
    id: &str,
    repo: &std::path::Path,
    idx: Option<&crate::index::CodeIndex>,
    base: &str,
    head: &str,
) {
    let short = base.rsplit('/').next().unwrap_or(base).to_string();
    let mut assessed = Vec::new();
    if let Some(idx) = idx {
        for super::worktrees::Listed { path, branch, prunable, .. } in super::worktrees::list(repo).into_iter().take(16)
        {
            if prunable || branch.as_deref() == Some(short.as_str()) {
                continue;
            }
            let Some(b) = crate::basemove::assess(&path, idx, &short, head) else { continue };
            let (title, detail) = crate::basemove::describe(&b);
            let mut e = event(id, "base_moved", title, detail);
            e.branch = b.branch.clone();
            e.involves.push(b.worktree.clone());
            e.involves.extend(b.branch.clone());
            assessed.push(format!("assessed:{}", b.worktree));
            assessed.extend(b.branch.iter().map(|x| format!("assessed:{x}")));
            fire(hub, e);
        }
    }
    let subject = super::worktrees::subject(repo, head).unwrap_or_default();
    let mut e = event(id, "base_moved", format!("{base} moved to {}", &head[..8.min(head.len())]), subject);
    e.branch = Some(short);
    e.involves.push(base.to_string());
    e.involves.extend(assessed);
    fire(hub, e);
}

pub fn spawn(hub: SharedHub) {
    let rt = tokio::runtime::Handle::current();
    std::thread::Builder::new()
        .name("gm-watches".into())
        .spawn(move || {
            let (mut last_fetch, mut asked) = (HashMap::new(), Asked::new());
            // Let the first forge fetch and worktree scan land: they are compared with what was
            // seen before a restart, or become the baseline.
            std::thread::sleep(Duration::from_secs(8));
            loop {
                tick(&hub, &rt, &mut last_fetch, &mut asked);
                ready::tick(&hub, &rt);
                hub.watches.save_seen();
                for _ in 0..40 {
                    if hub.watches.poke.swap(false, std::sync::atomic::Ordering::Relaxed) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
        })
        .ok();
}

/// Keep each project's conflict report current: recomputed when its inputs change.
pub fn spawn_conflicts(hub: SharedHub) {
    std::thread::Builder::new()
        .name("gm-conflicts".into())
        .spawn(move || {
            let mut sigs: HashMap<String, String> = HashMap::new();
            std::thread::sleep(Duration::from_secs(5));
            loop {
                for p in hub.projects() {
                    // A context-quality snapshot a day, even when nobody opens the page.
                    let today = super::context_quality::day_of(crate::sysdetect::now_ms());
                    if p.index().is_some() && hub.context_history.get(&p.id).last().is_none_or(|s| s.day != today) {
                        if let Ok((rules, checks)) = super::context_quality_inputs(&p) {
                            let (snap, ..) = super::context_quality::evaluate(&rules, checks.as_deref());
                            hub.context_history.record(&p.id, snap);
                        }
                        // Start the size trend from git, so the page has it when opened.
                        let _ = super::context_quality::size_history_cached(&p.path);
                    }
                    let wts = hub.worktrees(&p.id);
                    if wts.is_empty() {
                        continue;
                    }
                    let pulls = hub.forge.peek(&p.id).map(|v| v.open_pulls).unwrap_or_default();
                    // Looked up each time: a remote can appear, and the default branch be renamed.
                    let base = super::worktrees::default_branch(&p.path);
                    let base_head = base.as_deref().and_then(|b| super::worktrees::rev(&p.path, b)).unwrap_or_default();
                    let sig = format!(
                        "{}@{base_head}#{}",
                        base.as_deref().unwrap_or_default(),
                        super::conflicts::signature(&wts, &pulls)
                    );
                    if sigs.get(&p.id) == Some(&sig) {
                        continue;
                    }
                    let idx = p.index();
                    let defined = |n: &str| idx.as_ref().map_or(0, |i| i.definitions_named(n));
                    let rep = super::conflicts::compute(&p.id, &p.path, base.as_deref(), &wts, &pulls, &defined);
                    tracing::info!(
                        "conflicts in {}: {} pieces of work, {} overlaps ({} high) in {} ms",
                        p.id,
                        rep.work.len(),
                        rep.overlaps.len(),
                        rep.overlaps.iter().filter(|o| o.risk == "high").count(),
                        rep.duration_ms
                    );
                    sigs.insert(p.id.clone(), sig);
                    hub.set_conflicts(&p.id, rep);
                }
                std::thread::sleep(Duration::from_secs(15));
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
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
            let w =
                hub.watches.add("p", new(serde_json::json!({ "pr": 9, "events": ["merged"], "once": true }))).unwrap();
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
    }
}
