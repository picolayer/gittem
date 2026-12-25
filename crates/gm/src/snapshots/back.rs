//! Put a checkout back as a snapshot has it: its files, its index, the branch's commit, a merge
//! under way, dropped stashes. The checkout as it is now becomes a snapshot first.

use std::collections::{HashMap, HashSet};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;

use super::state::{Changed, Git, State};
use super::{Snapshot, When, Why, find, take_with};

#[derive(Debug, Serialize)]
pub struct Back {
    pub path: String,
    /// The snapshot gone back to.
    pub id: String,
    /// The snapshot of how it was until now.
    pub undo: String,
    pub written: usize,
    pub removed: usize,
    pub notes: Vec<String>,
}

impl Back {
    pub fn did(&self) -> String {
        let n = |n: usize| format!("{n} file{}", if n == 1 { "" } else { "s" });
        match (self.written, self.removed) {
            (0, 0) => "no file differed".into(),
            (w, 0) => format!("{} written", n(w)),
            (0, r) => format!("{} removed", n(r)),
            (w, r) => format!("{} written, {r} removed", n(w)),
        }
    }
}

fn short(c: &str) -> &str {
    c.get(..10).unwrap_or(c)
}

fn within(path: &str, at: &str) -> bool {
    let at = at.trim_end_matches('/');
    at.is_empty() || path.strip_prefix(at).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// Go back to snapshot `id`. With `only` (files or folders, from the top of the checkout): just
/// their content, and the index and the branch stay.
pub fn back(root: &Path, id: &str, only: &[String], who: Why) -> Result<Back> {
    let root = root.canonicalize()?;
    let to = find(&root, id)?;
    let git = Git::new(&root, false)?;
    if git.dir.join("index.lock").exists() {
        bail!("another git command is running here (index.lock)");
    }
    let whole = only.is_empty();
    if whole {
        fits(&git, &to)?;
    }
    // A file that git ignores now and the snapshot has: kept as well, or it would be lost.
    let now = git.state(git.status()?, &[])?;
    let there = |c: &Changed| c.is_new() && root.join(&c.path).symlink_metadata().is_ok_and(|m| !m.is_dir());
    let also: Vec<String> = git.diff(&now.work, &to.state.work)?.into_iter().filter(there).map(|c| c.path).collect();
    let why = Why { kind: "back".into(), before: Some(to.id.clone()), ..who };
    let undo =
        take_with(&root, why, When::Always, !to.stashes.is_empty(), &also)?.context("a snapshot of how it is now")?;
    go(&git, &to, &undo, only)
        .with_context(|| format!("went back only in part; `gm worktree back {}` puts it as it was before", undo.id))
}

/// Whether the whole of it can go back from where the checkout is.
fn fits(git: &Git, to: &Snapshot) -> Result<()> {
    if git.rebasing() && !to.state.rebasing {
        bail!("a rebase is under way: end it with `git rebase --abort`, then go back");
    }
    let branch = git.branch();
    if branch != to.state.branch {
        let now = branch.map_or("no branch".into(), |b| format!("`{b}`"));
        let (was, how) = match (&to.state.branch, &to.state.head) {
            (Some(b), _) => (format!("`{b}`"), format!("git switch {b}")),
            (None, h) => ("no branch".into(), format!("git switch --detach {}", short(h.as_deref().unwrap_or("HEAD")))),
        };
        bail!("it was taken on {was}, and this is on {now}: `{how}` first, or take single files with --file");
    }
    if to.state.head.is_none() && git.head().is_some() {
        bail!("it is from before the first commit: take single files with --file");
    }
    Ok(())
}

fn go(git: &Git, to: &Snapshot, undo: &Snapshot, only: &[String]) -> Result<Back> {
    let (then, now) = (&to.state, &undo.state);
    let mut notes = Vec::new();
    for o in only {
        let here = |l: &&super::LeftOut| within(&l.path, o);
        notes.extend(then.left_out.iter().filter(here).map(|l| format!("{} isn't in the snapshot: {}", l.path, l.why)));
    }
    let asked = |p: &str| only.is_empty() || only.iter().any(|o| within(p, o));
    let unsaved: HashSet<&str> = then.left_out.iter().chain(&now.left_out).map(|l| l.path.as_str()).collect();
    let mut changes = git.diff(&now.work, &then.work)?;
    changes.retain(|c| asked(&c.path));
    let (written, removed) = files(git, then, &changes, &unsaved, &mut notes)?;
    if only.is_empty() {
        index(git, then, now)?;
        head(git, to, now, &undo.id, &mut notes)?;
        git.put_merging(&then.merging)?;
        if then.rebasing && !git.rebasing() {
            notes.push("it was taken in the middle of a rebase, which doesn't go on again".into());
        }
        stashes(git, to, &mut notes)?;
    }
    Ok(Back {
        path: git.root.to_string_lossy().into_owned(),
        id: to.id.clone(),
        undo: undo.id.clone(),
        written,
        removed,
        notes,
    })
}

/// Whether a file can be written at `rel` without following a link out of the checkout.
fn plain_parents(root: &Path, rel: &str) -> bool {
    let mut at = root.to_path_buf();
    let Some((dirs, _)) = rel.rsplit_once('/') else { return true };
    dirs.split('/').all(|d| {
        at.push(d);
        at.symlink_metadata().map_or(true, |m| m.is_dir())
    })
}

fn files(
    git: &Git,
    then: &State,
    changes: &[Changed],
    unsaved: &HashSet<&str>,
    notes: &mut Vec<String>,
) -> Result<(usize, usize)> {
    let root = git.root;
    let mut write: Vec<&Changed> = Vec::new();
    let mut removed = 0;
    for c in changes {
        if c.is_submodule() {
            notes.push(format!("{} is a submodule: left as it is", c.path));
        } else if unsaved.contains(c.path.as_str()) {
            notes.push(format!("{} was too large or couldn't be read for a snapshot: left as it is", c.path));
        } else if !c.gone() {
            write.push(c);
        } else if plain_parents(root, &c.path) {
            let at = root.join(&c.path);
            if at.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
                std::fs::remove_file(&at).with_context(|| c.path.clone())?;
                removed += 1;
            }
            // The folders it leaves empty go too: git doesn't have empty ones.
            for d in at.ancestors().skip(1).take_while(|d| *d != root) {
                if std::fs::remove_dir(d).is_err() {
                    break;
                }
            }
        }
    }
    write.retain(|c| {
        let dir = root.join(&c.path).symlink_metadata().is_ok_and(|m| m.is_dir());
        let ok = !dir && plain_parents(root, &c.path);
        if !ok {
            notes.push(format!("{} couldn't be written: a folder or link that git ignores is in the way", c.path));
        }
        ok
    });
    // What wasn't committed is there byte for byte; the rest goes through git's filters (line
    // ends, LFS), as a checkout does.
    let exact: HashSet<&str> = then.files.iter().filter(|f| f.oid.is_some()).map(|f| f.path.as_str()).collect();
    let (raw, clean): (Vec<&Changed>, Vec<&Changed>) = write.iter().partition(|c| exact.contains(c.path.as_str()));
    raw_files(git, &raw)?;
    // The attributes say which filters the others get.
    let (first, rest): (Vec<&Changed>, Vec<&Changed>) =
        clean.into_iter().partition(|c| c.path.rsplit('/').next() == Some(".gitattributes"));
    for some in [first, rest].iter().filter(|s| !s.is_empty()) {
        let index = git.scratch("checkout");
        let _ = std::fs::remove_file(&index);
        let lines: String = some.iter().map(|c| format!("{} {}\t{}\0", c.mode, c.oid, c.path)).collect();
        git.set(Some(&index), &lines)?;
        let paths: String = some.iter().map(|c| format!("{}\0", c.path)).collect();
        git.run(Some(&index), &["checkout-index", "-f", "-q", "-z", "--stdin"], Some(paths.as_bytes()))?;
    }
    Ok((write.len(), removed))
}

