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
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::git;
use serde::{Deserialize, Serialize};

/// `branches:` in .gittem/project.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The default branch, the one changes merge into (default: the remote's HEAD, else main or
    /// master). For repositories whose remote HEAD isn't set, or isn't the integration branch.
    pub default: Option<String>,
    /// Branches kept current besides the default branch (default: main, master, develop, dev and
    /// staging, when the remote has them).
    pub keep_current: Option<Vec<String>>,
    /// Whether the hub fetches them (default: yes; GITTEM_FETCH=off turns it off everywhere).
    pub fetch: bool,
    /// Seconds between fetches.
    pub every: u64,
    /// Advise a rebase this many commits behind…
    pub rebase_after_commits: u64,
    /// …or this many days after the first commit the branch is missing.
    pub rebase_after_days: u64,
    /// The files that instruct agents (git pathspecs): when the base changed one since the
    /// branch parted from it, the session is told which, and how to read the current version.
    pub instructions: Option<Vec<String>>,
}

/// Agent instructions as the common tools read them.
const INSTRUCTIONS: [&str; 10] = [
    ":(glob)**/CLAUDE.md",
    ":(glob)**/AGENTS.md",
    ":(glob)**/GEMINI.md",
    ".claude/rules",
    ".claude/skills",
    ".claude/agents",
    ".claude/commands",
    ".cursor/rules",
    ".github/copilot-instructions.md",
    ".github/instructions",
];

impl Default for Settings {
    fn default() -> Self {
        Settings {
            default: None,
            keep_current: None,
            fetch: true,
            every: 300,
            rebase_after_commits: 30,
            rebase_after_days: 3,
            instructions: None,
        }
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

fn sha(root: &Path, r: &str) -> Option<String> {
    git::read_trimmed(root, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]).filter(|s| !s.is_empty())
}

fn is_ancestor(root: &Path, a: &str, b: &str) -> bool {
    git::read_trimmed(root, &["merge-base", "--is-ancestor", a, b]).is_some()
}

fn count(root: &Path, range: &str) -> u64 {
    git::read_trimmed(root, &["rev-list", "--count", range]).and_then(|n| n.parse().ok()).unwrap_or(0)
}

/// The remote the important branches come from: `origin`, else the only remote.
pub fn remote(root: &Path) -> Option<String> {
    let list = git::read_trimmed(root, &["remote"])?;
    let remotes: Vec<&str> = list.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if remotes.contains(&"origin") {
        return Some("origin".into());
    }
    (remotes.len() == 1).then(|| remotes[0].to_string())
}

/// The default branch's short name, and how it was found: `branches: default:`, else the
/// remote's HEAD, else the first of main, master, develop and trunk that exists.
fn default_branch(root: &Path, remote: Option<&str>, s: &Settings) -> Option<(String, String)> {
    if let Some(d) = s.default.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        return Some((d.to_string(), "the default branch set in .gittem/project.yaml".into()));
    }
    if let Some(r) = remote
        && let Some(h) = git::read_trimmed(root, &["symbolic-ref", "--quiet", &format!("refs/remotes/{r}/HEAD")])
        && let Some((_, b)) = h.rsplit_once(&format!("refs/remotes/{r}/"))
    {
        return Some((b.to_string(), format!("the default branch of `{r}`")));
    }
    let b = ["main", "master", "develop", "trunk"]
        .into_iter()
        .find(|b| sha(root, b).is_some() || remote.is_some_and(|r| sha(root, &format!("{r}/{b}")).is_some()))?;
    let why = match remote {
        Some(r) => format!(
            "assumed: `{r}/HEAD` isn't set (`git remote set-head {r} --auto`, or `branches: default:` in \
             .gittem/project.yaml)"
        ),
        None => "assumed: the repository has no remote".into(),
    };
    Some((b.to_string(), why))
}

/// A ref to measure a change against, and why that one: shown next to every count of changes.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Base {
    /// e.g. `origin/develop`.
    pub name: String,
    pub why: String,
}

/// The default branch as a ref: the remote's copy when there is one, else the local branch.
pub fn default_ref(root: &Path) -> Option<Base> {
    let remote = remote(root);
    let (b, why) = default_branch(root, remote.as_deref(), &settings(root))?;
    let theirs = remote.map(|r| format!("{r}/{b}")).filter(|r| sha(root, r).is_some());
    let name = theirs.or_else(|| sha(root, &b).map(|_| b))?;
    Some(Base { name, why })
}

