//! macOS: the template kept in an APFS disk image, so a new worktree costs one file copy and a
//! mount, whatever the number of files in it. The idea is clove's
//! (<https://github.com/pierre-borckmans/clove>, MIT); this is gittem's own implementation.
//!
//! - A template generation is the root of its image's volume. A worktree is a `clonefile(2)` copy
//!   of the image file (tens of milliseconds), mounted at the worktree's path (about half a
//!   second). Every file keeps its inode and times, so the template's git index is valid in the
//!   copy as it is: no index patch, no rehash.
//! - ASIF images where macOS has them (26 and later), else sparse images.
//! - A mount point can be renamed within its folder but not moved to another (`EXDEV`). So the
//!   ready spare is mounted next to the worktrees, and a removed worktree is renamed aside in its
//!   folder, then detached in the background.
//! - Mounts don't survive a restart. Worktrees on an image are locked in git's record, so
//!   `git worktree prune` keeps them meanwhile, and [`super::mount_all`] (the hub when it starts,
//!   `gm worktree mount`) mounts them again.
//! - Volumes are mounted with `nobrowse`: Finder and Spotlight leave them alone, FSEvents still
//!   reports changes in them (watchers, dev servers and editors work).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};

const DISKUTIL: &str = "/usr/sbin/diskutil";
const HDIUTIL: &str = "/usr/bin/hdiutil";

/// The image kind new templates use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    /// Apple Sparse Image Format, macOS 26 and later.
    Asif,
    /// `.sparseimage`, earlier macOS.
    Sparse,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Asif => "asif",
            Format::Sparse => "sparseimage",
        }
    }

    fn of(image: &Path) -> Format {
        if image.extension().is_some_and(|e| e == "asif") { Format::Asif } else { Format::Sparse }
    }
}

/// The format this Mac makes, if it can make images at all. From the kernel's version (Darwin 25
/// is macOS 26), so it costs nothing on every `new`.
pub fn format() -> Option<Format> {
    if !cfg!(target_os = "macos") || !Path::new(HDIUTIL).exists() {
        return None;
    }
    let darwin = darwin_major().unwrap_or(0);
    Some(if darwin >= 25 { Format::Asif } else { Format::Sparse })
}

fn darwin_major() -> Option<u32> {
    // SAFETY: uname fills a zeroed struct we own.
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut u) } != 0 {
        return None;
    }
    c_str(&u.release).split('.').next()?.parse().ok()
}

/// A NUL-terminated C string from a fixed buffer. `c_char` is `i8` on some platforms and `u8` on
/// others (Linux on arm64), so each is read as its byte rather than cast.
fn c_str(buf: &[libc::c_char]) -> String {
    let bytes: Vec<u8> = buf.iter().take_while(|&&c| c != 0).map(|&c| c.to_ne_bytes()[0]).collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
thread_local! {
    /// Tests use images only when they ask for them.
    pub static IN_TESTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Below this many files, copying the template's folder is faster than mounting a copy of its
/// image: about 50 µs a file, against about 0.6 s for a mount whatever the size (M1 Pro).
pub const MIN_FILES: usize = 10_000;

/// Whether a template goes into a disk image: on macOS, when the repository's checkout holds at
/// least [`MIN_FILES`] files. `GITTEM_WORKTREE_STORE` (or `store:` in `.gittem/worktrees.yaml`)
/// set to `image` or `dir` decides instead.
pub fn wanted(store: Option<&str>, checkout: &Path) -> bool {
    #[cfg(test)]
    if !IN_TESTS.with(|c| c.get()) {
        return false;
    }
    if format().is_none() {
        return false;
    }
    let env = std::env::var("GITTEM_WORKTREE_STORE").ok();
    match env.as_deref().or(store) {
        Some("dir") => false,
        Some("image") => true,
        _ => has_entries(checkout, MIN_FILES),
    }
}

/// Whether `dir` holds at least `n` files and folders, `.git` left out. Stops counting at `n`.
pub fn has_entries(dir: &Path, n: usize) -> bool {
    let mut left = n;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            if e.file_name() == ".git" {
                continue;
            }
            left -= 1;
            if left == 0 {
                return true;
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push(e.path());
            }
        }
    }
    false
}

