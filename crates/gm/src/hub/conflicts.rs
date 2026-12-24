//! Conflicts before they happen.
//!
//! Every piece of in-flight work (each worktree with its uncommitted changes, each open pull
//! request whose branch we have) is diffed against its merge base with the default branch. Line
//! ranges of the base version that two pieces of work both change mean a textual conflict when the
//! second one merges; the same lines changed on the default branch since a branch started mean it
//! will conflict on rebase. Files many pieces of work touch at once are hotspots, with advice on
//! how to stop them conflicting (lockfiles, changelogs, registries, migrations).
//!
//! A piece of work that removes a definition another one starts using breaks the second when
//! both merge ([`breaks`]), and two that each add a migration after the same one leave the
//! database's history with two heads ([`migrations`]).
//!
//! Everything is read-only: `git diff` and `git merge-base`, with optional locks off, so watching
//! someone's checkouts never touches them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;

pub mod breaks;
mod generated;
mod merge;
pub mod migrations;
pub mod now;

pub use breaks::{Break, Uses};

use super::worktrees::Worktree;
use crate::forge::ChangeRequest;
use crate::git;
use crate::gitstate;
use crate::text::hash;

/// Above this many changed files a piece of work is a mass change (a rename, a reformat): it's
/// listed with its files but not diffed line by line.
const MAX_FILES_FOR_HUNKS: usize = 1500;
/// Untracked files whose lines are read for the names they use, and the size of each.
const MAX_UNTRACKED_READ: usize = 200;
const MAX_UNTRACKED_BYTES: u64 = 256 * 1024;
/// Hunks this close (in lines) conflict: git merges changes with an unchanged line between them,
/// and conflicts on overlapping or touching ones.
const NEAR: u32 = 1;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Work {
    /// Worktree path, or `pr:<number>`.
    pub id: String,
    /// worktree | pull_request
    pub kind: &'static str,
    pub branch: Option<String>,
    pub label: String,
    pub agent: Option<String>,
    pub pr: Option<u64>,
    pub main: bool,
    pub active: bool,
    pub files: usize,
    pub mass_change: bool,
    /// The branch it merges into: its pull request's base, else the closest long-lived branch.
    pub target: String,
    /// Files where the default branch changed the same lines since this work started.
    pub base_conflicts: Vec<String>,
    /// Files the default branch also changed (other lines): a rebase now is cheap.
    pub base_touched: usize,
    pub behind: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileOverlap {
    pub path: String,
    /// lines: the same (or touching) lines changed on both sides, a conflict; added: both add
    /// the file, differently; rebase: overlapping, but one side already conflicts with its target
    /// there, so rebasing comes first; whole: a file git can't merge (an image, or one marked so
    /// in `.gitattributes`), changed differently; file: different parts of one file, merges cleanly.
    pub kind: &'static str,
    /// First overlapping ranges (base line numbers), a and b.
    pub ranges: Vec<[u32; 4]>,
}

impl FileOverlap {
    /// Whether the second of the two to merge stops here.
    pub fn conflicts(&self) -> bool {
        matches!(self.kind, "lines" | "added" | "whole")
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Overlap {
    pub a: String,
    pub b: String,
    /// high: a conflict; low: same files only.
    pub risk: &'static str,
    pub files: Vec<FileOverlap>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hotspot {
    pub path: String,
    pub work: Vec<String>,
    /// lockfile | changelog | generated | registry | migration | file
    pub kind: &'static str,
    pub advice: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ConflictReport {
    pub base: Option<String>,
    pub work: Vec<Work>,
    pub overlaps: Vec<Overlap>,
    pub hotspots: Vec<Hotspot>,
    /// Generated files several change, written again after the merge: no conflict.
    pub regenerated: Vec<generated::Regenerated>,
    /// path → ids of work changing it, for "who else is editing this file".
    pub in_flight: BTreeMap<String, Vec<String>>,
    /// Work that removes a definition other work starts using.
    pub breaks: Vec<Break>,
    /// Pairs of work that each add a definition of the same new name.
    pub twins: Vec<breaks::Twin>,
    /// Migrations two pieces of work, or one and its target, put in the same place.
    pub migrations: Vec<migrations::Clash>,
    /// Per piece of work, the names its added lines use and define.
    #[serde(skip)]
    pub uses: HashMap<String, Arc<Uses>>,
    pub computed_at: u64,
    pub duration_ms: u64,
}

type Range = (u32, u32, u64);

/// One diffed piece of work: changed files → changed base ranges (empty: whole file / added).
#[derive(Clone, Default)]
struct Diff {
    /// file → (first, last, hash of the hunk's text) in base line numbers.
    files: HashMap<String, Vec<Range>>,
    /// Files this work adds → hash of what it adds.
    added: HashMap<String, u64>,
    /// Files → hash of the blob id they have after the change.
    ids: HashMap<String, u64>,
    /// Files with no lines to compare.
    binary: HashSet<String>,
    deleted: HashSet<String>,
    /// Old → new name. `files` has what changed in them under the old one.
    renamed: HashMap<String, String>,
    mass: bool,
    merge_base: Option<String>,
    target: Option<String>,
    /// Per file, (old start, old count, new start, new count) of each hunk: to move line numbers
    /// from the old side to the new.
    moves: HashMap<String, Vec<(u32, u32, u32, u32)>>,
    /// What its removed lines define (and its added lines don't again), and what its added lines
    /// use and define. Shared with the report.
    names: Arc<Uses>,
    /// The database migrations it adds, and those it deletes.
    migrations: crate::migrations::Change,
}

/// A base line number after the changes in `moves` (old → new side).
fn shift(line: u32, moves: &[(u32, u32, u32, u32)]) -> u32 {
    let mut delta: i64 = 0;
    for &(os, oc, ns, nc) in moves {
        let before = if oc == 0 { os < line } else { os + oc - 1 < line };
        if before {
            // The first old line after the hunk becomes the first new line after it.
            let old_next = if oc == 0 { os + 1 } else { os + oc };
            delta = (ns + nc) as i64 - old_next as i64;
        } else if oc > 0 && os <= line {
            // Inside a hunk the target changed: its start in the new numbering.
            return ns;
        } else {
            break;
        }
    }
    (line as i64 + delta).max(0) as u32
}

/// The path in `a/<path> b/<path>`, the same on both sides (a rename's header has other lines
/// that name it).
fn header_path(rest: &str) -> Option<String> {
    let half = rest.len().checked_sub(1)? / 2;
    let (a, b) = (rest.get(..half)?, rest.get(half + 1..)?);
    let path = git::diff_path(b, "b/")?;
    (git::diff_path(a, "a/")? == path).then_some(path)
}

/// `@@ -a,b +c,d @@` hunks of a `-U0` diff → per file, base line ranges, each with a hash of
/// its text (the same change made on two branches, by a cherry-pick or a stacked PR, merges
/// cleanly and isn't a conflict).
fn parse_hunks(diff: &str, into: &mut Diff) {
    let mut file: Option<String> = None;
    let mut new_file = false;
    // Between a file's first line and its first hunk.
    let mut header = false;
    let mut body = String::new();
    let mut cur: Option<(u32, u32)> = None;
    // The new side's line of the next added line.
    let mut line = 0u32;
    // The top-level line the hunk is under (`@@ … @@ const (`), then the last one it changes.
    let mut block = String::new();
    let flush =
        |into: &mut Diff, file: &Option<String>, new_file: bool, cur: &mut Option<(u32, u32)>, body: &mut String| {
            if let Some(f) = file {
                if new_file {
                    let id = into.ids.get(f).copied();
                    into.added.insert(f.clone(), id.unwrap_or_else(|| hash(body)));
                } else if let Some((a, b)) = cur.take() {
                    into.files.entry(f.clone()).or_default().push((a, b, hash(body)));
                }
            }
            *cur = None;
            body.clear();
        };
    for l in diff.lines() {
        if let Some(rest) = l.strip_prefix("diff --git ") {
            flush(into, &file, new_file, &mut cur, &mut body);
            file = header_path(rest);
            new_file = false;
            header = true;
            if let Some(f) = &file {
                into.files.entry(f.clone()).or_default();
            }
        } else if header && !l.starts_with("@@ -") {
            if l.starts_with("new file mode") {
                new_file = true;
            } else if let Some(old) = l.strip_prefix("rename from ") {
                file = git::diff_path(old, "");
                into.files.entry(file.clone().unwrap_or_default()).or_default();
            } else if let (Some(new), Some(f)) = (l.strip_prefix("rename to "), &file) {
                into.renamed.insert(f.clone(), git::diff_path(new, "").unwrap_or_default());
            } else if let Some(f) = &file {
                if let Some((_, id)) = l.strip_prefix("index ").and_then(|ids| ids.split_once("..")) {
                    into.ids.insert(f.clone(), hash(id.split(' ').next().unwrap_or(id)));
                } else if l.starts_with("deleted file mode") {
                    into.deleted.insert(f.clone());
                } else if l.starts_with("Binary files ") {
                    into.binary.insert(f.clone());
                }
            }
        } else if let (Some(rest), Some(_)) = (l.strip_prefix("@@ -"), &file) {
            header = false;
            if !new_file {
                flush(into, &file, new_file, &mut cur, &mut body);
            }
            let mut parts = rest.split_whitespace();
            let old = parts.next().unwrap_or("");
            let new = parts.next().unwrap_or("").trim_start_matches('+');
            let mut it = old.split(',');
            let start: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let count: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
            let mut nt = new.split(',');
            let ns: u32 = nt.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let nc: u32 = nt.next().and_then(|x| x.parse().ok()).unwrap_or(1);
            if let Some(f) = &file {
                into.moves.entry(f.clone()).or_default().push((start, count, ns, nc));
            }
            line = ns;
            block = rest.split_once("@@").map_or("", |(_, ctx)| ctx.trim_start()).to_string();
            cur = Some(if count == 0 { (start, start) } else { (start, start + count - 1) });
        } else if l.starts_with('+') || l.starts_with('-') {
            body.push_str(l);
            body.push('\n');
            if let Some(f) = &file {
                Arc::make_mut(&mut into.names).read(f, l, line, &block);
            }
            if breaks::top_level(&l[1..]) {
                block = l[1..].to_string();
            }
            if l.starts_with('+') {
                line += 1;
            }
        }
    }
    flush(into, &file, new_file, &mut cur, &mut body);
    Arc::make_mut(&mut into.names).settle();
}

/// A new file's lines, read as a diff that adds them all. Binary and large files are skipped.
fn read_new_file(path: &Path, rel: &str, names: &mut breaks::Uses) {
    if std::fs::metadata(path).map_or(true, |m| !m.is_file() || m.len() > MAX_UNTRACKED_BYTES) {
        return;
    }
    let Ok(text) = std::fs::read_to_string(path) else { return };
    if text.contains('\0') {
        return;
    }
    let mut block = "";
    for (n, l) in text.lines().enumerate() {
        names.read(rel, &format!("+{l}"), n as u32 + 1, block);
        if breaks::top_level(l) {
            block = l;
        }
    }
}

fn diff_range(dir: &Path, from: &str, to: Option<&str>, paths: &[String]) -> Diff {
    let mut d = Diff::default();
    let mut args: Vec<&str> = vec!["diff", "--name-only", "--no-renames", from];
    if let Some(t) = to {
        args.push(t);
    }
    if !paths.is_empty() {
        args.push("--");
        args.extend(paths.iter().map(|s| s.as_str()));
    }
    let names = git::read(dir, &args).unwrap_or_default();
    let count = names.lines().count();
    if count > MAX_FILES_FOR_HUNKS {
        d.mass = true;
        for n in names.lines() {
            d.files.insert(n.to_string(), vec![]);
        }
        return d;
    }
    if count == 0 {
        return d;
    }
    let mut args: Vec<&str> = vec!["diff", "-U0", "--full-index", "--no-renames", from];
    if let Some(t) = to {
        args.push(t);
    }
    if !paths.is_empty() {
        args.push("--");
        args.extend(paths.iter().map(|s| s.as_str()));
    }
    parse_hunks(&git::read(dir, &args).unwrap_or_default(), &mut d);
    merge::read_hidden(dir, from, to, &mut d);
    if !d.added.is_empty() {
        merge::follow_renames(dir, from, to, paths, &mut d);
    }
    d
}

/// What the checkout at `dir` changed since `from`, uncommitted changes included. Git is asked
/// about the changed files only: else it looks at every file of the checkout, twice.
fn diff_checkout(dir: &Path, from: &str) -> Diff {
    match gitstate::changed_since(dir, from) {
        Some(files) if files.is_empty() => Diff::default(),
        Some(files) if files.len() <= MAX_FILES_FOR_HUNKS => diff_range(dir, from, None, &files),
        _ => diff_range(dir, from, None, &[]),
    }
}

fn near(a: Range, b: Range) -> bool {
    a.0 <= b.1 + NEAR && b.0 <= a.1 + NEAR
}

fn overlap_ranges(a: &[Range], b: &[Range]) -> Vec<[u32; 4]> {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            // The very same edit on both sides merges cleanly.
            if x == y {
                continue;
            }
            if near(*x, *y) {
                out.push([x.0, x.1, y.0, y.1]);
                if out.len() >= 5 {
                    return out;
                }
            }
        }
    }
    out
}

/// The base moved under a checkout's change: since the branch started, its base changed the same
/// lines (or added the same new file differently).
#[derive(Debug, Clone)]
pub struct BaseMoved {
    /// The ref, e.g. `origin/main`.
    pub base: String,
    pub base_sha: String,
    /// Commits on the base the checkout doesn't have.
    pub behind: u64,
    /// Files where merging the base conflicts with the change, uncommitted edits included.
    pub files: Vec<String>,
}

/// For one checkout, read now rather than from the last report: whether merging its base would
/// conflict with the change, as the report's `base_conflicts` measures it. None when the checkout
/// isn't behind, or nothing conflicts.
pub fn base_moved(root: &Path) -> Option<BaseMoved> {
    let base = crate::branches::base(root)?.name;
    let head = git::read_trimmed(root, &["rev-parse", "HEAD"])?;
    let base_sha = git::read_trimmed(root, &["rev-parse", &base])?;
    let mb = git::read_trimmed(root, &["merge-base", &head, &base_sha])?;
    if mb == base_sha {
        return None;
    }
    // The change: committed and uncommitted, against where it started.
    let ours = diff_range(root, &mb, None, &[]);
    if ours.mass || ours.files.is_empty() {
        return None;
    }
    let mut paths: Vec<String> = ours.files.keys().cloned().collect();
    paths.sort();
    let mut theirs = diff_range(root, &mb, Some(&base_sha), &paths);
    merge::follow_renames(root, &mb, Some(&base_sha), &[], &mut theirs);
    paths.retain(|f| theirs.files.contains_key(f));
    let attributes = merge::Attributes::of(root, &paths.iter().map(String::as_str).collect::<Vec<_>>());
    paths.retain(|f| merge::meet(&ours, &theirs, f, &attributes).is_some_and(|m| m.conflicts()));
    let mut files = paths;
    if files.is_empty() {
        return None;
    }
    files.sort();
    let behind = git::read_trimmed(root, &["rev-list", "--count", &format!("{head}..{base_sha}")])
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    Some(BaseMoved { base, base_sha, behind, files })
}

fn hotspot_kind(path: &str) -> (&'static str, String) {
    let file = path.rsplit('/').next().unwrap_or(path);
    let low = file.to_lowercase();
    if matches!(
        file,
        "package-lock.json"
            | "pnpm-lock.yaml"
            | "yarn.lock"
            | "bun.lock"
            | "uv.lock"
            | "poetry.lock"
            | "Cargo.lock"
            | "Gemfile.lock"
            | "composer.lock"
            | "go.sum"
            | "packages.lock.json"
    ) {
        return ("lockfile", "Don't hand-merge lockfiles: let one branch at a time change dependencies, and after a merge regenerate the lockfile instead of resolving it. A `.gitattributes` line `<lockfile> merge=binary` stops git from producing broken half-merges.".into());
    }
    if low.starts_with("changelog") || low.starts_with("history") || low.starts_with("release-notes") {
        return ("changelog", "Everyone appends to the same place. Use one file per change (changesets, towncrier, `changelog.d/`), or mark it `merge=union` in `.gitattributes` so both sides' lines are kept.".into());
    }
    if path.split('/').any(|d| matches!(d, "migrations" | "versions" | "Migrations" | "alembic")) {
        return ("migration", "Parallel migrations conflict on ordering even when files differ (two `0042_*`, two Alembic heads). Generate the migration after rebasing, right before merge, and add a CI check for a single head.".into());
    }
    if low.contains(".generated.")
        || low.contains(".g.")
        || path.contains("/generated/")
        || path.contains("__generated__")
        || low.ends_with(".snap")
        || low == "schema.graphql"
        || low.ends_with("schema.json")
        || low.contains("openapi")
        || low.contains("swagger")
    {
        return ("generated", "Generated output: don't merge it, regenerate it. Ignore it in git and build it in CI, or mark it `linguist-generated` and regenerate after each merge.".into());
    }
    if matches!(
        file.split('.').next().unwrap_or(""),
        "index"
            | "__init__"
            | "routes"
            | "registry"
            | "urls"
            | "exports"
            | "mod"
            | "lib"
            | "nav"
            | "App"
            | "app"
            | "constants"
            | "settings"
            | "config"
    ) {
        return ("registry", "A shared list everyone adds to (exports, routes, settings). Keep entries sorted so additions land in different places, or register entries next to their code (one file per item, discovered by convention).".into());
    }
    ("file", "Several pieces of work change this file at once. Split it by responsibility, or sequence the work: land the smallest change first and rebase the others.".into())
}

/// Inputs that, unchanged, give the same report: no git work is done.
pub fn signature(wts: &[Worktree], pulls: &[ChangeRequest]) -> String {
    let mut s = String::new();
    for w in wts {
        let pr = w.pr.as_ref().map(|p| p.state.as_str()).unwrap_or("");
        s.push_str(&format!(
            "{}|{}|{}|{}|{}|{};",
            w.path,
            w.head,
            w.changed,
            w.last_activity.unwrap_or(0),
            w.behind,
            pr
        ));
    }
    for p in pulls {
        s.push_str(&format!("{}|{};", p.number, p.updated_at));
    }
    s
}

/// Diffs reused while their work hasn't moved: (id, signature) → diff.
type DiffCache = HashMap<String, (String, Arc<Diff>)>;
static CACHE: Mutex<Option<HashMap<String, DiffCache>>> = Mutex::new(None);
/// What each work's target changed since its merge base, in its files.
type BaseCache = HashMap<String, Arc<Diff>>;
static BASE_CACHE: Mutex<Option<HashMap<String, BaseCache>>> = Mutex::new(None);

/// `defined` says how many definitions of a name the project has: a removal is only flagged for
/// a name defined once, so a common method name isn't mistaken for another's.
pub fn compute(
    project: &str,
    root: &Path,
    base: Option<&str>,
    wts: &[Worktree],
    pulls: &[ChangeRequest],
    defined: &dyn Fn(&str) -> usize,
) -> ConflictReport {
    let start = std::time::Instant::now();
    let Some(base) = base else { return ConflictReport::default() };
    // A copy: `now::compare` reads the last run's while this one is made.
    let mut cache = CACHE.lock().unwrap().get_or_insert_default().get(project).cloned().unwrap_or_default();

    // In-flight work: worktrees with changes or commits of their own, then open PRs whose branch
    // isn't checked out in one.
    // Long-lived branches work can target; a worktree targets the one it branched from most recently.
    let mut targets: Vec<String> = vec![base.to_string()];
    let remote = crate::branches::remote(root).unwrap_or_else(|| "origin".into());
    let long_lived = crate::branches::important(root, &crate::branches::settings(root));
    for b in long_lived.iter().map(String::as_str).chain(["main", "master", "release"]).map(|b| format!("{remote}/{b}"))
    {
        if !targets.contains(&b) && super::worktrees::tip(root, &b).is_some() {
            targets.push(b);
        }
    }
    struct Item {
        work: Work,
        dir: PathBuf,
        from_head: Option<String>,
        pr_target: Option<String>,
        sig: String,
    }
    let mut items: Vec<Item> = Vec::new();
    let checked_out: HashSet<&str> = wts.iter().filter_map(|w| w.branch.as_deref()).collect();
    for w in wts {
        if w.prunable || (w.changed == 0 && w.ahead == 0) {
            continue;
        }
        // Its PR already merged or closed and nothing new since: the work is done, so it can't
        // conflict with anything (its commits are ahead of the base only by merge history).
        if w.changed == 0 && w.pr.as_ref().is_some_and(|p| p.state == "merged" || p.state == "closed") {
            continue;
        }
        let label = w.branch.clone().unwrap_or_else(|| w.head.chars().take(8).collect());
        items.push(Item {
            work: Work {
                id: w.path.clone(),
                kind: "worktree",
                branch: w.branch.clone(),
                label,
                agent: w.agent.clone(),
                pr: w.pr.as_ref().filter(|p| p.state == "open" || p.state == "draft").map(|p| p.number),
                main: w.main,
                active: w.active,
                files: 0,
                mass_change: false,
                target: String::new(),
                base_conflicts: vec![],
                base_touched: 0,
                behind: w.behind,
            },
            dir: PathBuf::from(&w.path),
            from_head: None,
            pr_target: None,
            sig: format!("{}|{}|{}|{}", w.head, w.changed, w.last_activity.unwrap_or(0), targets.join(" ")),
        });
    }
    for p in pulls.iter().filter(|p| p.state == "open" || p.state == "draft") {
        let Some(branch) = Some(p.branch.as_str()).filter(|b| !checked_out.contains(b)) else { continue };
        let r = format!("refs/remotes/{remote}/{branch}");
        let Some(sha) = git::read(root, &["rev-parse", "--verify", "--quiet", &r]).map(|s| s.trim().to_string()) else {
            continue;
        };
        let pr_target = format!("{remote}/{}", p.base);
        let pr_target = if targets.contains(&pr_target)
            || git::read(root, &["rev-parse", "--verify", "--quiet", &pr_target]).is_some()
        {
            pr_target
        } else {
            base.to_string()
        };
        items.push(Item {
            work: Work {
                id: format!("pr:{}", p.number),
                kind: "pull_request",
                branch: Some(branch.to_string()),
                label: format!("#{} {}", p.number, p.title),
                agent: None,
                pr: Some(p.number),
                main: false,
                active: false,
                files: 0,
                mass_change: false,
                target: String::new(),
                base_conflicts: vec![],
                base_touched: 0,
                behind: 0,
            },
            dir: root.to_path_buf(),
            sig: format!("{sha}|{pr_target}"),
            from_head: Some(sha),
            pr_target: Some(pr_target),
        });
    }

    // Diff each against its merge base (cached while unchanged), a few at a time.
    let next = Mutex::new(0usize);
    let out: Mutex<Vec<Option<Arc<Diff>>>> = Mutex::new(vec![None; items.len()]);
    std::thread::scope(|sc| {
        let (next, out, items, cache_ro, targets) = (&next, &out, &items, &cache, &targets);
        for _ in 0..3 {
            sc.spawn(move || {
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        let i = *n;
                        *n += 1;
                        i
                    };
                    let Some(it) = items.get(i) else { break };
                    if let Some((sig, d)) = cache_ro.get(&it.work.id)
                        && *sig == it.sig
                    {
                        out.lock().unwrap()[i] = Some(d.clone());
                        continue;
                    }
                    let own_head = it.from_head.clone().or_else(|| gitstate::head(&it.dir));
                    let head = own_head.as_deref().unwrap_or("HEAD");
                    // The target, and the merge base with it.
                    let chosen: Option<(String, String)> = match &it.pr_target {
                        Some(t) => {
                            git::read(&it.dir, &["merge-base", head, t]).map(|m| (t.clone(), m.trim().to_string()))
                        }
                        None => targets
                            .iter()
                            .filter_map(|t| {
                                let tip = super::worktrees::tip(root, t)?;
                                let mb = gitstate::fixed(&it.dir, &["merge-base", head, &tip])?.trim().to_string();
                                // Fewest commits of our own on top: the branch we started from.
                                let own = format!("{mb}..{head}");
                                let n: u64 =
                                    gitstate::fixed(&it.dir, &["rev-list", "--count", &own])?.trim().parse().ok()?;
                                Some((n, t.clone(), mb))
                            })
                            .min_by_key(|(n, t, _)| (*n, t != base))
                            .map(|(_, t, mb)| (t, mb)),
                    };
                    let mut d = match chosen {
                        Some((t, mb)) => {
                            let mut d = match &it.from_head {
                                Some(h) => diff_range(&it.dir, &mb, Some(h), &[]),
                                None => diff_checkout(&it.dir, &mb),
                            };
                            d.merge_base = Some(mb);
                            d.target = Some(t);
                            d
                        }
                        None => Diff::default(),
                    };
                    if it.from_head.is_none() {
                        // Untracked new files count as added.
                        let list = || {
                            let u = git::read(&it.dir, &["ls-files", "-z", "--others", "--exclude-standard"])?;
                            Some(u.split('\0').filter(|f| !f.is_empty()).map(String::from).collect())
                        };
                        if let Some(u) = gitstate::files(&it.dir, list) {
                            for (k, f) in u.iter().take(MAX_FILES_FOR_HUNKS).enumerate() {
                                d.files.entry(f.to_string()).or_default();
                                // Unknown content: hash the path with the worktree, so two never match.
                                d.added.insert(f.to_string(), hash(&format!("{}:{f}", it.work.id)));
                                // The names it uses: an agent's new module stays untracked until it
                                // commits, and is where it starts using what other work removes.
                                if k < MAX_UNTRACKED_READ {
                                    read_new_file(&it.dir.join(f), f, Arc::make_mut(&mut d.names));
                                }
                            }
                            Arc::make_mut(&mut d.names).settle();
                        }
                    }
                    d.migrations =
                        migrations::read(&it.dir, it.from_head.as_deref(), d.merge_base.as_deref(), &d.added);
                    out.lock().unwrap()[i] = Some(Arc::new(d));
                }
            });
        }
    });
    let diffs: Vec<Arc<Diff>> = out.into_inner().unwrap().into_iter().map(|d| d.unwrap_or_default()).collect();
    cache.clear();
    for (it, d) in items.iter().zip(&diffs) {
        cache.insert(it.work.id.clone(), (it.sig.clone(), d.clone()));
    }

    // Against the base: what the default branch changed since each work's merge base, in its files.
    // Only the files the work changes, so an old merge base doesn't mean diffing half the repo.
    // Cached by (merge base, target commit, those files); 3 git processes at a time.
    let target_sha: HashMap<String, String> =
        targets.iter().filter_map(|t| Some((t.clone(), super::worktrees::tip(root, t)?))).collect();
    let keys: Vec<Option<String>> = items
        .iter()
        .zip(&diffs)
        .map(|(it, d)| {
            let mb = d.merge_base.as_ref()?;
            if d.files.is_empty() || d.mass {
                return None;
            }
            let t = d.target.as_deref().unwrap_or(base);
            // Which files, not what is in them: that is all the base's side depends on.
            let mut files: Vec<&str> = d.files.keys().map(String::as_str).collect();
            files.sort_unstable();
            let to = target_sha.get(t).map(String::as_str).unwrap_or(t);
            Some(format!("{mb}..{to}|{}|{:x}", it.work.id, hash(&files.join("\n"))))
        })
        .collect();
    let mut base_cache = BASE_CACHE.lock().unwrap().get_or_insert_default().remove(project).unwrap_or_default();
    let next = Mutex::new(0usize);
    let out: Mutex<Vec<Option<Arc<Diff>>>> = Mutex::new(vec![None; items.len()]);
    std::thread::scope(|sc| {
        let (next, out, keys, diffs, cache) = (&next, &out, &keys, &diffs, &base_cache);
        for _ in 0..3 {
            sc.spawn(move || {
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        *n += 1;
                        *n - 1
                    };
                    if i >= keys.len() {
                        break;
                    }
                    let Some(key) = &keys[i] else { continue };
                    if let Some(d) = cache.get(key) {
                        out.lock().unwrap()[i] = Some(d.clone());
                        continue;
                    }
                    let d = &diffs[i];
                    let (Some(mb), t) = (d.merge_base.as_ref(), d.target.as_deref().unwrap_or(base)) else { continue };
                    let mut paths: Vec<String> = d.files.keys().cloned().collect();
                    paths.sort();
                    let mut acc = Diff::default();
                    for chunk in paths.chunks(300) {
                        let part = diff_range(root, mb, Some(t), chunk);
                        acc.files.extend(part.files);
                        acc.added.extend(part.added);
                        acc.moves.extend(part.moves);
                        acc.ids.extend(part.ids);
                        acc.binary.extend(part.binary);
                        acc.deleted.extend(part.deleted);
                        acc.renamed.extend(part.renamed);
                    }
                    // The new names aren't among this work's files.
                    merge::follow_renames(root, mb, Some(t), &[], &mut acc);
                    out.lock().unwrap()[i] = Some(Arc::new(acc));
                }
            });
        }
    });
    let base_diffs: Vec<Option<Arc<Diff>>> = out.into_inner().unwrap();
    base_cache.clear();
    for (k, d) in keys.iter().zip(&base_diffs) {
        if let (Some(k), Some(d)) = (k, d) {
            base_cache.insert(k.clone(), d.clone());
        }
    }
    BASE_CACHE.lock().unwrap().get_or_insert_default().insert(project.to_string(), base_cache);

    let attributes = {
        let mut sides: HashMap<&str, usize> = HashMap::new();
        for f in diffs.iter().chain(base_diffs.iter().flatten()).filter(|d| !d.mass).flat_map(|d| d.files.keys()) {
            *sides.entry(f).or_default() += 1;
        }
        let shared: Vec<&str> = sides.into_iter().filter(|(_, n)| *n > 1).map(|(f, _)| f).collect();
        merge::Attributes::of(root, &shared)
    };
    let mut work: Vec<Work> = Vec::new();
    for (it, d) in items.iter().zip(&diffs) {
        let mut w = it.work.clone();
        w.files = d.files.len();
        w.mass_change = d.mass;
        w.target = d.target.clone().unwrap_or_else(|| base.to_string());
        if let Some(bd) = &base_diffs[work.len()] {
            for f in d.files.keys().filter(|f| bd.files.contains_key(*f)) {
                w.base_touched += 1;
                if merge::meet(d, bd, f, &attributes).is_some_and(|m| m.conflicts()) {
                    w.base_conflicts.push(f.clone());
                }
            }
            w.base_conflicts.sort();
        }
        work.push(w);
    }

    // Every work's ranges in its target's current line numbers, so two branches started from
    // different points compare like with like.
    let diffs: Vec<Diff> = diffs
        .iter()
        .zip(&base_diffs)
        .map(|(d, bd)| {
            let mut d = Diff::clone(d);
            if let Some(bd) = bd {
                for (f, ranges) in d.files.iter_mut() {
                    if let Some(m) = bd.moves.get(f) {
                        for r in ranges.iter_mut() {
                            let (a, b) = (shift(r.0, m), shift(r.1, m));
                            *r = (a, b.max(a), r.2);
                        }
                    }
                }
            }
            d
        })
        .collect();

    // Pairs.
    let mut in_flight: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (it, d) in items.iter().zip(&diffs) {
        for f in d.files.keys() {
            in_flight.entry(f.clone()).or_default().push(it.work.id.clone());
        }
    }
    let mut shared: Vec<&str> = in_flight.iter().filter(|(_, ids)| ids.len() > 1).map(|(p, _)| p.as_str()).collect();
    shared.extend(work.iter().flat_map(|w| w.base_conflicts.iter().map(String::as_str)));
    let outputs = generated::Outputs::of(root, &shared);
    for w in &mut work {
        w.base_conflicts.retain(|p| !outputs.settles(p));
    }
    let idx: HashMap<&str, usize> = items.iter().enumerate().map(|(i, it)| (it.work.id.as_str(), i)).collect();
    let mut pairs: BTreeMap<(usize, usize), Vec<FileOverlap>> = BTreeMap::new();
    for (path, ids) in &in_flight {
        if ids.len() < 2 || ids.len() > 25 || outputs.settles(path) {
            continue;
        }
        for x in 0..ids.len() {
            for y in x + 1..ids.len() {
                let (i, j) = (idx[ids[x].as_str()], idx[ids[y].as_str()]);
                let (a, b) = (&diffs[i], &diffs[j]);
                // Work aimed at different branches (a hotfix on main, a feature on develop) meets later, if ever.
                if a.target != b.target {
                    continue;
                }
                // None: the same change on both (stacked or cherry-picked).
                let Some(m) = merge::meet(a, b, path, &attributes) else { continue };
                let mut fo = FileOverlap { path: path.clone(), kind: m.kind, ranges: m.ranges };
                if fo.kind != "file" && (work[i].base_conflicts.contains(path) || work[j].base_conflicts.contains(path))
                {
                    fo.kind = "rebase";
                }
                pairs.entry((i.min(j), i.max(j))).or_default().push(fo);
            }
        }
    }
    let mut overlaps: Vec<Overlap> = pairs
        .into_iter()
        .filter(|((i, j), _)| !(diffs[*i].mass || diffs[*j].mass))
        .map(|((i, j), mut files)| {
            files.sort_by_key(|f| (matches!(f.kind, "file" | "rebase"), f.path.clone()));
            let risk = if files.iter().any(FileOverlap::conflicts) { "high" } else { "low" };
            Overlap { a: items[i].work.id.clone(), b: items[j].work.id.clone(), risk, files }
        })
        .collect();
    overlaps.sort_by_key(|o| {
        (
            o.risk != "high",
            std::cmp::Reverse(o.files.iter().filter(|f| f.conflicts()).count()),
            std::cmp::Reverse(o.files.len()),
        )
    });
    overlaps.truncate(200);

    let mass: HashSet<&str> =
        items.iter().zip(&diffs).filter(|(_, d)| d.mass).map(|(it, _)| it.work.id.as_str()).collect();
    let mut hotspots: Vec<Hotspot> = in_flight
        .iter()
        .filter(|(p, _)| !outputs.settles(p))
        .filter_map(|(p, ids)| {
            let ids: Vec<String> = ids.iter().filter(|i| !mass.contains(i.as_str())).cloned().collect();
            (ids.len() >= 3).then(|| {
                let (kind, advice) = outputs.advice(p).map_or_else(|| hotspot_kind(p), |a| ("generated", a));
                Hotspot { path: p.clone(), work: ids, kind, advice }
            })
        })
        .collect();
    hotspots.sort_by_key(|h| std::cmp::Reverse(h.work.len()));
    hotspots.truncate(50);
    // Mass changes would list every file: keep the map to normal work.
    for ids in in_flight.values_mut() {
        ids.retain(|i| !mass.contains(i.as_str()));
    }
    in_flight.retain(|_, ids| !ids.is_empty());
    let regenerated = outputs.list(&in_flight);

    let ids: Vec<&str> = items.iter().map(|it| it.work.id.as_str()).collect();
    let breaks = breaks::find(&ids, &diffs, defined);
    let twins = breaks::twins(&ids, &diffs, defined);
    let migrations = migrations::find(root, &ids, &diffs, &target_sha);
    let uses = items.iter().zip(&diffs).map(|(it, d)| (it.work.id.clone(), d.names.clone())).collect();

    work.sort_by_key(|w| (std::cmp::Reverse(w.base_conflicts.len()), !w.active, w.main));
    CACHE.lock().unwrap().get_or_insert_default().insert(project.to_string(), cache);
    ConflictReport {
        base: Some(base.to_string()),
        work,
        overlaps,
        hotspots,
        regenerated,
        in_flight,
        breaks,
        twins,
        migrations,
        uses,
        computed_at: crate::sysdetect::now_ms(),
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests;
