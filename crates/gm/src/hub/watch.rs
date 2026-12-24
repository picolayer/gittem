//! The hub's daemon: watches every project and its worktrees (FSEvents on macOS, inotify on
//! Linux) and keeps what the GUI and agents read up to date, so no request has to rescan.
//!
//! - A change in a project's checkout (not ignored: no node_modules, build output, gitignored
//!   files) reindexes it once the writes go quiet: 0.15 s after a save (a few files), 0.8 s
//!   after a burst such as a checkout or a formatter run, and 5 s at most during a long one.
//!   Reindexing rebuilds the code index incrementally and, with it, the derived results (rules,
//!   checks, design system, services map), then announces them on the event stream.
//! - A change in a worktree, or in git state (HEAD, index, refs), refreshes that worktree's
//!   status; one that moves the base, every worktree's.
//! - A change to the settings (`gittem.toml`, `.gittem/`), in any checkout, is announced, so the
//!   pages that show services, secrets, extensions and settings read them again.
//! - The worktree list is read again when git's worktree folder or a HEAD changes, and every
//!   5 minutes in case an event was missed (30 s where the git folder isn't watched).
//!
//! Nothing here asks git about a checkout nobody wrote to: see [`crate::gitstate`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{Config, EventKindMask, Watcher};

use super::projects::Project;
use super::state::SharedHub;
use super::watch_tree::Trees;
use super::worktrees::{self, ACTIVE_MS, Listed as Wt, Worktree};
use crate::gitstate::{self, Marks};
use crate::sysdetect::now_ms;

mod ignores;
mod route;
#[cfg(test)]
mod tests;

use ignores::{Ignores, Parsed, Tracked};
use route::Pending;

const QUIET: Duration = Duration::from_millis(800);
/// A save writes a file and maybe a backup or a rename: up to this many paths.
const SAVE_EVENTS: u32 = 3;
const SAVE_QUIET: Duration = Duration::from_millis(150);
const MAX_WAIT: Duration = Duration::from_secs(5);
const WT_QUIET: Duration = Duration::from_millis(1500);
const DIAG_QUIET: Duration = Duration::from_millis(400);
/// The worktree list is read again this often where events say when it changes, and elsewhere.
const RELIST: Duration = Duration::from_secs(300);
const RELIST_BLIND: Duration = Duration::from_secs(30);
/// Pull requests are linked again this often while someone uses the hub.
const RELINK: Duration = Duration::from_secs(30);
/// A worktree nothing was heard from is looked at after this long, in case an event was missed.
const RECHECK: Duration = Duration::from_secs(30 * 60);
/// The longest sleep: new projects are noticed after it.
const TICK: Duration = Duration::from_secs(1);
/// While events keep coming, they are taken this far apart.
const GATHER: Duration = Duration::from_millis(15);

/// What the loop wakes up for.
enum Msg {
    Event(notify::Event),
    /// A project's worktree list, read again.
    Listed(String, Vec<Wt>),
    /// Files git tracks in a checkout: (project, checkout, paths).
    Tracks(String, PathBuf, Vec<String>),
}

struct Proj {
    id: String,
    handle: Arc<Project>,
    root: PathBuf,
    /// Per checkout, the project's own included.
    ignores: HashMap<PathBuf, Ignores>,
    parsed: Rc<Parsed>,
    tracked: RefCell<Tracked>,
    /// Checkouts whose ignore rules changed: the folders to watch did too (Linux).
    rewatch: RefCell<HashSet<PathBuf>>,
    wts: Vec<Wt>,
    listed_at: Instant,
    /// The list is being read.
    listing: bool,
    relinked_at: Instant,
    /// When each worktree was last inspected.
    inspected: HashMap<PathBuf, Instant>,
    /// The base branch and its commit when the worktrees were last measured against it.
    base: Arc<Mutex<Option<Base>>>,
}

type Base = (String, Option<String>);

