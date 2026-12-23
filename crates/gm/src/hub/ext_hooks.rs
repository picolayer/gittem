//! Events that call an extension's tool (`surfaces.hooks` in its manifest). What the hub already
//! notices (worktrees, pull requests, CI runs, jobs) is told here by the code that notices it,
//! and a task of its own makes the calls, so a slow extension holds nothing up.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::SharedHub;
use super::watches::Event;
use crate::ext::{self, By, Place};

/// Calls at once, over all extensions.
const AT_ONCE: usize = 4;
/// Calls per extension in `WINDOW`: a hook whose tool causes the event it is called for (a job
/// that starts a job) would otherwise never end.
const MOST: usize = 60;
const WINDOW: Duration = Duration::from_secs(10 * 60);
/// A pull request's checks and each workflow behind them end as events of their own. Within this
/// time, the same result on the same branch is one.
const SAME: Duration = Duration::from_secs(60);

struct Happened {
    project: String,
    /// A name from `ext::EVENTS`.
    event: &'static str,
    about: Value,
}

pub struct Hooks {
    tx: mpsc::UnboundedSender<Happened>,
    rx: Mutex<Option<mpsc::UnboundedReceiver<Happened>>>,
    /// Projects with a hook on pull requests or CI: the forge is asked for them without a watch.
    polled: Mutex<HashSet<String>>,
}

impl Default for Hooks {
    fn default() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Hooks { tx, rx: Mutex::new(Some(rx)), polled: Default::default() }
    }
}

impl Hooks {
    fn tell(&self, project: &str, event: &'static str, about: Value) {
        let _ = self.tx.send(Happened { project: project.into(), event, about });
    }

    /// Something a watch could wait for happened.
    pub fn happened(&self, e: &Event) {
        // A pull request seen for the first time long after it was merged: news to a watch only.
        if e.detail.starts_with("already ") {
            return;
        }
        let event = match e.kind.as_str() {
            "merged" => "pr.merged",
            "closed" => "pr.closed",
            "reopened" => "pr.reopened",
            "approved" => "pr.approved",
            "changes_requested" => "pr.changes_requested",
            "ci_passed" => "ci.passed",
            "ci_failed" => "ci.failed",
            "job_succeeded" => "job.succeeded",
            "job_failed" => "job.failed",
            _ => return,
        };
        let mut about = json!({ "title": e.title, "detail": e.detail, "pr": e.pr, "branch": e.branch, "url": e.url });
        if let Some(f) = &e.failure {
            about["failure"] = json!(f);
        }
        if event.starts_with("job.") {
            about["job"] = json!(e.involves.first());
        }
        self.tell(&e.project, event, about);
    }

    /// A pull request the hub hadn't seen. Opened just now, unless it's older than the hub.
    pub fn pr_seen(&self, project: &str, p: &crate::forge::ChangeRequest, hub_started: u64) {
        let new = crate::resources::created_ms(&p.created_at).is_some_and(|t| t >= hub_started);
        if new && matches!(p.state.as_str(), "open" | "draft") {
            let title = format!("#{} opened: {}", p.number, p.title);
            let about = json!({ "title": title, "detail": "", "pr": p.number, "branch": p.branch, "url": p.url });
            self.tell(project, "pr.opened", about);
        }
    }

    /// A worktree the hub hadn't listed. Git writes its `.git` file when it makes the worktree,
    /// which tells a new one from those there when the hub started.
    pub fn worktree_seen(&self, project: &str, w: &super::worktrees::Worktree, hub_started: u64) {
        let git = std::path::Path::new(&w.path).join(".git");
        let made = std::fs::metadata(&git).ok().filter(|m| m.is_file()).and_then(|m| m.modified().ok());
        let made = made.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
        if !w.main && made.is_some_and(|t| t.as_millis() as u64 >= hub_started) {
            self.tell(project, "worktree.created", json!({ "worktree": w.path, "branch": w.branch }));
        }
    }

    pub fn worktree_gone(&self, project: &str, path: &str) {
        self.tell(project, "worktree.removed", json!({ "worktree": path }));
    }

