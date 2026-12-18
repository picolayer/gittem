//! The branches a team builds on, kept current, and how far a branch has fallen behind its base.
//!
//! The hub fetches the important branches (the default branch, `develop`, `dev` and `staging`
//! when the remote has them, or `branches: keep_current:` in .gittem/project.yaml) every few
//! minutes, and fast-forwards a local copy that is only behind and checked out nowhere: a
//! working tree is never touched. A checkout's branch is then measured against its base:
//! commits behind, how long it has been behind, and files changed on both sides. Past a
//! threshold the agent working there is told to rebase, with the command.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// `branches:` in .gittem/project.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Branches kept current besides the default branch (default: develop, dev and staging,
    /// when the remote has them).
    pub keep_current: Option<Vec<String>>,
    /// Whether the hub fetches them (default: yes; GITTEM_FETCH=off turns it off everywhere).
    pub fetch: bool,
    /// Seconds between fetches.
    pub every: u64,
    /// Advise a rebase this many commits behind…
    pub rebase_after_commits: u64,
    /// …or this many days after the first commit the branch is missing.
    pub rebase_after_days: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { keep_current: None, fetch: true, every: 300, rebase_after_commits: 30, rebase_after_days: 3 }
    }
}

#[derive(Deserialize, Default)]
struct ProjectFile {
    #[serde(default)]
    branches: Option<Settings>,
}

pub fn settings(root: &Path) -> Settings {
    let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    let mut s = serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.branches).unwrap_or_default();
    if std::env::var("GITTEM_FETCH").is_ok_and(|v| matches!(v.as_str(), "off" | "0" | "false" | "no")) {
        s.fetch = false;
    }
    s.every = s.every.max(30);
    s
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn sha(root: &Path, r: &str) -> Option<String> {
    git(root, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]).filter(|s| !s.is_empty())
}

fn is_ancestor(root: &Path, a: &str, b: &str) -> bool {
    git(root, &["merge-base", "--is-ancestor", a, b]).is_some()
}

