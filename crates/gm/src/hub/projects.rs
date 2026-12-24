//! Projects: the repositories a hub serves. Each has its own code index.
//!
//! The list is persisted to `<gittem dir>/hub-projects.json`. Removing a project only forgets it;
//! files on disk are never touched.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde::{Deserialize, Serialize};

use super::state::Hub;
use crate::index::{CodeIndex, Summary};
use crate::sysdetect::{now_ms, slug};

pub struct Project {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub added_at: u64,
    index: RwLock<Held>,
    /// When something last asked for the index (ms).
    used_at: AtomicU64,
    status: Mutex<(&'static str, Option<String>)>,
    /// When it was first seen to be in error (ms); 0 while it isn't.
    error_at: AtomicU64,
    /// One build at a time, so a later build starts from an earlier one's result and an older
    /// build can't replace a newer one.
    build: Mutex<()>,
    building: AtomicBool,
    /// Code files the watcher saw change after the last build began: path → when (ms).
    pending: Mutex<BTreeMap<String, u64>>,
    /// When the watcher began watching the checkout (ms); 0 while it isn't.
    pub watched_at: AtomicU64,
}

/// A project's index.
enum Held {
    /// Not built yet.
    None,
    Here(Arc<CodeIndex>),
    /// Dropped to save memory (`hub/memory.rs`), and built again when it is asked for.
    Asleep(Box<Summary>),
}

/// Pending files tracked by name; past this, only that there are more.
const PENDING_MAX: usize = 5000;

impl Project {
    fn new(id: String, name: String, path: PathBuf, added_at: u64) -> Arc<Project> {
        Arc::new(Project {
            id,
            name,
            path,
            added_at,
            index: RwLock::new(Held::None),
            used_at: AtomicU64::new(now_ms()),
            status: Mutex::new(("pending", None)),
            error_at: AtomicU64::new(0),
            build: Mutex::new(()),
            building: AtomicBool::new(false),
            pending: Mutex::new(BTreeMap::new()),
            watched_at: AtomicU64::new(0),
        })
    }
    /// The index, to answer something. One that was dropped to save memory is built again first,
    /// from the parse cache: that takes a moment, and the answer is complete.
    pub fn index(&self) -> Option<Arc<CodeIndex>> {
        self.used_at.store(now_ms(), Ordering::Relaxed);
        if !self.asleep() {
            return self.loaded();
        }
        // On a thread that serves requests, the others go on elsewhere.
        match tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()) {
            Ok(tokio::runtime::RuntimeFlavor::MultiThread) => tokio::task::block_in_place(|| self.wake()),
            _ => self.wake(),
        }
    }

    /// The index if it is in memory, for work that doesn't need one now: this isn't a use of it.
    pub fn loaded(&self) -> Option<Arc<CodeIndex>> {
        match &*self.index.read().unwrap() {
            Held::Here(i) => Some(i.clone()),
            _ => None,
        }
    }

    pub fn asleep(&self) -> bool {
        matches!(&*self.index.read().unwrap(), Held::Asleep(_))
    }

    /// Whether there is an index, in memory or not.
    pub fn indexed(&self) -> bool {
        !matches!(&*self.index.read().unwrap(), Held::None)
    }

    pub fn summary(&self) -> Option<Summary> {
        match &*self.index.read().unwrap() {
            Held::None => None,
            Held::Here(i) => Some(i.summary()),
            Held::Asleep(s) => Some((**s).clone()),
        }
    }

    /// How long ago something asked for the index (ms).
    pub fn unused_ms(&self) -> u64 {
        now_ms().saturating_sub(self.used_at.load(Ordering::Relaxed))
    }

    /// Drops the index from memory until it is asked for, unless it is being built or was used in
    /// the last `unused` ms. Whether it did.
    pub fn sleep(&self, unused: u64) -> bool {
        let Ok(_one) = self.build.try_lock() else { return false };
        let mut held = self.index.write().unwrap();
        let Held::Here(i) = &*held else { return false };
        if self.unused_ms() < unused {
            return false;
        }
        *held = Held::Asleep(Box::new(i.summary()));
        true
    }