/// The default branch as reviewed: the full name of `origin`'s copy, and the short one to show. For
/// what an agent mustn't decide itself, so nothing in the checkout counts: `branches: default:` is
/// read as merged, and the full name can't be taken by a tag or a local branch called
/// `origin/main`, which git would look at first.
pub fn reviewed_ref(root: &Path) -> Option<(String, String)> {
    const ORIGIN: &str = "refs/remotes/origin/";
    let full = |b: &str| Some(format!("{ORIGIN}{b}")).filter(|r| sha(root, r).is_some());
    let head = git::read_trimmed(root, &["symbolic-ref", "--quiet", &format!("{ORIGIN}HEAD")])
        .and_then(|h| full(h.strip_prefix(ORIGIN)?))
        .or_else(|| ["main", "master", "develop", "trunk"].into_iter().find_map(full))?;
    let merged = git::read(root, &["show", &format!("{head}:.gittem/project.yaml")]).unwrap_or_default();
    let set = serde_yaml_ng::from_str::<ProjectFile>(&merged).ok().and_then(|f| f.branches?.default);
    let r = match set.as_deref().map(str::trim).filter(|b| !b.is_empty()) {
        Some(b) => full(b)?,
        None => head,
    };
    let short = r.trim_start_matches("refs/remotes/").to_string();
    Some((r, short))
}

/// What a checkout's change is measured against. On a long-lived branch: its copy on the remote.
/// Elsewhere: the long-lived branch it was started from, the one with the fewest commits of this
/// branch since they parted (one that hasn't moved since, then the default branch, on a tie).
pub fn base(root: &Path) -> Option<Base> {
    let s = settings(root);
    let remote = remote(root);
    let branch = git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let def = default_branch(root, remote.as_deref(), &s);
    let imp = important_from(root, &s, remote.as_deref(), def.as_ref().map(|(b, _)| b.clone()));
    if let Some(b) = branch.filter(|b| imp.contains(b)) {
        let kind =
            if def.as_ref().is_some_and(|(d, _)| *d == b) { "the default branch" } else { "a long-lived branch" };
        return Some(match remote.as_deref().map(|r| format!("{r}/{b}")).filter(|r| sha(root, r).is_some()) {
            Some(r) => Base { name: r, why: format!("`{b}` is {kind}: its copy on the remote") },
            None => Base { why: format!("`{b}` is {kind} with no copy on a remote: its last commit"), name: b },
        });
    }
    let (i, name) =
        imp.iter().enumerate().filter_map(|(i, b)| freshest(root, remote.as_deref(), b).map(|r| (i, r))).min_by_key(
            |(i, r)| {
                // Fewest commits of this branch since they parted; on a tie, one that hasn't moved
                // since (a hotfix from main isn't measured against a develop that contains main);
                // then the default branch.
                let own = git::read_trimmed(root, &["merge-base", "HEAD", r])
                    .map(|mb| count(root, &format!("{mb}..HEAD")))
                    .unwrap_or(u64::MAX);
                (own, count(root, &format!("HEAD..{r}")) > 0, *i)
            },
        )?;
    let why = match (i, def) {
        (0, Some((_, why))) => why,
        _ => format!("the long-lived branch this one was started from (`{}`)", imp[i]),
    };
    Some(Base { name, why })
}

/// The important branches, default branch first.
pub fn important(root: &Path, s: &Settings) -> Vec<String> {
    let remote = remote(root);
    let def = default_branch(root, remote.as_deref(), s).map(|(b, _)| b);
    important_from(root, s, remote.as_deref(), def)
}

