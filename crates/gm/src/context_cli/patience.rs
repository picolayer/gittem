//! How long hooks go on waiting for a hub that doesn't answer. Every hook call is a process of its
//! own, so what the last ones met is kept in a small file: after two timeouts in a row the hub
//! isn't asked for half a minute, then once more.

use std::path::{Path, PathBuf};
use std::time::Duration;

/// Timeouts in a row before the hub is left alone. One can be a single slow answer.
const TRIES: u32 = 2;
const LEAVE_ALONE: Duration = Duration::from_secs(30);
/// Timeouts further apart than this aren't in a row.
const IN_A_ROW: Duration = Duration::from_secs(300);

pub(super) struct Patience {
    file: PathBuf,
}

impl Patience {
    pub(super) fn with(dir: &Path, hub: &str) -> Patience {
        let key = blake3::hash(hub.trim_end_matches('/').as_bytes()).to_hex();
        Patience { file: dir.join(format!("hub-silent-{}", &key[..8])) }
    }

    /// Timeouts in a row, and how long ago the last one was.
    fn read(&self) -> Option<(u32, Duration)> {
        let ago = std::fs::metadata(&self.file).ok()?.modified().ok()?.elapsed().unwrap_or_default();
        let n = std::fs::read_to_string(&self.file).ok()?.trim().parse().ok()?;
        (ago < IN_A_ROW).then_some((n, ago))
    }

    pub(super) fn spent(&self) -> bool {
        self.read().is_some_and(|(n, ago)| n >= TRIES && ago < LEAVE_ALONE)
    }

    pub(super) fn timed_out(&self) {
        let n = self.read().map_or(0, |(n, _)| n) + 1;
        // Best effort: without the file, the next call waits again.
        let _ = std::fs::write(&self.file, n.to_string());
    }

    pub(super) fn answered(&self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_hub_is_left_alone_after_two_timeouts() {
        let dir = std::env::temp_dir().join(format!("gm-patience-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = Patience::with(&dir, "http://127.0.0.1:7420");
        let same = Patience::with(&dir, "http://127.0.0.1:7420/");
        assert!(!p.spent());
        p.timed_out();
        assert!(!p.spent(), "one slow answer isn't a silent hub");
        p.answered();
        p.timed_out();
        assert!(!p.spent(), "not in a row");
        p.timed_out();
        assert!(p.spent() && same.spent());
        assert!(!Patience::with(&dir, "http://127.0.0.1:7999").spent(), "another hub's");
        // Half a minute later it is asked again, and one more timeout is enough.
        let old = std::time::SystemTime::now() - Duration::from_secs(31);
        std::fs::File::options().write(true).open(&p.file).unwrap().set_modified(old).unwrap();
        assert!(!p.spent());
        p.timed_out();
        assert!(p.spent());
        p.answered();
        assert!(!p.spent());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
