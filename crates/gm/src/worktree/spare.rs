//! The ready copy ("spare") of the template: made in the background after each new worktree, so
//! the next one only renames it into place.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::register::{clone_image, copy_template, lock_admin, register_copy, register_image};
use super::{Repo, Template, delete_in_background, image, lock, read_json, write_json};
use crate::git;
use crate::sysdetect::now_ms;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Spare {
    generation: u32,
    /// For a template on a disk image: the copy's image, and where it's mounted (next to the
    /// worktrees: a mount point can only be renamed within its folder).
    #[serde(default)]
    image: Option<String>,
    #[serde(default)]
    mount: Option<String>,
}

impl Spare {
    /// Whether it can be taken now (a restart unmounts an image's copy).
    fn ready(&self, dir: &Path) -> bool {
        match &self.mount {
            Some(m) => image::is_mounted(Path::new(m)),
            None => dir.join("tree").is_dir(),
        }
    }
}

/// Prefix of the ready copy's mount point, in the folder new worktrees go to.
const SPARE_MOUNT: &str = ".gm-spare-";

/// Whether to keep a ready copy of the template. `GITTEM_SPARE=0` turns it off, for a disk that is
/// short of room (a copy shares its file contents with the template, but each file still costs a
/// little metadata) or to time new worktrees without it.
pub fn spare_enabled() -> bool {
    std::env::var("GITTEM_SPARE").map(|v| v != "0").unwrap_or(true)
}

/// Prepare a copy of the template, registered and with its index carried over, so the next new
/// worktree only renames it into place. Returns whether it made one.
pub fn fill_spare(repo: &Repo) -> Result<bool> {
    let Some(t) = repo.template() else { return Ok(false) };
    let dir = repo.template_dir().join("spare");
    let Some(_l) = lock(&repo.template_dir().join("spare.lock"), true, false) else { return Ok(false) };
    let old = read_json::<Spare>(&dir.join("spare.json"));
    if old.as_ref().is_some_and(|s| s.generation == t.generation && s.ready(&dir)) {
        return Ok(false);
    }
    hold_off(repo);
    // An older template's copy, or one a restart unmounted: out of the way at once, deleted after.
    if let Some(Spare { image: Some(i), mount: Some(m), .. }) = &old {
        image::detach_in_background(Path::new(m), &[PathBuf::from(i)]);
    }
    if dir.exists() {
        delete_in_background(&dir)?;
    }
    std::fs::create_dir_all(&dir)?;
    let spare = match &t.image {
        Some(timg) => {
            let cfg = repo.config(false).map(|c| c.0).unwrap_or_default();
            let mount = repo.root(&cfg).join(format!("{SPARE_MOUNT}{}", now_ms()));
            let file = clone_image(repo, Path::new(timg), "spare")?;
            if let Err(e) = image::attach(&file, &mount, false) {
                let _ = std::fs::remove_file(&file);
                let _ = std::fs::remove_dir(&mount);
                return Err(e);
            }
            if let Err(e) = register_image(repo, &mount, &dir.join("admin"), &t.commit, &t.admin().join("index"), true)
            {
                image::detach_in_background(&mount, &[file]);
                return Err(e);
            }
            // A volume just mounted reads each file's metadata and each folder from the image:
            // done now, so the first `git status` in the worktree that takes it doesn't (0.47 s
            // against 0.17 s on typescript's 70,000 files).
            let _ = git::run(&mount, &["status", "--porcelain"]);
            Spare {
                generation: t.generation,
                image: Some(file.to_string_lossy().into_owned()),
                mount: Some(mount.to_string_lossy().into_owned()),
            }
        }
        None => {
            let _shared = lock(&repo.template_dir().join("use.lock"), false, true);
            copy_template(Path::new(&t.root), &dir.join("tree"))?;
            register_copy(repo, &dir.join("tree"), &dir.join("admin"), &t.commit, &t.admin().join("index"), true)?;
            Spare { generation: t.generation, image: None, mount: None }
        }
    };
    write_json(&dir.join("spare.json"), &spare)?;
    let _ = std::fs::remove_file(repo.template_dir().join("spare.hurry"));
    Ok(true)
}