    /// Whether a hook waits for this project's pull requests or CI.
    pub fn polls(&self, project: &str) -> bool {
        self.polled.lock().unwrap().contains(project)
    }

    /// Look again at which projects need the forge.
    pub fn refresh(&self, hub: &SharedHub) {
        let forge = |p: &std::path::Path| {
            let hooks = Place::of(p).map(|p| ext::hooks(&p)).unwrap_or_default();
            hooks.iter().any(|(_, h)| h.on.starts_with("pr.") || h.on.starts_with("ci."))
        };
        let now = hub.projects().iter().filter(|p| forge(&p.path)).map(|p| p.id.clone()).collect();
        *self.polled.lock().unwrap() = now;
    }
}

/// What was called lately, to call neither twice for one thing nor without end.
#[derive(Default)]
struct Lately {
    seen: HashMap<String, Instant>,
    calls: HashMap<(String, String), VecDeque<Instant>>,
}

impl Lately {
    /// Whether this is the first of its kind lately. Only CI results come more than once.
    fn first(&mut self, h: &Happened, now: Instant) -> bool {
        self.seen.retain(|_, t| now.duration_since(*t) < SAME);
        !h.event.starts_with("ci.")
            || self.seen.insert(format!("{} {} {}", h.project, h.event, h.about["branch"]), now).is_none()
    }

    fn may_call(&mut self, project: &str, id: &str, now: Instant) -> bool {
        let calls = self.calls.entry((project.into(), id.into())).or_default();
        calls.retain(|t| now.duration_since(*t) < WINDOW);
        let ok = calls.len() < MOST;
        if ok {
            calls.push_back(now);
        }
        ok
    }
}

