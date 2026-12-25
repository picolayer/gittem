//! Snapshots of a checkout's uncommitted work: taken before a command that throws it away and at
//! the end of a turn that changed files, kept a few days, and put back with `gm worktree back`.
//!
//! One is a commit on a hidden ref, `refs/gittem/snapshots/<checkout>/<id>`. Its tree is the files
//! as they were, byte for byte (no filters), its message says the rest as JSON ([`Snapshot`]), and
//! its parents keep what else it needs from git's collection: HEAD, the index, stashes. It is
//! written with an index of its own, so the checkout's index, stash and branch aren't touched.

mod back;
mod lost;
pub mod risky;
mod state;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

pub use back::back;
pub use lost::{notes_after, take_before};
use state::{Git, State};

const REFS: &str = "refs/gittem/snapshots";
/// A file larger than this is left out, and named.
const FILE_MAX: u64 = 10 << 20;
/// One snapshot keeps at most this much of files, and this many.
const TOTAL_MAX: u64 = 100 << 20;
const FILES_MAX: usize = 10_000;
/// Kept this long, and this much of all of a repository's together, unless `[worktrees]` says.
const DAYS: u64 = 3;
const MB: u64 = 500;

/// A file with uncommitted changes, as it was in the checkout.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct File {
    pub path: String,
    /// None: it was deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oid: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    size: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A file the snapshot doesn't have.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LeftOut {
    pub path: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stash {
    oid: String,
    pub message: String,
}

/// Why one was taken.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Why {
    /// `command`, `turn` or `back`.
    pub kind: String,
    /// The command it was taken before; for `back`, the snapshot gone back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    pub id: String,
    /// The checkout.
    pub path: PathBuf,
    /// Milliseconds since 1970.
    pub at: u64,
    #[serde(flatten)]
    pub why: Why,
    #[serde(flatten)]
    state: State,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stashes: Vec<Stash>,
}

impl Snapshot {
    pub fn left_out(&self) -> &[LeftOut] {
        &self.state.left_out
    }

    fn refname(&self) -> String {
        format!("{REFS}/{}/{}", key(&self.path), self.id)
    }

    /// Why it was taken, for people: "before `git reset --hard`".
    pub fn reason(&self) -> String {
        match (self.why.kind.as_str(), &self.why.before) {
            ("command", Some(c)) => format!("before `{c}`"),
            ("back", Some(id)) => format!("before going back to {id}"),
            _ => "end of a turn".into(),
        }
    }
}

/// The part of a ref's name that says which checkout.
fn key(root: &Path) -> String {
    let p = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    blake3::hash(p.to_string_lossy().as_bytes()).to_hex()[..12].to_string()
}

/// Days and megabytes a repository's snapshots are kept; 0 days: none are taken.
fn limits(root: &Path) -> (u64, u64) {
    let cfg = crate::config::section(root, None, crate::config::Section::Worktrees)
        .ok()
        .flatten()
        .and_then(|t| crate::worktree::snapshot_limits(&t))
        .unwrap_or_default();
    (cfg.0.unwrap_or(DAYS), cfg.1.unwrap_or(MB))
}

/// Which changes are reason enough to take one.
pub enum When<'a> {
    Always,
    /// Something isn't committed.
    Changed,
    /// Something in one of these files or folders (absolute) isn't committed.
    Under(&'a [PathBuf]),
    /// There is a stash, or changes the same command line may stash first.
    Stashed,
}

impl When<'_> {
    fn enough(&self, git: &Git, listed: &[(String, String)], stashes: &[Stash]) -> bool {
        match self {
            When::Always => true,
            When::Changed => !listed.is_empty(),
            When::Under(dirs) => listed.iter().any(|(_, p)| dirs.iter().any(|d| git.root.join(p).starts_with(d))),
            When::Stashed => !stashes.is_empty() || !listed.is_empty(),
        }
    }
}

/// Take a snapshot of the checkout at `root`. None when there is nothing to keep, or snapshots are
/// off. The same state twice is one snapshot: a command it was last taken before replaces the
/// reason it had, a turn that ends leaves it as it is.
/// `stashes`: keep those too.
pub fn take(root: &Path, why: Why, when: When, stashes: bool) -> Result<Option<Snapshot>> {
    let (days, mb) = limits(root);
    if days == 0 {
        return Ok(None);
    }
    let taken = take_with(root, why, when, stashes, &[])?;
    if taken.is_some() {
        drop_old(root, days, mb)?;
    }
    Ok(taken)
}