impl Proj {
    fn new(p: Arc<Project>) -> Proj {
        let root = p.path.canonicalize().unwrap_or_else(|_| p.path.clone());
        let parsed = Rc::<Parsed>::default();
        let past = Instant::now() - Duration::from_secs(3600);
        Proj {
            id: p.id.clone(),
            handle: p,
            ignores: HashMap::from([(root.clone(), Ignores::new(&root, &root, parsed.clone()))]),
            parsed,
            tracked: RefCell::new(Tracked::read(&root)),
            rewatch: RefCell::default(),
            root,
            wts: Vec::new(),
            listed_at: past,
            listing: false,
            relinked_at: past,
            inspected: HashMap::new(),
            base: Arc::default(),
        }
    }

    fn roots(&self) -> impl Iterator<Item = &PathBuf> {
        self.ignores.keys()
    }

    /// Whether to watch the folder `rel` of the checkout at `root`. A checkout inside another is
    /// watched for itself.
    fn keep(&self, root: &Path, rel: &Path) -> bool {
        let own = |i: &Ignores| i.keep(rel, &self.tracked.borrow());
        !self.ignores.contains_key(&root.join(rel)) && self.ignores.get(root).is_some_and(own)
    }

    fn has_git_folder(&self) -> bool {
        self.root.join(".git").is_dir()
    }
}

/// The project's checkouts with their paths resolved, so they compare with the watcher's events.
fn read_wts(root: &Path) -> Vec<Wt> {
    let main = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    worktrees::list(root)
        .into_iter()
        .map(|mut w| {
            w.path = w.path.canonicalize().unwrap_or(w.path);
            w.main = w.path == main;
            w
        })
        .collect()
}

/// Call from inside the hub's tokio runtime (forge lookups run on it).
pub fn spawn(hub: SharedHub) {
    crate::diagnostics::SEPARATE_OUTPUT.store(true, std::sync::atomic::Ordering::Relaxed);
    let rt = tokio::runtime::Handle::current();
    if let Err(e) = std::thread::Builder::new().name("gm-watch".into()).spawn(move || run(hub, rt)) {
        tracing::error!("couldn't start file watching: {e}; projects reindex only on request");
    }
}

/// Pull requests for a project's worktree branches (cached a minute in the forge cache; a stale
/// answer comes back at once and refreshes in the background).
fn pulls(
    hub: &SharedHub,
    rt: &tokio::runtime::Handle,
    project: &str,
    root: &Path,
    branches: Vec<String>,
) -> Vec<crate::forge::ChangeRequest> {
    if !branches.is_empty() {
        rt.block_on(hub.forge.branch_pulls(project, root, branches));
    }
    hub.forge.known_pulls(project)
}

fn branches(wts: &[Wt]) -> Vec<String> {
    wts.iter().filter(|w| !w.main).filter_map(|w| w.branch.clone()).collect()
}

/// Inspects worktrees in the background, one refresh per project at a time.
struct WtRefresher {
    hub: SharedHub,
    rt: tokio::runtime::Handle,
    tx: Sender<Msg>,
    /// Projects with a refresh running.
    busy: Arc<Mutex<HashSet<String>>>,
}

impl WtRefresher {
    fn busy(&self, project: &str) -> bool {
        self.busy.lock().unwrap().contains(project)
    }

