//! Copy-on-write copies of folders, where the filesystem can share blocks.
//!
//! - macOS (APFS): `clonefile(2)`. No disk is used until something is written, and file times are
//!   kept, so git's index can be reused (see `gitindex`). One call can clone a whole folder, but
//!   APFS holds the volume's namespace for the whole call: on a tree of 300k files (a JavaScript
//!   monorepo with its `node_modules`), creating or renaming any file anywhere on the disk waits
//!   ~10 s for it, the user's editor and git included. So a big tree is cloned in pieces of at most
//!   [`UNIT`] files, following a [`Plan`] worked out once per source tree, on a few threads.
//! - Linux: `FICLONE` (btrfs, XFS, bcachefs), file by file, following the same plan on as many
//!   threads. Times are kept too. The first file that can't be cloned ends the copy.
//!
//! Anywhere else copies fail with [`Unsupported`] and the caller falls back to a plain checkout.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The most files one clone call copies (~60 ms of the volume held on APFS).
pub const UNIT: usize = 2000;

/// How to copy a tree in pieces: folders to create (parents first, with their mode), then entries
/// to clone whole (files, links, and folders of at most [`UNIT`] entries). Paths are relative.
#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub dirs: Vec<(String, u32)>,
    pub units: Vec<String>,
}

struct Node {
    rel: String,
    mode: u32,
    count: usize,
    kids: Vec<Node>,
    files: Vec<String>,
}

fn scan(abs: &Path, rel: &str) -> std::io::Result<Node> {
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::symlink_metadata(abs)?.permissions().mode() & 0o7777;
    let mut n = Node { rel: rel.to_string(), mode, count: 1, kids: Vec::new(), files: Vec::new() };
    for e in std::fs::read_dir(abs)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().into_owned();
        let child = if rel.is_empty() { name } else { format!("{rel}/{name}") };
        let ft = e.file_type()?;
        if ft.is_dir() {
            let k = scan(&e.path(), &child)?;
            n.count += k.count;
            n.kids.push(k);
        } else if ft.is_file() || ft.is_symlink() {
            // Not sockets or pipes, which can't be cloned (a tool's, left in its folder).
            n.count += 1;
            n.files.push(child);
        }
    }
    Ok(n)
}

fn emit(n: Node, plan: &mut Plan) {
    if n.count <= UNIT && !n.rel.is_empty() {
        plan.units.push(n.rel);
        return;
    }
    plan.dirs.push((n.rel, n.mode));
    plan.units.extend(n.files);
    for k in n.kids {
        emit(k, plan);
    }
}

impl Plan {
    /// Walk `src` once (a second or two for a big tree).
    pub fn of(src: &Path) -> std::io::Result<Plan> {
        let mut p = Plan::default();
        emit(scan(src, "")?, &mut p);
        Ok(p)
    }

    /// The plan kept at `cache`, else made and kept there.
    pub fn cached(src: &Path, cache: &Path) -> std::io::Result<Plan> {
        if let Some(p) = std::fs::read(cache).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
            return Ok(p);
        }
        let p = Plan::of(src)?;
        if let Ok(b) = serde_json::to_vec(&p) {
            let tmp = cache.with_extension("tmp");
            if std::fs::write(&tmp, b).is_ok() {
                let _ = std::fs::rename(&tmp, cache);
            }
        }
        Ok(p)
    }

    /// The part of this plan under `rel` (a folder of the tree), relative to it; None when `rel` is
    /// inside one unit, which is then small enough to clone whole.
    pub fn under(&self, rel: &str) -> Option<Plan> {
        let pre = format!("{rel}/");
        let strip = |p: &str| if p == rel { Some(String::new()) } else { p.strip_prefix(&pre).map(str::to_string) };
        let dirs: Vec<(String, u32)> = self.dirs.iter().filter_map(|(p, m)| strip(p).map(|r| (r, *m))).collect();
        if dirs.is_empty() {
            return None;
        }
        Some(Plan { dirs, units: self.units.iter().filter_map(|p| strip(p).filter(|r| !r.is_empty())).collect() })
    }
}

