//! GitHub's answers, kept on disk with their ETags: asking whether one changed is free when it
//! hasn't, and what can't change (a finished attempt, its log) isn't asked for twice. On disk, so
//! that the hub after a restart and the command line use what was read before.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// Kept at most; past it, the longest unread go first.
const MOST_BYTES: u64 = 256 * 1024 * 1024;
/// Answers written between two checks of the size.
const CHECK_EVERY: u32 = 200;

#[derive(Debug)]
pub struct Kept {
    dir: PathBuf,
    most: u64,
    writes: AtomicU32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Empty when GitHub gave none.
    pub etag: String,
    pub body: Vec<u8>,
}

impl Kept {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir, most: MOST_BYTES, writes: AtomicU32::new(0) }
    }

    fn file(&self, account: &str, key: &str) -> PathBuf {
        let mut h = blake3::Hasher::new();
        h.update(account.as_bytes()).update(b"\0").update(key.as_bytes());
        self.dir.join(&h.finalize().to_hex()[..40])
    }

    /// The answer `account` got for `key`. One account's answers are never another's: they may
    /// not see the same.
    pub fn get(&self, account: &str, key: &str) -> Option<Answer> {
        let file = self.file(account, key);
        let mut raw = Vec::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&file).ok()?).read_to_end(&mut raw).ok()?;
        let end = raw.iter().position(|b| *b == b'\n')?;
        let body = raw.split_off(end + 1);
        raw.truncate(end);
        // Read now: the last to go.
        if let Ok(f) = std::fs::File::options().append(true).open(&file) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        Some(Answer { etag: String::from_utf8(raw).ok()?, body })
    }

    pub fn put(&self, account: &str, key: &str, a: &Answer) {
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let packed = gz
            .write_all(a.etag.as_bytes())
            .and_then(|()| gz.write_all(b"\n"))
            .and_then(|()| gz.write_all(&a.body))
            .and_then(|()| gz.finish());
        if let Ok(b) = packed {
            crate::files::save_private(&self.file(account, key), b);
        }
        if self.writes.fetch_add(1, Ordering::Relaxed).is_multiple_of(CHECK_EVERY) {
            prune(&self.dir, self.most);
        }
    }
}

fn prune(dir: &Path, most: u64) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= most {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_kept_per_account_and_the_longest_unread_go() {
        let dir = std::env::temp_dir().join(format!("gm-github-kept-{}", uuid::Uuid::new_v4()));
        let k = Kept::new(dir.clone());
        let a = Answer { etag: "W/\"1\"".into(), body: b"{\"a\":\n1}".to_vec() };
        k.put("me", "/x", &a);
        assert_eq!(k.get("me", "/x"), Some(a.clone()));
        assert_eq!(k.get("app", "/x"), None);
        k.put("me", "/y", &a);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options().append(true).open(k.file("me", "/y")).unwrap().set_modified(old).unwrap();
        prune(&dir, std::fs::metadata(k.file("me", "/x")).unwrap().len());
        assert!(k.get("me", "/x").is_some() && k.get("me", "/y").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