    fn wake(&self) -> Option<Arc<CodeIndex>> {
        let _one = self.build.lock().unwrap_or_else(|e| e.into_inner());
        // Another question woke it meanwhile.
        if !self.asleep() {
            return self.loaded();
        }
        // An edit from now on needs an index after this one (`due_reindex`).
        self.building.store(true, Ordering::Relaxed);
        let built = CodeIndex::build(&self.path);
        self.building.store(false, Ordering::Relaxed);
        match built {
            Ok(i) => {
                tracing::info!("{}: index loaded again in {} ms", self.id, i.duration_ms);
                Some(self.set(i))
            }
            Err(e) => {
                tracing::warn!("{}: loading the index again failed: {e}", self.id);
                None
            }
        }
    }

    fn set(&self, idx: CodeIndex) -> Arc<CodeIndex> {
        let idx = Arc::new(idx);
        // Changes seen before the walk began are in this index; later ones wait for the next.
        self.pending.lock().unwrap().retain(|_, t| *t > idx.started_at);
        *self.index.write().unwrap() = Held::Here(idx.clone());
        idx
    }
    /// pending | indexing | ready | error
    pub fn status(&self) -> &'static str {
        self.status.lock().unwrap().0
    }
    fn set_status(&self, status: &'static str, error: Option<String>) {
        match status {
            "error" => {
                let _ = self.error_at.compare_exchange(0, now_ms(), Ordering::Relaxed, Ordering::Relaxed);
            }
            "ready" => self.error_at.store(0, Ordering::Relaxed),
            _ => {}
        }
        *self.status.lock().unwrap() = (status, error);
    }
    /// Its folder was moved or deleted (or its drive isn't there).
    pub fn gone(&self) -> bool {
        !self.path.is_dir()
    }
    /// The watcher saw a code file change.
    pub fn note_changed(&self, rel: String) {
        let mut p = self.pending.lock().unwrap();
        if p.len() < PENDING_MAX {
            p.entry(rel).or_insert_with(now_ms);
        }
    }
    /// Code files changed since the last build began (all of them up to `PENDING_MAX`), oldest
    /// change first.
    pub fn pending(&self) -> Vec<(String, u64)> {
        let mut v: Vec<(String, u64)> = self.pending.lock().unwrap().iter().map(|(p, t)| (p.clone(), *t)).collect();
        v.sort_by_key(|x| x.1);
        v
    }
    pub fn building(&self) -> bool {
        self.building.load(Ordering::Relaxed)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectView {
    pub id: String,
    pub name: String,
    pub path: String,
    pub added_at: u64,
    pub default: bool,
    /// pending | indexing | ready | error
    pub status: String,
    pub error: Option<String>,
    /// When it was first seen to be in error (ms).
    pub error_at: Option<u64>,
    /// The error is that its folder isn't there.
    pub gone: bool,
    pub summary: Option<Summary>,
    /// Its index was dropped to save memory, and is loaded when it is asked for.
    pub asleep: bool,
}

#[derive(Serialize, Deserialize, Default)]
struct Stored {
    projects: Vec<StoredProject>,
}

#[derive(Serialize, Deserialize, Clone)]
struct StoredProject {
    id: String,
    name: String,
    path: PathBuf,
    added_at: u64,
}

/// Why a project lookup or add failed, mapped to an HTTP status by the API.
#[derive(Debug)]
pub enum ProjectError {
    NotFound(String),
    NoProjects,
    /// The hub has it, but its folder was moved or deleted: (name, folder).
    Gone(String, PathBuf),
    Invalid(String),
    Exists(String),
}

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProjectError::NotFound(id) => write!(f, "no project `{id}`"),
            ProjectError::NoProjects => write!(f, "no projects yet: add one, or start the hub with --repo"),
            ProjectError::Gone(name, path) => write!(
                f,
                "the folder of project `{name}` is gone: {} (if it was moved, run `gm up` in the new place)",
                path.display()
            ),
            ProjectError::Invalid(m) | ProjectError::Exists(m) => f.write_str(m),
        }
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).and_then(|h| h.canonicalize().ok())
}

