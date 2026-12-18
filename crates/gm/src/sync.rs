//! Incremental project sync between the hub and nodes.
//!
//! The hub keeps a content-addressed manifest of each project (path → blake3 hash), refreshed by
//! a stat walk that only re-hashes files whose size or mtime changed. A node remembers the id of
//! the manifest it last applied and which files it wrote. On the next sync it sends that id plus
//! any files it changed locally, and the hub answers with only the files that differ and a list
//! of files to delete.
//!
//! Wire format of `POST /api/repo/sync`: a gzipped tar of changed files, followed by a last entry
//! named [`META_ENTRY`] holding [`SyncMeta`].

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::index::skip_dir;

/// Name of the tar entry carrying [`SyncMeta`]. A repo file with this name at the root is not synced.
pub const META_ENTRY: &str = ".gittem-sync-meta.json";
/// Files above this size are not synced (same limit as the full snapshot).
pub const MAX_FILE_BYTES: u64 = 20_000_000;
/// Manifests kept per project, so nodes a few versions behind still get a diff.
const HISTORY: usize = 6;

#[derive(Debug)]
pub struct Manifest {
    pub id: String,
    /// Relative path (forward slashes) → hex blake3 hash.
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SyncRequest {
    /// Manifest id the node last applied.
    #[serde(default)]
    pub base: Option<String>,
    /// Full list of what the node has (path → hash), sent when the hub doesn't know `base`.
    #[serde(default)]
    pub have: Option<BTreeMap<String, String>>,
    /// Files the node changed or lost locally since its last sync: always re-sent or deleted.
    #[serde(default)]
    pub dirty: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SyncMeta {
    pub manifest: String,
    /// Files in this archive with their hashes.
    pub files: BTreeMap<String, String>,
    pub deleted: Vec<String>,
    /// Number of files in the manifest (what the node has after applying this).
    pub total: usize,
    /// True when the diff was against nothing (first sync, or unknown base without `have`).
    pub full: bool,
}

#[derive(Clone)]
struct Stat {
    size: u64,
    mtime_ns: i128,
    hash: String,
}

#[derive(Default)]
struct ProjectCache {
    stats: HashMap<String, Stat>,
    history: VecDeque<Arc<Manifest>>,
}

/// Per-project manifest caches on the hub.
#[derive(Default)]
pub struct SyncCache {
    projects: Mutex<HashMap<String, Arc<Mutex<ProjectCache>>>>,
}

pub enum Diff {
    Ok {
        manifest: Arc<Manifest>,
        changed: Vec<String>,
        deleted: Vec<String>,
        full: bool,
    },
    /// The hub doesn't remember `base`; the node should retry with `have`.
    UnknownBase,
}

fn mtime_ns(m: &std::fs::Metadata) -> i128 {
    m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i128).unwrap_or(0)
}

/// Relative path with forward slashes, or None if it isn't valid UTF-8.
fn rel_key(root: &Path, p: &Path) -> Option<String> {
    let rel = p.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

/// Accepts only plain relative paths (no `..`, no root, no prefix), for paths coming off the wire.
pub fn safe_rel(p: &str) -> Option<PathBuf> {
    if p.is_empty() || p.contains('\0') {
        return None;
    }
    let path = Path::new(p);
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::Normal(s) => out.push(s),
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

pub fn hash_bytes(b: &[u8]) -> String {
    blake3::hash(b).to_hex().to_string()
}

impl SyncCache {
    fn project(&self, id: &str) -> Arc<Mutex<ProjectCache>> {
        self.projects.lock().unwrap().entry(id.to_string()).or_default().clone()
    }

    /// Current manifest of `root`, re-hashing only files whose size or mtime changed.
    pub fn manifest(&self, project_id: &str, root: &Path) -> anyhow::Result<Arc<Manifest>> {
        let cache = self.project(project_id);
        let mut c = cache.lock().unwrap();
        let scan_start = SystemTime::now();
        // A file modified within this window of the scan could change again with the same mtime
        // (coarse filesystem clocks), so its cached hash is not trusted.
        let racy_after = scan_start
            .checked_sub(Duration::from_secs(2))
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i128)
            .unwrap_or(0);
        let walker = ignore::WalkBuilder::new(root)
            .hidden(false)
            .filter_entry(|e| !e.file_name().to_str().map(skip_dir).unwrap_or(false))
            .build();
        let mut stats = HashMap::with_capacity(c.stats.len());
        let mut files = BTreeMap::new();
        for entry in walker.flatten() {
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if meta.len() > MAX_FILE_BYTES {
                continue;
            }
            let Some(key) = rel_key(root, entry.path()) else { continue };
            if key == META_ENTRY {
                continue;
            }
            let size = meta.len();
            let mtime = mtime_ns(&meta);
            let hash = match c.stats.get(&key) {
                Some(s) if s.size == size && s.mtime_ns == mtime && mtime < racy_after => s.hash.clone(),
                _ => match std::fs::read(entry.path()) {
                    Ok(b) => hash_bytes(&b),
                    Err(_) => continue,
                },
            };
            files.insert(key.clone(), hash.clone());
            stats.insert(key, Stat { size, mtime_ns: mtime, hash });
        }
        c.stats = stats;
        let mut h = blake3::Hasher::new();
        for (p, hash) in &files {
            h.update(p.as_bytes());
            h.update(&[0]);
            h.update(hash.as_bytes());
            h.update(b"\n");
        }
        let id = h.finalize().to_hex()[..16].to_string();
        if let Some(m) = c.history.iter().find(|m| m.id == id) {
            return Ok(m.clone());
        }
        let m = Arc::new(Manifest { id, files });
        c.history.push_front(m.clone());
        c.history.truncate(HISTORY);
        Ok(m)
    }

    fn remembered(&self, project_id: &str, id: &str) -> Option<Arc<Manifest>> {
        let cache = self.project(project_id);
        let c = cache.lock().unwrap();
        c.history.iter().find(|m| m.id == id).cloned()
    }

    /// What a node holding `req` needs to reach the current state of `root`.
    pub fn diff(&self, project_id: &str, root: &Path, req: &SyncRequest) -> anyhow::Result<Diff> {
        let cur = self.manifest(project_id, root)?;
        let base_owned;
        let (base, full): (&BTreeMap<String, String>, bool) = if let Some(have) = &req.have {
            (have, false)
        } else if let Some(id) = &req.base {
            match self.remembered(project_id, id) {
                Some(m) => {
                    base_owned = m;
                    (&base_owned.files, false)
                }
                None => return Ok(Diff::UnknownBase),
            }
        } else {
            base_owned = Arc::new(Manifest { id: String::new(), files: BTreeMap::new() });
            (&base_owned.files, true)
        };
        let dirty: std::collections::HashSet<&str> = req.dirty.iter().map(|s| s.as_str()).collect();
        let changed: Vec<String> = cur
            .files
            .iter()
            .filter(|(p, h)| dirty.contains(p.as_str()) || base.get(*p) != Some(*h))
            .map(|(p, _)| p.clone())
            .collect();
        let mut deleted: Vec<String> = base.keys().filter(|p| !cur.files.contains_key(*p)).cloned().collect();
        for d in &req.dirty {
            if !cur.files.contains_key(d) && !base.contains_key(d) {
                deleted.push(d.clone());
            }
        }
        deleted.sort();
        deleted.dedup();
        Ok(Diff::Ok { manifest: cur, changed, deleted, full })
    }
}

/// Builds the sync archive: changed files, then the meta entry last.
pub fn build_archive(
    root: &Path,
    manifest: &Manifest,
    changed: &[String],
    deleted: Vec<String>,
    full: bool,
) -> anyhow::Result<Vec<u8>> {
    let enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(enc);
    let mut sent = BTreeMap::new();
    for rel in changed {
        let Some(safe) = safe_rel(rel) else { continue };
        let path = root.join(&safe);
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        let mut bytes = Vec::with_capacity(meta.len() as usize);
        if std::fs::File::open(&path).and_then(|mut f| f.read_to_end(&mut bytes)).is_err() {
            continue;
        }
        let mut header = tar::Header::new_gnu();
        header.set_metadata(&meta);
        header.set_size(bytes.len() as u64);
        tar.append_data(&mut header, &safe, &bytes[..])?;
        // The hash of what was actually sent, in case the file changed since the manifest scan.
        sent.insert(rel.clone(), hash_bytes(&bytes));
    }
    let meta = SyncMeta { manifest: manifest.id.clone(), files: sent, deleted, total: manifest.files.len(), full };
    let body = serde_json::to_vec(&meta)?;
    let mut header = tar::Header::new_gnu();
    header.set_size(body.len() as u64);
    header.set_mode(0o644);
    header.set_mtime(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0));
    tar.append_data(&mut header, META_ENTRY, &body[..])?;
    Ok(tar.into_inner()?.finish()?)
}

// ---- node side ----

/// What a node knows about one synced project directory.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct NodeState {
    pub manifest: Option<String>,
    /// path → (hash, size, mtime ns) as written by the last sync.
    pub files: BTreeMap<String, (String, u64, i128)>,
}