    /// Inspect the worktrees `want` of a project (all of them when the base moved since the last
    /// time), store the results and announce them. `activity`: each worktree's last watcher write.
    fn refresh(&self, p: &Proj, want: HashSet<PathBuf>, activity: HashMap<PathBuf, u64>) {
        self.busy.lock().unwrap().insert(p.id.clone());
        let (hub, rt, tx, busy) = (self.hub.clone(), self.rt.clone(), self.tx.clone(), self.busy.clone());
        let (project, root, wts, seen) = (p.id.clone(), p.root.clone(), p.wts.clone(), p.base.clone());
        std::thread::spawn(move || {
            let name = worktrees::default_branch(&root);
            let sha = name.as_deref().and_then(|b| worktrees::tip(&root, b));
            let base: Option<Base> = name.map(|n| (n, sha));
            let moved = std::mem::replace(&mut *seen.lock().unwrap(), base.clone()) != base;
            let targets: Vec<Wt> = wts.into_iter().filter(|w| moved || want.contains(&w.path)).collect();
            let jobs = Mutex::new(targets.into_iter());
            let results = Mutex::new(Vec::new());
            let base = base.map(|(n, _)| n);
            // At most 3 git processes at once: a large monorepo has dozens of worktrees.
            std::thread::scope(|sc| {
                for _ in 0..3 {
                    sc.spawn(|| {
                        loop {
                            let Some(t) = jobs.lock().unwrap().next() else { break };
                            let w = worktrees::inspect(&t, base.as_deref(), activity.get(&t.path).copied());
                            let tracked = w.files.iter().filter(|f| f.status != "untracked").map(|f| f.path.clone());
                            let tracked: Vec<String> = tracked.chain(w.committed.iter().cloned()).collect();
                            if !tracked.is_empty() {
                                let _ = tx.send(Msg::Tracks(project.clone(), t.path.clone(), tracked));
                            }
                            results.lock().unwrap().push(w);
                        }
                    });
                }
            });
            let mut fresh = results.into_inner().unwrap();
            let branches = fresh.iter().filter(|w| !w.main).filter_map(|w| w.branch.clone()).collect();
            worktrees::link_prs(&mut fresh, &pulls(&hub, &rt, &project, &root, branches));
            for w in fresh {
                hub.upsert_worktree(&project, w);
            }
            busy.lock().unwrap().remove(&project);
        });
    }
}

/// How long until something is due that isn't held up already.
fn next_wake(todo: &Pending) -> Duration {
    let now = Instant::now();
    let src = todo.src.values().map(|&(first, last, n)| (last + src_quiet(n)).min(first + MAX_WAIT));
    let wt = todo.wt.values().chain(todo.base.values()).map(|&(first, last)| (last + WT_QUIET).min(first + MAX_WAIT));
    let settings = todo.settings.values().map(|&(first, last)| (last + SAVE_QUIET).min(first + MAX_WAIT));
    let diag = todo.diag.values().map(|&last| last + DIAG_QUIET);
    // One that was due and is still here waits for a run in progress.
    let left = |at: Instant| {
        let left = at.saturating_duration_since(now);
        if left.is_zero() { Duration::from_millis(50) } else { left }
    };
    src.chain(wt).chain(settings).chain(diag).map(left).min().unwrap_or(TICK).min(TICK)
}

/// Wait for messages, and take all there are together.
fn gather(rx: &Receiver<Msg>, wait: Duration, last: Instant) -> Option<Vec<Msg>> {
    let first = match rx.recv_timeout(wait) {
        Ok(m) => m,
        Err(RecvTimeoutError::Timeout) => return Some(Vec::new()),
        Err(RecvTimeoutError::Disconnected) => return None,
    };
    if last.elapsed() < GATHER {
        std::thread::sleep(GATHER);
    }
    Some(std::iter::once(first).chain(rx.try_iter()).collect())
}

