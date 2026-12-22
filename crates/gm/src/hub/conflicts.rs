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
//! both merge ([`breaks`]).
//!
//! Everything is read-only: `git diff` and `git merge-base`, with optional locks off, so watching
//! someone's checkouts never touches them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

pub mod breaks;
pub mod now;

pub use breaks::{Break, Uses};

use super::worktrees::Worktree;
use crate::forge::ChangeRequest;
use crate::git;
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
    /// there, so rebasing comes first; file: different parts of one file, merges cleanly.
    pub kind: &'static str,
    /// First overlapping ranges (base line numbers), a and b.
    pub ranges: Vec<[u32; 4]>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overlap {
    pub a: String,
    pub b: String,
    /// high: overlapping lines; low: same files only.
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
    /// path → ids of work changing it, for "who else is editing this file".
    pub in_flight: BTreeMap<String, Vec<String>>,
    /// Work that removes a definition other work starts using.
    pub breaks: Vec<Break>,
    /// Pairs of work that each add a definition of the same new name.
    pub twins: Vec<breaks::Twin>,
    /// Per piece of work, the names its added lines use and define.
    #[serde(skip)]
    pub uses: HashMap<String, std::sync::Arc<Uses>>,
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
    mass: bool,
    merge_base: Option<String>,
    target: Option<String>,
    /// Per file, (old start, old count, new start, new count) of each hunk: to move line numbers
    /// from the old side to the new.
    moves: HashMap<String, Vec<(u32, u32, u32, u32)>>,
    /// What its removed lines define (and its added lines don't again), and what its added lines
    /// use and define.
    names: Uses,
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

/// `@@ -a,b +c,d @@` hunks of a `-U0` diff → per file, base line ranges, each with a hash of
/// its text (the same change made on two branches, by a cherry-pick or a stacked PR, merges
/// cleanly and isn't a conflict).
fn parse_hunks(diff: &str, into: &mut Diff) {
    let mut file: Option<String> = None;
    let mut new_file = false;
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
                    into.added.insert(f.clone(), hash(body));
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
            file = rest.split(" b/").nth(1).map(String::from);
            new_file = false;
            if let Some(f) = &file {
                into.files.entry(f.clone()).or_default();
            }
        } else if l.starts_with("new file mode") {
            new_file = true;
        } else if let (Some(rest), Some(_)) = (l.strip_prefix("@@ -"), &file) {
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
        } else if (l.starts_with('+') || l.starts_with('-')) && !l.starts_with("+++ ") && !l.starts_with("--- ") {
            body.push_str(l);
            body.push('\n');
            if let Some(f) = &file {
                into.names.read(f, l, line, &block);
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
    into.names.settle();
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
    let mut args: Vec<&str> = vec!["diff", "-U0", "--no-color", "--no-ext-diff", "--no-renames", from];
    if let Some(t) = to {
        args.push(t);
    }
    if !paths.is_empty() {
        args.push("--");
        args.extend(paths.iter().map(|s| s.as_str()));
    }
    parse_hunks(&git::read(dir, &args).unwrap_or_default(), &mut d);
    d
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
    let theirs = diff_range(root, &mb, Some(&base_sha), &paths);
    let mut files: Vec<String> = paths
        .into_iter()
        .filter(|f| {
            let (Some(a), Some(b)) = (ours.files.get(f), theirs.files.get(f)) else { return false };
            let both_add = matches!((ours.added.get(f), theirs.added.get(f)), (Some(x), Some(y)) if x != y);
            both_add || (!a.is_empty() && !b.is_empty() && !overlap_ranges(a, b).is_empty())
        })
        .collect();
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
type DiffCache = HashMap<String, (String, Diff)>;
static CACHE: Mutex<Option<HashMap<String, DiffCache>>> = Mutex::new(None);
/// What each work's target changed since its merge base, in its files.
static BASE_CACHE: Mutex<Option<HashMap<String, HashMap<String, Diff>>>> = Mutex::new(None);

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
        if !targets.contains(&b) && git::read(root, &["rev-parse", "--verify", "--quiet", &b]).is_some() {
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
    let out: Mutex<Vec<Option<Diff>>> = Mutex::new(vec![None; items.len()]);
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
                    let head = it.from_head.as_deref().unwrap_or("HEAD");
                    // The target, and the merge base with it.
                    let chosen: Option<(String, String)> = match &it.pr_target {
                        Some(t) => {
                            git::read(&it.dir, &["merge-base", head, t]).map(|m| (t.clone(), m.trim().to_string()))
                        }
                        None => targets
                            .iter()
                            .filter_map(|t| {
                                let mb = git::read(&it.dir, &["merge-base", head, t])?.trim().to_string();
                                // Fewest commits of our own on top: the branch we started from.
                                let n: u64 = git::read(&it.dir, &["rev-list", "--count", &format!("{mb}..{head}")])?
                                    .trim()
                                    .parse()
                                    .ok()?;
                                Some((n, t.clone(), mb))
                            })
                            .min_by_key(|(n, t, _)| (*n, t != base))
                            .map(|(_, t, mb)| (t, mb)),
                    };
                    let mut d = match chosen {
                        Some((t, mb)) => {
                            let mut d = diff_range(&it.dir, &mb, it.from_head.as_deref(), &[]);
                            d.merge_base = Some(mb);
                            d.target = Some(t);
                            d
                        }
                        None => Diff::default(),
                    };
                    if it.from_head.is_none() {
                        // Untracked new files count as added.
                        if let Some(u) = git::read(&it.dir, &["ls-files", "--others", "--exclude-standard"]) {
                            for (k, f) in u.lines().take(MAX_FILES_FOR_HUNKS).enumerate() {
                                d.files.entry(f.to_string()).or_default();
                                // Unknown content: hash the path with the worktree, so two never match.
                                d.added.insert(f.to_string(), hash(&format!("{}:{f}", it.work.id)));
                                // The names it uses: an agent's new module stays untracked until it
                                // commits, and is where it starts using what other work removes.
                                if k < MAX_UNTRACKED_READ {
                                    read_new_file(&it.dir.join(f), f, &mut d.names);
                                }
                            }
                            d.names.settle();
                        }
                    }
                    out.lock().unwrap()[i] = Some(d);
                }
            });
        }
    });
    let diffs: Vec<Diff> = out.into_inner().unwrap().into_iter().map(|d| d.unwrap_or_default()).collect();
    cache.clear();
    for (it, d) in items.iter().zip(&diffs) {
        cache.insert(it.work.id.clone(), (it.sig.clone(), d.clone()));
    }

    // Against the base: what the default branch changed since each work's merge base, in its files.
    // Only the files the work changes, so an old merge base doesn't mean diffing half the repo.
    // Cached by (merge base, target commit, work state); 3 git processes at a time.
    let target_sha: HashMap<String, String> = targets
        .iter()
        .filter_map(|t| {
            Some((t.clone(), git::read(root, &["rev-parse", "--verify", "--quiet", t])?.trim().to_string()))
        })
        .collect();
    let keys: Vec<Option<String>> = items
        .iter()
        .zip(&diffs)
        .map(|(it, d)| {
            let mb = d.merge_base.as_ref()?;
            if d.files.is_empty() || d.mass {
                return None;
            }
            let t = d.target.as_deref().unwrap_or(base);
            Some(format!("{mb}..{}|{}|{}", target_sha.get(t).map(String::as_str).unwrap_or(t), it.work.id, it.sig))
        })
        .collect();
    let mut base_cache = BASE_CACHE.lock().unwrap().get_or_insert_default().remove(project).unwrap_or_default();
    let next = Mutex::new(0usize);
    let out: Mutex<Vec<Option<Diff>>> = Mutex::new(vec![None; items.len()]);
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
                    }
                    out.lock().unwrap()[i] = Some(acc);
                }
            });
        }
    });
    let base_diffs: Vec<Option<Diff>> = out.into_inner().unwrap();
    base_cache.clear();
    for (k, d) in keys.iter().zip(&base_diffs) {
        if let (Some(k), Some(d)) = (k, d) {
            base_cache.insert(k.clone(), d.clone());
        }
    }
    BASE_CACHE.lock().unwrap().get_or_insert_default().insert(project.to_string(), base_cache);

    let mut work: Vec<Work> = Vec::new();
    for (it, d) in items.iter().zip(&diffs) {
        let mut w = it.work.clone();
        w.files = d.files.len();
        w.mass_change = d.mass;
        w.target = d.target.clone().unwrap_or_else(|| base.to_string());
        if let Some(bd) = &base_diffs[work.len()] {
            for (f, ranges) in &d.files {
                if let Some(br) = bd.files.get(f) {
                    w.base_touched += 1;
                    let both_add = matches!((d.added.get(f), bd.added.get(f)), (Some(x), Some(y)) if x != y);
                    if !ranges.is_empty() && !br.is_empty() && !overlap_ranges(ranges, br).is_empty() || both_add {
                        w.base_conflicts.push(f.clone());
                    }
                }
            }
            w.base_conflicts.sort();
        }
        work.push(w);
    }

    // Every work's ranges in its target's current line numbers, so two branches started from
    // different points compare like with like.
    let diffs: Vec<Diff> = diffs
        .into_iter()
        .zip(&base_diffs)
        .map(|(mut d, bd)| {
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
    let idx: HashMap<&str, usize> = items.iter().enumerate().map(|(i, it)| (it.work.id.as_str(), i)).collect();
    let mut pairs: BTreeMap<(usize, usize), Vec<FileOverlap>> = BTreeMap::new();
    for (path, ids) in &in_flight {
        if ids.len() < 2 || ids.len() > 25 {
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
                let fo = if let (Some(x), Some(y)) = (a.added.get(path), b.added.get(path)) {
                    if x == y {
                        continue; // the same file added by both (stacked or cherry-picked)
                    }
                    FileOverlap { path: path.clone(), kind: "added", ranges: vec![] }
                } else if a.added.contains_key(path) || b.added.contains_key(path) {
                    FileOverlap { path: path.clone(), kind: "file", ranges: vec![] }
                } else {
                    let (ra, rb) = (&a.files[path], &b.files[path]);
                    if !ra.is_empty() && ra == rb {
                        continue; // identical changes
                    }
                    let r = overlap_ranges(ra, rb);
                    if r.is_empty() {
                        FileOverlap { path: path.clone(), kind: "file", ranges: vec![] }
                    } else {
                        FileOverlap { path: path.clone(), kind: "lines", ranges: r }
                    }
                };
                let mut fo = fo;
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
            let risk = if files.iter().any(|f| matches!(f.kind, "lines" | "added")) { "high" } else { "low" };
            Overlap { a: items[i].work.id.clone(), b: items[j].work.id.clone(), risk, files }
        })
        .collect();
    overlaps.sort_by_key(|o| {
        (
            o.risk != "high",
            std::cmp::Reverse(o.files.iter().filter(|f| matches!(f.kind, "lines" | "added")).count()),
            std::cmp::Reverse(o.files.len()),
        )
    });
    overlaps.truncate(200);

    let mass: HashSet<&str> =
        items.iter().zip(&diffs).filter(|(_, d)| d.mass).map(|(it, _)| it.work.id.as_str()).collect();
    let mut hotspots: Vec<Hotspot> = in_flight
        .iter()
        .filter_map(|(p, ids)| {
            let ids: Vec<String> = ids.iter().filter(|i| !mass.contains(i.as_str())).cloned().collect();
            (ids.len() >= 3).then(|| {
                let (kind, advice) = hotspot_kind(p);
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

    let ids: Vec<&str> = items.iter().map(|it| it.work.id.as_str()).collect();
    let breaks = breaks::find(&ids, &diffs, defined);
    let twins = breaks::twins(&ids, &diffs, defined);
    let uses =
        items.iter().zip(&diffs).map(|(it, d)| (it.work.id.clone(), std::sync::Arc::new(d.names.clone()))).collect();

    work.sort_by_key(|w| (std::cmp::Reverse(w.base_conflicts.len()), !w.active, w.main));
    CACHE.lock().unwrap().get_or_insert_default().insert(project.to_string(), cache);
    ConflictReport {
        base: Some(base.to_string()),
        work,
        overlaps,
        hotspots,
        in_flight,
        breaks,
        twins,
        uses,
        computed_at: crate::sysdetect::now_ms(),
        duration_ms: start.elapsed().as_millis() as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hunks() {
        let diff = "diff --git a/x.py b/x.py\n--- a/x.py\n+++ b/x.py\n@@ -10,3 +10,4 @@ def f\n@@ -40,0 +42 @@\ndiff --git a/n.py b/n.py\nnew file mode 100644\n@@ -0,0 +1,3 @@\n";
        let mut d = Diff::default();
        parse_hunks(diff, &mut d);
        assert_eq!(d.files["x.py"].iter().map(|r| (r.0, r.1)).collect::<Vec<_>>(), vec![(10, 12), (40, 40)]);
        assert!(d.added.contains_key("n.py"));
        assert!(near((10, 12, 0), (13, 20, 1)));
        assert!(!near((10, 12, 0), (14, 22, 1)));
    }

    #[test]
    fn shifting() {
        // The target inserted 2 lines after line 5 and replaced lines 20-21 with 1 line.
        let m = vec![(5, 0, 6, 2), (20, 2, 22, 1)];
        assert_eq!(shift(3, &m), 3);
        assert_eq!(shift(10, &m), 12);
        assert_eq!(shift(21, &m), 22);
        assert_eq!(shift(30, &m), 31);
    }

    fn git(dir: &Path, args: &[&str]) {
        let o = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@localhost"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }

    #[test]
    fn a_default_branch_that_appears_later_is_compared_with() {
        let d = std::env::temp_dir().join(format!("gm-newbase-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        let write = |n: u32| std::fs::write(d.join("app.py"), format!("def rate():\n    return {n}\n")).unwrap();
        git(&d, &["init", "-q", "-b", "main"]);
        write(1);
        git(&d, &["add", "-A"]);
        git(&d, &["commit", "-qm", "init"]);
        git(&d, &["checkout", "-qb", "feature"]);
        write(2);
        git(&d, &["commit", "-qam", "feature"]);
        let report = || {
            let base = crate::hub::worktrees::default_branch(&d);
            let wts: Vec<Worktree> = crate::hub::worktrees::list(&d)
                .iter()
                .map(|l| crate::hub::worktrees::inspect(l, base.as_deref(), None))
                .collect();
            compute("gm-newbase", &d, base.as_deref(), &wts, &[], &|_| 0)
        };
        let before = report();
        assert_eq!((before.base.as_deref(), before.work[0].base_conflicts.len()), (Some("main"), 0));

        // A remote appears, and its main changed the same line.
        git(&d, &["checkout", "-q", "main"]);
        write(3);
        git(&d, &["commit", "-qam", "theirs"]);
        git(&d, &["remote", "add", "origin", "https://example.com/acme/app.git"]);
        git(&d, &["update-ref", "refs/remotes/origin/main", "main"]);
        git(&d, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main"]);
        git(&d, &["reset", "-q", "--hard", "HEAD~1"]);
        git(&d, &["checkout", "-q", "feature"]);
        let after = report();
        assert_eq!(after.base.as_deref(), Some("origin/main"));
        assert_eq!(after.work[0].base_conflicts, ["app.py"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn pull_requests_count_whatever_the_remote_is_called() {
        let d = std::env::temp_dir().join(format!("gm-remote-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        git(&d, &["init", "-q", "-b", "main"]);
        std::fs::write(d.join("app.py"), "a = 1\n").unwrap();
        git(&d, &["add", "-A"]);
        git(&d, &["commit", "-qm", "init"]);
        git(&d, &["remote", "add", "upstream", "https://example.com/acme/app.git"]);
        git(&d, &["update-ref", "refs/remotes/upstream/main", "main"]);
        git(&d, &["checkout", "-qb", "fix"]);
        std::fs::write(d.join("app.py"), "a = 2\n").unwrap();
        git(&d, &["commit", "-qam", "fix"]);
        git(&d, &["update-ref", "refs/remotes/upstream/fix", "fix"]);
        git(&d, &["checkout", "-q", "main"]);
        git(&d, &["branch", "-qD", "fix"]);
        let pr = ChangeRequest {
            number: 7,
            title: "Fix".into(),
            url: String::new(),
            author: "ann".into(),
            state: "open".into(),
            branch: "fix".into(),
            base: "main".into(),
            created_at: String::new(),
            updated_at: String::new(),
            additions: 1,
            deletions: 1,
            review: "none".into(),
            checks: "none".into(),
            labels: vec![],
            head_sha: String::new(),
        };
        let rep = compute("gm-remote", &d, Some("upstream/main"), &[], &[pr], &|_| 0);
        assert_eq!(
            rep.work.iter().map(|w| (w.id.as_str(), w.target.as_str())).collect::<Vec<_>>(),
            [("pr:7", "upstream/main")]
        );
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_new_files_uses_are_read() {
        let d = std::env::temp_dir().join(format!("gm-newfile-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("report.py"),
            "from app.config import load_settings\n\ndef build_report():\n    return load_settings()\n",
        )
        .unwrap();
        std::fs::write(d.join("blob.bin"), b"load_settings\0\x01").unwrap();
        let mut names = breaks::Uses::default();
        read_new_file(&d.join("report.py"), "report.py", &mut names);
        read_new_file(&d.join("blob.bin"), "blob.bin", &mut names);
        names.settle();
        let (file, line) = names.uses("load_settings").expect("the new file uses it");
        assert_eq!((&**file, *line), ("report.py", 1));
        // What it defines isn't a use of something removed elsewhere.
        assert!(names.uses("build_report").is_none());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn hotspot_kinds() {
        assert_eq!(hotspot_kind("web/pnpm-lock.yaml").0, "lockfile");
        assert_eq!(hotspot_kind("app/migrations/0042_x.py").0, "migration");
        assert_eq!(hotspot_kind("CHANGELOG.md").0, "changelog");
        assert_eq!(hotspot_kind("src/nav.ts").0, "registry");
    }
}
