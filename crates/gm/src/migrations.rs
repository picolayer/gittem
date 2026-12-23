//! Database migrations, and two of them after the same parent (G9 in docs/spec/12-generated-code.md).
//!
//! Two branches each add a migration on the head they both started from. Git merges them without a
//! word, both pass CI, and the default branch then has two heads: the deploy fails. The same
//! happens when a branch is rebased and its migration keeps its old parent. This reads what a
//! change adds and what its target has, for Alembic (`down_revision`), Django (`dependencies`),
//! and SQL files ordered by the number or timestamp in their name.
//!
//! A repository may live with several heads: labelled Alembic branches, a second database's
//! history, a fork nobody merges. Only a new fork is reported, never one that is there already, one
//! with a label, or one the same change joins again with a merge migration.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::git;

mod fork;
mod parse;
#[cfg(test)]
mod tests;

pub use fork::{Fork, after_base, between};

/// Migration files read per change: more is a squash or an import, not a step.
const MAX_ADDED: usize = 200;
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Alembic,
    Django,
    /// SQL files run in the order of the number in their name.
    Sql(Sql),
}

/// What runs a folder of numbered SQL files, as far as it matters here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sql {
    Plain,
    /// Names and snapshots are generated: a clash is regenerated, not renamed.
    Drizzle,
    /// These refuse, or silently skip, a migration older than one already applied.
    Flyway,
    Goose,
    GolangMigrate,
    Supabase,
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Tool::Alembic => "Alembic",
            Tool::Django => "Django",
            Tool::Sql(Sql::Plain) => "SQL",
            Tool::Sql(Sql::Drizzle) => "Drizzle",
            Tool::Sql(Sql::Flyway) => "Flyway",
            Tool::Sql(Sql::Goose) => "goose",
            Tool::Sql(Sql::GolangMigrate) => "golang-migrate",
            Tool::Sql(Sql::Supabase) => "Supabase",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Migration {
    pub tool: Tool,
    /// The folder of the history it belongs to: Alembic's environment (which may have several
    /// folders of versions), else the file's own folder.
    pub history: String,
    pub path: String,
    /// Alembic's revision, a Django migration's name, or a SQL file's number without leading zeros.
    pub id: String,
    /// The number or timestamp as written, for tools that go by it.
    pub number: Option<String>,
    /// What a SQL file is called besides its number and direction: `up` and `down` are one migration.
    pub title: String,
    /// What it comes after: (app label, name) for Django, else ("", revision).
    pub after: Vec<(String, String)>,
    /// Starts a branch on purpose (Alembic's `branch_labels`).
    pub labelled: bool,
    /// A squash standing in for others (Django's `replaces`).
    pub replaces: bool,
}

/// Whether a path could be a migration, before its text is read.
pub fn candidate(path: &str) -> bool {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    if file.ends_with(".py") {
        let dir = dir.to_ascii_lowercase();
        return file != "__init__.py" && ["migrat", "version", "alembic", "revision"].iter().any(|w| dir.contains(w));
    }
    parse::number(file).is_some()
}

/// What a change does to migrations.
#[derive(Debug, Clone, Default)]
pub struct Change {
    pub added: Vec<Migration>,
    /// Paths it deletes: a squash takes the place of what it removes.
    pub removed: HashSet<String>,
    /// Ones the base has, as it rewrites them: putting a migration in the middle gives the next
    /// one a new parent.
    pub edited: Vec<Migration>,
}

