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

pub const KINDS: &[&str] = &["merged", "closed", "reopened", "ci_failed", "ci_passed", "approved", "changes_requested", "conflict", "base_moved", "job_failed", "job_succeeded", "message", "board", "diagnostics"];
/// What a watch listens for when it doesn't say.
pub const DEFAULT_KINDS: &[&str] = &["merged", "closed", "ci_failed", "ci_passed", "approved", "changes_requested", "conflict", "message"];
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
}

#[derive(Default)]
struct Inner {
    watches: Vec<Watch>,
    events: VecDeque<Event>,
    seq: u64,
    // Last seen state, to turn snapshots into transitions.
    prs: HashMap<(String, u64), (String, String, String, String)>,
    runs: HashSet<(String, u64)>,
    runs_ready: HashSet<String>,
    conflicts: HashMap<String, HashSet<String>>,
    base_heads: HashMap<String, String>,
}

pub struct Watches {
    inner: Mutex<Inner>,
    pub notify: tokio::sync::Notify,
    file: Option<PathBuf>,
    /// Set when a watch is added: the checker runs now instead of at its next tick.
    poke: std::sync::atomic::AtomicBool,
}

impl Watches {
    pub fn new(file: Option<PathBuf>) -> Self {
        let mut inner = Inner::default();
        if let Some(saved) = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str::<Vec<Watch>>(&t).ok()) {
            let now = now_ms();
            inner.watches = saved.into_iter().filter(|w| w.expires_at > now).collect();
        }
        Watches { inner: Mutex::new(inner), notify: tokio::sync::Notify::new(), file, poke: Default::default() }
    }

    fn save(&self, watches: &[Watch]) {
        if let Some(f) = &self.file {
            if let Ok(t) = serde_json::to_string_pretty(watches) {
                let _ = std::fs::write(f, t);
            }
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
        if n.pr.is_none() && n.branch.is_none() && n.worktree.is_none() && !events.iter().any(|e| matches!(e.as_str(), "base_moved" | "any" | "job_failed" | "job_succeeded" | "ci_failed" | "ci_passed")) {
            return Err("say what to watch: pr, branch or worktree".into());
        }
        let now = now_ms();
        let hours = n.hours.unwrap_or(24).clamp(1, MAX_HOURS);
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
            once: n.once.unwrap_or(false),
            created_at: now,
            expires_at: now + hours * 3_600_000,
            fired: 0,
            last_fired_at: None,
        };
        let mut g = self.inner.lock().unwrap();
        g.watches.push(w.clone());
        self.save(&g.watches);
        self.poke.store(true, std::sync::atomic::Ordering::Relaxed);
        Ok(w)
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
        let g = self.inner.lock().unwrap();
        let ev: Vec<Event> = g
            .events
            .iter()
            .filter(|e| e.seq > since)
            .filter(|e| watch.is_none_or(|w| e.watches.iter().any(|x| x == w)))
            .filter(|e| project.is_none_or(|p| e.project == p))
            .take(limit)
            .cloned()
            .collect();
        (ev, g.seq)
    }

    pub fn watched_projects(&self) -> HashSet<String> {
        self.inner.lock().unwrap().watches.iter().map(|w| w.project.clone()).collect()
    }

    pub fn watched_prs(&self, project: &str) -> Vec<(u64, Option<String>)> {
        self.inner.lock().unwrap().watches.iter().filter(|w| w.project == project).filter_map(|w| w.pr.map(|p| (p, w.branch.clone()))).collect()
    }
}