/// Validate a folder the user wants to add: absolute, existing directory, not `/` or `$HOME` itself.
pub fn validate_path(raw: &str) -> Result<PathBuf, ProjectError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(ProjectError::Invalid("enter the folder's path".into()));
    }
    let expanded = match raw.strip_prefix("~/") {
        Some(rest) => match std::env::var_os("HOME") {
            Some(h) => PathBuf::from(h).join(rest),
            None => PathBuf::from(raw),
        },
        None => PathBuf::from(raw),
    };
    if !expanded.is_absolute() {
        return Err(ProjectError::Invalid("use an absolute path, like /Users/you/code/app".into()));
    }
    let meta = std::fs::metadata(&expanded)
        .map_err(|_| ProjectError::Invalid(format!("{} does not exist on the hub's machine", expanded.display())))?;
    if !meta.is_dir() {
        return Err(ProjectError::Invalid(format!("{} is a file, not a folder", expanded.display())));
    }
    let canon = expanded
        .canonicalize()
        .map_err(|e| ProjectError::Invalid(format!("cannot open {}: {e}", expanded.display())))?;
    if canon.parent().is_none() {
        return Err(ProjectError::Invalid("the filesystem root can't be a project".into()));
    }
    if home().as_deref() == Some(canon.as_path()) {
        return Err(ProjectError::Invalid("your home folder can't be a project; pick a repository inside it".into()));
    }
    Ok(canon)
}

impl Hub {
    pub(super) fn projects_file(&self) -> Option<&Path> {
        self.projects_file.as_deref()
    }

    fn read_stored(&self) -> Stored {
        self.projects_file()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Read-modify-write, so hubs sharing a gittem dir don't drop each other's projects.
    fn persist(&self, f: impl FnOnce(&mut Stored)) {
        let Some(path) = self.projects_file() else { return };
        let mut stored = self.read_stored();
        f(&mut stored);
        let write = || -> std::io::Result<()> {
            if let Some(d) = path.parent() {
                std::fs::create_dir_all(d)?;
            }
            let tmp = path.with_extension(format!("json.{}", std::process::id()));
            std::fs::write(&tmp, serde_json::to_vec_pretty(&stored)?)?;
            std::fs::rename(&tmp, path)
        };
        if let Err(e) = write() {
            tracing::warn!("cannot save {}: {e}", path.display());
        }
    }

    /// Load persisted projects (paths that no longer exist are kept and show an error when indexed).
    pub fn load_projects(&self) {
        let stored = self.read_stored();
        let mut list = self.projects.write().unwrap();
        for p in stored.projects {
            if list.iter().any(|x| x.id == p.id || x.path == p.path) {
                continue;
            }
            list.push(Project::new(p.id, p.name, p.path, p.added_at));
        }
    }

    pub fn projects(&self) -> Vec<Arc<Project>> {
        self.projects.read().unwrap().clone()
    }

    pub fn default_project_id(&self) -> Option<String> {
        let list = self.projects.read().unwrap();
        let d = self.default_project.read().unwrap();
        d.as_ref()
            .filter(|id| list.iter().any(|p| &p.id == *id))
            .cloned()
            .or_else(|| list.first().map(|p| p.id.clone()))
    }

    /// The project with `id`, or the default project when `id` is None or empty. One whose folder
    /// is gone is an error: what is left of it in memory would pass for the state of the project.
    pub fn project(&self, id: Option<&str>) -> Result<Arc<Project>, ProjectError> {
        let p = self.listed_project(id)?;
        if p.gone() {
            self.note_gone(&p);
            return Err(ProjectError::Gone(p.name.clone(), p.path.clone()));
        }
        Ok(p)
    }

    /// Tell the GUI once: nothing may say so otherwise, as when the project's index is asleep.
    fn note_gone(&self, p: &Project) {
        let why = ("error", Some("folder not found".to_string()));
        if *p.status.lock().unwrap() != why {
            p.set_status(why.0, why.1);
            self.emit("project", &self.project_view(p));
        }
    }

    /// Like [`Hub::project`], also when its folder is gone.
    pub fn listed_project(&self, id: Option<&str>) -> Result<Arc<Project>, ProjectError> {
        let id = match id.filter(|s| !s.is_empty()) {
            Some(i) => i.to_string(),
            None => self.default_project_id().ok_or(ProjectError::NoProjects)?,
        };
        self.projects.read().unwrap().iter().find(|p| p.id == id).cloned().ok_or(ProjectError::NotFound(id))
    }

    pub fn project_view(&self, p: &Project) -> ProjectView {
        let (status, error) = p.status.lock().unwrap().clone();
        ProjectView {
            id: p.id.clone(),
            name: p.name.clone(),
            path: p.path.display().to_string(),
            added_at: p.added_at,
            default: self.default_project_id().as_deref() == Some(&p.id),
            status: status.into(),
            error,
            error_at: Some(p.error_at.load(Ordering::Relaxed)).filter(|at| status == "error" && *at > 0),
            gone: status == "error" && p.gone(),
            summary: p.summary(),
            asleep: p.asleep(),
        }
    }

    pub fn project_views(&self) -> Vec<ProjectView> {
        self.projects().iter().map(|p| self.project_view(p)).collect()
    }

    /// Add a project. An already-added path is `Exists` unless `allow_existing` (used by `--repo`).
    pub fn add_project(
        &self,
        raw_path: &str,
        name: Option<String>,
        allow_existing: bool,
    ) -> Result<Arc<Project>, ProjectError> {
        let path = validate_path(raw_path)?;
        let mut list = self.projects.write().unwrap();
        if let Some(p) = list.iter().find(|p| p.path == path) {
            return if allow_existing {
                Ok(p.clone())
            } else {
                Err(ProjectError::Exists(format!("{} is already a project (`{}`)", path.display(), p.name)))
            };
        }
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| {
            path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into())
        });
        let base = match slug(&name) {
            s if s.is_empty() => "project".to_string(),
            s => s,
        };
        let mut id = base.clone();
        let mut n = 2;
        while list.iter().any(|p| p.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        let p = Project::new(id, name, path, now_ms());
        list.push(p.clone());
        drop(list);
        let sp = StoredProject { id: p.id.clone(), name: p.name.clone(), path: p.path.clone(), added_at: p.added_at };
        self.persist(|s| {
            s.projects.retain(|x| x.path != sp.path);
            if s.projects.iter().any(|x| x.id == sp.id) {
                return;
            }
            s.projects.push(sp);
        });
        self.emit("project", &self.project_view(&p));
        Ok(p)
    }

