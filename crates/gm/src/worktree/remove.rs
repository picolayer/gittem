//! Taking worktrees away: teardown, the trash and restoring from it, deleting in the background,
//! and finding the worktrees whose work has landed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};

use super::create::checked_out_at;
use super::register::unique_admin;
use super::setup::step_env;
use super::{
    Config, Meta, Ran, RemoveOpts, Removed, Repo, Restored, Step, TrashEntry, folder_name, image, read_json, save_json,
    steps, write_json,
};
use crate::git;
use crate::sysdetect::now_ms;

fn admin_of(tree: &Path) -> Option<PathBuf> {
    let t = std::fs::read_to_string(tree.join(".git")).ok()?;
    let p = PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim());
    Some(if p.is_absolute() { p } else { tree.join(p) })
}

/// Run the configured teardown commands in a worktree.
pub fn teardown(repo: &Repo, path: &Path, cfg: &Config) -> Vec<Ran> {
    let env = step_env(repo, path, cfg);
    cfg.teardown
        .iter()
        .enumerate()
        .map(|(i, c)| {
            steps::run(
                path,
                &Step { name: format!("teardown {}", i + 1), run: c.clone(), ..Default::default() },
                "remove",
                &env,
            )
        })
        .collect()
}

/// The worktree that `target` names: its branch, its folder's name, or the path of its root, seen
/// from `cwd`. `.` is the one `cwd` is in. Another folder inside a worktree never stands for the
/// whole: many branches have the name of one (`docs`, `web`).
pub fn resolve(repo: &Repo, cwd: &Path, target: &str) -> Result<PathBuf> {
    let list = crate::hub::worktrees::list(&repo.main);
    let at = cwd.join(target);
    let real = at.canonicalize().ok();
    let root = |w: &Path| w == at || real.as_deref().is_some_and(|r| w.canonicalize().is_ok_and(|w| w == r));
    let around = || {
        let real = real.as_deref()?;
        list.iter().map(|w| &w.path).filter(|w| real.starts_with(w)).max_by_key(|w| w.as_os_str().len())
    };
    if target == "." {
        return around().cloned().ok_or_else(|| anyhow!("{} is not in a worktree", cwd.display()));
    }
    let mut hits: Vec<_> = list
        .iter()
        .filter(|w| {
            w.branch.as_deref() == Some(target) || w.path.file_name().is_some_and(|n| n == target) || root(&w.path)
        })
        .collect();
    // The main checkout can't be removed, so it doesn't make a name ambiguous.
    if hits.len() > 1 {
        hits.retain(|w| !w.main);
    }
    match hits.as_slice() {
        [w] => Ok(w.path.clone()),
        [] => match around() {
            Some(w) => bail!("no worktree named {target}: it's a folder in {}", w.display()),
            None => bail!("no worktree named {target}"),
        },
        _ => {
            let each = hits
                .iter()
                .map(|w| format!("\n  {} ({})", w.path.display(), w.branch.as_deref().unwrap_or("detached")));
            bail!(
                "{target} fits {} worktrees, so none was touched. Give the path:{}",
                hits.len(),
                each.collect::<String>()
            )
        }
    }
}