impl Change {
    /// `added`, with what the diff from `mb` to `commit` (none: the files on disk) deletes and edits.
    pub fn new(root: &Path, mb: &str, commit: Option<&str>, added: Vec<Migration>) -> Change {
        if added.is_empty() {
            return Change::default();
        }
        let mut args = vec!["diff", "--name-status", "--no-renames", "--diff-filter=DM", "-z", mb];
        args.extend(commit);
        let out = git::read(root, &args).unwrap_or_default();
        let mut parts = out.split('\0');
        let (mut removed, mut edited) = (HashSet::new(), Vec::new());
        while let (Some(status), Some(path)) = (parts.next(), parts.next()) {
            match status {
                _ if !candidate(path) => {}
                "D" => drop(removed.insert(path.to_string())),
                _ => edited.push(path),
            }
        }
        let edited = match commit {
            _ if edited.is_empty() => vec![],
            Some(c) => self::added(root, c, &edited, |p| git::read(root, &["show", &format!("{c}:{p}")])),
            None => added_on_disk(root, &edited),
        };
        Change { added, removed, edited }
    }

    /// `base` as this change leaves it.
    pub fn left_of(&self, base: &[Migration]) -> Vec<Migration> {
        base.iter()
            .filter(|m| !self.removed.contains(&m.path))
            .map(|m| self.edited.iter().find(|e| e.path == m.path).unwrap_or(m).clone())
            .collect()
    }
}

/// The migrations among files a change adds. `root` is a checkout or its repository, `commit` one
/// it can read, for what stands around the files; `read` gives a file's text.
pub fn added(root: &Path, commit: &str, paths: &[&str], read: impl Fn(&str) -> Option<String>) -> Vec<Migration> {
    let new: HashSet<&str> = paths.iter().copied().collect();
    let around = Around { root, commit, new: &new, seen: Default::default() };
    paths.iter().filter(|p| candidate(p)).take(MAX_ADDED).filter_map(|p| parse::parse(p, &read(p)?, &around)).collect()
}

/// [`added`], for files on disk under `root`.
pub fn added_on_disk(root: &Path, paths: &[&str]) -> Vec<Migration> {
    added(root, "HEAD", paths, |p| {
        let f = root.join(p);
        std::fs::metadata(&f)
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES)
            .then(|| std::fs::read_to_string(f).ok())?
    })
}

/// What a migration's surroundings say about it: the files next to it, committed or new.
struct Around<'a> {
    root: &'a Path,
    commit: &'a str,
    new: &'a HashSet<&'a str>,
    /// Each question is asked once per change: a `git` process each.
    seen: std::cell::RefCell<HashMap<String, Option<String>>>,
}

impl Around<'_> {
    /// The first of `paths` that exists.
    fn first(&self, paths: &[String]) -> Option<String> {
        if let Some(p) = paths.iter().find(|p| self.new.contains(p.as_str())) {
            return Some(p.clone());
        }
        let key = paths.join("\n");
        if let Some(v) = self.seen.borrow().get(&key) {
            return v.clone();
        }
        let mut args = vec!["ls-tree", "--name-only", "-z", "--full-tree", self.commit, "--"];
        args.extend(paths.iter().map(String::as_str));
        let out = git::read(self.root, &args).unwrap_or_default();
        let there: HashSet<&str> = out.split('\0').collect();
        let v = paths.iter().find(|p| there.contains(p.as_str())).cloned();
        self.seen.borrow_mut().insert(key, v.clone());
        v
    }

    /// Whether a file matching `files` has a line matching `pattern`.
    fn says(&self, pattern: &str, files: &[&str]) -> bool {
        let key = format!("\0{pattern}\0{}", files.join("\0"));
        if let Some(v) = self.seen.borrow().get(&key) {
            return v.is_some();
        }
        let mut args = vec!["grep", "-qiE", "-e", pattern, self.commit, "--"];
        args.extend(files);
        let v = git::read(self.root, &args).is_some();
        self.seen.borrow_mut().insert(key, v.then(String::new));
        v
    }
}