fn important_from(root: &Path, s: &Settings, remote: Option<&str>, default: Option<String>) -> Vec<String> {
    let mut out: Vec<String> = default.into_iter().collect();
    let extra: Vec<String> = match (&s.keep_current, remote) {
        (Some(list), _) => list.clone(),
        (None, None) => vec![],
        // The usual long-lived names the remote has, in one call.
        (None, Some(r)) => {
            let refs: Vec<String> = ["main", "master", "develop", "dev", "staging"]
                .iter()
                .map(|b| format!("refs/remotes/{r}/{b}"))
                .collect();
            let mut args = vec!["for-each-ref", "--format=%(refname)"];
            args.extend(refs.iter().map(String::as_str));
            let have = git::read(root, &args).unwrap_or_default();
            refs.iter()
                .filter(|r| have.lines().any(|l| l == r.as_str()))
                .filter_map(|r| r.rsplit('/').next().map(str::to_string))
                .collect()
        }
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
    let mut child = crate::git::command(root)
        .args(["fetch", "--quiet", "--no-tags", "--no-write-fetch-head", remote])
        .args(&specs)
        .env("GCM_INTERACTIVE", "never")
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
    let Some(out) = git::read_trimmed(root, &["worktree", "list", "--porcelain"]) else { return vec![] };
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
                    None => match git::read_trimmed(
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
    /// Agent instructions the base changed since they parted, and how: added, changed, removed.
    pub instructions: Vec<(String, &'static str)>,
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
    let branch = git::read_trimmed(root, &["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD");
    let remote = remote(root);
    let (base, short) = match base {
        Some(b) => (b.to_string(), b.rsplit('/').next().unwrap_or(b).to_string()),
        None => {
            let b = self::base(root)?.name;
            if branch.as_ref() == Some(&b) {
                return None;
            }
            let short = remote.as_deref().and_then(|r| b.strip_prefix(&format!("{r}/"))).unwrap_or(&b).to_string();
            (b, short)
        }
    };
    let base_sha = sha(root, &base)?;
    let mb = git::read_trimmed(root, &["merge-base", &head, &base_sha])?;
    let behind = count(root, &format!("{head}..{base_sha}"));
    let ahead = count(root, &format!("{base_sha}..{head}"));
    let now = crate::sysdetect::now_ms() / 1000;
    let days = if behind == 0 {
        0
    } else {
        git::read_trimmed(root, &["log", "--format=%ct", &format!("{head}..{base_sha}")])
            .and_then(|o| o.lines().last().and_then(|t| t.trim().parse::<u64>().ok()))
            .map(|t| now.saturating_sub(t) / 86_400)
            .unwrap_or(0)
    };
    let mut both_changed = Vec::new();
    if behind > 0 {
        let theirs = files(git::read_trimmed(root, &["diff", "--name-only", "--no-renames", "-z", &mb, &base_sha]));
        let mut ours = files(git::read_trimmed(root, &["diff", "--name-only", "--no-renames", "-z", &mb]));
        ours.extend(files(git::read_trimmed(root, &["ls-files", "-z", "--others", "--exclude-standard"])));
        both_changed = ours.intersection(&theirs).cloned().collect();
    }
    let instructions = if behind > 0 { instructions_changed(root, s, &mb, &base_sha) } else { vec![] };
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
    if !instructions.is_empty() {
        reasons.push(format!("{} changed on {base}", plural(instructions.len(), "agent instruction file")));
    }
    let rebase = behind > 0 && !reasons.is_empty();
    let dirty =
        git::read_trimmed(root, &["status", "--porcelain", "--untracked-files=no"]).is_some_and(|o| !o.is_empty());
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
        instructions,
        rebase,
        why: (!reasons.is_empty()).then(|| reasons.join("; ")),
        command,
    })
}

fn plural(n: usize, w: &str) -> String {
    if n == 1 { format!("1 {w}") } else { format!("{n} {w}s") }
}

/// One line for an agent: how far behind, why it matters, what to run.
/// The agent instructions changed between two commits, and how.
fn instructions_changed(root: &Path, s: &Settings, from: &str, to: &str) -> Vec<(String, &'static str)> {
    let specs: Vec<&str> = match &s.instructions {
        Some(v) => v.iter().map(String::as_str).collect(),
        None => INSTRUCTIONS.to_vec(),
    };
    if specs.is_empty() {
        return vec![];
    }
    let mut args = vec!["diff", "--name-status", "--no-renames", "-z", from, to, "--"];
    args.extend(specs);
    let out = git::read_trimmed(root, &args).unwrap_or_default();
    let parts: Vec<&str> = out.split('\0').filter(|p| !p.is_empty()).collect();
    let mut v = parts
        .chunks(2)
        .filter_map(|c| {
            let how = match c.first()?.chars().next()? {
                'A' => "added",
                'D' => "removed",
                _ => "changed",
            };
            Some((c.get(1)?.to_string(), how))
        })
        .collect::<Vec<_>>();
    // Whole-repository instructions first, then what was removed or added.
    let top = |f: &str| !["CLAUDE.md", "AGENTS.md", "GEMINI.md"].iter().any(|n| f.rsplit('/').next() == Some(*n));
    let order = |how: &str| ["removed", "added", "changed"].iter().position(|h| *h == how);
    v.sort_by(|a, b| (top(&a.0), order(a.1), &a.0).cmp(&(top(&b.0), order(b.1), &b.0)));
    v
}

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
    if !b.instructions.is_empty() {
        let list: Vec<String> = b.instructions.iter().take(8).map(|(f, how)| format!("`{f}` ({how})")).collect();
        let more =
            if b.instructions.len() > 8 { format!(" and {} more", b.instructions.len() - 8) } else { String::new() };
        s.push_str(&format!(
            " The agent instructions on `{}` differ from the ones this session loaded: {}{more}. Until you rebase, \
             follow the current ones: `git show {}:<path>`.",
            b.base,
            list.join(", "),
            b.base
        ));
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
    use std::process::Command;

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

        assert!(b.instructions.is_empty(), "{b:?}");

        // Upstream adds an agent rule: named, with how to read it; the setting can turn it off.
        run(&up, &["checkout", "-q", "main"]);
        std::fs::create_dir_all(up.join(".claude/rules")).unwrap();
        commit(&up, ".claude/rules/db.md", "never drop tables\n");
        refresh(&me, &s, true);
        let b = behind(&me, &s, None).unwrap();
        assert_eq!(b.instructions, vec![(".claude/rules/db.md".to_string(), "added")], "{b:?}");
        assert!(b.rebase && advice(&b).contains("`git show origin/main:<path>`"), "{}", advice(&b));
        let none = Settings { instructions: Some(vec![]), ..Settings::default() };
        assert!(behind(&me, &none, None).unwrap().instructions.is_empty());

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

    /// A remote whose default branch is `develop`, and a local `main` far behind: a clean
    /// checkout of develop has no change, a feature branch only its own, a hotfix branch from
    /// main is measured against main, and the setting wins over the remote.
    #[test]
    fn the_base_follows_the_remote_default_branch() {
        let d = std::env::temp_dir().join(format!("gm-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (up, me) = (d.join("up"), d.join("me"));
        std::fs::create_dir_all(&up).unwrap();
        run(&up, &["init", "-q", "-b", "main"]);
        commit(&up, "a.txt", "1\n");
        run(&up, &["checkout", "-qb", "develop"]);
        for i in 0..5 {
            commit(&up, &format!("d{i}.txt"), "x\n");
        }
        run(&d, &["clone", "-q", up.to_str().unwrap(), "me"]);
        run(&me, &["branch", "main", "origin/main"]);

        let base_of = |dir: &Path| base(dir).map(|b| (b.name, b.why)).unwrap();
        let changed = |dir: &Path| {
            let b = crate::checks::resolve_base(dir, None, None);
            (b.base.clone().unwrap(), crate::checks::changed_files(dir, &b).unwrap())
        };
        // On develop itself: nothing changed.
        let (name, why) = base_of(&me);
        assert_eq!(name, "origin/develop");
        assert!(why.contains("default branch"), "{why}");
        assert_eq!(changed(&me), ("origin/develop".to_string(), vec![]));

        // A feature branch from develop: its own file only.
        run(&me, &["checkout", "-qb", "feature"]);
        commit(&me, "f.txt", "f\n");
        assert_eq!(changed(&me), ("origin/develop".to_string(), vec!["f.txt".to_string()]));
        assert_eq!(base_of(&me).1, "the default branch of `origin`");
        assert_eq!(crate::diagnostics::merge_base(&me, None).unwrap(), sha(&me, "origin/develop").unwrap());

        // A hotfix branch from main: against main.
        run(&me, &["checkout", "-qb", "hotfix", "origin/main"]);
        commit(&me, "h.txt", "h\n");
        assert_eq!(changed(&me), ("origin/main".to_string(), vec!["h.txt".to_string()]));
        assert!(base_of(&me).1.contains("started from (`main`)"), "{:?}", base_of(&me));

        // Detached at develop's tip (a CI checkout, an agent's scratch worktree): nothing changed.
        run(&me, &["checkout", "-q", "--detach", "origin/develop"]);
        assert_eq!(changed(&me), ("origin/develop".to_string(), vec![]));

        // Without origin/HEAD, gm says it assumed main; the setting overrides that.
        run(&me, &["remote", "set-head", "origin", "-d"]);
        let assumed = default_ref(&me).unwrap();
        assert!(assumed.name == "origin/main" && assumed.why.starts_with("assumed"), "{assumed:?}");
        std::fs::create_dir_all(me.join(".gittem")).unwrap();
        std::fs::write(me.join(".gittem/project.yaml"), "branches:\n  default: develop\n").unwrap();
        assert_eq!(base_of(&me), ("origin/develop".into(), "the default branch set in .gittem/project.yaml".into()));
        assert_eq!(crate::hub::worktrees::default_branch(&me).as_deref(), Some("origin/develop"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