fn run(hub: SharedHub, rt: tokio::runtime::Handle) {
    // Both reach beyond this hub: other tests have their own, and outlive it.
    if !cfg!(test) {
        super::diag::share_through_team_cache(&hub, rt.clone());
        super::diag::reap_leftovers();
    }
    let (tx, rx) = channel::<Msg>();
    let events = tx.clone();
    // Not who opens or closes a file: `git status` alone opens every folder of a checkout, and
    // inotify would report each.
    let config = Config::default().with_event_kinds(EventKindMask::CORE);
    let handler = move |res: notify::Result<notify::Event>| {
        if let Ok(e) = res {
            let _ = events.send(Msg::Event(e));
        }
    };
    let watcher = match notify::RecommendedWatcher::new(handler, config) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("file watching unavailable: {e}; projects reindex only on request");
            return;
        }
    };
    let mut trees = Trees::new(watcher);
    let marks = Marks::new(&super::diag::pid_file_named("watch-marks").with_extension("d"))
        .ok()
        .filter(|m| trees.watch_folder(m.dir()).is_ok());
    if let Some(m) = &marks {
        Marks::install(m.clone());
    }
    let mut w =
        Watching { hub: hub.clone(), trees, watched: HashSet::new(), cant_watch: HashSet::new(), tx: tx.clone() };
    let mut projects: HashMap<String, Proj> = HashMap::new();
    let mut todo = Pending::default();
    let reindexing: Arc<Mutex<HashSet<String>>> = Default::default();
    let refresher = WtRefresher { hub: hub.clone(), rt: rt.clone(), tx, busy: Default::default() };
    let mut last_active_sweep = Instant::now();
    let mut last_batch = Instant::now();

    loop {
        // ---- keep the watched set in step with the hub's projects ----
        let live: Vec<Arc<Project>> = hub.projects();
        projects.retain(|id, p| {
            let keep = live.iter().any(|x| x.id == *id);
            if !keep {
                p.roots().for_each(|r| w.unwatch(r));
            }
            keep
        });
        for p in live {
            projects.entry(p.id.clone()).or_insert_with(|| Proj::new(p));
        }
        for p in projects.values_mut() {
            let every = if p.has_git_folder() && w.watched.contains(&p.root) { RELIST } else { RELIST_BLIND };
            if !p.listing && (todo.list.remove(&p.id) || p.listed_at.elapsed() >= every) {
                w.list(p);
            }
            let every = if hub.in_use(&p.id) { RELINK } else { RELIST };
            if p.relinked_at.elapsed() >= every && !p.wts.is_empty() {
                // Nothing changed on disk; PRs may have on GitHub (merged, checks finished).
                p.relinked_at = Instant::now();
                let (h, rt, id, root, br) = (hub.clone(), rt.clone(), p.id.clone(), p.root.clone(), branches(&p.wts));
                std::thread::spawn(move || h.relink_prs(&id, &pulls(&h, &rt, &id, &root, br)));
            }
        }

        // ---- events ----
        let Some(batch) = gather(&rx, next_wake(&todo), last_batch) else { return };
        if !batch.is_empty() {
            last_batch = Instant::now();
        }
        let mut events = Vec::new();
        for m in batch {
            match m {
                Msg::Event(e) => events.push(e),
                Msg::Listed(id, wts) => {
                    if let Some(p) = projects.get_mut(&id) {
                        w.listed(p, wts, &mut todo);
                    }
                }
                Msg::Tracks(id, root, files) => {
                    if let Some(p) = projects.get(&id)
                        && let Some(i) = p.ignores.get(&root)
                        && i.learn(&files, &mut p.tracked.borrow_mut())
                    {
                        p.ignores.values().for_each(Ignores::forget);
                        p.rewatch.borrow_mut().insert(root);
                    }
                }
            }
        }
        let now = Instant::now();
        if events.iter().any(notify::Event::need_rescan) {
            lost_events(&projects, now, &mut todo);
        }
        let mut mark = None;
        for (path, change) in route::paths(&events, &projects, &mut w.trees) {
            match marks.as_ref().and_then(|m| m.number(&path)) {
                Some(n) => mark = mark.max(Some(n)),
                None => route::route(&path, change, &projects, now, &mut todo),
            }
        }
        if let (Some(m), Some(n)) = (&marks, mark) {
            m.seen(n);
        }
        for p in projects.values() {
            for root in std::mem::take(&mut *p.rewatch.borrow_mut()) {
                w.trees.rewatch(&root, &|rel| p.keep(&root, rel));
            }
        }
        let lsp = std::mem::take(&mut todo.lsp);
        if !lsp.is_empty() && hub.lsp.running() {
            let h = hub.clone();
            std::thread::spawn(move || super::lsp::files_changed(&h, &lsp.into_iter().collect::<Vec<_>>()));
        }

        // ---- due work ----
        let now = Instant::now();
        for (k, _) in todo.diag.extract_if(|_, last| now - *last >= DIAG_QUIET) {
            if let Some(p) = projects.get(&k.0)
                && super::diag::auto_enabled(&p.root)
            {
                super::diag::changed(&hub, &k.0, &k.1);
            }
        }
        for (id, _) in
            todo.settings.extract_if(|_, (first, last)| now - *last >= SAVE_QUIET || now - *first >= MAX_WAIT)
        {
            hub.emit("settings", &serde_json::json!({ "project": id }));
        }
        due_reindex(&hub, &reindexing, &mut todo, now);
        let due = |&(first, last): &(Instant, Instant)| now - last >= WT_QUIET || now - first >= MAX_WAIT;
        for p in projects.values_mut() {
            // HEAD or a branch moved: the list says where to, and its answer wakes the loop.
            if refresher.busy(&p.id) || p.listing || todo.list.contains(&p.id) {
                continue;
            }
            let want: HashSet<PathBuf> =
                todo.wt.extract_if(|k, t| k.0 == p.id && due(t)).map(|((_, path), _)| path).collect();
            let base = todo.base.extract_if(|id, t| *id == p.id && due(t)).next().is_some();
            if base || !want.is_empty() {
                p.inspected.extend(want.iter().map(|path| (path.clone(), now)));
                refresher.refresh(p, want, todo.activity.clone());
            }
        }

        // ---- worktrees going quiet: active → idle without running git ----
        if last_active_sweep.elapsed() >= Duration::from_secs(15) {
            last_active_sweep = Instant::now();
            hub.sweep_active(ACTIVE_MS);
        }
    }
}

