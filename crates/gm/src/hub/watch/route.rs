//! From written paths to the work they cause. A burst of events is taken together: each path
//! once, whatever the number of events about it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use notify::event::{EventKind, ModifyKind};

use super::ignores::{Folder, Ignores};
use super::{Proj, Wt};
use crate::gitstate::{self, Change};
use crate::hub::watch_tree::Trees;
use crate::sysdetect::now_ms;

/// The work waiting for its writes to go quiet, with when it was first and last asked for.
#[derive(Default)]
pub struct Pending {
    /// project → (first event, last event, paths)
    pub src: HashMap<String, (Instant, Instant, u32)>,
    /// (project, worktree) → its git status and commits.
    pub wt: HashMap<(String, PathBuf), (Instant, Instant)>,
    /// Projects whose refs moved: the base may have, which every worktree is measured against.
    pub base: HashMap<String, (Instant, Instant)>,
    /// Projects whose worktree list, or a worktree's HEAD or branch, has to be read again.
    pub list: HashSet<String>,
    /// Worktrees with edits, for diagnostics, on their own short debounce so a slow refresh
    /// never delays a type check.
    pub diag: HashMap<(String, PathBuf), Instant>,
    /// Last write to each checkout, ms.
    pub activity: HashMap<PathBuf, u64>,
    /// Projects with a write to `gittem.toml` or in `.gittem/`, in any checkout: what the pages
    /// about services, secrets, extensions and settings show.
    pub settings: HashMap<String, (Instant, Instant)>,
    /// Source files written, for the language servers.
    pub lsp: HashSet<PathBuf>,
}

impl Pending {
    pub fn worktree(&mut self, project: &str, wt: &Path, now: Instant) {
        mark(&mut self.wt, (project.to_string(), wt.to_path_buf()), now);
    }

    fn head(&mut self, project: &str, wt: &Path, now: Instant) {
        gitstate::touched_git(wt, true);
        self.list.insert(project.to_string());
        self.worktree(project, wt, now);
    }
}

fn mark<K: std::hash::Hash + Eq>(m: &mut HashMap<K, (Instant, Instant)>, k: K, now: Instant) {
    m.entry(k).and_modify(|e| e.1 = now).or_insert((now, now));
}

/// The paths a burst of events wrote, each once. Folders that appeared are watched (Linux), and
/// the files already in them count as made.
pub fn paths(
    events: &[notify::Event],
    projects: &HashMap<String, Proj>,
    trees: &mut Trees,
) -> HashMap<PathBuf, Change> {
    let mut out: HashMap<PathBuf, Change> = HashMap::new();
    for ev in events {
        let change = match ev.kind {
            EventKind::Access(_) => continue,
            EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_)) => Change::Content,
            _ => Change::Made,
        };
        if change == Change::Made {
            for (p, root) in projects.values().flat_map(|p| p.roots().map(move |r| (p, r))) {
                if ev.paths.iter().any(|x| x.starts_with(root)) {
                    for f in trees.follow(ev, root, &|rel| p.keep(root, rel)) {
                        out.insert(f, Change::Made);
                    }
                }
            }
        }
        for path in &ev.paths {
            let c = out.entry(path.clone()).or_insert(change);
            if change == Change::Made {
                *c = change;
            }
        }
    }
    out
}

/// Route one written path to the work it causes.
pub fn route(path: &Path, change: Change, projects: &HashMap<String, Proj>, now: Instant, todo: &mut Pending) {
    let mut heard = false;
    for p in projects.values() {
        // The innermost checkout: worktrees may live inside the project folder.
        let Some(root) = path.ancestors().find(|a| p.ignores.contains_key(*a)) else { continue };
        let rel = path.strip_prefix(root).unwrap_or(path);
        if rel.iter().next().is_some_and(|c| c == ".git") {
            if root == p.root {
                in_git(rel, p, now, todo);
            }
            continue;
        }
        let ignores_changed = rel.file_name().is_some_and(|n| n == ".gitignore");
        if ignores_changed {
            p.ignores[root].forget();
            p.rewatch.borrow_mut().insert(root.to_path_buf());
        }
        match p.ignores[root].change(rel, &p.tracked.borrow()) {
            Folder::Kept => {}
            Folder::Unlisted if change == Change::Made => {
                gitstate::touched(path, change);
                continue;
            }
            _ => continue,
        }
        if !std::mem::replace(&mut heard, true) {
            gitstate::touched(path, if ignores_changed { Change::Ignores } else { change });
        }
        written(path, root, rel, p, now, todo);
    }
}