/// `also`: files to have even when git ignores them.
fn take_with(root: &Path, why: Why, when: When, stashes: bool, also: &[String]) -> Result<Option<Snapshot>> {
    let root = root.canonicalize()?;
    let git = Git::new(&root, false)?;
    let stashes = if stashes { git.stashes() } else { vec![] };
    let listed = git.status()?;
    if !when.enough(&git, &listed, &stashes) {
        return Ok(None);
    }
    // A file that went away since it was listed: once more, with what is there now.
    let state = git.state(listed, also).or_else(|_| git.state(git.status()?, also))?;
    let mut s = Snapshot { id: String::new(), path: root.clone(), at: crate::sysdetect::now_ms(), why, state, stashes };
    let same = of(&root).into_iter().find(|o| o.state == s.state && o.stashes == s.stashes);
    if let Some(old) = same {
        if s.why.kind == "turn" {
            return Ok(Some(old));
        }
        s.id = old.id;
    }
    let commit = git.commit(&s)?;
    if s.id.is_empty() {
        s.id = commit[..8].to_string();
        // Two that begin alike are as good as impossible, and must not replace each other.
        if git.exists(&s.refname()) {
            s.id = commit[..16].to_string();
        }
    }
    git.run(None, &["update-ref", &s.refname(), &commit], None)?;
    Ok(Some(s))
}

/// The repository's snapshots under `refs`, newest first.
fn read(root: &Path, refs: &str) -> Vec<Snapshot> {
    let format = "--format=%(refname)%00%(contents:body)%00";
    let out = crate::git::command(root).args(["for-each-ref", format, refs]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let mut parts = text.split('\0');
    let mut all = Vec::new();
    while let (Some(name), Some(body)) = (parts.next(), parts.next()) {
        if let Ok(mut s) = serde_json::from_str::<Snapshot>(body.trim()) {
            s.id = name.trim().rsplit('/').next().unwrap_or("").to_string();
            all.push(s);
        }
    }
    all.sort_by_key(|s| std::cmp::Reverse(s.at));
    all
}

/// The snapshots of one checkout, newest first.
pub fn of(root: &Path) -> Vec<Snapshot> {
    read(root, &format!("{REFS}/{}/", key(root)))
}

/// Drop the snapshots older than `days`, and the oldest past `mb` of files, in the whole
/// repository. Git deletes what only they held at a later `gc`.
fn drop_old(root: &Path, days: u64, mb: u64) -> Result<usize> {
    let since = crate::sysdetect::now_ms().saturating_sub(days * 86_400_000);
    let mut seen = HashSet::new();
    let mut size = 0;
    let mut gone = String::new();
    for (i, s) in read(root, &format!("{REFS}/")).iter().enumerate() {
        let mut new = |f: &&File| f.oid.as_ref().is_some_and(|o| seen.insert(o.clone()));
        size += s.state.files.iter().filter(|f| new(f)).map(|f| f.size).sum::<u64>();
        if s.at < since || (i > 0 && size > mb << 20) {
            gone += &format!("delete {}\n", s.refname());
        }
    }
    if !gone.is_empty() {
        state::pipe(crate::git::command(root).args(["update-ref", "--stdin"]), gone.as_bytes())?;
    }
    Ok(gone.lines().count())
}

/// Drop what is past the repository's limits (the hub, now and then).
pub fn clean(root: &Path) -> usize {
    let (days, mb) = limits(root);
    drop_old(root, days, mb).unwrap_or(0)
}

/// What going back would do to a file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Differs {
    pub path: String,
    /// `changes`, `returns` or `goes`.
    pub how: &'static str,
}

/// A snapshot, and how it differs from the checkout now.
#[derive(Debug, Serialize)]
pub struct Listed {
    pub id: String,
    pub at: u64,
    pub reason: String,
    #[serde(flatten)]
    pub why: Why,
    pub branch: Option<String>,
    pub head: Option<String>,
    /// HEAD was at another commit.
    pub head_moved: bool,
    /// Files with uncommitted changes in it.
    pub files: usize,
    pub differs: Vec<Differs>,
    /// Files that differ, also past the ones listed.
    pub differ: usize,
    pub left_out: Vec<LeftOut>,
    pub stashes: Vec<Stash>,
}

/// Each checkout's snapshots compared with it now, newest first.
pub fn compared(root: &Path) -> Result<Vec<Listed>> {
    let all = of(root);
    if all.is_empty() {
        return Ok(vec![]);
    }
    let root = root.canonicalize()?;
    // Its objects go to a folder that is deleted after: a look leaves nothing in the repository.
    let git = Git::new(&root, true)?;
    let now = git.state(git.status()?, &[])?;
    all.into_iter()
        .map(|s| {
            let diff = git.diff(&now.work, &s.state.work)?;
            let left = |p: &str| now.left_out.iter().chain(&s.state.left_out).any(|l| l.path == p);
            let differs: Vec<Differs> = diff
                .into_iter()
                .filter(|d| !d.is_submodule() && !left(&d.path))
                .map(|d| {
                    let how = match d.gone() {
                        true => "goes",
                        false if d.is_new() => "returns",
                        false => "changes",
                    };
                    Differs { how, path: d.path }
                })
                .collect();
            Ok(Listed {
                reason: s.reason(),
                head_moved: s.state.head != now.head,
                branch: s.state.branch.clone(),
                head: s.state.head.clone(),
                files: s.state.files.len(),
                differ: differs.len(),
                differs: differs.into_iter().take(200).collect(),
                left_out: s.state.left_out.clone(),
                stashes: s.stashes,
                id: s.id,
                at: s.at,
                why: s.why,
            })
        })
        .collect()
}