fn run(c: &mut Command) -> Result<()> {
    let o = c.stdin(Stdio::null()).output().map_err(|e| anyhow!("{e}"))?;
    if o.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&o.stderr);
    let out = String::from_utf8_lossy(&o.stdout);
    Err(anyhow!("{}", if err.trim().is_empty() { out.trim() } else { err.trim() }))
}

/// A new, empty image at `path`, holding one APFS volume called `volume`. It only takes the disk
/// space its files use; `GITTEM_IMAGE_SIZE` sets how big it may grow (default 500G).
pub fn create(path: &Path, volume: &str) -> Result<()> {
    let size = std::env::var("GITTEM_IMAGE_SIZE").unwrap_or_else(|_| "500G".into());
    let made = match Format::of(path) {
        Format::Asif => run(Command::new(DISKUTIL)
            .args([
                "image",
                "create",
                "blank",
                "--format",
                "ASIF",
                "--size",
                &size,
                "--volumeName",
                volume,
                "--fs",
                "APFS",
            ])
            .arg(path)),
        Format::Sparse => run(Command::new(HDIUTIL)
            .args(["create", "-quiet", "-type", "SPARSE", "-fs", "APFS", "-size", &size, "-volname", volume])
            .arg(path)),
    };
    made.map_err(|e| {
        let _ = std::fs::remove_file(path);
        anyhow!("making a disk image at {}: {e}", path.display())
    })
}

/// Mount `image` at `mount` (made if missing; must be empty). Waits and retries while disk
/// arbitration is busy, as it is for a moment after a detach.
pub fn attach(image: &Path, mount: &Path, read_only: bool) -> Result<()> {
    if is_mounted(mount) {
        return Ok(());
    }
    std::fs::create_dir_all(mount)?;
    let mut last = anyhow!("not mounted");
    for (i, wait_ms) in [0u64, 300, 1000, 2500].into_iter().enumerate() {
        std::thread::sleep(Duration::from_millis(wait_ms));
        if i == 1 {
            // An image that was unmounted without being detached refuses to mount again.
            eject_unmounted(image);
        }
        let mut c = match Format::of(image) {
            Format::Asif => {
                let mut c = Command::new(DISKUTIL);
                c.args(["image", "attach", "--nobrowse"]);
                if read_only {
                    c.arg("--readOnly");
                }
                c.arg("--mountPoint").arg(mount).arg(image);
                c
            }
            Format::Sparse => {
                let mut c = Command::new(HDIUTIL);
                c.args(["attach", "-quiet", "-nobrowse", "-noautoopen"]);
                if read_only {
                    c.arg("-readonly");
                }
                c.arg("-mountpoint").arg(mount).arg(image);
                c
            }
        };
        match run(&mut c) {
            _ if is_mounted(mount) => return Ok(()),
            Err(e) => last = e,
            Ok(()) => last = anyhow!("attached, but nothing is mounted at {}", mount.display()),
        }
    }
    Err(last.context(format!("mounting {} at {}", image.display(), mount.display())))
}

#[cfg(target_os = "macos")]
fn statfs(path: &Path) -> Option<libc::statfs> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: a zeroed statfs is a valid out-parameter; c is NUL-terminated.
    let mut st: libc::statfs = unsafe { std::mem::zeroed() };
    (unsafe { libc::statfs(c.as_ptr(), &mut st) } == 0).then_some(st)
}

/// Whether a volume is mounted exactly at `path`.
#[cfg(target_os = "macos")]
pub fn is_mounted(path: &Path) -> bool {
    let Some(st) = statfs(path) else { return false };
    let want = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    Path::new(&c_str(&st.f_mntonname)) == want
}

#[cfg(not(target_os = "macos"))]
pub fn is_mounted(_path: &Path) -> bool {
    false
}