/// Write files with their blob's bytes, each at once: a reader sees the old one or the new one.
fn raw_files(git: &Git, all: &[&Changed]) -> Result<()> {
    if all.is_empty() {
        return Ok(());
    }
    let ask: String = all.iter().map(|c| format!("{}\n", c.oid)).collect();
    let out = git.bytes(None, &["cat-file", "--batch"], Some(ask.as_bytes()))?;
    let mut rest = out.as_slice();
    for c in all {
        let cut = rest.iter().position(|b| *b == b'\n').ok_or_else(|| anyhow!("cat-file ended early"))?;
        let head = String::from_utf8_lossy(&rest[..cut]).into_owned();
        let size: usize = head.rsplit(' ').next().and_then(|n| n.parse().ok()).ok_or_else(|| anyhow!("{head}"))?;
        let body = rest.get(cut + 1..cut + 1 + size).ok_or_else(|| anyhow!("cat-file ended early"))?;
        rest = rest.get(cut + size + 2..).unwrap_or_default();
        let at = git.root.join(&c.path);
        let dir = at.parent().unwrap_or(git.root);
        std::fs::create_dir_all(dir)?;
        let new = dir.join(format!(".gm-back-{}", uuid::Uuid::new_v4().simple()));
        let put = || -> std::io::Result<()> {
            if c.mode == "120000" {
                use std::os::unix::ffi::OsStrExt;
                std::os::unix::fs::symlink(std::ffi::OsStr::from_bytes(body), &new)?;
            } else {
                std::fs::write(&new, body)?;
                // The permissions the file has now, and those a new one gets; git knows one bit.
                let old = at.symlink_metadata().ok().filter(|m| m.is_file()).map(|m| m.permissions().mode());
                let mode = old.unwrap_or(new.metadata()?.permissions().mode()) & 0o777;
                let run = if c.mode == "100755" { mode | (mode & 0o444) >> 2 } else { mode & !0o111 };
                std::fs::set_permissions(&new, std::fs::Permissions::from_mode(run))?;
            }
            std::fs::rename(&new, &at)
        };
        if let Err(e) = put() {
            let _ = std::fs::remove_file(&new);
            bail!("{}: {e}", c.path);
        }
    }
    Ok(())
}

