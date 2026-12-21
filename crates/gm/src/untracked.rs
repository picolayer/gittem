//! A checkout's untracked files, kept between asks while nothing could have changed them.
//!
//! Listing them (`git ls-files --others --exclude-standard`) walks the whole tree: about 0.35 s on
//! a 22k-file checkout, at every session start and stop. In the hub, the file watcher reports what
//! it sees in each checkout it watches: a file created, removed or renamed outside the ignored
//! folders, a `.gitignore` changed, git's index or excludes written. The list is listed again
//! after any of those, and at least every [`MAX_AGE`]; a checkout no watcher covers is always
//! listed afresh.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A kept list is listed again after this long, whatever the watcher said.
pub const MAX_AGE: Duration = Duration::from_secs(300);

#[derive(Default)]
struct Checkout {
    /// The path as the watcher was given it, when it differs from its canonical form (the key):
    /// changes are matched against both.
    given: Option<PathBuf>,
    /// Bumped by every change that can change the list.
    epoch: u64,
    /// The list, with the epoch it was listed at and when.
    kept: Option<(u64, Instant, Arc<Vec<String>>)>,
}

static WATCHED: Mutex<Option<HashMap<PathBuf, Checkout>>> = Mutex::new(None);

fn key(root: &Path) -> PathBuf {
    root.canonicalize().unwrap_or_else(|_| root.to_path_buf())
}

/// The watcher now covers `root`: from here on, its changes are reported.
pub fn watching(root: &Path) {
    let k = key(root);
    let given = (k != root).then(|| root.to_path_buf());
    WATCHED.lock().unwrap().get_or_insert_with(HashMap::new).entry(k).or_default().given = given;
}

/// The watcher no longer covers `root`.
pub fn unwatched(root: &Path) {
    if let Some(m) = WATCHED.lock().unwrap().as_mut() {
        m.remove(&key(root));
    }
}

/// Something at `path` may have changed the untracked files of the checkouts holding it.
pub fn touched(path: &Path) {
    if let Some(m) = WATCHED.lock().unwrap().as_mut() {
        for (root, c) in m.iter_mut() {
            if path.starts_with(root) || c.given.as_ref().is_some_and(|g| path.starts_with(g)) {
                c.epoch += 1;
            }
        }
    }
}

/// Events may have been lost: list every checkout again.
pub fn touched_all() {
    if let Some(m) = WATCHED.lock().unwrap().as_mut() {
        for c in m.values_mut() {
            c.epoch += 1;
        }
    }
}

/// The untracked files of `root`: the kept list when the watcher covers it and has seen nothing
/// that could change it, else `list()`, kept for next time.
pub fn files(root: &Path, list: impl FnOnce() -> Option<Vec<String>>) -> Option<Arc<Vec<String>>> {
    let k = key(root);
    let epoch = {
        let g = WATCHED.lock().unwrap();
        let Some(c) = g.as_ref().and_then(|m| m.get(&k)) else {
            drop(g);
            return list().map(Arc::new);
        };
        if let Some((at, when, v)) = &c.kept
            && *at == c.epoch
            && when.elapsed() < MAX_AGE
        {
            return Some(v.clone());
        }
        c.epoch
    };
    let v = Arc::new(list()?);
    if let Some(c) = WATCHED.lock().unwrap().as_mut().and_then(|m| m.get_mut(&k)) {
        // Kept only if nothing changed while it was listed.
        if c.epoch == epoch {
            c.kept = Some((epoch, Instant::now(), v.clone()));
        }
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_list_until_the_watcher_sees_a_change() {
        let root = std::env::temp_dir().join(format!("gm-untracked-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let calls = std::cell::Cell::new(0);
        let list = || {
            calls.set(calls.get() + 1);
            Some(vec![format!("new-{}.txt", calls.get())])
        };
        // Not watched: listed every time.
        files(&root, list);
        files(&root, list);
        assert_eq!(calls.get(), 2);
        watching(&root);
        let a = files(&root, list).unwrap();
        let b = files(&root, list).unwrap();
        assert_eq!((calls.get(), &a, &b), (3, &a, &a), "kept while nothing changed");
        touched(&root.join("src/other.rs"));
        assert_eq!(files(&root, list).unwrap()[0], "new-4.txt", "listed again after a change");
        touched(Path::new("/somewhere/else.rs"));
        files(&root, list);
        assert_eq!(calls.get(), 4, "a change elsewhere doesn't count");
        touched_all();
        files(&root, list);
        assert_eq!(calls.get(), 5);
        unwatched(&root);
        files(&root, list);
        files(&root, list);
        assert_eq!(calls.get(), 7);
        let _ = std::fs::remove_dir_all(&root);
    }
}
