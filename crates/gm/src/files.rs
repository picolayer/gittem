//! Files the hub and the CLI keep for themselves.

use std::io::Write;
use std::path::Path;

/// Write `bytes` to `path` through a temporary file next to it, so a reader never sees half a
/// file. Creates the folder.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::File::create(&tmp)?.write_all(bytes)?;
    std::fs::rename(&tmp, path)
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
}