#[derive(Debug)]
pub struct Unsupported(pub String);

impl std::fmt::Display for Unsupported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unsupported {}

/// Copy `src` (a file, a link or a small folder) to `dst`, which must not exist, sharing blocks.
/// For a big folder use [`copy_tree`].
#[cfg(target_os = "macos")]
pub fn copy(src: &Path, dst: &Path) -> Result<(), Unsupported> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let (Ok(s), Ok(d)) = (CString::new(src.as_os_str().as_bytes()), CString::new(dst.as_os_str().as_bytes())) else {
        return Err(Unsupported("path has a NUL byte".into()));
    };
    // CLONE_NOFOLLOW: a link is copied as a link. CLONE_NOOWNERCOPY: the copy belongs to whoever
    // makes it.
    let rc = unsafe { libc::clonefile(s.as_ptr(), d.as_ptr(), 0x0001 | 0x0002) };
    if rc == 0 {
        return Ok(());
    }
    let e = std::io::Error::last_os_error();
    Err(Unsupported(match e.raw_os_error() {
        Some(libc::EXDEV) => {
            format!("{} and {} are on different volumes, so they can't share blocks", src.display(), dst.display())
        }
        Some(libc::ENOTSUP) => "this volume can't clone files (not APFS)".to_string(),
        _ => format!("clonefile {}: {e}", src.display()),
    }))
}

/// Copy the folder `src` to `dst` (which must not exist) following `plan`: its folders made one by
/// one, its units cloned on a few threads. On failure nothing is left at `dst`.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub fn copy_tree(src: &Path, dst: &Path, plan: &Plan) -> Result<(), Unsupported> {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    if dst.exists() {
        return Err(Unsupported(format!("{} already exists", dst.display())));
    }
    let undo = |e: Unsupported| {
        let _ = std::fs::remove_dir_all(dst);
        Err(e)
    };
    for (rel, mode) in &plan.dirs {
        let d = if rel.is_empty() { dst.to_path_buf() } else { dst.join(rel) };
        if let Err(e) = std::fs::create_dir(&d) {
            return undo(Unsupported(format!("{}: {e}", d.display())));
        }
        let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(*mode));
    }
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let first: std::sync::Mutex<Option<Unsupported>> = std::sync::Mutex::new(None);
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                while !failed.load(Ordering::Relaxed) {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(rel) = plan.units.get(i) else { break };
                    if let Err(e) = copy(&src.join(rel), &dst.join(rel)) {
                        failed.store(true, Ordering::Relaxed);
                        first.lock().unwrap().get_or_insert(e);
                    }
                }
            });
        }
    });
    match first.into_inner().unwrap() {
        Some(e) => undo(e),
        None => Ok(()),
    }
}

#[cfg(target_os = "linux")]
pub fn copy(src: &Path, dst: &Path) -> Result<(), Unsupported> {
    let done = std::fs::symlink_metadata(src).and_then(|m| clone_entry(src, dst, &m));
    done.map_err(|e| {
        let _ = if dst.is_dir() { std::fs::remove_dir_all(dst) } else { std::fs::remove_file(dst) };
        Unsupported(match e.raw_os_error() {
            Some(libc::EXDEV) => {
                format!(
                    "{} and {} are on different filesystems, so they can't share blocks",
                    src.display(),
                    dst.display()
                )
            }
            Some(libc::EOPNOTSUPP | libc::ENOTTY | libc::EINVAL) => {
                "this filesystem can't share blocks (btrfs or XFS can)".to_string()
            }
            _ => format!("cloning {}: {e}", src.display()),
        })
    })
}

