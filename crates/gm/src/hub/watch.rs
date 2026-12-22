//! The hub's daemon: watches every project and its worktrees (FSEvents on macOS, inotify on
//! Linux) and keeps what the GUI and agents read up to date, so no request has to rescan.
//!
//! - A change in a project's checkout (not ignored: no node_modules, build output, gitignored
//!   files) reindexes it once the writes go quiet: 0.15 s after a save (a few events), 0.8 s
//!   after a burst such as a checkout or a formatter run, and 5 s at most during a long one.
//!   Reindexing rebuilds the code index incrementally and, with it, the derived results (rules,
//!   checks, design system, services map), then announces them on the event stream.
//! - A change in a worktree, or in git state (HEAD, index, refs), refreshes that worktree's status.
//! - The worktree list is re-read every 30 s and whenever git's worktree folder changes.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::EventKind;

use super::projects::Project;
use super::state::SharedHub;
use super::watch_tree::{Trees, keep_git};
use super::worktrees::{self, ACTIVE_MS, Worktree};
use crate::sysdetect::now_ms;

const QUIET: Duration = Duration::from_millis(800);
/// A save writes a file and maybe a backup or a rename: up to this many events.
const SAVE_EVENTS: u32 = 3;
const SAVE_QUIET: Duration = Duration::from_millis(150);
const MAX_WAIT: Duration = Duration::from_secs(5);
const WT_QUIET: Duration = Duration::from_millis(1500);
const RELIST: Duration = Duration::from_secs(30);
const DIAG_QUIET: Duration = Duration::from_millis(400);

fn skip_component(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | "target"
            | "dist"
            | "build"
            | ".next"
            | ".venv"
            | "venv"
            | "__pycache__"
            | "coverage"
            | ".turbo"
            | ".cache"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | "storybook-static"
            | ".DS_Store"
            | ".idea"
            | ".gradle"
            | ".dart_tool"
            | "bin"
            | "obj"
    )
}

use worktrees::Listed as Wt;

/// The project's .gitignore files: the root one (plus .git/info/exclude) and nested ones, each
/// matching paths below its own folder.
struct Ignores {
    root: Gitignore,
    nested: Vec<(PathBuf, Gitignore)>,
}

impl Ignores {
    /// Whether changes in this folder of a checkout matter (see [`classify`]).
    fn keep(&self, rel: &Path) -> bool {
        if rel.starts_with(".git") {
            return keep_git(rel);
        }
        let skipped = rel.file_name().and_then(|n| n.to_str()).is_some_and(skip_component);
        !skipped && !self.ignored(rel)
    }

    /// `rel`: relative to the project root (or to a worktree, which has the same layout).
    fn ignored(&self, rel: &Path) -> bool {
        // The changed path may be a folder, or already gone: try it both as a file and as a
        // folder, so `test-results/` rules match the folder's own create/delete events.
        let hit = |gi: &Gitignore, p: &Path| {
            gi.matched_path_or_any_parents(p, false).is_ignore() || gi.matched(p, true).is_ignore()
        };
        hit(&self.root, rel)
            || self
                .nested
                .iter()
                .any(|(dir, gi)| rel.strip_prefix(dir).is_ok_and(|sub| !sub.as_os_str().is_empty() && hit(gi, sub)))
    }
}

struct Proj {
    id: String,
    handle: Arc<Project>,
    root: PathBuf,
    ignore: Ignores,
    base: Option<String>,
    wts: Vec<Wt>,
    listed_at: Instant,
}

fn gitignore(root: &Path) -> Ignores {
    let mut b = GitignoreBuilder::new(root);
    b.add(root.join(".gitignore"));
    b.add(root.join(".git/info/exclude"));
    let root_gi = b.build().unwrap_or_else(|_| Gitignore::empty());
    // Nested .gitignore files (the walk itself skips ignored folders, so this stays quick).
    let mut nested = Vec::new();
    for e in ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|e| !e.file_name().to_str().is_some_and(|n| n == ".git" || skip_component(n)))
        .build()
        .flatten()
    {
        if e.file_name() == ".gitignore" && e.depth() > 1 {
            let dir = e.path().parent().unwrap_or(root);
            let (gi, _) = Gitignore::new(e.path());
            nested.push((dir.strip_prefix(root).unwrap_or(dir).to_path_buf(), gi));
        }
    }
    Ignores { root: root_gi, nested }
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
    crate::diagnostics::SEPARATE_CARGO_TARGET.store(true, std::sync::atomic::Ordering::Relaxed);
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