/// An attached image, from `hdiutil info`. `image` is its path when it was attached: renaming the
/// file later doesn't change it, so it's found by its mount point instead.
struct Attached {
    image: PathBuf,
    disk: String,
    mounts: Vec<PathBuf>,
}

fn attached() -> Vec<Attached> {
    let Ok(o) = Command::new(HDIUTIL).arg("info").stdin(Stdio::null()).output() else { return Vec::new() };
    parse_info(&String::from_utf8_lossy(&o.stdout))
}

fn parse_info(text: &str) -> Vec<Attached> {
    let mut out = Vec::new();
    for block in text.split("\n====").skip(1) {
        let (mut image, mut disk, mut mounts) = (None, None, Vec::new());
        for line in block.lines() {
            if let Some(p) = line.strip_prefix("image-path") {
                image = p.split_once(':').map(|(_, p)| PathBuf::from(p.trim()));
            } else if line.starts_with("/dev/") {
                let mut f = line.split('\t').map(str::trim);
                let dev = f.next().unwrap_or_default().to_string();
                disk.get_or_insert(dev);
                if let Some(m) = f.nth(1).filter(|m| !m.is_empty()) {
                    mounts.push(PathBuf::from(m));
                }
            }
        }
        if let (Some(image), Some(disk)) = (image, disk) {
            out.push(Attached { image, disk, mounts });
        }
    }
    out
}

/// Eject `disk` until `hdiutil info` no longer lists it.
fn eject_disk(disk: &str) {
    for wait_ms in [0u64, 300, 1000, 2500] {
        std::thread::sleep(Duration::from_millis(wait_ms));
        if !attached().iter().any(|a| a.disk == disk) {
            return;
        }
        let _ = run(Command::new(DISKUTIL).arg("eject").arg(disk));
    }
}

/// Detach `image` if it's attached with nothing mounted.
fn eject_unmounted(image: &Path) {
    let image = image.canonicalize().unwrap_or_else(|_| image.to_path_buf());
    for a in attached().into_iter().filter(|a| a.image == image && a.mounts.is_empty()) {
        eject_disk(&a.disk);
    }
}

/// Unmount the volume at `mount` and detach its image. With `force`, a volume still in use (a
/// shell or an editor in the worktree that was removed) is unmounted anyway.
pub fn detach(mount: &Path, force: bool) -> Result<()> {
    if !is_mounted(mount) {
        return Ok(());
    }
    let want = mount.canonicalize().unwrap_or_else(|_| mount.to_path_buf());
    let disk = attached().into_iter().find(|a| a.mounts.contains(&want)).map(|a| a.disk);
    let mut done = false;
    // A volume mounted a moment ago can be held briefly by a system service.
    for wait_ms in [0u64, 300, 1000] {
        std::thread::sleep(Duration::from_millis(wait_ms));
        if run(Command::new(DISKUTIL).arg("eject").arg(mount)).is_ok() || !is_mounted(mount) {
            done = true;
            break;
        }
    }
    if !done && force {
        for wait_ms in [0u64, 500, 1500] {
            std::thread::sleep(Duration::from_millis(wait_ms));
            if run(Command::new(DISKUTIL).args(["unmount", "force"]).arg(mount)).is_ok() || !is_mounted(mount) {
                done = true;
                break;
            }
        }
    }
    if !done {
        bail!("{} is in use", mount.display());
    }
    if let Some(d) = disk {
        eject_disk(&d);
    }
    Ok(())
}

/// Detach the volume at `mount` in a process of its own (half a second, or more while something
/// still uses it), then remove the empty mount point and the files in `delete`.
pub fn detach_in_background(mount: &Path, delete: &[PathBuf]) {
    let finish = |mount: &Path, delete: &[PathBuf]| {
        let _ = detach(mount, true);
        let _ = std::fs::remove_dir(mount);
        for d in delete {
            let _ = std::fs::remove_file(d);
        }
    };
    if cfg!(test) {
        return finish(mount, delete);
    }
    let Ok(exe) = std::env::current_exe() else { return finish(mount, delete) };
    let mut c = Command::new(exe);
    c.args(["worktree", "detach"]).arg(mount);
    for d in delete {
        c.arg("--delete").arg(d);
    }
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    use std::os::unix::process::CommandExt;
    c.process_group(0);
    if c.spawn().is_err() {
        finish(mount, delete);
    }
}

