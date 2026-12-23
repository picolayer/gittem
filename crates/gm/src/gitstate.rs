//! What git says about the checkouts the hub watches, asked once per state.
//!
//! `git status` and the list of untracked files look at every file of a checkout: up to a second
//! of processor time on 24k files. The refresh of a worktree, the context hooks, the conflict
//! report and the checks all want them, often about the same moment. The file watcher reports what
//! changes in each checkout it covers, so an answer is kept until something did, and callers who
//! ask while git runs share its answer. When only a few files were written since, git is asked
//! about those alone, which costs a fraction, and the kept answer is brought up to date.
//!
//! A kept answer is as fresh as asking git: before one is used, a mark is put through the
//! watcher ([`Marks`]), and whatever was written before the mark has been counted when it comes
//! back. If it doesn't come back soon, git is asked. A checkout no watcher covers (and everything
//! outside the hub) always asks git.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::git;

/// A kept answer is asked again after this long, whatever the watcher said.
pub const MAX_AGE: Duration = Duration::from_secs(300);
/// Written paths remembered for the next status; with more, git looks at everything.
const MAX_PATHS: usize = 64;
/// How long a mark may take through the watcher.
const MARK_WAIT: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Checkout {
    /// The path as the watcher was given it, when it differs from its canonical form (the key).
    given: Option<PathBuf>,
    /// Bumped by every change that can change what git says.
    epoch: u64,
    /// The last change that says nothing about which files it was (the index, HEAD, an ignore
    /// file, lost events): a status older than this is asked in full.
    all_at: u64,
    /// The last change that can change the list of untracked files.
    list_at: u64,
    /// The last change to HEAD or to the branch checked out.
    head_at: u64,
    /// Paths written, with the epoch of each, since the kept status.
    paths: Vec<(u64, PathBuf)>,
    status: Option<Kept<Arc<str>>>,
    /// When git last looked at every file for a status.
    full_at: Option<Instant>,
    files: Option<Kept<Arc<Vec<String>>>>,
    head: Option<Kept<Option<String>>>,
    /// Held while git runs for this checkout, so callers in one state share the run.
    turn: Arc<Mutex<()>>,
}

/// An answer, with the epoch it was asked at and when.
#[derive(Clone)]
struct Kept<T> {
    at: u64,
    when: Instant,
    what: T,
}

impl<T: Clone> Kept<T> {
    /// The answer, if nothing changed it after `changed` and it isn't too old.
    fn good(&self, changed: u64) -> Option<T> {
        (self.at >= changed && self.when.elapsed() < MAX_AGE).then(|| self.what.clone())
    }
}

static WATCHED: Mutex<Option<HashMap<PathBuf, Checkout>>> = Mutex::new(None);

fn key(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

fn with<T>(k: &Path, f: impl FnOnce(&mut Checkout) -> T) -> Option<T> {
    WATCHED.lock().unwrap().as_mut()?.get_mut(k).map(f)
}

// ---- what the watcher tells ----

/// The watcher now covers `root` and its git folder: from here on, its changes are reported.
pub fn watching(root: &Path) {
    let k = key(root);
    let given = (k != root).then(|| root.to_path_buf());
    WATCHED.lock().unwrap().get_or_insert_default().insert(k, Checkout { given, ..Default::default() });
}

/// The watcher no longer covers `root`.
pub fn unwatched(root: &Path) {
    if let Some(m) = WATCHED.lock().unwrap().as_mut() {
        m.remove(&key(root));
    }
}

/// What a write can change.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Change {
    /// A file's content.
    Content,
    /// A file or folder made, removed or renamed.
    Made,
    /// What git ignores: an ignore file.
    Ignores,
}

/// `path` was written. It counts for every checkout that holds it (one may be inside another).
pub fn touched(path: &Path, change: Change) {
    let mut g = WATCHED.lock().unwrap();
    let Some(m) = g.as_mut() else { return };
    let mut found = false;
    for root in path.ancestors() {
        if let Some(c) = m.get_mut(root) {
            c.written(root, path, change);
            found = true;
        }
    }
    if !found {
        for c in m.values_mut() {
            if let Some(g) = c.given.clone().filter(|g| path.starts_with(g)) {
                c.written(&g, path, change);
            }
        }
    }
}

/// Git wrote `root`'s index; with `head`, also HEAD or the branch it's on.
pub fn touched_git(root: &Path, head: bool) {
    with(&key(root), |c| c.git_changed(head));
}

