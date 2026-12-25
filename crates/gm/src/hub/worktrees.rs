//! Worktree monitoring: every git worktree of a project (agents create many: Claude Code, Codex,
//! Conductor, pico, …), with its branch, what changed, how far it is from the base branch, whether
//! something is writing to it right now, and its pull request.
//!
//! Read-only: git runs with GIT_OPTIONAL_LOCKS=0, so status never rewrites a worktree's index.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Serialize;

use crate::git;
use crate::sysdetect::now_ms;

/// Activity within this window marks a worktree active.
pub const ACTIVE_MS: u64 = 120_000;

#[derive(Debug, Clone, Serialize)]
pub struct ChangedFile {
    /// modified | added | deleted | renamed | untracked | conflicted
    pub status: &'static str,
    pub path: String,
    pub staged: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PullRef {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub state: String,
    pub checks: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Worktree {
    pub path: String,
    /// The checkout the project points at.
    pub main: bool,
    pub branch: Option<String>,
    pub head: String,
    pub head_subject: String,
    /// Commit time of HEAD, ms.
    pub head_time: u64,
    pub detached: bool,
    pub locked: bool,
    pub prunable: bool,
    /// Base the ahead/behind counts are against (the default branch).
    pub base: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changed: usize,
    pub staged: usize,
    pub untracked: usize,
    pub conflicted: usize,
    /// First changed files.
    pub files: Vec<ChangedFile>,
    /// Files its own commits change against the base, for teammates' hubs.
    #[serde(skip)]
    pub committed: Vec<String>,
    /// Files it deletes or mostly rewrites that the base changed since the branch started.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dropped: Option<crate::dropped::Report>,
    /// Credentials in its commits that a remote has.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub leaked: Vec<crate::credentials::Found>,
    /// Last write seen by the watcher (or, before any, the newest changed file's mtime), ms.
    pub last_activity: Option<u64>,
    pub active: bool,
    /// Tool that made it, from where it lives: Claude Code, Codex, Conductor, pico, Cursor, …
    pub agent: Option<String>,
    pub pr: Option<PullRef>,
    pub checked_at: u64,
    pub error: Option<String>,
}

/// One checkout from `git worktree list --porcelain` (bare repositories left out).
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub path: PathBuf,
    /// The commit checked out (full id).
    pub head: String,
    pub branch: Option<String>,
    pub detached: bool,
    pub locked: bool,
    /// Its folder is gone; `git worktree prune` would remove it.
    pub prunable: bool,
    /// The main checkout, which git lists first.
    pub main: bool,
    /// `.git/worktrees/<name>` of a linked worktree, from the `.git` file in its folder.
    pub admin: Option<String>,
}

/// The repository's checkouts, the main one first.
pub fn list(repo: &Path) -> Vec<Listed> {
    let Some(text) = git::read(repo, &["worktree", "list", "--porcelain"]) else { return Vec::new() };
    let mut out = Vec::new();
    for (i, block) in text.split("\n\n").enumerate() {
        let mut path = None;
        let (mut head, mut branch, mut detached, mut locked, mut prunable, mut bare) =
            (String::new(), None, false, false, false, false);
        for l in block.lines() {
            if let Some(p) = l.strip_prefix("worktree ") {
                path = Some(PathBuf::from(p));
            } else if let Some(h) = l.strip_prefix("HEAD ") {
                head = h.to_string();
            } else if let Some(b) = l.strip_prefix("branch ") {
                branch = Some(b.trim_start_matches("refs/heads/").to_string());
            } else if l == "detached" {
                detached = true;
            } else if l.starts_with("locked") {
                locked = true;
            } else if l.starts_with("prunable") {
                prunable = true;
            } else if l == "bare" {
                bare = true;
            }
        }
        if let Some(path) = path.filter(|_| !bare) {
            let admin = std::fs::read_to_string(path.join(".git")).ok().and_then(|t| {
                let dir = t.trim().strip_prefix("gitdir: ")?.to_string();
                Path::new(&dir).file_name().map(|n| n.to_string_lossy().into_owned())
            });
            out.push(Listed { path, head, branch, detached, locked, prunable, main: i == 0, admin });
        }
    }
    out
}

/// The default branch as a ref (e.g. `origin/develop`): see [`crate::branches::default_ref`].
pub fn default_branch(repo: &Path) -> Option<String> {
    let set = crate::branches::settings(repo).default.unwrap_or_default();
    let ask = || crate::branches::default_ref(repo).map(|b| b.name);
    crate::gitstate::by_refs(repo, &format!("default branch {set}"), ask)
}

/// The commit a branch (`origin/main`, `main`) points at, asked again when a ref changed.
pub fn tip(repo: &Path, branch: &str) -> Option<String> {
    crate::gitstate::by_refs(repo, branch, || rev(repo, branch))
}

/// The commit a ref points at.
pub fn rev(repo: &Path, r: &str) -> Option<String> {
    git::read(repo, &["rev-parse", "--verify", "--quiet", r]).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// A commit's subject line.
pub fn subject(repo: &Path, sha: &str) -> Option<String> {
    git::read(repo, &["log", "-1", "--format=%s", sha]).map(|s| s.trim().to_string())
}

pub fn agent_for(path: &Path) -> Option<String> {
    let p = path.to_string_lossy();
    [
        ("/.claude/worktrees/", "Claude Code"),
        ("/.codex/", "Codex"),
        ("/conductor/workspaces/", "Conductor"),
        ("/.pico/worktrees/", "pico"),
        ("/.cursor/", "Cursor"),
        ("/.windsurf/", "Windsurf"),
        ("/.gittem/worktrees/", "gittem"),
        ("/.t3/", "T3 Code"),
        ("/.orca/", "Orca"),
        ("/orca/workspaces/", "Orca"),
    ]
    .iter()
    .find(|(m, _)| p.contains(m))
    .map(|(_, n)| n.to_string())
}

fn status_code(c: char) -> &'static str {
    match c {
        'A' => "added",
        'D' => "deleted",
        'R' | 'C' => "renamed",
        'U' => "conflicted",
        _ => "modified",
    }
}

/// What a worktree's commits say, which only changes with its HEAD or the base.
#[derive(Clone, Default)]
struct Commits {
    subject: String,
    time: u64,
    ahead: u32,
    behind: u32,
    committed: Vec<String>,
    dropped: Option<crate::dropped::Report>,
}

fn commits(path: &Path, head: &str, base: Option<&str>) -> Commits {
    type Seen = HashMap<(String, Option<(String, String)>), Commits>;
    static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
    let base = base.and_then(|b| Some((b.to_string(), tip(path, b)?)));
    let k = (head.to_string(), base);
    if let Some(c) = SEEN.lock().unwrap().get_or_insert_default().get(&k) {
        return c.clone();
    }
    let mut c = Commits::default();
    let Some(l) = git::read(path, &["log", "-1", "--format=%ct%x00%s", head]) else { return c };
    let (time, subject) = l.trim_end().split_once('\0').unwrap_or_default();
    c.time = time.parse::<u64>().unwrap_or(0) * 1000;
    c.subject = subject.to_string();
    if let Some((name, sha)) = &k.1 {
        let range = format!("{sha}...{head}");
        let Some(n) = git::read(path, &["rev-list", "--left-right", "--count", &range]) else { return c };
        let mut it = n.split_whitespace().filter_map(|n| n.parse::<u32>().ok());
        c.behind = it.next().unwrap_or(0);
        c.ahead = it.next().unwrap_or(0);
        if c.ahead > 0 {
            let names = git::read(path, &["diff", "--name-only", "--no-renames", "-z", &range]).unwrap_or_default();
            c.committed = names.split('\0').filter(|f| !f.is_empty()).take(200).map(String::from).collect();
            c.dropped =
                crate::dropped::cached(path, name, head).filter(|r| !r.files.is_empty() || r.not_checked.is_some());
        }
    }
    let mut g = SEEN.lock().unwrap();
    let m = g.get_or_insert_default();
    if m.len() >= 1000 {
        m.clear();
    }
    m.insert(k, c.clone());
    c
}

/// Full status of one worktree. `activity`: last watcher write, if any.
pub fn inspect(l: &Listed, base: Option<&str>, activity: Option<u64>) -> Worktree {
    let Listed { path, head, branch, detached, locked, prunable, main, .. } = l.clone();
    let path = path.as_path();
    let mut w = Worktree {
        path: path.to_string_lossy().into_owned(),
        main,
        branch,
        head: head.chars().take(12).collect(),
        head_subject: String::new(),
        head_time: 0,
        detached,
        locked,
        prunable,
        base: base.map(String::from),
        ahead: 0,
        behind: 0,
        changed: 0,
        staged: 0,
        untracked: 0,
        conflicted: 0,
        files: Vec::new(),
        committed: Vec::new(),
        dropped: None,
        leaked: Vec::new(),
        last_activity: activity,
        active: false,
        agent: agent_for(path),
        pr: None,
        checked_at: now_ms(),
        error: None,
    };
    if prunable || !path.is_dir() {
        w.error = Some("missing on disk (prunable)".into());
        return w;
    }
    let c = commits(path, &head, base);
    (w.head_subject, w.head_time, w.ahead, w.behind) = (c.subject, c.time, c.ahead, c.behind);
    (w.committed, w.dropped) = (c.committed, c.dropped);
    if w.ahead > 0
        && let Some(sha) = base.and_then(|b| tip(path, b))
    {
        w.leaked = crate::credentials::pushed(path, &sha, &head);
    }
    match crate::gitstate::status(path) {
        Some(s) => {
            let mut newest = 0u64;
            for e in crate::gitstate::entries(&s) {
                let (x, y) = (e.code.as_bytes()[0] as char, e.code.as_bytes()[1] as char);
                let (status, staged) = if x == '?' {
                    w.untracked += 1;
                    ("untracked", false)
                } else if x == 'U' || y == 'U' || (x == 'A' && y == 'A') || (x == 'D' && y == 'D') {
                    w.conflicted += 1;
                    ("conflicted", false)
                } else {
                    if x != ' ' {
                        w.staged += 1;
                    }
                    (status_code(if x != ' ' { x } else { y }), x != ' ')
                };
                w.changed += 1;
                if activity.is_none()
                    && w.files.len() < 200
                    && let Ok(m) = std::fs::metadata(path.join(e.path)).and_then(|m| m.modified())
                {
                    let t = m.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
                    newest = newest.max(t);
                }
                if w.files.len() < 50 {
                    w.files.push(ChangedFile { status, path: e.path.to_string(), staged });
                }
            }
            if w.last_activity.is_none() && newest > 0 {
                w.last_activity = Some(newest);
            }
        }
        None => w.error = Some("git status failed".into()),
    }
    w.active = w.last_activity.is_some_and(|t| now_ms().saturating_sub(t) < ACTIVE_MS);
    w
}

/// Attach open pull requests by branch name.
pub fn link_prs(wts: &mut [Worktree], pulls: &[crate::forge::ChangeRequest]) {
    let by_branch: HashMap<&str, &crate::forge::ChangeRequest> = pulls.iter().map(|p| (p.branch.as_str(), p)).collect();
    for w in wts {
        w.pr = w.branch.as_deref().and_then(|b| by_branch.get(b)).map(|p| PullRef {
            number: p.number,
            title: p.title.clone(),
            url: p.url.clone(),
            state: p.state.clone(),
            checks: p.checks.clone(),
        });
    }
}
