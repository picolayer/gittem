//! Copies of the template, and git's record of them: copying a generation's tree or disk image,
//! and registering the copy as a worktree with the template's index carried over.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};

#[cfg(test)]
use super::NO_COPIES;
use super::{Repo, cow, gitindex, image, lock};
use crate::git;
use crate::sysdetect::now_ms;

/// Copy a template generation's tree to `dst`: in pieces on macOS, following the plan kept next
/// to it (see `cow`), made now if it's missing.
pub(super) fn copy_template(root: &Path, dst: &Path) -> Result<(), cow::Unsupported> {
    #[cfg(test)]
    if NO_COPIES.with(|c| c.get()) {
        return Err(cow::Unsupported("copies are off in this test".into()));
    }
    if !cfg!(target_os = "macos") {
        return cow::copy(root, dst);
    }
    let plan = cow::Plan::cached(root, &cow::plan_path(root))
        .map_err(|e| cow::Unsupported(format!("reading {}: {e}", root.display())))?;
    cow::copy_tree(root, dst, &plan)
}

pub(super) fn unique_admin(common: &Path, name: &str) -> String {
    let wt = common.join("worktrees");
    if !wt.join(name).exists() {
        return name.to_string();
    }
    (2..).map(|n| format!("{name}{n}")).find(|n| !wt.join(n).exists()).unwrap()
}

/// Register `tree` (a copy of a worktree whose index is at `index_from`) as a worktree with git's
/// record in `admin`, at commit `head`.
pub(super) fn register_copy(
    repo: &Repo,
    tree: &Path,
    admin: &Path,
    head: &str,
    index_from: &Path,
    hidden: bool,
) -> Result<String> {
    std::fs::create_dir_all(admin)?;
    let common = if hidden { repo.common.to_string_lossy().into_owned() } else { "../..".into() };
    std::fs::write(admin.join("commondir"), format!("{common}\n"))?;
    std::fs::write(admin.join("gitdir"), format!("{}\n", tree.join(".git").display()))?;
    std::fs::write(admin.join("HEAD"), format!("{head}\n"))?;
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display()))?;
    let note = match std::fs::read(index_from)
        .map_err(anyhow::Error::from)
        .and_then(|b| gitindex::patch(&b, tree, repo.sha256))
    {
        Ok((bytes, p)) => {
            std::fs::write(admin.join("index"), bytes)?;
            format!("index carried over ({}/{} entries)", p.updated, p.entries)
        }
        Err(e) => {
            // git rebuilds stat data itself, once (slower first status).
            let _ = std::fs::copy(index_from, admin.join("index"));
            let _ = git::run(tree, &["update-index", "-q", "--refresh"]);
            format!("index refreshed by git ({e})")
        }
    };
    Ok(note)
}

/// Register `tree`, a mounted copy of a template's disk image, as a worktree with git's record in
/// `admin`, at commit `head`. Its files have the template's inodes and times, so the template's
/// index is right for it as it is.
pub(super) fn register_image(
    repo: &Repo,
    tree: &Path,
    admin: &Path,
    head: &str,
    index_from: &Path,
    hidden: bool,
) -> Result<String> {
    std::fs::create_dir_all(admin)?;
    let common = if hidden { repo.common.to_string_lossy().into_owned() } else { "../..".into() };
    std::fs::write(admin.join("commondir"), format!("{common}\n"))?;
    std::fs::write(admin.join("gitdir"), format!("{}\n", tree.join(".git").display()))?;
    std::fs::write(admin.join("HEAD"), format!("{head}\n"))?;
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", admin.display()))?;
    std::fs::copy(index_from, admin.join("index")).context("copying the template's index")?;
    if !hidden {
        lock_admin(admin);
    }
    Ok("index carried over with the image".into())
}

/// Lock a worktree on a disk image in git's record: while it isn't mounted (after a restart),
/// `git worktree prune` would otherwise forget it, and `git worktree remove` would empty its volume.
pub(super) fn lock_admin(admin: &Path) {
    let _ = std::fs::write(
        admin.join("locked"),
        "on a disk image that gm mounts (gm worktree mount); remove it with gm worktree rm\n",
    );
}

/// A copy of the template image `from` for a worktree named `name`, next to the other worktrees'
/// images.
pub(super) fn clone_image(repo: &Repo, from: &Path, name: &str) -> Result<PathBuf> {
    let dir = repo.images_dir();
    if !dir.exists() {
        std::fs::create_dir_all(&dir)?;
        image::keep_out_of_backups(&dir);
    }
    let ext = from.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let file = dir.join(format!("{name}-{}.{ext}", now_ms()));
    let _shared = lock(&repo.template_dir().join("use.lock"), false, true);
    cow::copy(from, &file).map_err(|e| anyhow!("{e}"))?;
    Ok(file)
}
