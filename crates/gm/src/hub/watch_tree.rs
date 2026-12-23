//! Watching whole checkouts without watching what nobody reads.
//!
//! macOS watches a folder with everything below it for the price of one watch. Linux (inotify)
//! takes one watch per folder, from a limit all the user's programs share, and a checkout with its
//! packages installed has ten times more folders in `node_modules` than in its code. A hub that
//! took them all left none for the editor and the dev server. So on Linux each folder is watched
//! by itself, the ignored ones are left out, and a folder that appears later is added when its
//! parent reports it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use notify::event::{EventKind, ModifyKind};
use notify::{ErrorKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Whether a folder of a checkout, relative to its root, is worth watching.
pub type Keep<'a> = &'a dyn Fn(&Path) -> bool;

pub struct Trees {
    watcher: RecommendedWatcher,
    /// One watch per folder (Linux), instead of one for a whole tree.
    per_folder: bool,
    /// The most folders to watch, so other programs of this user keep some.
    budget: usize,
    /// The folders watched, by checkout.
    folders: HashMap<PathBuf, HashSet<PathBuf>>,
    /// How many that is.
    count: usize,
}

impl Trees {
    pub fn new(watcher: RecommendedWatcher) -> Self {
        let limit = std::fs::read_to_string("/proc/sys/fs/inotify/max_user_watches")
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok());
        Trees {
            watcher,
            per_folder: cfg!(target_os = "linux"),
            budget: limit.map_or(usize::MAX, |n| n / 2),
            folders: HashMap::new(),
            count: 0,
        }
    }

    /// Watch one folder, without what is below it.
    pub fn watch_folder(&mut self, dir: &Path) -> notify::Result<()> {
        self.watcher.watch(dir, RecursiveMode::NonRecursive)
    }

    /// Watch a checkout. When it doesn't fit in the budget, none of it is watched and the error is
    /// [`ErrorKind::MaxFilesWatch`].
    pub fn watch(&mut self, root: &Path, keep: Keep) -> notify::Result<()> {
        if !self.per_folder {
            return self.watcher.watch(root, RecursiveMode::Recursive);
        }
        let r = self.add(root, root, keep, &mut Vec::new());
        if r.is_err() {
            self.unwatch(root);
        }
        r
    }

    pub fn unwatch(&mut self, root: &Path) {
        if !self.per_folder {
            let _ = self.watcher.unwatch(root);
            return;
        }
        for dir in self.folders.remove(root).unwrap_or_default() {
            self.count -= 1;
            let _ = self.watcher.unwatch(&dir);
        }
    }

    /// `keep` answers differently now (an ignore file changed): watch what it adds, and leave
    /// what it drops.
    pub fn rewatch(&mut self, root: &Path, keep: Keep) {
        let Some(old) = self.folders.get(root).cloned() else { return };
        for dir in old.iter().filter(|d| *d != root) {
            let rel = dir.strip_prefix(root).unwrap_or(dir);
            if !kept(rel, keep) {
                self.drop_folder(root, dir);
            }
        }
        // Only the folders not watched yet are new to the watcher.
        let _ = self.add(root, root, keep, &mut Vec::new());
    }

    fn drop_below(&mut self, root: &Path, dir: &Path) {
        let Some(set) = self.folders.get(root).filter(|s| s.contains(dir)) else { return };
        let old: Vec<PathBuf> = set.iter().filter(|d| d.starts_with(dir)).cloned().collect();
        for d in old {
            self.drop_folder(root, &d);
        }
    }

    fn drop_folder(&mut self, root: &Path, dir: &Path) {
        if self.folders.get_mut(root).is_some_and(|s| s.remove(dir)) {
            self.count -= 1;
            let _ = self.watcher.unwatch(dir);
        }
    }

    pub fn is_full(e: &notify::Error) -> bool {
        matches!(e.kind, ErrorKind::MaxFilesWatch)
    }

    /// Keep up with folders that `ev` made, moved or removed below `root`. Returns the files that
    /// were already in the new ones: they were written before the watch, so no event tells of them.
    pub fn follow(&mut self, ev: &notify::Event, root: &Path, keep: Keep) -> Vec<PathBuf> {
        let mut files = Vec::new();
        let moves =
            matches!(ev.kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)));
        if !self.per_folder || !moves || !self.folders.contains_key(root) {
            return files;
        }
        // Gone ones first: a renamed folder keeps its watch, and dropping the old name after
        // adding the new one would drop both.
        let (there, gone): (Vec<&PathBuf>, Vec<&PathBuf>) =
            ev.paths.iter().filter(|p| p.starts_with(root)).partition(|p| p.symlink_metadata().is_ok());
        for path in gone {
            self.drop_below(root, path);
        }
        for path in there {
            let dir = path.symlink_metadata().is_ok_and(|m| m.is_dir());
            let rel = path.strip_prefix(root).unwrap_or(path);
            if dir && kept(rel, keep) {
                // Made again under the same name: the old folder's watch went with it.
                self.drop_below(root, path);
                let _ = self.add(root, path, keep, &mut files);
            }
        }
        files
    }

    /// Watch `dir` and the folders below it, collecting the files met.
    fn add(&mut self, root: &Path, dir: &Path, keep: Keep, files: &mut Vec<PathBuf>) -> notify::Result<()> {
        let mut todo = vec![dir.to_path_buf()];
        while let Some(d) = todo.pop() {
            if !self.folders.get(root).is_some_and(|s| s.contains(&d)) {
                if self.count >= self.budget {
                    return Err(notify::Error::new(ErrorKind::MaxFilesWatch));
                }
                // The watch comes before the listing, so nothing written in between is missed.
                match self.watch_folder(&d) {
                    Ok(()) => {}
                    Err(e) if d == root || Self::is_full(&e) => return Err(e),
                    Err(_) => continue, // removed meanwhile, or not readable
                }
                self.folders.entry(root.to_path_buf()).or_default().insert(d.clone());
                self.count += 1;
            }
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let path = e.path();
                // Links aren't followed: the code index doesn't either.
                if !e.file_type().is_ok_and(|t| t.is_dir()) {
                    files.push(path);
                } else if keep(path.strip_prefix(root).unwrap_or(&path)) {
                    todo.push(path);
                }
            }
        }
        Ok(())
    }
}