/// What `gm worktree detach` does, in the background process.
pub fn detach_and_delete(mount: &Path, delete: &[PathBuf]) -> Result<()> {
    let r = detach(mount, true);
    let _ = std::fs::remove_dir(mount);
    if r.is_ok() {
        for d in delete {
            let _ = std::fs::remove_file(d);
        }
    }
    r
}

/// Files macOS may keep at the root of a volume. A worktree is a volume's root, so git is told to
/// ignore them, in the repository's `info/exclude` (no tracked file changes).
pub const VOLUME_FILES: &[&str] = &[
    ".fseventsd",
    ".Trashes",
    ".TemporaryItems",
    ".Spotlight-V100",
    ".DocumentRevisions-V100",
    ".metadata_never_index",
];

const EXCLUDE_MARK: &str = "# gittem: files macOS keeps at the root of a worktree's volume";

pub fn exclude_volume_files(common: &Path) {
    let p = common.join("info").join("exclude");
    let cur = std::fs::read_to_string(&p).unwrap_or_default();
    if cur.contains(EXCLUDE_MARK) {
        return;
    }
    let mut s = cur;
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    s.push_str(EXCLUDE_MARK);
    s.push('\n');
    for f in VOLUME_FILES {
        s.push_str(&format!("/{f}\n"));
    }
    let _ = std::fs::create_dir_all(p.parent().unwrap_or(common));
    let _ = std::fs::write(&p, s);
}

/// Keep `dir` (images that are mostly shared blocks, but that a backup copies whole) out of Time
/// Machine. Sticky, so once per folder; in the background.
pub fn keep_out_of_backups(dir: &Path) {
    if cfg!(test) || !cfg!(target_os = "macos") {
        return;
    }
    let _ = Command::new("/usr/bin/tmutil")
        .arg("addexclusion")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_disk_of_a_mount() {
        let info = "framework       : 1\n================================================\nimage-path      : /a/b.asif\nshadow-path     : <none>\n/dev/disk8\tGUID_partition_scheme\t\n/dev/disk8s1\t7C34\t\n/dev/disk9\tEF57\t\n/dev/disk9s1\t4150\t/x/wt\n================================================\nimage-path      : /c.dmg\n/dev/disk5\tx\t\n";
        let a = parse_info(info);
        assert_eq!(a.len(), 2);
        assert_eq!(a[0].disk, "/dev/disk8");
        assert_eq!(a[0].mounts, vec![PathBuf::from("/x/wt")]);
        assert_eq!(a[0].image, PathBuf::from("/a/b.asif"));
        assert!(a[1].mounts.is_empty());
    }

    #[test]
    fn counts_entries_up_to_a_limit() {
        let d = std::env::temp_dir().join(format!("gm-img-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        std::fs::create_dir_all(d.join(".git/objects")).unwrap();
        for i in 0..5 {
            std::fs::write(d.join("a/b").join(i.to_string()), "").unwrap();
        }
        // a, a/b and its 5 files; .git and what's in it don't count.
        assert!(has_entries(&d, 7));
        assert!(!has_entries(&d, 8));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn excludes_volume_files_once() {
        let d = std::env::temp_dir().join(format!("gm-image-exclude-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("info")).unwrap();
        std::fs::write(d.join("info/exclude"), "*.log").unwrap();
        exclude_volume_files(&d);
        exclude_volume_files(&d);
        let s = std::fs::read_to_string(d.join("info/exclude")).unwrap();
        let _ = std::fs::remove_dir_all(&d);
        assert!(s.starts_with("*.log\n"));
        assert_eq!(s.matches(EXCLUDE_MARK).count(), 1);
        assert!(s.contains("/.fseventsd\n"));
    }
}
