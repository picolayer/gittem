//! Which files of a checkout are worth hearing about: what git ignores isn't, nor are dependency
//! and build folders, except for the files in them that git tracks (`build/release.sh`).
//!
//! Each checkout has its own ignore files, as its branch may change them. They are read when a
//! path near them is first asked about, and parsed once for all checkouts with the same text.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ignore::Match;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::git;
use crate::hub::watch_tree::keep_git;

/// Remembered answers per checkout, at most: a walk over all its folders asks about thousands.
const REMEMBER: usize = 2000;

/// What tools keep beside the code, whether or not it's ignored.
fn cache(name: &str) -> bool {
    matches!(
        name,
        ".next" | ".turbo" | ".cache" | ".pytest_cache" | ".mypy_cache" | ".ruff_cache" | ".DS_Store" | ".idea"
    )
}

/// Folders nobody commits, usually. Names the code index reads (`bin`, `obj`, `coverage`) aren't
/// here: an edit there that isn't heard about leaves the index wrong while it says it's current.
/// `vendor` it doesn't read, but people do commit it.
fn skip_component(name: &str) -> bool {
    cache(name) || (crate::index::skip_dir(name) && name != "vendor")
}

/// Files git tracks where nobody would look for them: in folders with the names above, or in
/// spite of an ignore file.
#[derive(Default)]
pub struct Tracked {
    dirs: HashSet<PathBuf>,
    files: HashSet<PathBuf>,
}

impl Tracked {
    pub fn read(root: &Path) -> Tracked {
        let mut t = Tracked::default();
        let list = |args: &[&str]| git::read(root, args).unwrap_or_default();
        for f in list(&["ls-files", "-z"]).split('\0') {
            let p = Path::new(f);
            if p.parent().is_some_and(|d| d.iter().any(|c| c.to_str().is_some_and(skip_component))) {
                t.add(p, false);
            }
        }
        for f in list(&["ls-files", "-z", "--cached", "--ignored", "--exclude-standard"]).split('\0') {
            t.add(Path::new(f), true);
        }
        t
    }

    fn add(&mut self, file: &Path, ignored: bool) {
        for d in file.ancestors().skip(1) {
            if !d.as_os_str().is_empty() && !self.dirs.insert(d.to_path_buf()) {
                break; // and so the ones above it
            }
        }
        if ignored {
            self.files.insert(file.to_path_buf());
        }
    }
}

/// What the files of a folder are to git.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Folder {
    Kept,
    /// Ignored, but it holds tracked files: only those count.
    TrackedOnly,
    /// A dependency or build folder that no ignore file names: git lists it as one untracked
    /// folder, whatever is in it.
    Unlisted,
    Ignored,
}

/// Ignore files parsed, by their text.
#[derive(Default)]
pub struct Parsed(RefCell<HashMap<blake3::Hash, Arc<Gitignore>>>);

impl Parsed {
    fn read(&self, file: &Path) -> Option<Arc<Gitignore>> {
        let text = std::fs::read_to_string(file).ok()?;
        let mut m = self.0.borrow_mut();
        let gi = m.entry(blake3::hash(text.as_bytes())).or_insert_with(|| {
            // Matched against paths relative to its folder.
            let mut b = GitignoreBuilder::new(".");
            for l in text.lines() {
                let _ = b.add_line(None, l);
            }
            Arc::new(b.build().unwrap_or_else(|_| Gitignore::empty()))
        });
        Some(gi.clone())
    }
}

pub struct Ignores {
    root: PathBuf,
    /// `.git/info/exclude`, shared by all checkouts of the repository.
    exclude: Option<PathBuf>,
    parsed: std::rc::Rc<Parsed>,
    /// Folder → its ignore file. `.git` stands for the exclude file.
    read: RefCell<HashMap<PathBuf, Option<Arc<Gitignore>>>>,
    folders: RefCell<HashMap<PathBuf, Folder>>,
}

impl Ignores {
    pub fn new(root: &Path, repo: &Path, parsed: std::rc::Rc<Parsed>) -> Ignores {
        let git = repo.join(".git");
        Ignores {
            root: root.to_path_buf(),
            exclude: git.is_dir().then(|| git.join("info/exclude")),
            parsed,
            read: RefCell::default(),
            folders: RefCell::default(),
        }
    }