/// The snapshot of this checkout whose id begins with `id`.
fn find(root: &Path, id: &str) -> Result<Snapshot> {
    let mut hits: Vec<Snapshot> = of(root).into_iter().filter(|s| !id.is_empty() && s.id.starts_with(id)).collect();
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => match read(root, &format!("{REFS}/")).iter().find(|s| !id.is_empty() && s.id.starts_with(id)) {
            Some(s) => bail!("snapshot {id} is of {}: run this there", s.path.display()),
            None => bail!("no snapshot {id} here: `gm worktree snapshots` lists them"),
        },
        n => bail!("{n} snapshots begin with {id}: give more of it"),
    }
}

/// The checkout a command given in `dir` is about.
pub fn checkout(dir: &Path) -> Result<PathBuf> {
    let top = crate::git::read_trimmed(dir, &["rev-parse", "--show-toplevel"]).filter(|t| !t.is_empty());
    PathBuf::from(top.ok_or_else(|| anyhow!("{} is not in a git checkout", dir.display()))?)
        .canonicalize()
        .context("the checkout")
}

/// A path given in `cwd`, from the top of the checkout.
pub fn inside(root: &Path, cwd: &Path, path: &Path) -> Result<String> {
    let cwd = cwd.canonicalize()?;
    let mut at = PathBuf::new();
    for c in cwd.join(path).components() {
        match c {
            std::path::Component::ParentDir => drop(at.pop()),
            std::path::Component::CurDir => {}
            c => at.push(c),
        }
    }
    // The folder it is in, or the nearest one there is, by its real name. Not the file's own: it
    // may be a link, or gone, which is why somebody asks.
    let real = |up: &Path| Some(up.canonicalize().ok()?.join(at.strip_prefix(up).ok()?));
    let full = at.ancestors().skip(1).find_map(real).unwrap_or_else(|| at.clone());
    let rel = full.strip_prefix(root).map_err(|_| anyhow!("{} is not in {}", path.display(), root.display()))?;
    Ok(rel.to_string_lossy().into_owned())
}

/// The list as `gm worktree snapshots` prints it.
pub fn print(all: &[Listed]) -> String {
    use std::fmt::Write;
    if all.is_empty() {
        return "no snapshots of this checkout\n".into();
    }
    let now = crate::sysdetect::now_ms();
    let ago = |at: u64| match now.saturating_sub(at) / 60_000 {
        0 => "just now".to_string(),
        m if m < 60 => format!("{m} min ago"),
        m if m < 48 * 60 => format!("{} h ago", m / 60),
        m => format!("{} days ago", m / 1440),
    };
    let mut out = String::new();
    for s in all {
        let who = match (&s.why.agent, &s.why.session) {
            (Some(a), Some(id)) => format!("  ({a} {})", id.get(..8).unwrap_or(id)),
            (Some(a), None) => format!("  ({a})"),
            _ => String::new(),
        };
        let _ = writeln!(out, "{}  {:<11} {}{who}", s.id, ago(s.at), s.reason);
        let mut what = Vec::new();
        if s.differ > 0 {
            let shown: Vec<String> = s.differs.iter().take(4).map(|d| format!("{} {}", d.path, d.how)).collect();
            let more = if s.differ > 4 { format!(" and {} more", s.differ - 4) } else { String::new() };
            what.push(format!("going back: {}{more}", shown.join(", ")));
        }
        if s.head_moved {
            let at = s.head.as_deref().map_or("no commit", |h| h.get(..10).unwrap_or(h));
            what.push(format!("{} was at {at}", s.branch.as_deref().unwrap_or("HEAD")));
        }
        for x in &s.stashes {
            what.push(format!("has the stash \"{}\"", x.message));
        }
        if what.is_empty() {
            what.push("the files are the same now".into());
        }
        let _ = writeln!(out, "          {}", what.join("; "));
        for l in &s.left_out {
            let _ = writeln!(out, "          without {}: {}", l.path, l.why);
        }
    }
    out
}

type Merging = BTreeMap<String, String>;