    pub fn set_default_project(&self, id: &str) {
        *self.default_project.write().unwrap() = Some(id.to_string());
    }

    /// Forget a project. Never touches its files.
    pub fn remove_project(&self, id: &str) -> Result<ProjectView, ProjectError> {
        let old_default = self.default_project_id();
        let mut list = self.projects.write().unwrap();
        let i = list.iter().position(|p| p.id == id).ok_or_else(|| ProjectError::NotFound(id.into()))?;
        let p = list.remove(i);
        drop(list);
        let view = self.project_view(&p);
        let path = p.path.clone();
        self.persist(|s| s.projects.retain(|x| x.path != path));
        let new_default = self.default_project_id();
        self.emit("project_removed", &serde_json::json!({ "id": id, "default": new_default }));
        if new_default != old_default
            && let Ok(d) = self.listed_project(None)
        {
            self.emit("project", &self.project_view(&d));
        }
        Ok(view)
    }

    /// Build the project's code index (blocking; call from `spawn_blocking`).
    pub fn reindex_project(&self, p: &Arc<Project>) -> anyhow::Result<Arc<CodeIndex>> {
        let _one = p.build.lock().unwrap_or_else(|e| e.into_inner());
        // Without "indexing" in between: while the folder is gone, every page is about that.
        if p.gone() {
            self.note_gone(p);
            anyhow::bail!("folder not found: {}", p.path.display());
        }
        p.building.store(true, Ordering::Relaxed);
        p.set_status("indexing", None);
        self.emit("project", &self.project_view(p));
        let built = CodeIndex::build_incremental(&p.path, p.loaded().as_deref());
        p.building.store(false, Ordering::Relaxed);
        match built {
            Ok(idx) => {
                let idx = p.set(idx);
                p.set_status("ready", None);
                self.emit("project", &self.project_view(p));
                let mut code = serde_json::to_value(idx.summary())?;
                code["project"] = serde_json::Value::String(p.id.clone());
                self.emit("code", &code);
                self.emit_checks(p);
                // Contracts and the service map take ~1.5 s on a large repo: build them now, off
                // the request path, so impact analysis and the Services page answer at once.
                let docs = self.context.docs_cache();
                let (project, warm) = (p.clone(), idx.clone());
                let memory = self.memory.clone();
                std::thread::spawn(move || {
                    warm_up(&project, &warm, &docs);
                    drop(warm);
                    memory.look();
                });
                Ok(idx)
            }
            Err(e) => {
                p.set_status("error", Some(e.to_string()));
                self.emit("project", &self.project_view(p));
                Err(e)
            }
        }
    }