/// A file git would list was written in the checkout at `root`.
fn written(path: &Path, root: &Path, rel: &Path, p: &Proj, now: Instant, todo: &mut Pending) {
    if rel.starts_with(".gittem") || rel == Path::new(crate::config::FILE) {
        mark(&mut todo.settings, p.id.clone(), now);
    }
    let code = crate::index::Lang::from_path(rel).is_some();
    if root == p.root && !Ignores::in_skipped(rel) {
        if code {
            let r = rel.to_string_lossy().replace('\\', "/");
            // FSEvents reports a save again after it was indexed: nothing to do for a code file
            // the index already has as it is on disk.
            if p.handle.loaded().is_some_and(|i| i.disk_differs(&r) == Some(false)) {
                return;
            }
            p.handle.note_changed(r);
        }
        let e = todo.src.entry(p.id.clone()).or_insert_with(|| {
            tracing::debug!("{}: {} changed", p.id, rel.display());
            (now, now, 0)
        });
        e.1 = now;
        e.2 += 1;
    }
    let Some(w) = p.wts.iter().find(|w| w.path == root) else { return };
    todo.activity.insert(w.path.clone(), now_ms());
    todo.worktree(&p.id, &w.path, now);
    // Source and config files only: checkers write their own state (tsbuildinfo, caches).
    let source = crate::diagnostics::file_lang(&path.to_string_lossy()).is_some()
        || path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(e, "json" | "jsonc" | "toml" | "yaml" | "yml" | "cfg" | "ini" | "csproj" | "props")
        });
    if source {
        if code {
            todo.lsp.insert(path.to_path_buf());
        }
        todo.diag.insert((p.id.clone(), w.path.clone()), now);
    }
}

/// `rel` in the project's `.git` was written. Lock files, objects and logs say nothing.
fn in_git(rel: &Path, p: &Proj, now: Instant, todo: &mut Pending) {
    let parts: Vec<&str> = rel.iter().skip(1).filter_map(|c| c.to_str()).collect();
    if parts.last().is_none_or(|n| n.ends_with(".lock")) {
        return;
    }
    let main = p.wts.iter().find(|w| w.main);
    let base = |todo: &mut Pending| {
        gitstate::refs_touched();
        mark(&mut todo.base, p.id.clone(), now);
    };
    let everyone = |todo: &mut Pending| {
        for w in &p.wts {
            todo.head(&p.id, &w.path, now);
        }
    };
    let admin = |name: &str| p.wts.iter().find(|w| w.admin.as_deref() == Some(name));
    match parts[..] {
        ["HEAD"] => {
            if let Some(m) = main {
                todo.head(&p.id, &m.path, now);
            }
        }
        ["index"] => index(main, p, now, todo),
        ["worktrees", name, file] if admin(name).is_some() => match file {
            "HEAD" => todo.head(&p.id, &admin(name).unwrap().path, now),
            "index" => index(admin(name), p, now, todo),
            // Locked, or moved.
            "locked" | "gitdir" => todo.head(&p.id, &admin(name).unwrap().path, now),
            _ => {}
        },
        // The folder of one we know is written for each file in it; it matters when it goes.
        ["worktrees", name] if admin(name).is_some() && p.root.join(rel).is_dir() => {}
        ["worktrees", name, "reftable", ..] if admin(name).is_some() => {
            todo.head(&p.id, &admin(name).unwrap().path, now);
        }
        ["worktrees", name, _, ..] if admin(name).is_some() => {}
        ["worktrees", ..] => {
            todo.list.insert(p.id.clone());
        }
        ["refs", "heads", ..] => {
            let b = parts[2..].join("/");
            if p.listing || todo.list.contains(&p.id) {
                // Another worktree may have switched to it since the list was read.
                p.wts.iter().for_each(|w| gitstate::touched_git(&w.path, true));
            }
            if let Some(w) = p.wts.iter().find(|w| w.branch.as_deref() == Some(b.as_str())) {
                todo.head(&p.id, &w.path, now);
            }
            base(todo);
        }
        ["refs", "remotes", ..] | ["packed-refs"] => base(todo),
        ["reftable", ..] => {
            everyone(todo);
            base(todo);
        }
        ["config"] => {
            gitstate::touched_all();
            base(todo);
        }
        ["info", _] => {
            for i in p.ignores.values() {
                i.forget();
            }
            p.rewatch.borrow_mut().extend(p.ignores.keys().cloned());
            everyone(todo);
        }
        _ => {}
    }
}

fn index(w: Option<&Wt>, p: &Proj, now: Instant, todo: &mut Pending) {
    if let Some(w) = w {
        gitstate::touched_git(&w.path, false);
        todo.worktree(&p.id, &w.path, now);
    }
}