/// The migrations `commit` has in the history `like` belongs to. Remembered by content: a base that
/// moves without a new migration is read once.
pub fn at(root: &Path, commit: &str, like: &Migration) -> Arc<Vec<Migration>> {
    type Seen = HashMap<String, (blake3::Hash, Arc<Vec<Migration>>)>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let folder = if like.history.is_empty() { String::new() } else { format!("{}/", like.history) };
    let mut args = vec!["ls-tree", "-z", "--full-tree"];
    // An Alembic environment has its versions in folders below; the others are one folder.
    if like.tool == Tool::Alembic {
        args.push("-r");
    }
    args.push(commit);
    if !folder.is_empty() {
        args.extend(["--", folder.as_str()]);
    }
    let list = git::read(root, &args).unwrap_or_default();
    let key = format!("{}\0{}\0{:?}", root.display(), like.history, like.tool);
    let sum = blake3::hash(list.as_bytes());
    if let Some((s, v)) = SEEN.lock().unwrap().get_or_insert_default().get(&key)
        && *s == sum
    {
        return v.clone();
    }
    // "<mode> blob <oid>\t<path>"
    let files: Vec<(&str, &str)> = list
        .split('\0')
        .filter_map(|l| {
            let (meta, path) = l.split_once('\t')?;
            Some((meta.split(' ').nth(2)?, path))
        })
        .filter(|(_, p)| match like.tool {
            Tool::Sql(_) => parse::number(p.rsplit('/').next().unwrap_or(p)).is_some(),
            _ => p.ends_with(".py") && !p.ends_with("__init__.py"),
        })
        .collect();
    let found: Vec<Migration> = match like.tool {
        // The name says it all.
        Tool::Sql(kind) => files.iter().filter_map(|(_, p)| parse::sql(p, kind)).collect(),
        tool => {
            let texts = crate::index::read_blobs(root, files.iter().map(|(o, _)| *o)).unwrap_or_default();
            files
                .iter()
                .zip(texts)
                .filter_map(|((_, p), t)| match tool {
                    Tool::Alembic => parse::alembic(p, &t?, &like.history),
                    _ => parse::django(p, &t?),
                })
                .collect()
        }
    };
    let found = Arc::new(found);
    let mut seen = SEEN.lock().unwrap();
    let seen = seen.get_or_insert_default();
    if seen.len() > 500 {
        seen.clear();
    }
    seen.insert(key, (sum, found.clone()));
    found
}

/// A change's migrations by the history they belong to.
pub fn by_history(all: &[Migration]) -> BTreeMap<&str, Vec<&Migration>> {
    let mut out: BTreeMap<&str, Vec<&Migration>> = BTreeMap::new();
    for m in all {
        out.entry(m.history.as_str()).or_default().push(m);
    }
    out
}

/// The migrations a checkout adds that its base already has something in place of, with what to
/// change: for `gm base`, and an agent about to stop. Uncommitted and untracked files count.
pub fn against_base(root: &Path, base: &str) -> Vec<Fork> {
    let Some(sha) = git::read_trimmed(root, &["rev-parse", "--verify", "--quiet", &format!("{base}^{{commit}}")])
    else {
        return vec![];
    };
    let Some(mb) = git::read_trimmed(root, &["merge-base", "HEAD", &sha]) else { return vec![] };
    let mut paths =
        git::read(root, &["diff", "--name-only", "--no-renames", "--diff-filter=A", "-z", &mb]).unwrap_or_default();
    paths.push_str(&git::read(root, &["ls-files", "-z", "--others", "--exclude-standard"]).unwrap_or_default());
    let paths: Vec<&str> = paths.split('\0').filter(|p| candidate(p)).collect();
    if paths.is_empty() {
        return vec![];
    }
    forks(root, &sha, &Change::new(root, &mb, None, added_on_disk(root, &paths)))
}

/// Every fork `mine` makes in the histories `base` has.
fn forks(root: &Path, base: &str, mine: &Change) -> Vec<Fork> {
    let all = by_history(&mine.added);
    all.values().flat_map(|m| after_base(m, &mine.left_of(&at(root, base, m[0])))).collect()
}