/// Inspects worktrees in the background, one refresh per project at a time.
struct WtRefresher {
    hub: SharedHub,
    rt: tokio::runtime::Handle,
    /// Projects with a refresh running.
    busy: Arc<Mutex<HashSet<String>>>,
}

impl WtRefresher {
    /// Starts a refresh of `project`, unless one is running. Returns whether it started.
    fn claim(&self, project: &str) -> bool {
        self.busy.lock().unwrap().insert(project.to_string())
    }

    fn release(&self, project: &str) {
        self.busy.lock().unwrap().remove(project);
    }

    /// Inspect `targets` (worktrees of `project`, claimed first), store the results and announce them.
    /// `activity`: each worktree's last watcher write.
    fn refresh(
        &self,
        project: &str,
        root: &Path,
        base: Option<String>,
        targets: Vec<Wt>,
        activity: HashMap<PathBuf, u64>,
    ) {
        let (hub, rt, busy) = (self.hub.clone(), self.rt.clone(), self.busy.clone());
        let root = root.to_path_buf();
        let project = project.to_string();
        std::thread::spawn(move || {
            let jobs = Mutex::new(targets.into_iter());
            let results = Mutex::new(Vec::new());
            // At most 3 git processes at once: a large monorepo has dozens of worktrees.
            std::thread::scope(|sc| {
                for _ in 0..3 {
                    sc.spawn(|| {
                        loop {
                            let Some(t) = jobs.lock().unwrap().next() else { break };
                            let w = worktrees::inspect(&t, base.as_deref(), activity.get(&t.path).copied());
                            results.lock().unwrap().push(w);
                        }
                    });
                }
            });
            let mut fresh = results.into_inner().unwrap();
            let branches = fresh.iter().filter(|w| !w.main).filter_map(|w| w.branch.clone()).collect();
            worktrees::link_prs(&mut fresh, &pulls(&hub, &rt, &project, &root, branches));
            for w in &fresh {
                hub.upsert_worktree(&project, w.clone());
            }
            busy.lock().unwrap().remove(&project);
        });
    }
}