pub fn remove(repo: &Repo, path: &Path, o: &RemoveOpts, log: &dyn Fn(&str)) -> Result<Removed> {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    if path == repo.main {
        bail!("that's the main checkout");
    }
    let mut notes = Vec::new();
    // On a disk image that isn't mounted (after a restart): mounted first, so it's removed (or
    // trashed) with its files like any other.
    if let Some(i) = repo.meta_for(&path).and_then(|m| m.image).map(PathBuf::from).filter(|i| i.is_file())
        && !image::is_mounted(&path)
    {
        image::attach(&i, &path, false).with_context(|| format!("mounting {} to remove it", path.display()))?;
    }
    if !path.exists() {
        // Folder already gone (another tool deleted it): forget git's record of it.
        let _ = git::run(&repo.main, &["worktree", "prune"]);
        repo.free_slot(&path);
        return Ok(Removed {
            path: path.to_string_lossy().into_owned(),
            trash: None,
            branch_deleted: false,
            notes: vec!["folder was already gone".into()],
        });
    }
    // None: git can't say, so there may be some.
    let changed = match git::run(&path, &["status", "--porcelain"]) {
        Ok(status) => Some(status.lines().filter(|l| !l.is_empty()).count()),
        Err(e) if !o.force => bail!(
            "{} may have uncommitted changes: git status fails there ({e:#}). --force removes it anyway: it goes to the trash as it is, and `gm worktree restore` brings it back",
            path.display()
        ),
        Err(_) => None,
    };
    let has = match changed {
        Some(n) => format!("its {n} uncommitted change(s)"),
        None => "any uncommitted changes".into(),
    };
    if let Some(changed) = changed.filter(|n| *n > 0 && !o.force) {
        bail!(
            "{} has {changed} uncommitted change(s). --force removes it anyway: it goes to the trash with them, and `gm worktree restore` brings it back",
            path.display()
        );
    }
    // Before its files go: git's hooks may run a program from here, for every checkout.
    notes.extend(crate::commit_hooks::lost_with(&repo.main, &path));
    let branch = git::read_trimmed(&path, &["symbolic-ref", "--quiet", "--short", "HEAD"]);
    let head = git::read_trimmed(&path, &["rev-parse", "HEAD"]).unwrap_or_default();
    let (cfg, _) = repo.config(o.agent).unwrap_or_default();
    for r in teardown(repo, &path, &cfg) {
        log(&format!("{}: {}", r.name, if r.ok { "done" } else { "failed" }));
        if !r.ok {
            notes.push(format!("{} failed: {}", r.name, r.tail.lines().last().unwrap_or("")));
        }
    }
    let admin = admin_of(&path).ok_or_else(|| anyhow!("{} has no .git file: not a linked worktree", path.display()))?;
    let id = format!("{}-{}", folder_name(&path.file_name().unwrap_or_default().to_string_lossy()), now_ms());
    let tdir = repo.state.join("trash").join(&id);
    let mut trash = None;
    let meta = repo.meta_for(&path);
    let img = meta
        .as_ref()
        .and_then(|m| m.image.as_ref())
        .map(PathBuf::from)
        .filter(|i| i.is_file() && image::is_mounted(&path));
    let mut trash_image = None;
    if let Some(img) = &img {
        // The image goes to the trash; its volume is renamed aside in its folder (a mount point
        // can't move to another) and detached in the background.
        if !o.purge {
            std::fs::create_dir_all(&tdir)?;
            let f = format!("image.{}", img.extension().unwrap_or_default().to_string_lossy());
            match std::fs::rename(img, tdir.join(&f)) {
                Ok(()) => {
                    let _ = std::fs::rename(&admin, tdir.join("admin"));
                    trash = Some(id);
                    trash_image = Some(f);
                }
                Err(e) if changed != Some(0) => {
                    let _ = std::fs::remove_dir_all(&tdir);
                    bail!(
                        "can't move {}'s disk image to the trash ({e}); --purge deletes it with {has}",
                        path.display()
                    );
                }
                Err(_) => {
                    let _ = std::fs::remove_dir_all(&tdir);
                    notes.push("deleted: the trash is on another volume".into());
                }
            }
        }
        let delete: Vec<PathBuf> = if trash.is_none() { vec![img.clone()] } else { Vec::new() };
        if trash.is_none() {
            let _ = std::fs::remove_dir_all(&admin);
        }
        let aside = path.with_file_name(format!(
            "{DELETING}{}-{}",
            folder_name(&path.file_name().unwrap_or_default().to_string_lossy()),
            now_ms()
        ));
        let at = if std::fs::rename(&path, &aside).is_ok() { aside } else { path.clone() };
        image::detach_in_background(&at, &delete);
    } else if !o.purge {
        std::fs::create_dir_all(&tdir)?;
        match std::fs::rename(&path, tdir.join("tree")) {
            Ok(()) => {
                let _ = std::fs::rename(&admin, tdir.join("admin"));
                trash = Some(id);
            }
            Err(e) if changed != Some(0) => {
                let _ = std::fs::remove_dir_all(&tdir);
                bail!("can't move {} to the trash ({e}); --purge deletes it with {has}", path.display());
            }
            Err(_) => {
                let _ = std::fs::remove_dir_all(&tdir);
                notes.push("deleted: the trash is on another volume".into());
            }
        }
    }
    if trash.is_none() && img.is_none() {
        delete_in_background(&path).with_context(|| format!("deleting {}", path.display()))?;
        let _ = std::fs::remove_dir_all(&admin);
    }
    let _ = git::run(&repo.main, &["worktree", "prune"]);
    // The branch: only when nothing on it would be lost.
    let mut branch_deleted = false;
    if o.delete_branch
        && let Some(b) = &branch
    {
        let base = repo.base();
        let only_here = git::read_trimmed(&repo.main, &["rev-list", "--count", b, "--not", "--remotes", &base])
            .and_then(|n| n.parse::<u64>().ok())
            .unwrap_or(1);
        if only_here == 0 {
            branch_deleted = git::run(&repo.main, &["branch", "-D", b]).is_ok();
        } else {
            notes.push(format!("kept branch {b}: {only_here} commit(s) are neither pushed nor in {base}"));
        }
    }
    if let Some(id) = &trash {
        let by = meta.as_ref().and_then(|m| m.by.clone());
        let e = TrashEntry {
            id: id.clone(),
            path: path.to_string_lossy().into_owned(),
            branch,
            head,
            removed: now_ms(),
            changed: changed.unwrap_or(0),
            admin: admin.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            branch_deleted,
            by,
            image: trash_image,
        };
        write_json(&tdir.join("entry.json"), &e)?;
        // Who made it and how, for `restore` to put back.
        if let Some(m) = &meta {
            save_json(&tdir.join("meta.json"), m);
        }
    }
    if let Some(m) = &meta {
        let _ = std::fs::remove_file(repo.meta_path(&folder_name(&m.path)));
    }
    repo.free_slot(&path);
    purge_trash(repo, cfg.trash_days.unwrap_or(3));
    Ok(Removed { path: path.to_string_lossy().into_owned(), trash, branch_deleted, notes })
}

