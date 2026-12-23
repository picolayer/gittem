//! Files the hub and the CLI keep for themselves.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A temporary file next to `path` that no other save uses, in this process or another: two
/// saves of one file at once (two nodes connecting together) would otherwise share one, and one
/// save would be lost or leave the end of the other in the file.
fn temp_for(path: &Path) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    path.with_extension(format!("tmp{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
}

/// Write through `tmp` and rename it over `path`, removing `tmp` if anything fails.
fn replace(tmp: &Path, path: &Path, write: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
    let done = write().and_then(|()| std::fs::rename(tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    done
}

/// Write `bytes` to `path` through a temporary file next to it, so a reader never sees half a
/// file. Creates the folder.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = temp_for(path);
    replace(&tmp, path, || std::fs::File::create(&tmp)?.write_all(bytes))
}

/// [`write_atomic`] for a file too large to make in memory first: `write` gets the temporary file,
/// open for reading too.
pub fn create_atomic<T>(path: &Path, write: impl FnOnce(std::fs::File) -> std::io::Result<T>) -> std::io::Result<T> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = temp_for(path);
    let mut made = None;
    replace(&tmp, path, || {
        let f = std::fs::File::options().read(true).write(true).create(true).truncate(true).open(&tmp)?;
        made = Some(write(f)?);
        Ok(())
    })?;
    made.ok_or_else(|| std::io::Error::other("nothing written"))
}

#[cfg(unix)]
/// Fills `buf` from the file, starting at byte `at`. Any number of readers can do so at once.
pub fn read_at(f: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, at)
}

#[cfg(windows)]
pub fn read_at(f: &std::fs::File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        match std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], at + done as u64)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            n => done += n,
        }
    }
    Ok(())
}

/// A new file in `dir` that is gone when it is closed, however the program ends, and that no other
/// user can open.
pub fn unnamed(dir: &Path) -> std::io::Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let tmp = temp_for(&dir.join("unnamed"));
    let mut o = std::fs::File::options();
    o.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    #[cfg(windows)]
    {
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut o, FILE_FLAG_DELETE_ON_CLOSE);
    }
    let f = o.open(&tmp)?;
    #[cfg(unix)]
    std::fs::remove_file(&tmp)?;
    Ok(f)
}

/// [`write_atomic`] for a file someone else keeps (an agent's settings): its permissions stay.
pub fn write_keeping_mode(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let Ok(m) = std::fs::metadata(path) else { return write_atomic(path, bytes) };
    let tmp = temp_for(path);
    replace(&tmp, path, || {
        let mut f = std::fs::File::create(&tmp)?;
        f.set_permissions(m.permissions())?;
        f.write_all(bytes)
    })
}

/// [`write_atomic`] for files only their owner may read (keys, tokens, peers): the temporary file
/// is created owner-only before any byte is written, so the content is never readable by others.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = temp_for(path);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    replace(&tmp, path, || o.open(&tmp)?.write_all(bytes))
}

/// Open a file only its owner may read, to add to it: a log that can hold tokens or command lines.
/// One an earlier version left readable by others is closed to them.
pub fn append_private(path: &Path) -> std::io::Result<std::fs::File> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut o = std::fs::OpenOptions::new();
    o.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let f = o.open(path)?;
    #[cfg(unix)]
    f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
    Ok(f)
}

/// [`write_private`], logging a failure instead of returning it.
pub fn save_private(path: &Path, bytes: impl AsRef<[u8]>) {
    if let Err(e) = write_private(path, bytes.as_ref()) {
        tracing::warn!("couldn't save {}: {e}", path.display());
    }
}

/// [`write_atomic`], logging a failure instead of returning it: for state that is saved again
/// on its next change, where one lost save does no lasting harm but should not go unnoticed.
pub fn save(path: &Path, bytes: impl AsRef<[u8]>) {
    if let Err(e) = write_atomic(path, bytes.as_ref()) {
        tracing::warn!("couldn't save {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_whole_files_and_makes_folders() {
        let dir = std::env::temp_dir().join(format!("gm-files-{}", uuid::Uuid::new_v4()));
        let f = dir.join("a/b.json");
        super::save(&f, "{}");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{}");
        super::write_atomic(&f, b"[1]").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "[1]");
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1, "no temporary file is left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_private_log_is_its_owners() {
        use std::os::unix::fs::PermissionsExt;
        let f = std::env::temp_dir().join(format!("gm-log-{}", uuid::Uuid::new_v4()));
        std::fs::write(&f, "a").unwrap();
        std::fs::set_permissions(&f, PermissionsExt::from_mode(0o644)).unwrap();
        std::io::Write::write_all(&mut super::append_private(&f).unwrap(), b"b").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "ab");
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn saves_at_once_each_leave_a_whole_file() {
        // The hub saves its state from more than one task: two nodes connecting together save it twice.
        let dir = std::env::temp_dir().join(format!("gm-files-{}", uuid::Uuid::new_v4()));
        let f = dir.join("state.json");
        let texts: Vec<String> = (0..8).map(|i| "x".repeat(100 + i * 50)).collect();
        std::thread::scope(|s| {
            for t in &texts {
                let f = &f;
                s.spawn(move || {
                    for _ in 0..50 {
                        super::write_atomic(f, t.as_bytes()).unwrap();
                    }
                });
            }
        });
        assert!(texts.contains(&std::fs::read_to_string(&f).unwrap()), "the file is one save, whole");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temporary file is left");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn private_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("gm-files-{}", uuid::Uuid::new_v4()));
        let f = dir.join("key");
        super::write_private(&f, b"secret").unwrap();
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read(&f).unwrap(), b"secret");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