fn run(hub: SharedHub, rt: tokio::runtime::Handle) {
    super::diag::share_through_team_cache(&hub, rt.clone());
    super::diag::reap_leftovers();
    let (tx, rx) = channel::<notify::Event>();
    let watcher = match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(e) = res {
            let _ = tx.send(e);
        }
    }) {
        Ok(w) => w,
        Err(e) => {
            tracing::warn!("file watching unavailable: {e}; projects reindex only on request");
            return;
        }
    };
    let mut watcher = Trees::new(watcher);
    let mut watched: HashSet<PathBuf> = HashSet::new();
    let mut cant_watch: HashSet<PathBuf> = HashSet::new();
    let mut projects: HashMap<String, Proj> = HashMap::new();
    // project → (first event, last event, events)
    let mut pending_src: HashMap<String, (Instant, Instant, u32)> = HashMap::new();
    let mut pending_wt: HashMap<(String, PathBuf), (Instant, Instant)> = HashMap::new();
    let mut relist: HashSet<String> = HashSet::new();
    // Worktrees with file edits, for diagnostics: (last edit), on their own short debounce so a
    // slow worktree refresh never delays a type check.
    let mut pending_diag: HashMap<(String, PathBuf), Instant> = HashMap::new();
    let mut activity: HashMap<PathBuf, u64> = HashMap::new();
    let reindexing: Arc<Mutex<HashSet<String>>> = Default::default();
    let refresher = WtRefresher { hub: hub.clone(), rt: rt.clone(), busy: Default::default() };
    let mut last_sync = Instant::now() - Duration::from_secs(3600);
    let mut last_active_sweep = Instant::now();

    loop {
        // ---- keep the watched set in step with the hub's projects ----
        if last_sync.elapsed() >= Duration::from_secs(3) {
            last_sync = Instant::now();
            let live: Vec<Arc<Project>> = hub.projects();
            let ids: HashSet<String> = live.iter().map(|p| p.id.clone()).collect();
            projects.retain(|id, p| {
                let keep = ids.contains(id);
                if !keep {
                    for w in &p.wts {
                        if watched.remove(&w.path) {
                            watcher.unwatch(&w.path);
                        }
                    }
                }
                keep
            });
            for p in live {
                if projects.contains_key(&p.id) {
                    continue;
                }
                let root = p.path.canonicalize().unwrap_or_else(|_| p.path.clone());
                projects.insert(
                    p.id.clone(),
                    Proj {
                        id: p.id.clone(),
                        handle: p.clone(),
                        ignore: gitignore(&root),
                        base: worktrees::default_branch(&root),
                        root,
                        wts: Vec::new(),
                        listed_at: Instant::now() - RELIST,
                    },
                );
                relist.insert(p.id.clone());
            }
        }
        for p in projects.values_mut() {
            if p.listed_at.elapsed() >= RELIST {
                relist.insert(p.id.clone());
            }
        }
        // ---- (re)list worktrees: watch new ones, drop removed ones, inspect what changed ----
        for id in std::mem::take(&mut relist) {
            let Some(p) = projects.get_mut(&id) else { continue };
            p.listed_at = Instant::now();
            let fresh = read_wts(&p.root);
            let old: HashMap<PathBuf, (String, Option<String>)> =
                p.wts.iter().map(|w| (w.path.clone(), (w.head.clone(), w.branch.clone()))).collect();
            let new_paths: HashSet<PathBuf> = fresh.iter().map(|w| w.path.clone()).collect();
            for w in &p.wts {
                if !new_paths.contains(&w.path) && watched.remove(&w.path) {
                    watcher.unwatch(&w.path);
                    crate::untracked::unwatched(&w.path);
                    cant_watch.clear(); // there may be room for another now
                }
            }
            if p.wts.iter().any(|w| !new_paths.contains(&w.path)) {
                hub.retain_worktrees(&id, &new_paths);
            }
            if !watched.contains(&p.root) {
                if watcher.watch(&p.root, &|rel| p.ignore.keep(rel)).is_ok() {
                    watched.insert(p.root.clone());
                    crate::untracked::watching(&p.root);
                    p.handle.watched_at.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
                    // An index whose walk began before the watch may have missed edits made in
                    // between: catch up with an incremental build (one not begun yet will see them).
                    if p.handle.index().is_some() || p.handle.status() == "indexing" {
                        let now = Instant::now();
                        pending_src.entry(id.clone()).or_insert((now, now, 1));
                    }
                } else if cant_watch.insert(p.root.clone()) {
                    tracing::warn!(
                        "can't watch {}: edits there are picked up only when it's reindexed",
                        p.root.display()
                    );
                }
            }
            let mut targets = Vec::new();
            // The ones worked in last come first, in case they don't all fit.
            let mut unwatched: Vec<&Wt> = fresh
                .iter()
                .filter(|w| !w.main && !watched.contains(&w.path) && !cant_watch.contains(&w.path) && w.path.is_dir())
                .collect();
            unwatched.sort_by_cached_key(|w| {
                let index = w.admin.as_ref().map(|a| p.root.join(".git/worktrees").join(a).join("index"));
                std::cmp::Reverse(index.and_then(|i| i.metadata().ok()).and_then(|m| m.modified().ok()))
            });
            let mut left_out = 0;
            for w in unwatched {
                match watcher.watch(&w.path, &|rel| p.ignore.keep(rel)) {
                    Ok(()) => {
                        watched.insert(w.path.clone());
                        crate::untracked::watching(&w.path);
                    }
                    Err(e) if Trees::is_full(&e) => {
                        cant_watch.insert(w.path.clone());
                        left_out += 1;
                    }
                    Err(_) => {}
                }
            }
            if left_out > 0 {
                tracing::warn!(
                    "{id}: {left_out} worktrees aren't watched for edits: together they need more than half of this \
                     machine's file watches (raise fs.inotify.max_user_watches to watch them too)"
                );
            }
            for w in &fresh {
                let changed = old.get(&w.path).is_none_or(|(h, b)| *h != w.head || *b != w.branch);
                if changed || !hub.has_worktree(&id, &w.path) {
                    targets.push(w.clone());
                }
            }
            p.wts = fresh;
            if !targets.is_empty() && refresher.claim(&id) {
                refresher.refresh(&id, &p.root, p.base.clone(), targets, activity.clone());
            } else {
                // Nothing changed on disk; PRs may have on GitHub (merged, checks finished).
                let (h, rt, id, root) = (hub.clone(), rt.clone(), id.clone(), p.root.clone());
                let branches: Vec<String> = p.wts.iter().filter(|w| !w.main).filter_map(|w| w.branch.clone()).collect();
                std::thread::spawn(move || {
                    let known = pulls(&h, &rt, &id, &root, branches);
                    h.relink_prs(&id, &known);
                });
            }
        }

        // ---- events ----
        // Wake at the next reindex that falls due, so a save isn't held for a whole tick.
        let next_src = pending_src.values().map(|&(first, last, n)| (last + src_quiet(n)).min(first + MAX_WAIT)).min();
        let deadline = next_src.map_or(Instant::now() + Duration::from_millis(250), |d| {
            d.min(Instant::now() + Duration::from_millis(250))
        });
        let mut lsp_changed: HashSet<PathBuf> = HashSet::new();
        // Files found in folders that just appeared, as the events nobody sent.
        let mut found: Vec<notify::Event> = Vec::new();
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let ev = match found.pop().map_or_else(|| rx.recv_timeout(left), Ok) {
                Ok(e) => e,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if matches!(ev.kind, EventKind::Access(_)) {
                continue;
            }
            for p in projects.values() {
                let linked = p.wts.iter().filter(|w| !w.main).map(|w| &w.path);
                for root in linked.chain([&p.root]) {
                    let files = watcher.follow(&ev, root, &|rel| p.ignore.keep(rel));
                    let created = EventKind::Create(notify::event::CreateKind::File);
                    found.extend(files.into_iter().map(|f| notify::Event::new(created).add_path(f)));
                }
            }
            untracked_change(&ev, &projects);
            let now = Instant::now();
            for path in &ev.paths {
                classify(path, &projects, now, &mut pending_src, &mut pending_wt, &mut relist, &mut activity);
                // Source and config files only: checkers write their own state (tsbuildinfo, caches).
                let source = crate::diagnostics::file_lang(&path.to_string_lossy()).is_some()
                    || path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                        matches!(e, "json" | "jsonc" | "toml" | "yaml" | "yml" | "cfg" | "ini" | "csproj" | "props")
                    });
                if source && !path.components().any(|c| c.as_os_str() == ".git") {
                    if crate::index::Lang::from_path(path).is_some() {
                        lsp_changed.insert(path.clone());
                    }
                    for (k, (_, last)) in pending_wt.iter() {
                        if *last == now && !k.1.as_os_str().is_empty() && path.starts_with(&k.1) {
                            pending_diag.insert(k.clone(), now);
                        }
                    }
                }
            }
        }

        if !lsp_changed.is_empty() && hub.lsp.running() {
            let (h, paths) = (hub.clone(), lsp_changed.into_iter().collect::<Vec<_>>());
            std::thread::spawn(move || super::lsp::files_changed(&h, &paths));
        }

        // ---- due work ----
        let now = Instant::now();
        let due_diag: Vec<(String, PathBuf)> =
            pending_diag.iter().filter(|(_, last)| now - **last >= DIAG_QUIET).map(|(k, _)| k.clone()).collect();
        for k in due_diag {
            pending_diag.remove(&k);
            if let Some(p) = projects.get(&k.0)
                && super::diag::auto_enabled(&p.root)
            {
                super::diag::changed(&hub, &k.0, &k.1);
            }
        }
        let due: Vec<String> = pending_src
            .iter()
            .filter(|(_, (first, last, n))| now - *last >= src_quiet(*n) || now - *first >= MAX_WAIT)
            .map(|(id, _)| id.clone())
            .collect();
        for id in due {
            if !reindexing.lock().unwrap().insert(id.clone()) {
                continue; // one at a time per project; the pending mark stays for the next round
            }
            pending_src.remove(&id);
            let Ok(p) = hub.project(Some(&id)) else {
                reindexing.lock().unwrap().remove(&id);
                continue;
            };
            let (h, busy) = (hub.clone(), reindexing.clone());
            std::thread::spawn(move || {
                let t = Instant::now();
                if h.reindex_project(&p).is_ok() {
                    tracing::info!("files changed in {}: reindexed in {} ms", p.id, t.elapsed().as_millis());
                }
                busy.lock().unwrap().remove(&p.id);
            });
        }
        let due_wt: Vec<(String, PathBuf)> = pending_wt
            .iter()
            .filter(|(_, (first, last))| now - *last >= WT_QUIET || now - *first >= MAX_WAIT)
            .map(|(k, _)| k.clone())
            .collect();
        let mut per_project: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for k in due_wt {
            per_project.entry(k.0.clone()).or_default().push(k.1);
        }
        for (id, paths) in per_project {
            if !refresher.claim(&id) {
                continue;
            }
            for path in &paths {
                pending_wt.remove(&(id.clone(), path.clone()));
            }
            let Some(p) = projects.get(&id) else {
                refresher.release(&id);
                continue;
            };
            let want: HashSet<&PathBuf> = paths.iter().collect();
            let all = paths.iter().any(|x| x.as_os_str().is_empty());
            // HEAD/branch may have moved: read them fresh for the targets.
            let fresh = read_wts(&p.root);
            let targets: Vec<_> = fresh.iter().filter(|w| all || want.contains(&w.path)).cloned().collect();
            refresher.refresh(&id, &p.root, p.base.clone(), targets, activity.clone());
        }

        // ---- worktrees going quiet: active → idle without running git ----
        if last_active_sweep.elapsed() >= Duration::from_secs(15) {
            last_active_sweep = Instant::now();
            hub.sweep_active(ACTIVE_MS);
        }
    }
}