    /// Re-run the project's enforced rules (whole tree) and announce the result as a `checks`
    /// event, so open GUIs refresh after a reindex. Projects without a checks file stay quiet.
    pub fn emit_checks(&self, p: &Project) {
        if !crate::checks::load_at(&p.path, None).found {
            return;
        }
        // Through the index snapshot's cache, so the Checks page reads this same result.
        let v = match p.loaded() {
            Some(idx) => idx
                .derived("checks:tree", || {
                    crate::checks::run(&p.path, crate::checks::Mode::Tree, None)
                        .ok()
                        .and_then(|r| serde_json::to_value(&r).ok())
                })
                .map(|v| (*v).clone()),
            None => crate::checks::run(&p.path, crate::checks::Mode::Tree, None)
                .ok()
                .and_then(|r| serde_json::to_value(&r).ok()),
        };
        if let Some(v) = v {
            self.emit("checks", &serde_json::json!({ "project": p.id, "mode": v["mode"], "ok": v["ok"], "summary": v["summary"], "checked_at": v["checked_at"] }));
        }
    }

    /// Index projects one after another in the background, in the given order.
    pub fn spawn_index(self: &Arc<Self>, projects: Vec<Arc<Project>>) {
        let hub = self.clone();
        tokio::task::spawn_blocking(move || {
            for p in projects {
                match hub.reindex_project(&p) {
                    Ok(idx) => {
                        let s = idx.summary();
                        tracing::info!(
                            "indexed {} ({}): {} files, {} symbols in {} ms ({} of {} parses from the parse cache)",
                            p.id,
                            s.repo,
                            s.files,
                            s.symbols,
                            s.duration_ms,
                            s.cache_hits,
                            s.reparsed
                        )
                    }
                    Err(e) => tracing::warn!("indexing {} failed: {e}", p.id),
                }
            }
        });
    }
}