pub fn spawn(hub: SharedHub) {
    let Some(mut rx) = hub.hooks.rx.lock().unwrap().take() else { return };
    tokio::spawn(async move {
        let slots = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
        let mut lately = Lately::default();
        while let Some(h) = rx.recv().await {
            if !lately.first(&h, Instant::now()) {
                continue;
            }
            let Some(p) = hub.projects().into_iter().find(|p| p.id == h.project) else { continue };
            // The main checkout's extensions, as trusted: a hook in a worktree's edit doesn't run.
            let found = tokio::task::spawn_blocking(move || {
                let place = Place::of(&p.path).ok()?;
                let hooks = ext::hooks(&place);
                Some((place, hooks))
            });
            let Ok(Some((place, hooks))) = found.await else { continue };
            // `ci.finished` and `job.finished` stand for both results.
            let either = match h.event.split_once('.') {
                Some(("ci", _)) => "ci.finished",
                Some(("job", _)) => "job.finished",
                _ => "",
            };
            for (id, hook) in hooks.into_iter().filter(|(_, k)| k.on == h.event || k.on == either) {
                if !lately.may_call(&h.project, &id, Instant::now()) {
                    tracing::warn!("{id}: {} hook calls in 10 minutes, so {} is skipped", MOST, h.event);
                    continue;
                }
                let mut event = h.about.clone();
                event["name"] = json!(h.event);
                event["project"] = json!(h.project);
                event["at"] = json!(crate::sysdetect::now_ms());
                let (hub, place, slots) = (hub.clone(), place.clone(), slots.clone());
                tokio::spawn(async move {
                    let _slot = slots.acquire().await;
                    let by = By::Event(hook.on.clone());
                    let args = json!({ "event": event });
                    if let Err(e) = ext::call(&hub.extensions, &place, &id, &hook.tool, args, by).await {
                        tracing::warn!("hook on {}: {e}", hook.on);
                    }
                    super::api::extensions::changed(&hub);
                });
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ci(branch: &str, event: &'static str) -> Happened {
        Happened { project: "p".into(), event, about: json!({ "branch": branch }) }
    }

    #[test]
    fn one_result_on_a_branch_is_one_event() {
        let (mut l, now) = (Lately::default(), Instant::now());
        assert!(l.first(&ci("a", "ci.failed"), now));
        assert!(!l.first(&ci("a", "ci.failed"), now + SAME / 2));
        assert!(l.first(&ci("b", "ci.failed"), now) && l.first(&ci("a", "ci.passed"), now));
        assert!(l.first(&ci("a", "ci.failed"), now + SAME * 2));
        assert!(l.first(&ci("a", "job.failed"), now) && l.first(&ci("a", "job.failed"), now));
    }

    #[test]
    fn a_hook_that_causes_its_event_ends() {
        let (mut l, now) = (Lately::default(), Instant::now());
        assert_eq!((0..200).filter(|_| l.may_call("p", "a", now)).count(), MOST);
        assert!(l.may_call("p", "b", now));
        assert!(l.may_call("p", "a", now + WINDOW));
    }

    const MANIFEST: &str = "id: bookshop.board\nversion: 0.1.0\ndescription: Board\nruntime: { command: [python3, main.py] }\npermissions: { events: [pr.merged, job.finished] }\nsurfaces: { hooks: [{ on: pr.merged, tool: tell }, { on: job.finished, tool: tell }] }\n";
    const PROGRAM: &str = r#"
import json, os, sys
for line in sys.stdin:
    m = json.loads(line)
    r = {}
    if m.get("method") == "tools/list":
        r = {"tools": [{"name": "tell", "inputSchema": {"type": "object"}}]}
    elif m.get("method") == "tools/call":
        with open(os.path.join(os.environ["GITTEM_EXTENSION_DATA"], "told"), "a") as f:
            f.write(json.dumps(m["params"]["arguments"]["event"]) + "\n")
        r = {"content": []}
    if "id" in m:
        print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

    #[tokio::test]
    async fn a_trusted_hook_is_told() {
        if !crate::sysdetect::on_path("python3") {
            eprintln!("skipped: no python3");
            return;
        }
        let repo = std::env::temp_dir().join(format!("gm-hub-hooks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        let folder = repo.join(".gittem/extensions/bookshop.board");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("gittem-extension.yaml"), MANIFEST).unwrap();
        std::fs::write(folder.join("main.py"), PROGRAM).unwrap();
        let git =
            std::process::Command::new(crate::sysdetect::git()).arg("-C").arg(&repo).args(["init", "-q"]).status();
        assert!(git.unwrap().success());
        let hub = crate::hub::Hub::new("t".into(), "tok".into(), None);
        let project = hub.add_project(&repo.to_string_lossy(), None, true).unwrap().id.clone();
        let place = Place::of(&repo).unwrap();
        spawn(hub.clone());
        let fire = |kind: &str, title: &str| {
            super::super::watches::fire(&hub, super::super::watches::event(&project, kind, title.into(), "".into()));
        };
        // Not trusted: nothing runs, and nothing polls the forge for it.
        fire("merged", "before");
        hub.hooks.refresh(&hub);
        assert!(!hub.hooks.polls(&project));
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(ext::log(&place, None, 10).is_empty());

        let hash = ext::view(&place, None).unwrap()["extensions"][0]["hash"].as_str().unwrap().to_string();
        ext::trust(&place, "bookshop.board", &hash).unwrap();
        hub.hooks.refresh(&hub);
        assert!(hub.hooks.polls(&project));
        fire("merged", "#7 merged: Sort by author");
        fire("closed", "no hook for this one");
        fire("job_failed", "Job failed");
        let told = place.dir.join("bookshop.board/data/told");
        let mut events: Vec<Value> = Vec::new();
        for _ in 0..100 {
            let text = std::fs::read_to_string(&told).unwrap_or_default();
            events = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
            if events.len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let mut names: Vec<&str> = events.iter().filter_map(|e| e["name"].as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["job.failed", "pr.merged"]);
        hub.extensions.shut_down().await;
        let who: HashSet<String> = ext::log(&place, None, 10).into_iter().map(|e| e.who).collect();
        assert!(who.contains("event:pr.merged") && who.contains("event:job.finished"), "{who:?}");
        let _ = std::fs::remove_dir_all(&repo);
    }
}