/// The system dropped events: anything may have changed anywhere.
fn lost_events(projects: &HashMap<String, Proj>, now: Instant, todo: &mut Pending) {
    tracing::debug!("file events were lost: looking at every checkout again");
    gitstate::touched_all();
    gitstate::refs_touched();
    for p in projects.values() {
        p.ignores.values().for_each(Ignores::forget);
        todo.list.insert(p.id.clone());
        todo.src.insert(p.id.clone(), (now, now, SAVE_EVENTS + 1));
        p.wts.iter().for_each(|w| todo.worktree(&p.id, &w.path, now));
    }
}

fn due_reindex(hub: &SharedHub, reindexing: &Arc<Mutex<HashSet<String>>>, todo: &mut Pending, now: Instant) {
    let due = |(first, last, n): &(Instant, Instant, u32)| now - *last >= src_quiet(*n) || now - *first >= MAX_WAIT;
    let ids: Vec<String> = todo.src.iter().filter(|(_, t)| due(t)).map(|(id, _)| id.clone()).collect();
    for id in ids {
        if !reindexing.lock().unwrap().insert(id.clone()) {
            continue; // one at a time per project; the pending mark stays for the next round
        }
        todo.src.remove(&id);
        let Ok(p) = hub.listed_project(Some(&id)) else {
            reindexing.lock().unwrap().remove(&id);
            continue;
        };
        // Its index is built from the files as they are when someone asks for it. Unless the folder
        // is gone, which building it says.
        if p.asleep() && !p.building() && p.path.is_dir() {
            reindexing.lock().unwrap().remove(&id);
            continue;
        }
        let (h, busy) = (hub.clone(), reindexing.clone());
        std::thread::spawn(move || {
            let t = Instant::now();
            if h.reindex_project(&p).is_ok() {
                tracing::info!("files changed in {}: reindexed in {} ms", p.id, t.elapsed().as_millis());
            }
            busy.lock().unwrap().remove(&p.id);
        });
    }
}

/// The checkouts watched, and those that don't fit.
struct Watching {
    hub: SharedHub,
    trees: Trees,
    watched: HashSet<PathBuf>,
    cant_watch: HashSet<PathBuf>,
    tx: Sender<Msg>,
}

impl Watching {
    fn unwatch(&mut self, root: &Path) {
        if self.watched.remove(root) {
            self.trees.unwatch(root);
            gitstate::unwatched(root);
            self.cant_watch.clear(); // there may be room for another now
        }
    }