fn count(root: &Path, range: &str) -> u64 {
    git(root, &["rev-list", "--count", range]).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// The remote the important branches come from: `origin`, else the only remote.
pub fn remote(root: &Path) -> Option<String> {
    let list = git(root, &["remote"])?;
    let remotes: Vec<&str> = list.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if remotes.contains(&"origin") {
        return Some("origin".into());
    }
    (remotes.len() == 1).then(|| remotes[0].to_string())
}

/// The default branch's short name: the remote's HEAD, else main or master.
fn default_branch(root: &Path, remote: Option<&str>) -> Option<String> {
    if let Some(r) = remote
        && let Some(h) = git(root, &["symbolic-ref", "--quiet", &format!("refs/remotes/{r}/HEAD")])
    {
        return h.rsplit_once(&format!("refs/remotes/{r}/")).map(|(_, b)| b.to_string());
    }
    ["main", "master"]
        .into_iter()
        .find(|b| sha(root, b).is_some() || remote.is_some_and(|r| sha(root, &format!("{r}/{b}")).is_some()))
        .map(str::to_string)
}

/// The important branches, default branch first.
pub fn important(root: &Path, s: &Settings) -> Vec<String> {
    let remote = remote(root);
    let mut out: Vec<String> = default_branch(root, remote.as_deref()).into_iter().collect();
    let extra: Vec<String> = match &s.keep_current {
        Some(list) => list.clone(),
        None => ["develop", "dev", "staging"]
            .iter()
            .filter(|b| remote.as_deref().is_some_and(|r| sha(root, &format!("{r}/{b}")).is_some()))
            .map(|b| b.to_string())
            .collect(),
    };
    for b in extra {
        if !out.contains(&b) {
            out.push(b);
        }
    }
    out
}

/// One important branch after a refresh.
#[derive(Debug, Clone, Serialize)]
pub struct Kept {
    pub branch: String,
    /// current, fast-forwarded, behind (not updated), checked-out (behind, but in use), ahead
    /// (commits not pushed), diverged, no-local (only the remote's copy) or not-on-remote.
    pub state: &'static str,
    /// Commits the local branch is behind the remote's.
    pub behind: u64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Refresh {
    pub remote: Option<String>,
    pub fetched: bool,
    pub error: Option<String>,
    pub branches: Vec<Kept>,
}

/// `git fetch` for some branches, with no prompt and a time limit.
fn fetch(root: &Path, remote: &str, branches: &[String]) -> Result<(), String> {
    let specs: Vec<String> = branches.iter().map(|b| format!("+refs/heads/{b}:refs/remotes/{remote}/{b}")).collect();
    let mut child = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false", "fetch", "--quiet", "--no-tags", "--no-write-fetch-head", remote])
        .args(&specs)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    use std::io::Read;
                    let _ = e.read_to_string(&mut err);
                }
                return if st.success() {
                    Ok(())
                } else {
                    Err(err.trim().lines().last().unwrap_or("git fetch failed").to_string())
                };
            }
            Ok(None) if start.elapsed() > Duration::from_secs(120) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("git fetch took over 2 minutes".into());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Where each branch is checked out.
fn checked_out(root: &Path) -> Vec<(String, String)> {
    let Some(out) = git(root, &["worktree", "list", "--porcelain"]) else { return vec![] };
    let mut res = Vec::new();
    let mut path = String::new();
    for l in out.lines() {
        if let Some(p) = l.strip_prefix("worktree ") {
            path = p.to_string();
        } else if let Some(b) = l.strip_prefix("branch refs/heads/") {
            res.push((b.to_string(), path.clone()));
        }
    }
    res
}

/// Fetch the important branches and fast-forward the local copies that are only behind and
/// checked out nowhere; with `update` false, only say where each stands.
pub fn refresh(root: &Path, s: &Settings, update: bool) -> Refresh {
    let do_fetch = update;
    let Some(remote) = remote(root) else { return Refresh { error: Some("no remote".into()), ..Default::default() } };
    let branches = important(root, s);
    let mut r = Refresh { remote: Some(remote.clone()), ..Default::default() };
    let mut missing: BTreeSet<String> = BTreeSet::new();
    if do_fetch && !branches.is_empty() {
        match fetch(root, &remote, &branches) {
            Ok(()) => r.fetched = true,
            // One branch the remote doesn't have fails the whole fetch: fetch them one by one.
            Err(e) if branches.len() > 1 && e.contains("couldn't find remote ref") => {
                for b in &branches {
                    match fetch(root, &remote, std::slice::from_ref(b)) {
                        Ok(()) => r.fetched = true,
                        Err(e) if e.contains("couldn't find remote ref") => {
                            missing.insert(b.clone());
                        }
                        Err(e) => r.error = Some(e),
                    }
                }
            }
            Err(e) if e.contains("couldn't find remote ref") => {
                missing.extend(branches.iter().cloned());
            }
            Err(e) => r.error = Some(e),
        }
    }
    let used = checked_out(root);
    for b in branches {
        let theirs = sha(root, &format!("refs/remotes/{remote}/{b}"));
        let ours = sha(root, &format!("refs/heads/{b}"));
        let kept = |state, behind, note: Option<String>| Kept { branch: b.clone(), state, behind, note };
        let k = match (ours, theirs) {
            (_, None) => kept("not-on-remote", 0, missing.contains(&b).then(|| format!("{remote} has no branch {b}"))),
            (None, Some(_)) => kept("no-local", 0, None),
            (Some(o), Some(t)) if o == t => kept("current", 0, None),
            (Some(o), Some(t)) if is_ancestor(root, &o, &t) => {
                let behind = count(root, &format!("{o}..{t}"));
                match used.iter().find(|(x, _)| *x == b) {
                    Some((_, at)) => {
                        kept("checked-out", behind, Some(format!("checked out in {at}: `git pull --ff-only` there")))
                    }
                    None if !update => {
                        kept("behind", behind, Some(format!("`gm base --refresh` fast-forwards it to {remote}/{b}")))
                    }
                    None => match git(
                        root,
                        &[
                            "update-ref",
                            "-m",
                            &format!("gittem: fast-forward to {remote}/{b}"),
                            &format!("refs/heads/{b}"),
                            &t,
                            &o,
                        ],
                    ) {
                        Some(_) => kept("fast-forwarded", behind, None),
                        None => kept("checked-out", behind, Some("the branch moved while it was updated".into())),
                    },
                }
            }
            (Some(o), Some(t)) if is_ancestor(root, &t, &o) => {
                kept("ahead", 0, Some(format!("{} commits not on {remote}/{b}", count(root, &format!("{t}..{o}")))))
            }
            (Some(o), Some(t)) => kept(
                "diverged",
                count(root, &format!("{o}..{t}")),
                Some(format!("{b} and {remote}/{b} have both moved")),
            ),
        };
        r.branches.push(k);
    }
    r
}

/// How far a checkout's branch is behind its base.
#[derive(Debug, Clone, Serialize)]
pub struct Behind {
    pub branch: Option<String>,
    /// The ref measured against: the remote's copy when it has everything the local one has.
    pub base: String,
    pub base_sha: String,
    pub behind: u64,
    pub ahead: u64,
    /// Days since the first commit of the base the branch doesn't have.
    pub days: u64,
    /// Files changed both on the branch (committed or not) and on the base since they parted.
    pub both_changed: Vec<String>,
    pub rebase: bool,
    pub why: Option<String>,
    pub command: Option<String>,
}

/// The freshest ref of a branch: the remote's copy when it has all of the local one.
fn freshest(root: &Path, remote: Option<&str>, b: &str) -> Option<String> {
    let local = sha(root, &format!("refs/heads/{b}"));
    let theirs = remote.and_then(|r| sha(root, &format!("refs/remotes/{r}/{b}")).map(|s| (format!("{r}/{b}"), s)));
    match (local, theirs) {
        (Some(l), Some((name, t))) => Some(if l == t || is_ancestor(root, &l, &t) { name } else { b.to_string() }),
        (Some(_), None) => Some(b.to_string()),
        (None, Some((name, _))) => Some(name),
        (None, None) => None,
    }
}

fn files(out: Option<String>) -> BTreeSet<String> {
    out.unwrap_or_default().split('\0').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// `base`: a ref to measure against; default the important branch this one parted from last.
pub fn behind(root: &Path, s: &Settings, base: Option<&str>) -> Option<Behind> {
    let head = sha(root, "HEAD")?;
    let branch = git(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let remote = remote(root);
    let (base, short) = match base {
        Some(b) => (b.to_string(), b.rsplit('/').next().unwrap_or(b).to_string()),
        None => {
            // On an important branch itself: its remote copy. Else the important branch with the
            // fewest commits of this one since they parted (the one it was started from).
            let imp = important(root, s);
            if let Some(b) = branch.as_ref().filter(|b| imp.contains(b)) {
                let r = remote.as_deref().map(|r| format!("{r}/{b}")).filter(|r| sha(root, r).is_some())?;
                (r, b.clone())
            } else {
                imp.iter().filter_map(|b| freshest(root, remote.as_deref(), b).map(|r| (r, b.clone()))).min_by_key(
                    |(r, _)| {
                        git(root, &["merge-base", "HEAD", r])
                            .map(|mb| count(root, &format!("{mb}..HEAD")))
                            .unwrap_or(u64::MAX)
                    },
                )?
            }
        }
    };
    let base_sha = sha(root, &base)?;
    let mb = git(root, &["merge-base", &head, &base_sha])?;
    let behind = count(root, &format!("{head}..{base_sha}"));
    let ahead = count(root, &format!("{base_sha}..{head}"));
    let now = crate::sysdetect::now_ms() / 1000;
    let days = if behind == 0 {
        0
    } else {
        git(root, &["log", "--format=%ct", &format!("{head}..{base_sha}")])
            .and_then(|o| o.lines().last().and_then(|t| t.trim().parse::<u64>().ok()))
            .map(|t| now.saturating_sub(t) / 86_400)
            .unwrap_or(0)
    };
    let mut both_changed = Vec::new();
    if behind > 0 {
        let theirs = files(git(root, &["diff", "--name-only", "--no-renames", "-z", &mb, &base_sha]));
        let mut ours = files(git(root, &["diff", "--name-only", "--no-renames", "-z", &mb]));
        ours.extend(files(git(root, &["ls-files", "-z", "--others", "--exclude-standard"])));
        both_changed = ours.intersection(&theirs).cloned().collect();
    }
    let on_base = branch.as_deref() == Some(short.as_str());
    let mut reasons = Vec::new();
    if behind >= s.rebase_after_commits {
        reasons.push(format!("{behind} commits behind"));
    }
    if behind > 0 && days >= s.rebase_after_days {
        reasons.push(format!("missing {base}'s commits for {days} days"));
    }
    if !both_changed.is_empty() {
        reasons.push(format!("{} of your changed files also changed on {base}", both_changed.len()));
    }
    let rebase = behind > 0 && !reasons.is_empty();
    let dirty = git(root, &["status", "--porcelain", "--untracked-files=no"]).is_some_and(|o| !o.is_empty());
    let autostash = if dirty { " --autostash" } else { "" };
    let command = rebase.then(|| {
        if on_base { format!("git pull --rebase{autostash}") } else { format!("git rebase{autostash} {base}") }
    });
    Some(Behind {
        branch,
        base,
        base_sha,
        behind,
        ahead,
        days,
        both_changed,
        rebase,
        why: (!reasons.is_empty()).then(|| reasons.join("; ")),
        command,
    })
}

fn plural(n: usize, w: &str) -> String {
    if n == 1 { format!("1 {w}") } else { format!("{n} {w}s") }
}

/// One line for an agent: how far behind, why it matters, what to run.
pub fn advice(b: &Behind) -> String {
    let who = b.branch.as_deref().map(|x| format!("Branch `{x}`")).unwrap_or_else(|| "This checkout".into());
    let mut s = format!("{who} is {} behind `{}`", plural(b.behind as usize, "commit"), b.base);
    if b.days > 0 {
        s.push_str(&format!(" (the oldest one missing is {} old)", plural(b.days as usize, "day")));
    }
    s.push('.');
    if !b.both_changed.is_empty() {
        let list: Vec<String> = b.both_changed.iter().take(6).map(|f| format!("`{f}`")).collect();
        let more =
            if b.both_changed.len() > 6 { format!(" and {} more", b.both_changed.len() - 6) } else { String::new() };
        s.push_str(&format!(" Changed on both sides, so a rebase may conflict: {}{more}.", list.join(", ")));
    }
    if let Some(c) = &b.command {
        s.push_str(&format!(" Rebase now, while it's small: `{c}`, then run the affected tests again."));
    }
    s
}

static FETCHES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Counts the hub's fetches: what was measured before one may be out of date.
pub fn fetches() -> u64 {
    FETCHES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The hub: refresh each project's important branches every `every` seconds.
pub fn spawn(hub: crate::hub::state::SharedHub) {
    std::thread::Builder::new()
        .name("gm-branches".into())
        .spawn(move || {
            let mut last: std::collections::HashMap<PathBuf, Instant> = Default::default();
            std::thread::sleep(Duration::from_secs(20));
            loop {
                for p in hub.projects() {
                    let s = settings(&p.path);
                    if !s.fetch || last.get(&p.path).is_some_and(|t| t.elapsed() < Duration::from_secs(s.every)) {
                        continue;
                    }
                    last.insert(p.path.clone(), Instant::now());
                    let r = refresh(&p.path, &s, true);
                    for k in r.branches.iter().filter(|k| k.state == "fast-forwarded") {
                        tracing::info!(project = %p.id, branch = %k.branch, commits = k.behind, "fast-forwarded to the remote's copy");
                    }
                    if let Some(e) = &r.error {
                        tracing::warn!(project = %p.id, "keeping branches current: {e}");
                    }
                    if r.fetched {
                        FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                    // The checker sees the moved base now and tells the worktrees it reaches.
                    hub.watches.poke();
                }
                std::thread::sleep(Duration::from_secs(15));
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(dir: &Path, args: &[&str]) {
        let st = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@e")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@e")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "git {args:?}");
    }
    fn commit(dir: &Path, file: &str, text: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        run(dir, &["add", "-A"]);
        run(dir, &["commit", "-qm", file]);
    }

    /// The upstream moves; the hub's refresh fetches it, fast-forwards the local main that is
    /// checked out nowhere, leaves the checked-out develop alone, and the branch is told to rebase
    /// when it falls behind on a file it changed.
    #[test]
    fn keeps_branches_current_and_advises_a_rebase() {
        let d = std::env::temp_dir().join(format!("gm-branches-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (up, me) = (d.join("up"), d.join("me"));
        std::fs::create_dir_all(&up).unwrap();
        run(&up, &["init", "-q", "-b", "main"]);
        commit(&up, "a.txt", "1\n");
        run(&up, &["branch", "develop"]);
        run(&d, &["clone", "-q", up.to_str().unwrap(), "me"]);
        run(&me, &["branch", "develop", "origin/develop"]);
        run(&me, &["checkout", "-qb", "feature", "origin/main"]);
        commit(&me, "a.txt", "mine\n");
        // A worktree holds develop: it is never moved under it.
        run(&me, &["worktree", "add", "-q", d.join("dev").to_str().unwrap(), "develop"]);
        // Upstream: main gains two commits, one on the file the feature changed; develop one.
        commit(&up, "a.txt", "theirs\n");
        commit(&up, "b.txt", "x\n");
        run(&up, &["checkout", "-q", "develop"]);
        commit(&up, "c.txt", "y\n");

        let s = Settings::default();
        assert_eq!(important(&me, &s), vec!["main", "develop"]);
        let r = refresh(&me, &s, true);
        assert!(r.fetched && r.error.is_none(), "{r:?}");
        let state = |b: &str| r.branches.iter().find(|k| k.branch == b).map(|k| (k.state, k.behind)).unwrap();
        assert_eq!(state("main"), ("fast-forwarded", 2));
        assert_eq!(state("develop"), ("checked-out", 1));
        assert_eq!(sha(&me, "main"), sha(&me, "origin/main"));

        let b = behind(&me, &s, None).unwrap();
        assert_eq!((b.base.as_str(), b.behind, b.ahead), ("origin/main", 2, 1));
        assert_eq!(b.both_changed, vec!["a.txt"]);
        assert!(b.rebase);
        assert_eq!(b.command.as_deref(), Some("git rebase origin/main"));
        assert!(advice(&b).contains("`a.txt`"), "{}", advice(&b));

        // After the rebase there is nothing to say.
        run(&me, &["rebase", "-q", "-X", "theirs", "origin/main"]);
        let b = behind(&me, &s, None).unwrap();
        assert!(!b.rebase && b.behind == 0, "{b:?}");

        // Far behind with no shared file: still told, past the threshold.
        let few = Settings { rebase_after_commits: 2, ..Settings::default() };
        run(&up, &["checkout", "-q", "main"]);
        commit(&up, "d.txt", "1\n");
        commit(&up, "e.txt", "1\n");
        refresh(&me, &few, true);
        let b = behind(&me, &few, None).unwrap();
        assert!(b.rebase && b.both_changed.is_empty() && b.why.as_deref() == Some("2 commits behind"), "{b:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
