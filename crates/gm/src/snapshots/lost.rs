//! Around a shell command that throws away uncommitted work: the snapshot before it, and what to
//! tell the agent after, when something is gone.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::risky::{self, Kind};
use super::state::Git;
use super::{Snapshot, When, Why, of, take};

/// What a command line throws away in one checkout.
struct Threat {
    root: PathBuf,
    what: String,
    kinds: Vec<Kind>,
    /// None: more than files it names.
    under: Option<Vec<PathBuf>>,
}

/// By checkout: `git reset --hard && git clean -fd` needs one snapshot, before the first.
fn threats(cmd: &str, cwd: &Path) -> Vec<Threat> {
    let mut out: Vec<Threat> = Vec::new();
    for r in risky::of(cmd, cwd) {
        match out.iter_mut().find(|t| t.root == r.root) {
            Some(t) => {
                t.what += &format!(" && {}", r.what);
                t.kinds.push(r.kind);
                t.under = t.under.take().zip(r.under).map(|(a, b)| [a, b].concat());
            }
            None => out.push(Threat { root: r.root, what: r.what, kinds: vec![r.kind], under: r.under }),
        }
    }
    out
}

/// Before the command runs. What fails here must not hold the command up: it goes to the log.
pub fn take_before(cmd: &str, cwd: &Path, session: Option<&str>, agent: &str) -> Vec<Snapshot> {
    let mut out = Vec::new();
    for t in threats(cmd, cwd) {
        let all = |k: Kind| t.kinds.iter().all(|x| *x == k);
        let when = match &t.under {
            Some(dirs) => When::Under(dirs),
            None if all(Kind::Files) => When::Changed,
            None if all(Kind::Stash) => When::Stashed,
            None => When::Always,
        };
        let why = Why {
            kind: "command".into(),
            before: Some(t.what.clone()),
            session: session.map(String::from),
            agent: Some(agent.into()),
        };
        match take(&t.root, why, when, t.kinds.contains(&Kind::Stash)) {
            Ok(s) => out.extend(s),
            Err(e) => tracing::warn!("no snapshot before `{}`: {e:#}", t.what),
        }
    }
    out
}

/// After the command: a note for each checkout where work that wasn't committed is gone.
pub fn notes_after(cmd: &str, cwd: &Path, session: Option<&str>) -> Vec<String> {
    threats(cmd, cwd).iter().filter_map(|t| note(t, session)).collect()
}

fn names(all: &[&str]) -> String {
    let shown = all.iter().take(3).map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
    if all.len() > 3 { format!("{shown} and {} more", all.len() - 3) } else { shown }
}

fn count(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

fn note(t: &Threat, session: Option<&str>) -> Option<String> {
    // An abort puts the files back as it was asked to.
    if t.kinds.iter().all(|k| *k == Kind::Abort) {
        return None;
    }
    // The one taken before this command, a moment ago.
    let mine = |s: &Snapshot| s.why.before.as_ref() == Some(&t.what) && s.why.session.as_deref() == session;
    let s = of(&t.root).into_iter().find(|s| s.why.kind == "command" && mine(s))?;
    let git = Git::new(&t.root, false).ok()?;
    let mut gone: Vec<String> = Vec::new();
    if t.kinds.contains(&Kind::Stash) {
        let now: HashSet<String> = git.stashes().into_iter().map(|s| s.oid).collect();
        let dropped: Vec<&str> =
            s.stashes.iter().filter(|x| !now.contains(&x.oid)).map(|x| x.message.as_str()).collect();
        if !dropped.is_empty() {
            gone.push(format!("{} ({})", count(dropped.len(), "stash", "stashes"), names(&dropped)));
        }
    }
    let files = lost_files(&git, &s, t.kinds.contains(&Kind::Rebase));
    if !files.is_empty() {
        let shown: Vec<&str> = files.iter().map(String::as_str).collect();
        gone.push(format!("uncommitted changes in {} ({})", count(files.len(), "file", "files"), names(&shown)));
    }
    if t.kinds.contains(&Kind::Reset)
        && let Some(head) = &s.state.head
    {
        let args = ["rev-list", "--count", head, "--not", "HEAD", "--branches", "--tags", "--remotes"];
        let n = git.run(None, &args, None).ok().and_then(|n| n.parse().ok()).unwrap_or(0);
        if n > 0 {
            gone.push(format!("{} that no branch has now", count(n, "commit", "commits")));
        }
    }
    if gone.is_empty() {
        return None;
    }
    let mut text = format!(
        "`{}` threw away {}. gittem kept them in snapshot {id}: if they are still needed, `gm worktree back {id}` puts the checkout back as it was before the command, and `gm worktree back {id} --file PATH` one file or folder.",
        t.what,
        gone.join(" and "),
        id = s.id
    );
    if !s.left_out().is_empty() {
        let out: Vec<&str> = s.left_out().iter().map(|l| l.path.as_str()).collect();
        text += &format!(" Not in it: {} (`gm worktree snapshots` says why).", names(&out));
    }
    Some(text)
}

/// The snapshot's uncommitted files whose content is gone from the checkout.
fn lost_files(git: &Git, s: &Snapshot, rebase: bool) -> Vec<String> {
    let kept: Vec<_> = s.state.files.iter().filter(|f| f.oid.is_some()).collect();
    let is_file = |p: &str| git.root.join(p).symlink_metadata().is_ok_and(|m| !m.is_dir());
    let there: Vec<&str> = kept.iter().map(|f| f.path.as_str()).filter(|p| is_file(p)).collect();
    let Ok(oids) = git.hash(&there, false) else { return vec![] };
    let same: HashSet<(&str, &str)> = there.iter().copied().zip(oids.iter().map(String::as_str)).collect();
    let mut lost: Vec<String> = kept
        .iter()
        .filter(|f| !same.contains(&(f.path.as_str(), f.oid.as_deref().unwrap_or(""))))
        .map(|f| f.path.clone())
        .collect();
    // A rebase brings others' changes into the same files (`git stash; git rebase; git stash pop`):
    // the work is gone only where nothing uncommitted is left.
    if rebase && !lost.is_empty() {
        let now: HashSet<String> = git.status().unwrap_or_default().into_iter().map(|(_, p)| p).collect();
        lost.retain(|p| !now.contains(p));
    }
    lost
}
