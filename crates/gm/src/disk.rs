//! What gittem keeps on disk only to save time, kept small: results are written compressed, and
//! what nobody read for a while, or is over a folder's limit, goes. All of it can be made again.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const MB: u64 = 1024 * 1024;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// Folders of files below the data folder: how much each may hold, and how long a file nobody
/// reads stays.
const LIMITS: [(&str, u64, Duration); 4] = [
    ("cache/diag", 256 * MB, Duration::from_secs(14 * 24 * 60 * 60)),
    ("cache/cas", 1024 * MB, Duration::from_secs(14 * 24 * 60 * 60)),
    ("cache/ac", 64 * MB, Duration::from_secs(14 * 24 * 60 * 60)),
    ("cache/parse", 1024 * MB, Duration::from_secs(30 * 24 * 60 * 60)),
];
/// A base snapshot, with what was built in it, goes after this long without a use.
const SNAPSHOT_UNUSED: Duration = Duration::from_secs(14 * 24 * 60 * 60);
/// Written in a snapshot each time it is used.
pub const SNAPSHOT_MARKER: &str = ".gittem-snapshot";

pub fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gz.write_all(bytes).and_then(|()| gz.finish()).unwrap_or_default()
}

/// What [`pack`] was given. Bytes an older gittem wrote as they were stay so.
pub fn unpack(bytes: Vec<u8>) -> Option<Vec<u8>> {
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Some(bytes);
    }
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(&bytes[..]).read_to_end(&mut out).ok()?;
    Some(out)
}

/// The file was read now: the last to go.
pub fn touch(file: &Path) {
    if let Ok(f) = std::fs::File::options().append(true).open(file) {
        let _ = f.set_modified(SystemTime::now());
    }
}

struct Entry {
    at: SystemTime,
    len: u64,
    path: PathBuf,
}

fn files(dir: &Path, out: &mut Vec<Entry>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        // Not followed: a link's target isn't ours.
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            files(&e.path(), out);
        } else if m.is_file()
            && let Ok(at) = m.modified()
        {
            out.push(Entry { at, len: m.len(), path: e.path() });
        }
    }
}

/// Remove files below `dir` not read for `unread`, then the longest unread ones until the rest
/// is at most `most` bytes. Returns the bytes freed.
pub fn trim(dir: &Path, most: u64, unread: Option<Duration>) -> u64 {
    let mut all = Vec::new();
    files(dir, &mut all);
    all.sort_by_key(|e| e.at);
    let mut total: u64 = all.iter().map(|e| e.len).sum();
    let mut freed = 0;
    for e in all {
        let old = unread.is_some_and(|d| e.at.elapsed().is_ok_and(|age| age > d));
        if !old && total <= most {
            break;
        }
        if std::fs::remove_file(&e.path).is_ok() {
            total -= e.len;
            freed += e.len;
        }
    }
    freed
}

/// When a repository's base folder was last used: the newest of its snapshots' markers.
fn last_used(repo: &Path) -> Option<SystemTime> {
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let children = std::fs::read_dir(repo).ok()?.flatten().map(|e| e.path());
    children.flat_map(|c| [modified(&c), modified(&c.join(SNAPSHOT_MARKER))]).flatten().chain(modified(repo)).max()
}

/// Remove the snapshots of repositories nobody used for `unused`. Returns how many.
fn drop_snapshots(base: &Path, unused: Duration) -> usize {
    let repos = std::fs::read_dir(base).into_iter().flatten().flatten().map(|e| e.path());
    repos
        .filter(|r| last_used(r).and_then(|at| at.elapsed().ok()).is_some_and(|age| age > unused))
        // Links in it (node_modules, .venv) are removed, not what they point to.
        .filter(|r| std::fs::remove_dir_all(r).is_ok())
        .count()
}

fn tidy(home: &Path) {
    let freed: u64 = LIMITS.iter().map(|(dir, most, unread)| trim(&home.join(dir), *most, Some(*unread))).sum();
    let snapshots = drop_snapshots(&home.join("base"), SNAPSHOT_UNUSED);
    if freed > 0 || snapshots > 0 {
        tracing::info!("disk: {} MB of caches and {snapshots} unused snapshots removed", freed / MB);
    }
}

/// Tidy the data folder a while after the hub started, and once a day.
pub fn spawn_upkeep() {
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(5 * 60));
        loop {
            tidy(&crate::sysdetect::gittem_dir());
            std::thread::sleep(DAY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aged(path: &Path, len: usize, days: u32) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![b'x'; len]).unwrap();
        let f = std::fs::File::options().append(true).open(path).unwrap();
        f.set_modified(SystemTime::now() - DAY * days).unwrap();
    }

    #[test]
    fn packed_bytes_come_back_and_older_plain_ones_still_read() {
        let text = b"{\"a\":1}".repeat(1000);
        let small = pack(&text);
        assert!(small.len() * 10 < text.len());
        assert_eq!(unpack(small.clone()), Some(text.clone()));
        assert_eq!(unpack(text.clone()), Some(text));
        assert_eq!(unpack(small[..small.len() / 2].to_vec()), None, "cut short");
    }

    #[test]
    fn the_unread_and_then_the_oldest_files_go() {
        let d = std::env::temp_dir().join(format!("gm-disk-{}", uuid::Uuid::new_v4()));
        for (name, days) in [("a/old", 20), ("a/week", 7), ("b/day", 1), ("b/new", 0)] {
            aged(&d.join(name), 100, days);
        }
        let left = || ["a/old", "a/week", "b/day", "b/new"].map(|n| d.join(n).exists());
        assert_eq!(trim(&d, 1000, Some(DAY * 14)), 100);
        assert_eq!(left(), [false, true, true, true]);
        assert_eq!(trim(&d, 250, None), 100);
        assert_eq!(left(), [false, false, true, true]);
        touch(&d.join("b/day"));
        aged(&d.join("b/new"), 100, 2);
        trim(&d, 100, None);
        assert_eq!(left(), [false, false, true, false], "the one read last stays");
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn unused_snapshots_go_without_what_they_link_to() {
        let d = std::env::temp_dir().join(format!("gm-disk-{}", uuid::Uuid::new_v4()));
        let deps = d.join("checkout/node_modules");
        aged(&deps.join("x.js"), 1, 0);
        for repo in ["used", "unused"] {
            aged(&d.join("base").join(repo).join("tree").join(SNAPSHOT_MARKER), 1, 0);
            std::os::unix::fs::symlink(&deps, d.join("base").join(repo).join("tree/node_modules")).unwrap();
        }
        assert_eq!(drop_snapshots(&d.join("base"), DAY), 0);
        let old = SystemTime::now() - DAY * 20;
        for p in ["", "tree", "tree/.gittem-snapshot"] {
            std::fs::File::open(d.join("base/unused").join(p)).unwrap().set_modified(old).unwrap();
        }
        assert_eq!(drop_snapshots(&d.join("base"), DAY * 14), 1);
        assert!(d.join("base/used/tree").exists() && !d.join("base/unused").exists());
        assert!(deps.join("x.js").exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