/// Events may have been lost, or something all checkouts share changed: ask about each again.
pub fn touched_all() {
    if let Some(m) = WATCHED.lock().unwrap().as_mut() {
        m.values_mut().for_each(|c| c.git_changed(true));
    }
}

impl Checkout {
    fn written(&mut self, root: &Path, path: &Path, change: Change) {
        self.epoch += 1;
        if change != Change::Content {
            self.list_at = self.epoch;
        }
        self.paths.retain(|(_, p)| p != path);
        if change == Change::Ignores || path == root || self.paths.len() >= MAX_PATHS {
            self.all_at = self.epoch;
        } else {
            self.paths.push((self.epoch, path.to_path_buf()));
        }
    }

    fn git_changed(&mut self, head: bool) {
        self.epoch += 1;
        self.all_at = self.epoch;
        self.list_at = self.epoch;
        if head {
            self.head_at = self.epoch;
        }
    }
}

// ---- marks: is what was written already counted? ----

/// Files made in a folder the watcher covers too. The watcher reports events in order, so once
/// it reports a mark, it has reported everything written before it.
pub struct Marks {
    dir: PathBuf,
    next: AtomicU64,
    /// The newest mark seen.
    seen: Mutex<u64>,
    came: Condvar,
    /// Marks that didn't come back in a row; after a few, they aren't tried for a while.
    lost: AtomicU32,
    lost_at: Mutex<Option<Instant>>,
}

static MARKS: Mutex<Option<Arc<Marks>>> = Mutex::new(None);

impl Marks {
    /// Marks go in `dir` (made here), which the caller watches and reports with [`Marks::seen`].
    pub fn new(dir: &Path) -> std::io::Result<Arc<Marks>> {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir)?;
        Ok(Arc::new(Marks {
            dir: dir.canonicalize()?,
            next: AtomicU64::new(1),
            seen: Mutex::new(0),
            came: Condvar::new(),
            lost: AtomicU32::new(0),
            lost_at: Mutex::new(None),
        }))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Use these for every kept answer from now on.
    pub fn install(marks: Arc<Marks>) {
        *MARKS.lock().unwrap() = Some(marks);
    }

    /// The mark an event's path stands for.
    pub fn number(&self, path: &Path) -> Option<u64> {
        path.strip_prefix(&self.dir).ok()?.to_str()?.parse().ok()
    }

    /// Everything the watcher reported up to mark `n` has been counted.
    pub fn seen(&self, n: u64) {
        let mut s = self.seen.lock().unwrap();
        *s = n.max(*s);
        self.came.notify_all();
    }

    /// Wait until everything written before now has been counted. False: it wasn't in time.
    fn pass(&self) -> bool {
        if self.lost.load(Relaxed) >= 3 {
            let mut at = self.lost_at.lock().unwrap();
            if at.is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                return false;
            }
            *at = Some(Instant::now());
        }
        let n = self.next.fetch_add(1, Relaxed);
        let file = self.dir.join(n.to_string());
        if std::fs::write(&file, "").is_err() {
            return false;
        }
        let g = self.seen.lock().unwrap();
        let came = !self.came.wait_timeout_while(g, MARK_WAIT, |s| *s < n).unwrap().1.timed_out();
        let _ = std::fs::remove_file(&file);
        if came {
            self.lost.store(0, Relaxed);
        } else if self.lost.fetch_add(1, Relaxed) == 2 {
            *self.lost_at.lock().unwrap() = Some(Instant::now());
        }
        came
    }
}

/// Whether kept answers about `k` can be used: the watcher covers it, and has counted what was
/// written before now.
fn counted(k: &Path) -> bool {
    if with(k, |_| ()).is_none() {
        return false;
    }
    let marks = MARKS.lock().unwrap().clone();
    // Without marks (tests), the caller reports changes itself.
    marks.map_or(cfg!(test), |m| m.pass())
}

// ---- what callers ask ----