/// Computes what pages and hooks read from a new index, in the order they need it. Stops when a
/// newer index takes its place: each one kept alive for this is a whole index in memory, and
/// edits in quick succession would pile them up.
fn warm_up(project: &Project, idx: &CodeIndex, docs: &super::context::DocsCache) {
    fn json<T: serde::Serialize>(r: anyhow::Result<T>) -> Option<serde_json::Value> {
        serde_json::to_value(r.ok()?).ok()
    }
    let root = &idx.root;
    let steps: [&dyn Fn(); 10] = [
        // What agents' hooks read first: the full-text index and the docs' references.
        &|| idx.warm_text(),
        &|| _ = super::context::docs_for(docs, &project.id, root, idx.indexed_at),
        &|| _ = idx.imports(),
        &|| _ = idx.topology(),
        &|| _ = idx.design(),
        &|| _ = idx.derived("rules", || json(crate::rules::scan_with(root, Some(idx)))),
        &|| _ = idx.derived("deadcode", || json(Ok(crate::deadcode::analyze(idx)))),
        &|| _ = idx.derived("comments", || json(Ok(crate::comments::analyze(idx)))),
        &|| _ = idx.derived("mcp", || json(crate::rules::scan_mcp(root))),
        &|| _ = idx.derived("checks:tree", || json(crate::checks::run(root, crate::checks::Mode::Tree, None))),
    ];
    for step in steps {
        if !project.loaded().is_some_and(|now| std::ptr::eq(&*now, idx)) {
            return;
        }
        step();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_rejects_bad_paths() {
        assert!(matches!(validate_path(""), Err(ProjectError::Invalid(_))));
        assert!(matches!(validate_path("relative/dir"), Err(ProjectError::Invalid(_))));
        assert!(matches!(validate_path("/"), Err(ProjectError::Invalid(_))));
        assert!(matches!(validate_path("/definitely/not/here/gm"), Err(ProjectError::Invalid(_))));
        if let Some(h) = std::env::var_os("HOME") {
            assert!(matches!(validate_path(&h.to_string_lossy()), Err(ProjectError::Invalid(_))));
        }
        let d = std::env::temp_dir().join(format!("gm-proj-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("f.txt"), "x").unwrap();
        assert!(matches!(validate_path(&d.join("f.txt").to_string_lossy()), Err(ProjectError::Invalid(_))));
        assert_eq!(validate_path(&d.to_string_lossy()).unwrap(), d.canonicalize().unwrap());
        std::fs::remove_dir_all(&d).ok();
    }

    #[tokio::test]
    async fn add_dedupe_persist_remove() {
        let d = std::env::temp_dir().join(format!("gm-proj-{}", uuid::Uuid::new_v4().simple()));
        let a = d.join("repo-a");
        let b = d.join("other").join("repo-a");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let file = d.join("hub-projects.json");
        let hub = Hub::new("t".into(), "tok".into(), Some(file.clone()));
        let pa = hub.add_project(&a.to_string_lossy(), None, false).unwrap();
        assert_eq!(pa.id, "repo-a");
        assert!(matches!(hub.add_project(&format!("{}/", a.display()), None, false), Err(ProjectError::Exists(_))));
        let pb = hub.add_project(&b.to_string_lossy(), None, false).unwrap();
        assert_eq!(pb.id, "repo-a-2");
        assert_eq!(hub.default_project_id().as_deref(), Some("repo-a"));

        let hub2 = Hub::new("t2".into(), "tok".into(), Some(file.clone()));
        hub2.load_projects();
        assert_eq!(hub2.projects().len(), 2);

        hub.remove_project("repo-a").unwrap();
        assert!(a.is_dir(), "removing a project must not touch its files");
        assert_eq!(hub.default_project_id().as_deref(), Some("repo-a-2"));
        let hub3 = Hub::new("t3".into(), "tok".into(), Some(file));
        hub3.load_projects();
        assert_eq!(hub3.projects().iter().map(|p| p.id.clone()).collect::<Vec<_>>(), vec!["repo-a-2"]);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_dropped_index_comes_back_whole_when_asked_for() {
        let d = std::env::temp_dir().join(format!("gm-asleep-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("shop.py"), "def price(book):\n    return book.price\n").unwrap();
        let hub = Hub::new("t".into(), "t".into(), None);
        let p = hub.add_project(&d.to_string_lossy(), None, false).unwrap();
        hub.reindex_project(&p).unwrap();
        assert!(!p.sleep(60_000), "it was used just now");
        let one = p.loaded().unwrap();
        p.used_at.store(now_ms() - 120_000, Ordering::Relaxed);
        assert!(p.sleep(60_000));
        assert!(p.loaded().is_none() && p.asleep() && p.indexed());
        // Pages still list it, and reading the list doesn't load it.
        let v = hub.project_view(&p);
        assert!(v.asleep && v.status == "ready" && v.summary.unwrap().symbols == one.summary().symbols);
        assert!(p.asleep());

        // An edit made meanwhile is in the index that comes back.
        std::fs::write(d.join("shop.py"), "def price(book):\n    return book.price\n\ndef stock():\n    return 1\n")
            .unwrap();
        p.note_changed("shop.py".into());
        let ids: Vec<_> = (0..4)
            .map(|_| {
                let p = p.clone();
                std::thread::spawn(move || Arc::as_ptr(&p.index().unwrap()) as usize)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect();
        assert!(ids.windows(2).all(|w| w[0] == w[1]), "loaded once");
        let two = p.loaded().unwrap();
        assert_eq!(two.summary().symbols, one.summary().symbols + 1);
        assert!(p.pending().is_empty() && !p.asleep() && !p.building());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_request_can_load_a_dropped_index() {
        let d = std::env::temp_dir().join(format!("gm-asleep-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("shop.py"), "def price(book):\n    return book.price\n").unwrap();
        let hub = Hub::new("t".into(), "t".into(), None);
        let p = hub.add_project(&d.to_string_lossy(), None, false).unwrap();
        hub.reindex_project(&p).unwrap();
        p.used_at.store(0, Ordering::Relaxed);
        assert!(p.sleep(60_000));
        let q = p.clone();
        assert!(tokio::spawn(async move { q.index().is_some() }).await.unwrap());
        assert!(!p.asleep());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