/// Tell the kept lists of untracked files what an event may have changed (see
/// [`crate::untracked`]): a file created, removed or renamed that git doesn't ignore, a
/// `.gitignore` written, or git's index or excludes written.
fn untracked_change(ev: &notify::Event, projects: &HashMap<String, Proj>) {
    use notify::event::ModifyKind;
    if ev.need_rescan() {
        crate::untracked::touched_all();
        return;
    }
    let content_only = matches!(ev.kind, EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_)));
    for path in &ev.paths {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if path.components().any(|c| c.as_os_str() == ".git") {
            // A file added to or removed from git's index (any worktree's), or new excludes.
            if name == "index" || name == "exclude" {
                crate::untracked::touched_all();
            }
            continue;
        }
        if content_only && name != ".gitignore" {
            continue;
        }
        let ignored = projects.values().any(|p| {
            let rel = p
                .wts
                .iter()
                .filter(|w| !w.main)
                .find_map(|w| path.strip_prefix(&w.path).ok())
                .or_else(|| path.strip_prefix(&p.root).ok());
            rel.is_some_and(|r| !r.as_os_str().is_empty() && name != ".gitignore" && p.ignore.ignored(r))
        });
        if !ignored {
            crate::untracked::touched(path);
        }
    }
}

/// How long the writes to a checkout must stay quiet before it's reindexed.
fn src_quiet(events: u32) -> Duration {
    if events <= SAVE_EVENTS { SAVE_QUIET } else { QUIET }
}