/// One file, link or folder with everything in it, with its mode and times.
#[cfg(target_os = "linux")]
fn clone_entry(src: &Path, dst: &Path, m: &std::fs::Metadata) -> std::io::Result<()> {
    use std::fs::{File, FileTimes, OpenOptions};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    if m.is_symlink() {
        return std::os::unix::fs::symlink(std::fs::read_link(src)?, dst);
    }
    let times = FileTimes::new().set_modified(m.modified()?).set_accessed(m.accessed()?);
    if m.is_dir() {
        std::fs::create_dir(dst)?;
        for e in std::fs::read_dir(src)? {
            let e = e?;
            clone_entry(&e.path(), &dst.join(e.file_name()), &e.metadata()?)?;
        }
        std::fs::set_permissions(dst, m.permissions())?;
        return File::open(dst)?.set_times(times);
    }
    // Not sockets or pipes, which can't be cloned.
    if !m.is_file() {
        return Ok(());
    }
    let from = File::open(src)?;
    let to = OpenOptions::new().write(true).create_new(true).mode(0o600).open(dst)?;
    // SAFETY: both descriptors are open for the length of the call.
    if unsafe { libc::ioctl(to.as_raw_fd(), libc::FICLONE as _, from.as_raw_fd()) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    to.set_permissions(m.permissions())?;
    to.set_times(times)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn copy_tree(src: &Path, dst: &Path, _plan: &Plan) -> Result<(), Unsupported> {
    copy(src, dst)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn copy(_src: &Path, _dst: &Path) -> Result<(), Unsupported> {
    Err(Unsupported("copy-on-write copies need macOS (APFS) or Linux (btrfs, XFS)".into()))
}

/// Where the plan for copying the tree at `root` is kept: next to it.
pub fn plan_path(root: &Path) -> PathBuf {
    PathBuf::from(format!("{}.plan.json", root.display()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn copies_a_big_tree_in_pieces() {
        let base = std::env::temp_dir().join(format!("gm-cow-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src");
        // node_modules/.pnpm with more than UNIT files: split; src/ small: one unit.
        for i in 0..(super::UNIT + 50) {
            let d = src.join(format!("node_modules/.pnpm/p{}/node_modules", i / 10));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join(format!("f{i}.js")), format!("{i}")).unwrap();
        }
        std::fs::create_dir_all(src.join("src")).unwrap();
        std::fs::write(src.join("src/a.ts"), "a").unwrap();
        std::os::unix::fs::symlink(".pnpm/p0/node_modules", src.join("node_modules/p0")).unwrap();
        let plan = super::Plan::of(&src).unwrap();
        assert!(plan.dirs.iter().any(|(d, _)| d == "node_modules/.pnpm"), "{:?}", plan.dirs);
        assert!(plan.units.contains(&"src".to_string()));
        let nm = plan.under("node_modules").unwrap();
        assert!(nm.dirs.iter().any(|(d, _)| d == ".pnpm") && nm.units.contains(&"p0".to_string()));
        assert_eq!(plan.under("src"), None);
        match super::copy_tree(&src, &base.join("dst"), &plan) {
            Ok(()) => {
                assert_eq!(
                    std::fs::read_to_string(base.join("dst/node_modules/.pnpm/p3/node_modules/f35.js")).unwrap(),
                    "35"
                );
                assert!(std::fs::symlink_metadata(base.join("dst/node_modules/p0")).unwrap().file_type().is_symlink());
                assert_eq!(std::fs::read_to_string(base.join("dst/src/a.ts")).unwrap(), "a");
            }
            Err(e) => eprintln!("no copy-on-write here: {e}"),
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn copies_a_tree() {
        let base = std::env::temp_dir().join(format!("gm-cow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("a/b")).unwrap();
        std::fs::write(base.join("a/b/f.txt"), "hello").unwrap();
        match super::copy(&base.join("a"), &base.join("c")) {
            Ok(()) => assert_eq!(std::fs::read_to_string(base.join("c/b/f.txt")).unwrap(), "hello"),
            Err(e) => eprintln!("no copy-on-write here: {e}"),
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