    /// An ignore file, or what git tracks, changed: ask again.
    pub fn forget(&self) {
        self.read.borrow_mut().clear();
        self.folders.borrow_mut().clear();
    }

    fn ignore_file(&self, dir: &Path) -> Option<Arc<Gitignore>> {
        if let Some(gi) = self.read.borrow().get(dir) {
            return gi.clone();
        }
        let gi = if dir == Path::new(".git") {
            self.exclude.as_ref().and_then(|f| self.parsed.read(f))
        } else {
            self.parsed.read(&self.root.join(dir).join(".gitignore"))
        };
        let mut m = self.read.borrow_mut();
        if m.len() >= REMEMBER {
            m.clear();
        }
        m.insert(dir.to_path_buf(), gi.clone());
        gi
    }

    /// Whether a pattern ignores `rel` itself (the folders above it aside): the ignore file
    /// nearest to it decides, then those above, then the exclude file.
    fn matched(&self, rel: &Path, dir: bool) -> bool {
        let near = rel.ancestors().skip(1).filter_map(|d| Some((self.ignore_file(d)?, rel.strip_prefix(d).ok()?)));
        let all = near.chain(self.ignore_file(Path::new(".git")).map(|gi| (gi, rel)));
        for (gi, sub) in all {
            match gi.matched(sub, dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        false
    }

    /// `rel`: a folder, relative to the checkout.
    pub fn folder(&self, rel: &Path, tracked: &Tracked) -> Folder {
        let Some(above) = rel.parent() else { return Folder::Kept };
        if let Some(f) = self.folders.borrow().get(rel) {
            return *f;
        }
        let name = rel.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let holds = tracked.dirs.contains(rel);
        let f = match self.folder(above, tracked) {
            _ if name == ".git" => Folder::Ignored,
            Folder::Kept if self.matched(rel, true) => {
                if holds {
                    Folder::TrackedOnly
                } else {
                    Folder::Ignored
                }
            }
            Folder::Kept if skip_component(name) && !holds => Folder::Unlisted,
            Folder::TrackedOnly if !holds => Folder::Ignored,
            f => f,
        };
        let mut m = self.folders.borrow_mut();
        if m.len() >= REMEMBER {
            m.clear();
        }
        m.insert(rel.to_path_buf(), f);
        f
    }

    /// What a change at `rel` (a file, a folder, or something gone) is to git: Kept, Unlisted or
    /// Ignored.
    pub fn change(&self, rel: &Path, tracked: &Tracked) -> Folder {
        let Some(above) = rel.parent() else { return Folder::Kept };
        if tracked.files.contains(rel) {
            return Folder::Kept;
        }
        match self.folder(above, tracked) {
            Folder::Kept if tracked.dirs.contains(rel) => Folder::Kept,
            Folder::Kept if rel.file_name().is_some_and(|n| n == ".git" || n == ".DS_Store") => Folder::Ignored,
            // It may be gone: tried as both.
            Folder::Kept if self.matched(rel, false) || self.matched(rel, true) => Folder::Ignored,
            Folder::TrackedOnly => Folder::Ignored,
            f => f,
        }
    }

    /// Whether to watch a folder.
    pub fn keep(&self, rel: &Path, tracked: &Tracked) -> bool {
        if rel.starts_with(".git") {
            return keep_git(rel);
        }
        matches!(self.folder(rel, tracked), Folder::Kept | Folder::TrackedOnly)
    }

    /// Git tracks `files` in this checkout. Those that wouldn't be heard about are from now on;
    /// returns whether there were any.
    pub fn learn(&self, files: &[String], tracked: &mut Tracked) -> bool {
        let deaf: Vec<&Path> =
            files.iter().map(Path::new).filter(|f| self.change(f, tracked) != Folder::Kept).collect();
        for f in &deaf {
            tracked.add(f, true);
        }
        !deaf.is_empty()
    }

    /// Whether `rel` is in a folder the code index leaves out by its name.
    pub fn in_skipped(rel: &Path) -> bool {
        rel.iter().any(|c| c.to_str().is_some_and(|c| cache(c) || crate::index::skip_dir(c)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hears_about_what_the_index_reads() {
        let dir = std::env::temp_dir().join(format!("gm-ignores-{}", uuid::Uuid::new_v4().simple()));
        let folders = "src src/bin bin obj coverage src/coverage storybook-static node_modules target dist build vendor \
                       venv .venv __pycache__ .next .turbo .cache .pytest_cache .mypy_cache .ruff_cache .idea";
        let files: Vec<String> = folders.split_whitespace().map(|d| format!("{d}/a.py")).collect();
        for f in &files {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), "a = 1\n").unwrap();
        }
        let idx = crate::index::CodeIndex::build(&dir).unwrap();
        let i = Ignores::new(&dir, &dir, std::rc::Rc::default());
        for f in files.iter().map(Path::new) {
            let read = idx.has_file(&f.to_string_lossy());
            assert_eq!(read, !Ignores::in_skipped(f), "{}", f.display());
            assert!(!read || i.change(f, &Tracked::default()) == Folder::Kept, "{}", f.display());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn knows_what_git_ignores() {
        let dir = std::env::temp_dir().join(format!("gm-ignores-{}", uuid::Uuid::new_v4().simple()));
        let write = |f: &str, t: &str| {
            let p = dir.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        write(".gitignore", "*.log\n/out/\nshelf/\n!/docs/shelf/\n");
        write("docs/.gitignore", "!keep.log\ndraft.md\n");
        write("build/release.sh", "echo");
        write("logs/old.log", "kept on purpose");
        write("out/pinned.txt", "kept on purpose");
        let run = |args: &[&str]| git::run(&dir, args).unwrap();
        run(&["init", "-q", "-b", "main"]);
        run(&["add", "-A"]);
        run(&["add", "-f", "logs/old.log", "out/pinned.txt"]);
        std::fs::write(dir.join(".git/info/exclude"), "scratch/\n").unwrap();
        let mut t = Tracked::read(&dir);
        let i = Ignores::new(&dir, &dir, std::rc::Rc::default());
        let ask = |i: &Ignores, t: &Tracked, p: &str| i.change(Path::new(p), t);
        for p in ["src/a.rs", "docs/keep.log", "docs/shelf/a.md", "build/release.sh", "build/new.sh", ".gitignore"] {
            assert_eq!(ask(&i, &t, p), Folder::Kept, "{p}");
        }
        for p in ["logs/old.log", "out/pinned.txt", "out"] {
            assert_eq!(ask(&i, &t, p), Folder::Kept, "tracked although ignored: {p}");
        }
        for p in ["a.log", "logs/new.log", "out/x.txt", "out/deep/x.txt", "docs/draft.md", "shelf/a", "scratch/n"] {
            assert_eq!(ask(&i, &t, p), Folder::Ignored, "{p}");
        }
        for p in ["src/bin/checkout.rs", "bin/cli.js", "obj/mesh.py", "src/coverage/mod.rs", "vendor/x/x.go"] {
            assert_eq!(ask(&i, &t, p), Folder::Kept, "a new file: {p}");
        }
        assert_eq!(ask(&i, &t, "node_modules/x/index.js"), Folder::Unlisted);
        assert_eq!(ask(&i, &t, "build/node_modules/x.js"), Folder::Unlisted);
        assert!(!i.keep(Path::new("node_modules"), &t) && i.keep(Path::new("build"), &t));
        assert!(i.keep(Path::new("out"), &t) && !i.keep(Path::new("out/deep"), &t));
        assert!(i.keep(Path::new(".git/refs/heads"), &t) && !i.keep(Path::new(".git/objects/ab"), &t));

        // A file added in spite of the ignore file, and an ignore file that changed.
        assert!(i.learn(&["dist/tool.sh".into(), "src/a.rs".into()], &mut t));
        i.forget();
        assert!(!i.learn(&["dist/tool.sh".into()], &mut t));
        assert_eq!(ask(&i, &t, "dist/tool.sh"), Folder::Kept);
        write(".gitignore", "/out/\n");
        i.forget();
        assert_eq!(ask(&i, &t, "a.log"), Folder::Kept);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