fn index(git: &Git, then: &State, now: &State) -> Result<()> {
    let of = |l: &String| l.split_once('\t').map(|(_, p)| p.to_string());
    let mut lines = String::new();
    // Entries a tree can't hold: out first, so what the trees say comes on top.
    let special = now.unmerged.iter().chain(&then.unmerged).filter_map(of).chain(now.intended.iter().cloned());
    for p in special.collect::<HashSet<_>>() {
        lines += &git.without(&p);
    }
    for c in git.diff(&now.index, &then.index)? {
        lines += &match c.gone() {
            true => git.without(&c.path),
            false => format!("{} {}\t{}\0", c.mode, c.oid, c.path),
        };
    }
    for l in &then.unmerged {
        lines += &format!("{l}\0");
    }
    git.set(None, &lines)?;
    if !then.intended.is_empty() {
        let mut args = vec!["--literal-pathspecs", "add", "-N", "-f", "--"];
        args.extend(then.intended.iter().map(String::as_str));
        git.run(None, &args, None)?;
    }
    // Its exit code says that something is changed, which is expected.
    let _ = git.run(None, &["update-index", "-q", "--refresh"], None);
    Ok(())
}

fn head(git: &Git, to: &Snapshot, now: &State, undo: &str, notes: &mut Vec<String>) -> Result<()> {
    let (Some(was), Some(is)) = (&to.state.head, &now.head) else { return Ok(()) };
    if was == is {
        return Ok(());
    }
    let why = format!("gm worktree back {}", to.id);
    git.run(None, &["update-ref", "-m", &why, "HEAD", was, is], None)?;
    let after = git.run(None, &["rev-list", "--count", &format!("{was}..{is}")], None).unwrap_or_default();
    let what = to.state.branch.clone().map_or("HEAD".into(), |b| format!("`{b}`"));
    let more = match after.as_str() {
        "" | "0" => String::new(),
        "1" => format!("; 1 commit since then is kept in snapshot {undo}"),
        n => format!("; {n} commits since then are kept in snapshot {undo}"),
    };
    notes.push(format!("{what} is at {} again, it was at {}{more}", short(was), short(is)));
    Ok(())
}

/// Stashes the snapshot has and the repository hasn't any more, the oldest first.
fn stashes(git: &Git, to: &Snapshot, notes: &mut Vec<String>) -> Result<()> {
    if to.stashes.is_empty() {
        return Ok(());
    }
    let now: HashMap<String, String> = git.stashes().into_iter().map(|s| (s.oid, s.message)).collect();
    for s in to.stashes.iter().rev().filter(|s| !now.contains_key(&s.oid)) {
        git.run(None, &["stash", "store", "-m", &s.message, &s.oid], None)?;
        notes.push(format!("the stash \"{}\" is back, as stash@{{0}}", s.message));
    }
    Ok(())
}