pub fn trash(repo: &Repo) -> Vec<TrashEntry> {
    let Ok(rd) = std::fs::read_dir(repo.state.join("trash")) else { return Vec::new() };
    let mut v: Vec<TrashEntry> = rd
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with(DELETING))
        .filter_map(|e| read_json(&e.path().join("entry.json")))
        .collect();
    v.sort_by_key(|e| std::cmp::Reverse(e.removed));
    v
}

/// Delete trash entries older than `days`.
pub fn purge_trash(repo: &Repo, days: u64) -> usize {
    let cutoff = now_ms().saturating_sub(days * 86_400_000);
    let mut n = 0;
    for e in trash(repo) {
        if e.removed < cutoff && delete_in_background(&repo.state.join("trash").join(&e.id)).is_ok() {
            n += 1;
        }
    }
    n
}

/// Prefix of a folder being deleted in the background (next to where it was).
const DELETING: &str = ".gm-deleting-";

/// Delete a folder without waiting for it: rename it aside (instant) and delete it in a process of
/// its own. A worktree is tens of thousands of files; deleting them takes seconds.
pub fn delete_in_background(dir: &Path) -> std::io::Result<()> {
    // A mounted volume is detached, never emptied file by file.
    if image::is_mounted(dir) {
        image::detach_in_background(dir, &[]);
        return Ok(());
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let aside = dir.with_file_name(format!("{DELETING}{name}-{}-{}", now_ms(), std::process::id()));
    if std::fs::rename(dir, &aside).is_err() {
        return std::fs::remove_dir_all(dir);
    }
    let mut c = Command::new("/bin/rm");
    c.arg("-rf").arg(&aside).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    c.process_group(0);
    if cfg!(test) || c.spawn().is_err() {
        return std::fs::remove_dir_all(&aside);
    }
    Ok(())
}

/// Put a removed worktree back where it was, with its uncommitted changes.
pub fn restore(repo: &Repo, id: &str) -> Result<Restored> {
    let tdir = repo.state.join("trash").join(id);
    let e: TrashEntry =
        read_json(&tdir.join("entry.json")).ok_or_else(|| anyhow!("nothing in the trash called {id}"))?;
    let path = PathBuf::from(&e.path);
    if path.exists() {
        bail!("{} exists again: move it away first", path.display());
    }
    if let Some(b) = &e.branch
        && let Some(at) = checked_out_at(repo, b)
    {
        bail!("{b} is checked out at {} now", at.display());
    }
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let admin_name = unique_admin(&repo.common, &e.admin);
    let admin = repo.common.join("worktrees").join(&admin_name);
    std::fs::create_dir_all(repo.common.join("worktrees"))?;
    std::fs::rename(tdir.join("admin"), &admin).context("putting git's record back")?;
    // A worktree on a disk image: its image goes back with the others and is mounted where it was.
    let mut img = None;
    if let Some(f) = &e.image {
        let dir = repo.images_dir();
        std::fs::create_dir_all(&dir)?;
        let file = dir.join(format!(
            "{}-{}.{}",
            folder_name(&e.admin),
            now_ms(),
            Path::new(f).extension().unwrap_or_default().to_string_lossy()
        ));
        std::fs::rename(tdir.join(f), &file).context("putting the disk image back")?;
        if let Err(err) = image::attach(&file, &path, false) {
            let _ = std::fs::rename(&file, tdir.join(f));
            let _ = std::fs::rename(&admin, tdir.join("admin"));
            let _ = std::fs::remove_dir(&path);
            return Err(err.context("mounting it again"));
        }
        img = Some(file.to_string_lossy().into_owned());
    } else if let Err(err) = std::fs::rename(tdir.join("tree"), &path) {
        let _ = std::fs::rename(&admin, tdir.join("admin"));
        bail!("putting the folder back: {err}");
    }
    std::fs::write(path.join(".git"), format!("gitdir: {}\n", admin.display()))?;
    std::fs::write(admin.join("gitdir"), format!("{}\n", path.join(".git").display()))?;
    let mut notes = Vec::new();
    if let Some(b) = &e.branch {
        match git::read_trimmed(&repo.main, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{b}")]) {
            None => {
                let _ = git::run(&repo.main, &["branch", b, &e.head]);
            }
            Some(now) if now != e.head => notes.push(catch_up(&path, b, &e.head, &now)),
            Some(_) => {}
        }
    }
    if let Some(mut m) = read_json::<Meta>(&tdir.join("meta.json")) {
        if img.is_some() {
            m.image = img;
        }
        save_json(&repo.meta_path(&folder_name(&m.path)), &m);
    }
    let _ = std::fs::remove_dir_all(&tdir);
    // Its services get ports of their own again (its old slot may have been taken since).
    repo.slot(&path);
    Ok(Restored { path: path.to_string_lossy().into_owned(), notes })
}

/// A restored worktree has the files of `was`, and its branch has moved to `now` since. On the
/// branch, git would show what was committed meanwhile as staged for removal. So it goes to `was`
/// without a branch, and on to the branch only if there is nothing uncommitted. Says what it did.
fn catch_up(path: &Path, branch: &str, was: &str, now: &str) -> String {
    let short = |c: &str| c[..10.min(c.len())].to_string();
    let moved = format!("{branch} has moved from {} to {} since", short(was), short(now));
    if let Err(e) = git::run(path, &["update-ref", "--no-deref", "HEAD", was]) {
        return format!(
            "{moved}, and the files are from before ({e:#}): what was committed meanwhile shows as changes, so don't commit them"
        );
    }
    // Not the count in the trash entry: it is 0 as well when git couldn't say.
    let clean = git::run(path, &["status", "--porcelain"]).is_ok_and(|s| s.trim().is_empty());
    if clean {
        // By where it ends up: a post-checkout hook that fails makes git report failure as well.
        let _ = git::run(path, &["checkout", "--quiet", "--no-overwrite-ignore", branch]);
        if git::read_trimmed(path, &["symbolic-ref", "--quiet", "--short", "HEAD"]).as_deref() == Some(branch) {
            return format!("{moved}: the worktree is at the new one");
        }
    }
    let (what, how) = if clean {
        ("", format!("git switch {branch}"))
    } else {
        (" with its uncommitted changes", format!("git stash -u && git switch {branch} && git stash pop"))
    };
    format!("{moved}. This is {}{what}, on no branch. To go on with {branch}, run there: {how}", short(was))
}

/// Worktrees whose work has landed: the branch's upstream is gone (deleted after merging) or all
/// its commits are in the base, and nothing is uncommitted. `merged_prs` adds branches whose pull
/// request was merged (squash merges leave commits that aren't in the base).
pub fn landed(repo: &Repo, merged_prs: &[String]) -> Vec<(PathBuf, String, String)> {
    let base = repo.base();
    let tracks: BTreeMap<String, String> =
        git::read_trimmed(&repo.main, &["for-each-ref", "--format=%(refname:short)\t%(upstream:track)", "refs/heads"])
            .unwrap_or_default()
            .lines()
            .filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_string(), b.to_string())))
            .collect();
    let mut out = Vec::new();
    for crate::hub::worktrees::Listed { path, head, branch, .. } in crate::hub::worktrees::list(&repo.main) {
        let Some(b) = branch else { continue };
        if path == repo.main {
            continue;
        }
        let why = if merged_prs.contains(&b) {
            "pull request merged".to_string()
        } else if tracks.get(&b).is_some_and(|t| t.contains("gone")) {
            "its remote branch was deleted".to_string()
        } else if git::read_trimmed(&repo.main, &["rev-list", "--count", &format!("{base}..{head}")]).as_deref()
            == Some("0")
            && had_commits(&repo.main, &b)
        {
            format!("merged into {base}")
        } else {
            continue;
        };
        let dirty = git::run(&path, &["status", "--porcelain"]).map(|s| !s.trim().is_empty()).unwrap_or(true);
        if !dirty {
            out.push((path, b, why));
        }
    }
    out
}

/// Whether commits were made on the branch (a fresh branch is "in its base" too, but hasn't landed
/// anything). Its reflog says how it got each commit: creating, rebasing and fast-forwarding it
/// add entries without a commit of its own.
fn had_commits(main: &Path, branch: &str) -> bool {
    git::read_trimmed(main, &["reflog", "show", "--format=%gs", &format!("refs/heads/{branch}")])
        .is_some_and(|s| s.lines().any(made_a_commit))
}

fn made_a_commit(entry: &str) -> bool {
    let (action, how) = entry.split_once(':').unwrap_or((entry, ""));
    match action.split(' ').next().unwrap_or_default() {
        "commit" | "cherry-pick" | "revert" | "am" => true,
        "merge" | "pull" => how.contains("Merge made by"),
        _ => false,
    }
}