/// Route one changed path to the work it causes.
fn classify(
    path: &Path,
    projects: &HashMap<String, Proj>,
    now: Instant,
    pending_src: &mut HashMap<String, (Instant, Instant, u32)>,
    pending_wt: &mut HashMap<(String, PathBuf), (Instant, Instant)>,
    relist: &mut HashSet<String>,
    activity: &mut HashMap<PathBuf, u64>,
) {
    let mark = |m: &mut HashMap<(String, PathBuf), (Instant, Instant)>, id: &str, wt: PathBuf| {
        m.entry((id.to_string(), wt)).and_modify(|e| e.1 = now).or_insert((now, now));
    };
    for p in projects.values() {
        // Linked worktrees first: they may live inside the project folder (.claude/worktrees).
        if let Some(w) = p.wts.iter().filter(|w| !w.main).find(|w| path.starts_with(&w.path)) {
            let rel = path.strip_prefix(&w.path).unwrap_or(path);
            let first =
                rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
            if first == ".git" || rel.components().any(|c| skip_component(&c.as_os_str().to_string_lossy())) {
                return;
            }
            if p.ignore.ignored(rel) {
                return;
            }
            if !pending_wt.contains_key(&(p.id.clone(), w.path.clone())) {
                tracing::debug!("{}: worktree write {}", p.id, path.display());
            }
            activity.insert(w.path.clone(), now_ms());
            mark(pending_wt, &p.id, w.path.clone());
            return;
        }
        let Ok(rel) = path.strip_prefix(&p.root) else { continue };
        let mut comps = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned());
        let first = comps.next().unwrap_or_default();
        if first == ".git" {
            let rest: Vec<String> = comps.collect();
            let r0 = rest.first().map(String::as_str).unwrap_or("");
            match r0 {
                "HEAD" | "index" | "MERGE_HEAD" | "REBASE_HEAD" => {
                    if let Some(m) = p.wts.iter().find(|w| w.main) {
                        mark(pending_wt, &p.id, m.path.clone());
                    }
                }
                "worktrees" => {
                    // .git/worktrees/<name>/{HEAD,index}: that worktree; the folder itself: the list.
                    match rest.get(1).and_then(|n| p.wts.iter().find(|w| w.admin.as_deref() == Some(n.as_str()))) {
                        Some(w) if rest.len() > 2 => mark(pending_wt, &p.id, w.path.clone()),
                        _ => {
                            relist.insert(p.id.clone());
                        }
                    }
                }
                "refs" => {
                    // refs/heads/<branch>: the worktree on it; remote refs move everyone's behind count.
                    let branch = rest.get(1..).map(|r| r.join("/")).unwrap_or_default();
                    if let Some(b) = branch.strip_prefix("heads/") {
                        if let Some(w) = p.wts.iter().find(|w| w.branch.as_deref() == Some(b)) {
                            mark(pending_wt, &p.id, w.path.clone());
                        }
                    } else if branch.starts_with("remotes/") {
                        mark(pending_wt, &p.id, PathBuf::new()); // all
                    }
                }
                "packed-refs" | "FETCH_HEAD" => mark(pending_wt, &p.id, PathBuf::new()),
                _ => {}
            }
            return;
        }
        if first.is_empty()
            || std::iter::once(first.as_str())
                .chain(rel.components().skip(1).map(|c| c.as_os_str().to_str().unwrap_or("")))
                .any(skip_component)
        {
            return;
        }
        if p.ignore.ignored(rel) {
            return;
        }
        if crate::index::Lang::from_path(rel).is_some() {
            let r = rel.to_string_lossy().replace('\\', "/");
            // FSEvents reports a save again after it was indexed: nothing to do for a code file
            // the index already has as it is on disk.
            if p.handle.index().is_some_and(|i| i.disk_differs(&r) == Some(false)) {
                return;
            }
            p.handle.note_changed(r);
        }
        pending_src
            .entry(p.id.clone())
            .and_modify(|e| {
                e.1 = now;
                e.2 += 1;
            })
            .or_insert_with(|| {
                tracing::debug!("{}: {} changed", p.id, rel.display());
                (now, now, 1)
            });
        if let Some(m) = p.wts.iter().find(|w| w.main) {
            activity.insert(m.path.clone(), now_ms());
            mark(pending_wt, &p.id, m.path.clone());
        }
        return;
    }
}

/// For callers that only hold a worktree list (tests, MCP): the active ones.
pub fn active(wts: &[Worktree]) -> usize {
    wts.iter().filter(|w| w.active).count()
}