/// `git status --porcelain=v1 -z --untracked-files=normal` of the checkout at `root` (its top
/// folder). None when git fails.
pub fn status(root: &Path) -> Option<Arc<str>> {
    let k = key(root);
    let counted = counted(&k);
    let Some(turn) = with(&k, |c| c.turn.clone()) else { return full_status(root).map(Arc::from) };
    let kept = |c: &mut Checkout| c.status.as_ref().and_then(|s| s.good(c.epoch));
    if counted && let Some(s) = with(&k, kept).flatten() {
        return Some(s);
    }
    // One run at a time; whoever waited finds the answer of the one before, if it still holds.
    let _turn = turn.lock().unwrap();
    if counted && let Some(s) = with(&k, kept).flatten() {
        return Some(s);
    }
    // What was kept, when only `paths` were written since.
    let (epoch, old, paths) = with(&k, |c| {
        let recent = counted && c.full_at.is_some_and(|t| t.elapsed() < MAX_AGE);
        let old = c.status.as_ref().filter(|s| recent && s.at >= c.all_at).cloned();
        let since = old.as_ref().map_or(0, |s| s.at);
        let paths: Vec<PathBuf> = c.paths.iter().filter(|(e, _)| *e > since).map(|(_, p)| p.clone()).collect();
        (c.epoch, old.map(|s| s.what), relative(&paths, &[Some(&k), c.given.as_deref()]))
    })?;
    let part = old.zip(paths).and_then(|(old, rels)| status_after(root, &old, &rels));
    let full = part.is_none();
    let new: Arc<str> = match part {
        Some(s) => s.into(),
        None => full_status(root)?.into(),
    };
    with(&k, |c| {
        c.status = Some(Kept { at: epoch, when: Instant::now(), what: new.clone() });
        c.paths.retain(|(e, _)| *e > epoch);
        if full {
            c.full_at = Some(Instant::now());
        }
    });
    Some(new)
}

const STATUS: &[&str] = &["status", "--porcelain=v1", "-z", "--untracked-files=normal"];

fn full_status(root: &Path) -> Option<String> {
    git::read(root, STATUS)
}

/// `paths` relative to the checkout (any of `roots`): None when one is outside it.
fn relative(paths: &[PathBuf], roots: &[Option<&Path>]) -> Option<Vec<String>> {
    let rel = |p: &PathBuf| Some(roots.iter().flatten().find_map(|r| p.strip_prefix(r).ok())?.to_str()?.to_string());
    paths.iter().map(rel).collect()
}

/// One entry of a status: its two letters, its path, and the old path of a rename or copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry<'a> {
    pub code: &'a str,
    pub path: &'a str,
    pub old: Option<&'a str>,
}

impl Entry<'_> {
    pub fn untracked(&self) -> bool {
        self.code == "??"
    }
}

/// The entries of a `git status --porcelain=v1 -z`.
pub fn entries(status: &str) -> Vec<Entry<'_>> {
    let mut out = Vec::new();
    let mut it = status.split('\0').filter(|e| !e.is_empty());
    while let Some(e) = it.next() {
        let (Some(code), Some(path)) = (e.get(..2), e.get(3..)) else { continue };
        let old = code.contains(['R', 'C']).then(|| it.next()).flatten();
        out.push(Entry { code, path, old });
    }
    out
}