    /// Read the project's worktree list; [`Msg::Listed`] brings it.
    fn list(&self, p: &mut Proj) {
        p.listing = true;
        p.listed_at = Instant::now();
        let (tx, id, root) = (self.tx.clone(), p.id.clone(), p.root.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Listed(id, read_wts(&root)));
        });
    }

    /// Take a new worktree list: watch new ones, drop removed ones, inspect what changed.
    fn listed(&mut self, p: &mut Proj, fresh: Vec<Wt>, todo: &mut Pending) {
        p.listing = false;
        let now = Instant::now();
        let paths: HashSet<PathBuf> = fresh.iter().map(|w| w.path.clone()).collect();
        let gone: Vec<PathBuf> = p.wts.iter().map(|w| w.path.clone()).filter(|w| !paths.contains(w)).collect();
        for root in gone.iter().filter(|r| **r != p.root) {
            self.unwatch(root);
            p.ignores.remove(root);
            p.inspected.remove(root);
            todo.activity.remove(root);
        }
        if !gone.is_empty() {
            self.hub.retain_worktrees(&p.id, &paths);
        }
        for w in &fresh {
            if !p.ignores.contains_key(&w.path) {
                p.ignores.insert(w.path.clone(), Ignores::new(&w.path, &p.root, p.parsed.clone()));
            }
        }
        self.watch_project(p, todo, now);
        self.watch_worktrees(p, &fresh);
        // It is due at once.
        let past = now.checked_sub(MAX_WAIT).unwrap_or(now);
        for w in &fresh {
            let same = p.wts.iter().any(|o| {
                (&o.path, &o.head, &o.branch, o.locked, o.prunable)
                    == (&w.path, &w.head, &w.branch, w.locked, w.prunable)
            });
            let known = self.hub.has_worktree(&p.id, &w.path);
            let old = p.inspected.get(&w.path).is_none_or(|t| t.elapsed() >= RECHECK);
            if !same || !known || old {
                todo.wt.insert((p.id.clone(), w.path.clone()), (past, past));
            }
        }
        p.wts = fresh;
    }

    fn watch_project(&mut self, p: &Proj, todo: &mut Pending, now: Instant) {
        if self.watched.contains(&p.root) {
            return;
        }
        if self.trees.watch(&p.root, &|rel| p.keep(&p.root, rel)).is_ok() {
            self.watched.insert(p.root.clone());
            if p.has_git_folder() {
                gitstate::watching(&p.root);
            }
            p.handle.watched_at.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
            // An index whose walk began before the watch may have missed edits made in
            // between: catch up with an incremental build (one not begun yet will see them).
            // A folder that is back where it was is built too.
            if p.handle.loaded().is_some() || matches!(p.handle.status(), "indexing" | "error") {
                todo.src.entry(p.id.clone()).or_insert((now, now, 1));
            }
        } else if self.cant_watch.insert(p.root.clone()) {
            tracing::warn!("can't watch {}: edits there are picked up only when it's reindexed", p.root.display());
        }
    }

    fn watch_worktrees(&mut self, p: &Proj, fresh: &[Wt]) {
        // The ones worked in last come first, in case they don't all fit.
        let mut unwatched: Vec<&Wt> = fresh
            .iter()
            .filter(|w| {
                !w.main && !self.watched.contains(&w.path) && !self.cant_watch.contains(&w.path) && w.path.is_dir()
            })
            .collect();
        unwatched.sort_by_cached_key(|w| {
            let index = w.admin.as_ref().map(|a| p.root.join(".git/worktrees").join(a).join("index"));
            std::cmp::Reverse(index.and_then(|i| i.metadata().ok()).and_then(|m| m.modified().ok()))
        });
        let mut left_out = 0;
        for w in unwatched {
            match self.trees.watch(&w.path, &|rel| p.keep(&w.path, rel)) {
                Ok(()) => {
                    self.watched.insert(w.path.clone());
                    // Its index and HEAD are in the project's git folder.
                    if w.admin.is_some() && p.has_git_folder() && self.watched.contains(&p.root) {
                        gitstate::watching(&w.path);
                    }
                }
                Err(e) if Trees::is_full(&e) => {
                    self.cant_watch.insert(w.path.clone());
                    left_out += 1;
                }
                Err(_) => {}
            }
        }
        if left_out > 0 {
            tracing::warn!(
                "{}: {left_out} worktrees aren't watched for edits: together they need more than half of this \
                 machine's file watches (raise fs.inotify.max_user_watches to watch them too)",
                p.id
            );
        }
    }
}

/// How long the writes to a checkout must stay quiet before it's reindexed.
fn src_quiet(events: u32) -> Duration {
    if events <= SAVE_EVENTS { SAVE_QUIET } else { QUIET }
}

/// For callers that only hold a worktree list (tests, MCP): the active ones.
pub fn active(wts: &[Worktree]) -> usize {
    wts.iter().filter(|w| w.active).count()
}