impl NodeState {
    pub fn load(path: &Path) -> NodeState {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }

    /// Tracked files that were edited or removed in `dir` since the last sync (e.g. by a job).
    pub fn dirty(&self, dir: &Path) -> Vec<String> {
        self.files
            .iter()
            .filter(|(p, (_, size, mtime))| match std::fs::symlink_metadata(dir.join(p)) {
                Ok(m) => !m.is_file() || m.len() != *size || mtime_ns(&m) != *mtime,
                Err(_) => true,
            })
            .map(|(p, _)| p.clone())
            .collect()
    }

    pub fn request(&self, dir: &Path, with_have: bool) -> SyncRequest {
        SyncRequest {
            base: self.manifest.clone(),
            have: with_have.then(|| self.files.iter().map(|(p, (h, _, _))| (p.clone(), h.clone())).collect()),
            dirty: self.dirty(dir),
        }
    }
}

#[derive(Debug, Default)]
pub struct Applied {
    pub written: usize,
    pub deleted: usize,
    pub total: usize,
    pub manifest: String,
    pub full: bool,
}

/// Unpacks a sync archive into `dir` and updates `state`. Paths are checked before any write.
pub fn apply_archive(dir: &Path, archive: &[u8], state: &mut NodeState) -> anyhow::Result<Applied> {
    std::fs::create_dir_all(dir)?;
    let dec = flate2::read::GzDecoder::new(archive);
    let mut ar = tar::Archive::new(dec);
    ar.set_overwrite(true);
    let mut written: Vec<String> = Vec::new();
    let mut meta: Option<SyncMeta> = None;
    for entry in ar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().replace('\\', "/");
        if path == META_ENTRY {
            let mut s = Vec::new();
            entry.read_to_end(&mut s)?;
            meta = Some(serde_json::from_slice(&s)?);
            continue;
        }
        let Some(rel) = safe_rel(&path) else { anyhow::bail!("unsafe path in sync archive: {path}") };
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let target = dir.join(&rel);
        // A job may have left a directory or symlink where a file now goes.
        if let Ok(m) = std::fs::symlink_metadata(&target) {
            if m.is_dir() {
                std::fs::remove_dir_all(&target)?;
            } else if !m.is_file() {
                std::fs::remove_file(&target)?;
            }
        }
        if !entry.unpack_in(dir)? {
            anyhow::bail!("refused path in sync archive: {path}");
        }
        written.push(path);
    }
    let meta = meta.ok_or_else(|| anyhow::anyhow!("sync archive has no metadata"))?;
    let mut deleted = 0;
    for p in &meta.deleted {
        let Some(rel) = safe_rel(p) else { continue };
        let target = dir.join(&rel);
        if std::fs::symlink_metadata(&target).map(|m| !m.is_dir()).unwrap_or(false)
            && std::fs::remove_file(&target).is_ok()
        {
            deleted += 1;
        }
        state.files.remove(p);
        // Drop directories the deletes left empty, never `dir` itself.
        let mut parent = target.parent();
        while let Some(d) = parent {
            if d == dir || !d.starts_with(dir) || std::fs::remove_dir(d).is_err() {
                break;
            }
            parent = d.parent();
        }
    }
    for p in &written {
        let Some(hash) = meta.files.get(p) else { continue };
        if let Ok(m) = std::fs::symlink_metadata(dir.join(p)) {
            state.files.insert(p.clone(), (hash.clone(), m.len(), mtime_ns(&m)));
        }
    }
    if meta.full {
        // First sync into this directory: forget anything tracked that the hub no longer has.
        let keep: std::collections::HashSet<&String> = written.iter().collect();
        state.files.retain(|p, _| keep.contains(p));
    }
    state.manifest = Some(meta.manifest.clone());
    Ok(Applied { written: written.len(), deleted, total: meta.total, manifest: meta.manifest, full: meta.full })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, body: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, body).unwrap();
    }

    fn sync(cache: &SyncCache, hub: &Path, node: &Path, state: &mut NodeState) -> Applied {
        let req = state.request(node, false);
        let d = match cache.diff("p", hub, &req).unwrap() {
            Diff::UnknownBase => cache.diff("p", hub, &state.request(node, true)).unwrap(),
            d => d,
        };
        let Diff::Ok { manifest, changed, deleted, full } = d else { panic!("unknown base twice") };
        let ar = build_archive(hub, &manifest, &changed, deleted, full).unwrap();
        apply_archive(node, &ar, state).unwrap()
    }

    #[test]
    fn rejects_unsafe_paths() {
        assert!(safe_rel("../x").is_none());
        assert!(safe_rel("/etc/passwd").is_none());
        assert!(safe_rel("a/../../b").is_none());
        assert!(safe_rel("").is_none());
        assert_eq!(safe_rel("a/b.rs").unwrap(), PathBuf::from("a/b.rs"));
    }

    #[test]
    fn incremental_sync_sends_only_changes_and_deletes() {
        let t = std::env::temp_dir().join(format!("gm-sync-{}", uuid::Uuid::new_v4()));
        let (hub, node) = (t.join("hub"), t.join("node"));
        write(&hub, "src/a.rs", "fn a() {}");
        write(&hub, "src/b.rs", "fn b() {}");
        write(&hub, "old/gone.rs", "x");
        let cache = SyncCache::default();
        let mut st = NodeState::default();

        let a = sync(&cache, &hub, &node, &mut st);
        assert_eq!((a.written, a.deleted, a.total, a.full), (3, 0, 3, true));

        // No change: nothing sent.
        let a = sync(&cache, &hub, &node, &mut st);
        assert_eq!((a.written, a.deleted), (0, 0));

        // One edit, one delete, one add.
        write(&hub, "src/a.rs", "fn a() { 1 }");
        std::fs::remove_file(hub.join("old/gone.rs")).unwrap();
        write(&hub, "src/c.rs", "fn c() {}");
        let a = sync(&cache, &hub, &node, &mut st);
        assert_eq!((a.written, a.deleted, a.total), (2, 1, 3));
        assert!(!node.join("old/gone.rs").exists());
        assert!(!node.join("old").exists(), "empty dir left behind");
        assert_eq!(std::fs::read_to_string(node.join("src/a.rs")).unwrap(), "fn a() { 1 }");

        // A job edits a tracked file and deletes another on the node: both restored.
        write(&node, "src/b.rs", "local edit, longer");
        std::fs::remove_file(node.join("src/c.rs")).unwrap();
        // Untracked outputs (build dirs) survive.
        write(&node, "target/out.bin", "bin");
        let a = sync(&cache, &hub, &node, &mut st);
        assert_eq!(a.written, 2);
        assert_eq!(std::fs::read_to_string(node.join("src/b.rs")).unwrap(), "fn b() {}");
        assert!(node.join("src/c.rs").exists());
        assert!(node.join("target/out.bin").exists());

        // Hub forgot the base (restart): the node falls back to sending what it has.
        let fresh = SyncCache::default();
        write(&hub, "src/b.rs", "fn b() { 2 }");
        let a = sync(&fresh, &hub, &node, &mut st);
        assert_eq!((a.written, a.deleted, a.full), (1, 0, false));
        let _ = std::fs::remove_dir_all(&t);
    }
}