/// `rel` is `at` or below it. An untracked folder's path ends in a slash.
fn within(rel: &str, at: &str) -> bool {
    rel.strip_prefix(at.trim_end_matches('/')).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// `old`, a status from before `rels` were written and nothing else, brought up to date by asking
/// git about those paths only. None when that can't be told from them: git lists a new folder
/// instead of its files, and pairs the two paths of a rename.
fn status_after(root: &Path, old: &str, rels: &[String]) -> Option<String> {
    if rels.is_empty() {
        return Some(old.to_string());
    }
    // git refuses to look inside a submodule from outside.
    if root.join(".gitmodules").exists() {
        return None;
    }
    let near = |p: &str| rels.iter().any(|r| within(r, p) || within(p, r));
    let before = entries(old);
    if before.iter().any(|e| e.old.is_some_and(|o| near(o) || near(e.path))) {
        return None;
    }
    let mut args = vec!["--literal-pathspecs"];
    args.extend(STATUS);
    args.push("--");
    args.extend(rels.iter().map(String::as_str));
    let text = git::read(root, &args)?;
    let now = entries(&text);
    let mut all: Vec<&Entry> = Vec::with_capacity(before.len() + now.len());
    for e in &before {
        let asked = rels.iter().any(|r| within(e.path, r));
        if e.untracked() && near(e.path) && !asked {
            // A part of a new folder changed: the same now, or maybe there is nothing left in it.
            if !now.contains(e) {
                return None;
            }
        } else if !rels.iter().any(|r| within(e.path, r)) {
            all.push(e);
        }
    }
    if now.iter().any(|e| e.old.is_some()) {
        return None;
    }
    // A new file is listed by itself where git tracks something beside it, else as its folder.
    let new = now.iter().filter(|e| e.untracked() && !before.contains(e));
    let folders: HashSet<&Path> = new.filter_map(|e| Path::new(e.path).parent()).collect();
    for f in folders.iter().filter(|f| !f.as_os_str().is_empty()) {
        if git::read(root, &["--literal-pathspecs", "ls-files", "-z", "--", f.to_str()?])?.is_empty() {
            return None;
        }
    }
    all.extend(&now);
    // As git lists them: tracked files by path, then untracked ones.
    all.sort_by_key(|e| (e.untracked(), e.path));
    let mut out = String::with_capacity(old.len() + text.len());
    for e in all {
        out.extend([e.code, " ", e.path, "\0"]);
        if let Some(o) = e.old {
            out.extend([o, "\0"]);
        }
    }
    Some(out)
}

/// The untracked files of `root`: the kept list when nothing could have changed it, else
/// `list()`, kept for next time.
pub fn files(root: &Path, list: impl FnOnce() -> Option<Vec<String>>) -> Option<Arc<Vec<String>>> {
    keep(root, |c| c.list_at, |c| &mut c.files, || untracked(root).or_else(list).map(Arc::new))
}

/// The untracked files as the status of a watched checkout has them, which costs less than a walk
/// over all folders. It names a new folder, not the files in it: git lists those.
fn untracked(root: &Path) -> Option<Vec<String>> {
    with(&key(root), |_| ())?;
    let status = status(root)?;
    let (folders, mut out): (Vec<String>, Vec<String>) =
        entries(&status).iter().filter(|e| e.untracked()).map(|e| e.path.to_string()).partition(|p| p.ends_with('/'));
    if folders.len() > MAX_PATHS {
        return None;
    }
    if !folders.is_empty() {
        let mut args = vec!["--literal-pathspecs", "ls-files", "-z", "--others", "--exclude-standard", "--"];
        args.extend(folders.iter().map(String::as_str));
        out.extend(nul_list(&git::read(root, &args)?));
        out.sort_unstable();
    }
    Some(out)
}

/// The commit checked out at `root`.
pub fn head(root: &Path) -> Option<String> {
    let read =
        || Some(git::read_trimmed(root, &["rev-parse", "--verify", "--quiet", "HEAD"]).filter(|s| !s.is_empty()));
    keep(root, |c| c.head_at, |c| &mut c.head, read).flatten()
}

/// The answer in `slot` while nothing changed it, else what `ask` says, kept for next time.
fn keep<T: Clone>(
    root: &Path,
    changed: fn(&Checkout) -> u64,
    slot: fn(&mut Checkout) -> &mut Option<Kept<T>>,
    ask: impl FnOnce() -> Option<T>,
) -> Option<T> {
    let k = key(root);
    if !counted(&k) {
        return ask();
    }
    let known = with(&k, |c| {
        let at = changed(c);
        (c.epoch, slot(c).as_ref().and_then(|s| s.good(at)))
    });
    let epoch = match known {
        Some((_, Some(v))) => return Some(v),
        Some((e, None)) => e,
        None => return ask(),
    };
    let what = ask()?;
    with(&k, |c| *slot(c) = Some(Kept { at: epoch, when: Instant::now(), what: what.clone() }));
    Some(what)
}

fn nul_list(out: &str) -> Vec<String> {
    out.split('\0').filter(|f| !f.is_empty()).map(String::from).collect()
}

/// The tracked files that differ between `base` (a full commit id) and the checkout at `root`,
/// uncommitted changes included: what `git diff --name-only --no-renames <base>` lists, without
/// looking at every file of the checkout.
pub fn changed_since(root: &Path, base: &str) -> Option<Vec<String>> {
    let head = head(root)?;
    let status = status(root)?;
    let mut out: HashSet<String> = between(root, base, &head)?.into_iter().collect();
    // Changed in a commit and again since, or staged and changed again: maybe back to what the
    // base has. Git says.
    let mut check = Vec::new();
    for e in entries(&status).iter().filter(|e| !e.untracked()) {
        for p in [Some(e.path), e.old].into_iter().flatten() {
            if !out.insert(p.to_string()) || !e.code.contains(' ') || e.old.is_some() {
                check.push(p.to_string());
            }
        }
    }
    if !check.is_empty() {
        let mut args = vec!["--literal-pathspecs", "diff", "--name-only", "--no-renames", "-z", base, "--"];
        args.extend(check.iter().map(String::as_str));
        let still: HashSet<String> = nul_list(&git::read(root, &args)?).into_iter().collect();
        out.retain(|p| !check.contains(p) || still.contains(p));
    }
    let mut out: Vec<String> = out.into_iter().collect();
    out.sort();
    Some(out)
}

/// The files that differ from the last commit, new ones included, each by its path (deleted ones
/// and both names of a renamed one too).
pub fn dirty(root: &Path) -> Option<Vec<String>> {
    let status = status(root)?;
    let entries = entries(&status);
    let changed = entries.iter().filter(|e| !e.untracked()).flat_map(|e| [Some(e.path), e.old]).flatten();
    let mut out: Vec<String> = changed.map(String::from).collect();
    // The status names a new folder, not what is in it.
    if entries.iter().any(|e| e.untracked()) {
        let list = || Some(nul_list(&git::read(root, &["ls-files", "-z", "--others", "--exclude-standard"])?));
        out.extend(files(root, list)?.iter().cloned());
    }
    Some(out)
}

/// Files that differ between two commits given by their full ids, which never changes.
fn between(root: &Path, from: &str, to: &str) -> Option<Vec<String>> {
    Some(nul_list(&fixed(root, &["diff", "--name-only", "--no-renames", "-z", from, to])?))
}

/// What a git command prints whose arguments name commits by their full ids only: that never
/// changes, so it is asked once.
pub fn fixed(root: &Path, args: &[&str]) -> Option<Arc<str>> {
    static SEEN: Mutex<Option<HashMap<String, Arc<str>>>> = Mutex::new(None);
    let k = args.join(" ");
    if let Some(v) = SEEN.lock().unwrap().get_or_insert_default().get(&k) {
        return Some(v.clone());
    }
    let v: Arc<str> = git::read(root, args)?.into();
    // A mass change isn't worth the memory.
    if v.len() <= 64 * 1024 {
        let mut g = SEEN.lock().unwrap();
        let m = g.get_or_insert_default();
        if m.len() >= 2000 {
            m.clear();
        }
        m.insert(k, v.clone());
    }
    Some(v)
}

// ---- refs ----

/// Bumped whenever a branch, a remote's branch or the git config of any project changes.
static REFS: AtomicU64 = AtomicU64::new(1);

pub fn refs_touched() {
    REFS.fetch_add(1, Relaxed);
}

/// The git folder a checkout shares with the other worktrees of its repository.
fn shared_git(root: &Path) -> PathBuf {
    let own = root.join(".git");
    let linked = std::fs::read_to_string(&own).ok().and_then(|t| {
        let dir = PathBuf::from(t.trim().strip_prefix("gitdir: ")?);
        let shared = dir.parent()?.parent()?.to_path_buf();
        dir.parent()?.ends_with("worktrees").then_some(shared)
    });
    linked.unwrap_or(own)
}

/// The address of the remote called `origin`.
pub fn origin(root: &Path) -> Option<String> {
    by_refs(root, "origin's address", || {
        git::read_trimmed(root, &["remote", "get-url", "origin"]).filter(|s| !s.is_empty())
    })
}

/// What `ask` says about the refs of the repository at `root`, kept while no ref changed. Only
/// for repositories whose git folder the watcher covers; `what` names the question.
pub fn by_refs(root: &Path, what: &str, ask: impl FnOnce() -> Option<String>) -> Option<String> {
    type Seen = HashMap<(PathBuf, String), Kept<Option<String>>>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let root = key(root);
    if with(&root, |_| ()).is_none() {
        return ask();
    }
    let k = (key(&shared_git(&root)), what.to_string());
    let at = REFS.load(Relaxed);
    if let Some(v) = SEEN.lock().unwrap().get_or_insert_default().get(&k).and_then(|s| s.good(at)) {
        return v;
    }
    let what = ask();
    let mut g = SEEN.lock().unwrap();
    let m = g.get_or_insert_default();
    if m.len() >= 500 {
        m.clear();
    }
    m.insert(k, Kept { at, when: Instant::now(), what: what.clone() });
    what
}

#[cfg(test)]
mod tests;