/// `keep` for a folder and every folder above it: `node_modules/x` is not worth it either.
fn kept(rel: &Path, keep: Keep) -> bool {
    rel.ancestors().filter(|a| !a.as_os_str().is_empty()).all(keep)
}

/// The parts of `.git` that say something changed: HEAD and the index, refs, and each worktree's
/// own HEAD and index. Not the objects, which have hundreds of folders.
pub fn keep_git(rel: &Path) -> bool {
    let parts: Vec<_> = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect();
    match parts.get(1).map(|p| p.as_ref()) {
        None | Some("refs") => true,
        Some("info" | "reftable") => parts.len() == 2,
        Some("worktrees") => parts.len() <= 3 || (parts.len() == 4 && parts[3] == "reftable"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};
    #[cfg(target_os = "linux")]
    use std::time::Duration;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn keep(rel: &Path) -> bool {
        if rel.starts_with(".git") {
            return keep_git(rel);
        }
        !rel.components().any(|c| c.as_os_str() == "node_modules")
    }

    fn setup() -> (Tmp, PathBuf, Trees, Receiver<notify::Event>) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("gm-watch-tree-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = dir.canonicalize().unwrap();
        let tmp = Tmp(root.clone());
        for d in ["src/a", "node_modules/x/y", ".git/objects/ab", ".git/refs/heads", ".git/worktrees/w/logs"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        let (tx, rx) = channel();
        let w = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
            let _ = r.map(|e| tx.send(e));
        })
        .unwrap();
        let mut t = Trees::new(w);
        t.per_folder = true;
        t.budget = 100;
        (tmp, root, t, rx)
    }

    fn watched(t: &Trees, root: &Path) -> Vec<String> {
        let mut v: Vec<String> = t
            .folders
            .get(root)
            .into_iter()
            .flatten()
            .map(|d| d.strip_prefix(root).unwrap().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn event(kind: EventKind, paths: &[PathBuf]) -> notify::Event {
        notify::Event { kind, paths: paths.to_vec(), attrs: Default::default() }
    }

    #[test]
    fn leaves_ignored_folders_and_git_objects_unwatched() {
        let (_tmp, root, mut t, _rx) = setup();
        t.watch(&root, &keep).unwrap();
        let want = ["", ".git", ".git/refs", ".git/refs/heads", ".git/worktrees", ".git/worktrees/w", "src", "src/a"];
        assert_eq!(watched(&t, &root), want);
        t.unwatch(&root);
        assert!(watched(&t, &root).is_empty());
    }

    #[test]
    fn follows_folders_made_moved_and_removed() {
        use notify::event::{CreateKind, RemoveKind, RenameMode};
        let (_tmp, root, mut t, _rx) = setup();
        t.watch(&root, &keep).unwrap();
        let (new, moved) = (root.join("src/new"), root.join("src/moved"));
        std::fs::create_dir_all(new.join("deep")).unwrap();
        std::fs::write(new.join("deep/f.rs"), "").unwrap();
        let made = EventKind::Create(CreateKind::Folder);
        assert_eq!(t.follow(&event(made, std::slice::from_ref(&new)), &root, &keep), [new.join("deep/f.rs")]);
        assert!(watched(&t, &root).contains(&"src/new/deep".to_string()));

        std::fs::rename(&new, &moved).unwrap();
        let renamed = EventKind::Modify(ModifyKind::Name(RenameMode::Both));
        t.follow(&event(renamed, &[new.clone(), moved.clone()]), &root, &keep);
        let now = watched(&t, &root);
        assert!(
            now.contains(&"src/moved/deep".to_string()) && !now.iter().any(|d| d.starts_with("src/new")),
            "{now:?}"
        );

        std::fs::remove_dir_all(&moved).unwrap();
        t.follow(&event(EventKind::Remove(RemoveKind::Folder), &[moved]), &root, &keep);
        assert!(!watched(&t, &root).iter().any(|d| d.starts_with("src/moved")));

        let inside = root.join("node_modules/z");
        std::fs::create_dir(&inside).unwrap();
        assert!(t.follow(&event(made, &[inside]), &root, &keep).is_empty());
        assert!(!watched(&t, &root).iter().any(|d| d.starts_with("node_modules")));
    }

    #[test]
    fn an_ignore_file_that_changed_moves_the_watches() {
        let (_tmp, root, mut t, _rx) = setup();
        t.watch(&root, &keep).unwrap();
        t.rewatch(&root, &|rel: &Path| rel.starts_with(".git") && keep(rel) || rel.starts_with("node_modules"));
        let now = watched(&t, &root);
        assert!(now.contains(&"node_modules/x/y".to_string()) && !now.iter().any(|d| d.starts_with("src")), "{now:?}");
        assert_eq!(t.count, now.len());
        t.unwatch(&root);
        assert_eq!(t.count, 0);
    }

    #[test]
    fn a_checkout_over_the_budget_is_left_out_whole() {
        let (_tmp, root, mut t, _rx) = setup();
        t.budget = 3;
        assert!(Trees::is_full(&t.watch(&root, &keep).unwrap_err()));
        assert!(watched(&t, &root).is_empty());
    }

    /// inotify keeps a renamed folder's watch: edits below the new name must still be reported.
    #[cfg(target_os = "linux")]
    #[test]
    fn edits_in_new_and_renamed_folders_are_reported() {
        let (_tmp, root, mut t, rx) = setup();
        t.watch(&root, &keep).unwrap();
        let mut pump = |want: &Path| {
            let end = std::time::Instant::now() + Duration::from_secs(5);
            while std::time::Instant::now() < end {
                let Ok(e) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
                let files = t.follow(&e, &root, &keep);
                if e.paths.iter().chain(&files).any(|p| p == want) {
                    return true;
                }
            }
            false
        };
        let (a, b) = (root.join("src/one"), root.join("src/two"));
        std::fs::create_dir(&a).unwrap();
        assert!(pump(&a));
        std::fs::write(a.join("f.rs"), "1").unwrap();
        assert!(pump(&a.join("f.rs")));
        std::fs::rename(&a, &b).unwrap();
        assert!(pump(&b));
        std::thread::sleep(Duration::from_millis(200));
        while rx.try_recv().is_ok() {}
        std::fs::write(b.join("g.rs"), "2").unwrap();
        let end = std::time::Instant::now() + Duration::from_secs(5);
        let mut seen = false;
        while !seen && std::time::Instant::now() < end {
            seen = rx.recv_timeout(Duration::from_millis(200)).is_ok_and(|e| e.paths.contains(&b.join("g.rs")));
        }
        assert!(seen, "no event below the renamed folder");
    }
}