/// Set by refill_in_background: how long the refill waits before copying, so the copy doesn't
/// compete with the first commands in the worktree just taken. With the copy running at once, the
/// first `git status` on next.js took 1.4–1.5 s instead of 1.0 s; running it as background work
/// instead made it 4× slower (47 s against 11 s) without curing that.
pub(crate) const REFILL_DELAY_ENV: &str = "GITTEM_REFILL_DELAY_MS";
const REFILL_DELAY_MS: u64 = 2000;

/// The refill's wait. A `new` waiting for the spare (`spare.hurry`, see take_spare) ends it.
fn hold_off(repo: &Repo) {
    let ms = std::env::var(REFILL_DELAY_ENV).ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let hurry = repo.template_dir().join("spare.hurry");
    let until = Instant::now() + std::time::Duration::from_millis(ms);
    while Instant::now() < until && !hurry.exists() {
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let _ = std::fs::remove_file(&hurry);
}

/// How long `new` waits for a copy being made before making its own.
const SPARE_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// Move the ready copy to `path`, with git's record at `admin`. None when there is none (or it's
/// being made, or it's of an older template, or it's on a disk image mounted in another folder
/// than `path`'s); else the copy's disk image, if it has one.
pub(super) fn take_spare(repo: &Repo, t: &Template, path: &Path, admin: &Path) -> Option<Option<PathBuf>> {
    if !spare_enabled() {
        return None;
    }
    let dir = repo.template_dir().join("spare");
    // A copy being made is waited for: it's further along than one started now, which would
    // also compete with it for the disk.
    let waited = Instant::now();
    let mut hurried = false;
    let _l = loop {
        if let Some(l) = lock(&repo.template_dir().join("spare.lock"), true, false) {
            break l;
        }
        // A refill holding off (see hold_off) starts now.
        if !hurried {
            hurried = true;
            let _ = std::fs::write(repo.template_dir().join("spare.hurry"), "");
        }
        if waited.elapsed() > SPARE_WAIT {
            return None;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let s = read_json::<Spare>(&dir.join("spare.json")).filter(|s| s.generation == t.generation && s.ready(&dir))?;
    let _ = std::fs::create_dir_all(admin.parent().unwrap_or(admin));
    let img = match (&s.image, &s.mount) {
        (Some(i), Some(m)) => {
            let mount = PathBuf::from(m);
            let folder = |p: &Path| p.parent().and_then(|p| p.canonicalize().ok());
            if folder(path).is_none() || folder(path) != folder(&mount) {
                return None;
            }
            std::fs::rename(dir.join("admin"), admin).ok()?;
            if std::fs::rename(&mount, path).is_err() {
                let _ = std::fs::rename(admin, dir.join("admin"));
                return None;
            }
            lock_admin(admin);
            Some(PathBuf::from(i))
        }
        _ => {
            std::fs::rename(dir.join("tree"), path).ok()?;
            if std::fs::rename(dir.join("admin"), admin).is_err() {
                let _ = std::fs::rename(path, dir.join("tree"));
                return None;
            }
            None
        }
    };
    let _ = std::fs::remove_file(dir.join("spare.json"));
    let ok = std::fs::write(admin.join("commondir"), "../..\n").is_ok()
        && std::fs::write(admin.join("gitdir"), format!("{}\n", path.join(".git").display())).is_ok()
        && std::fs::write(path.join(".git"), format!("gitdir: {}\n", admin.display())).is_ok();
    ok.then_some(img)
}

/// Make the next ready copy in a process of its own (it outlives a CLI call).
pub fn refill_in_background(repo: &Repo) {
    if cfg!(test) || !spare_enabled() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let mut c = Command::new(exe);
    c.args(["worktree", "template", "spare"])
        .current_dir(&repo.main)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    c.process_group(0);
    c.env(REFILL_DELAY_ENV, REFILL_DELAY_MS.to_string());
    let _ = c.spawn();
}