fn matches(w: &Watch, e: &Event) -> bool {
    if w.project != e.project || !(w.events.iter().any(|k| k == "any" || *k == e.kind)) {
        return false;
    }
    // Project-wide events (jobs, the target branch moving) reach every watch that names them.
    // So are teammates' messages to the person (not to one branch) and board changes.
    let personal = matches!(e.kind.as_str(), "message" | "board") && e.branch.is_none();
    if (personal || matches!(e.kind.as_str(), "job_failed" | "job_succeeded" | "base_moved")) && w.events.iter().any(|k| *k == e.kind) {
        return true;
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
pub fn fire(hub: &super::state::Hub, mut e: Event) {
    let (event, wakes) = {
        let mut g = hub.watches.inner.lock().unwrap();
        g.seq += 1;
        e.seq = g.seq;
        e.at = now_ms();
        let now = e.at;
        let mut wakes = Vec::new();
        for w in g.watches.iter_mut().filter(|w| w.expires_at > now) {
            if matches(w, &e) {
                w.fired += 1;
                w.last_fired_at = Some(now);
                e.watches.push(w.id.clone());
                if let Some(cmd) = &w.wake {
                    wakes.push((w.id.clone(), cmd.clone(), w.node.clone().unwrap_or_else(|| "auto".into())));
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
        (e, wakes)
    };
    let mut event = event;
    for (_, cmd, node) in wakes {
        // The event goes in environment variables; the command itself is the watcher's own.
        let b64 = base64_encode(serde_json::to_string(&event).unwrap_or_default().as_bytes());
        let pr = event.pr.map(|p| p.to_string()).unwrap_or_default();
        let full = format!("export GITTEM_EVENT_KIND={} GITTEM_PR={} GITTEM_EVENT_SEQ={} GITTEM_EVENT_B64={}; {}", event.kind, pr, event.seq, b64, cmd);
        match hub.create_job(full, &node, None, Some(&event.project), None) {
            Ok(j) => event.jobs.push(j.id),
            Err(err) => tracing::warn!("watch wake job failed to start: {err}"),
        }
    }
    {
        let mut g = hub.watches.inner.lock().unwrap();
        g.events.push_back(event.clone());
        while g.events.len() > KEEP_EVENTS {
            g.events.pop_front();
        }
    }
    tracing::info!("event {} in {}: {}", event.kind, event.project, event.title);
    hub.emit("watch_event", &event);
    hub.watches.notify.notify_waiters();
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

pub fn event(project: &str, kind: &str, title: String, detail: String) -> Event {
    Event { seq: 0, at: 0, project: project.to_string(), kind: kind.to_string(), title, detail, pr: None, branch: None, url: None, involves: vec![], watches: vec![], jobs: vec![] }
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
    let mut e = event(&project, kind, format!("Job {} on {}", if kind == "job_failed" { "failed" } else { "succeeded" }, job.node_name), job.command.chars().take(200).collect());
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
    let now = (p.state.clone(), p.checks.clone(), p.review.clone(), p.updated_at.clone());
    let prev = hub.watches.inner.lock().unwrap().prs.insert(key, now.clone());
    let Some(prev) = prev else { return };
    if prev.0 != now.0 {
        match now.0.as_str() {
            "merged" => fire(hub, pr_event(project, "merged", p, format!("into {}", p.base))),
            "closed" => fire(hub, pr_event(project, "closed", p, String::new())),
            "open" | "draft" if matches!(prev.0.as_str(), "closed" | "merged") => fire(hub, pr_event(project, "reopened", p, String::new())),
            _ => {}
        }
    }
    if prev.1 != now.1 {
        match now.1.as_str() {
            "failure" => fire(hub, pr_event(project, "ci_failed", p, "the last commit's checks failed".into())),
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

fn tick(hub: &SharedHub, rt: &tokio::runtime::Handle, last_fetch: &mut HashMap<String, std::time::Instant>) {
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
                g.prs.iter().filter(|((proj, n), s)| *proj == id && !open.contains(n) && matches!(s.0.as_str(), "open" | "draft")).map(|((_, n), _)| (*n, String::new())).collect()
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
            for n in ask.into_iter().take(10) {
                if let Ok(pr) = rt.block_on(crate::forge::pull_by_number(&p.path, n)) {
                    let key = (id.clone(), n);
                    let first = !hub.watches.inner.lock().unwrap().prs.contains_key(&key);
                    if first {
                        // Watched before we ever saw it: record it, and if it already reached the
                        // state the watch waits for, say so now.
                        hub.watches.inner.lock().unwrap().prs.insert(key, (pr.state.clone(), pr.checks.clone(), pr.review.clone(), pr.updated_at.clone()));
                        match pr.state.as_str() {
                            "merged" => fire(hub, pr_event(&id, "merged", &pr, format!("already merged into {}", pr.base))),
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
                let mut e = event(&id, kind, format!("{} {} on {}", r.workflow, if kind == "ci_failed" { "failed" } else { "passed" }, r.branch), format!("{} · {}", r.title, &r.sha.chars().take(8).collect::<String>()));
                e.branch = Some(r.branch.clone());
                e.url = Some(r.url.clone());
                e.involves.push(r.branch.clone());
                // Link to the open PR for this branch, so PR watches hear about it.
                e.pr = v.open_pulls.iter().find(|p| p.branch == r.branch).map(|p| p.number);
                fire(hub, e);
            }
            if !v.runs.is_empty() {
                hub.watches.inner.lock().unwrap().runs_ready.insert(id.clone());
            }
        }

        // Conflicts: new overlapping lines between two pieces of work, or with the base.
        if let Some(rep) = hub.conflicts_for(&id) {
            let mut now: HashMap<String, (Vec<String>, String, String)> = HashMap::new();
            let label: HashMap<&str, (&str, Option<&str>)> = rep.work.iter().map(|w| (w.id.as_str(), (w.label.as_str(), w.branch.as_deref()))).collect();
            for o in rep.overlaps.iter().filter(|o| o.risk == "high") {
                let files: Vec<&str> = o.files.iter().filter(|f| f.kind != "file").map(|f| f.path.as_str()).collect();
                let key = format!("{}|{}|{}", o.a, o.b, files.join(","));
                let mut involves = vec![o.a.clone(), o.b.clone()];
                for id in [&o.a, &o.b] {
                    if let Some((_, Some(b))) = label.get(id.as_str()) {
                        involves.push(b.to_string());
                    }
                }
                let (la, lb) = (label.get(o.a.as_str()).map(|l| l.0).unwrap_or(&o.a), label.get(o.b.as_str()).map(|l| l.0).unwrap_or(&o.b));
                now.insert(key, (involves, format!("{la} and {lb} change the same lines"), files.iter().take(5).copied().collect::<Vec<_>>().join(", ")));
            }
            for w in rep.work.iter().filter(|w| !w.base_conflicts.is_empty()) {
                let key = format!("base|{}|{}", w.id, w.base_conflicts.join(","));
                let mut involves = vec![w.id.clone()];
                involves.extend(w.branch.clone());
                now.insert(key, (involves, format!("{} conflicts with {}", w.label, rep.base.as_deref().unwrap_or("the base")), w.base_conflicts.iter().take(5).cloned().collect::<Vec<_>>().join(", ")));
            }
            let prev = hub.watches.inner.lock().unwrap().conflicts.insert(id.clone(), now.keys().cloned().collect());
            if let Some(prev) = prev {
                for (k, (involves, title, files)) in now {
                    if !prev.contains(&k) {
                        let mut e = event(&id, "conflict", title, files);
                        e.branch = involves.iter().find(|i| !i.starts_with('/') && !i.starts_with("pr:")).cloned();
                        e.pr = involves.iter().find_map(|i| i.strip_prefix("pr:").and_then(|n| n.parse().ok()));
                        e.involves = involves;
                        fire(hub, e);
                    }
                }
            }
        }

        // The default branch moved (fetched, or merged into locally).
        if let Some(base) = super::worktrees::default_branch(&p.path) {
            if let Some(head) = super::worktrees::rev(&p.path, &base) {
                let prev = hub.watches.inner.lock().unwrap().base_heads.insert(id.clone(), head.clone());
                if prev.as_ref().is_some_and(|x| *x != head) {
                    let subject = super::worktrees::subject(&p.path, &head).unwrap_or_default();
                    let mut e = event(&id, "base_moved", format!("{base} moved to {}", &head[..8.min(head.len())]), subject);
                    e.branch = Some(base.rsplit('/').next().unwrap_or(&base).to_string());
                    e.involves.push(base.clone());
                    fire(hub, e);
                }
            }
        }
    }
}

pub fn spawn(hub: SharedHub) {
    let rt = tokio::runtime::Handle::current();
    std::thread::Builder::new()
        .name("gm-watches".into())
        .spawn(move || {
            let mut last_fetch = HashMap::new();
            // Let the first forge fetch and worktree scan land, so they become the baseline.
            std::thread::sleep(Duration::from_secs(8));
            loop {
                tick(&hub, &rt, &mut last_fetch);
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
            let mut bases: HashMap<String, Option<String>> = HashMap::new();
            std::thread::sleep(Duration::from_secs(5));
            loop {
                for p in hub.projects() {
                    // A context-quality snapshot a day, even when nobody opens the page.
                    let today = super::context_quality::day_of(crate::sysdetect::now_ms());
                    if p.index().is_some() && hub.context_history.get(&p.id).last().is_none_or(|s| s.day != today) {
                        if let Ok((rules, checks)) = super::context_quality_inputs(&hub, &p) {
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
                    let base = bases.entry(p.id.clone()).or_insert_with(|| super::worktrees::default_branch(&p.path)).clone();
                    let base_head = base.as_deref().and_then(|b| super::worktrees::rev(&p.path, b)).unwrap_or_default();
                    let sig = format!("{base_head}#{}", super::conflicts::signature(&wts, &pulls));
                    if sigs.get(&p.id) == Some(&sig) {
                        continue;
                    }
                    let rep = super::conflicts::compute(&p.id, &p.path, base.as_deref(), &wts, &pulls);
                    tracing::info!("conflicts in {}: {} pieces of work, {} overlaps ({} high) in {} ms", p.id, rep.work.len(), rep.overlaps.len(), rep.overlaps.iter().filter(|o| o.risk == "high").count(), rep.duration_ms);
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
    fn b64() {
        assert_eq!(base64_encode(b"hello"), "aGVsbG8=");
        assert_eq!(base64_encode(b"hi!"), "aGkh");
    }

    #[test]
    fn matching() {
        let w = Watch { id: "w".into(), project: "p".into(), label: None, pr: Some(7), branch: None, worktree: None, events: vec!["merged".into()], wake: None, node: None, once: true, created_at: 0, expires_at: u64::MAX, fired: 0, last_fired_at: None };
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
    }
}
