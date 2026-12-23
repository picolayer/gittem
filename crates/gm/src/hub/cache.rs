//! The shared cache: build outputs, tool caches and parse results, served to teammates.
//!
//! Two tiers, as in Bazel's remote cache:
//! - **Blobs** (`cas/`): bytes by blake3 hash. Self-verifying, so they may come from any
//!   teammate: a wrong byte changes the hash and the blob is refused.
//! - **Entries** (`ac/`): a key (the hash of everything that went into a build step) → output
//!   blobs. An entry says "running this produced that", which a hash can't check, so each one is
//!   signed by the hub that wrote it and only used when that hub is trusted for builds (yourself,
//!   and teammates you marked). Others' entries are a miss.
//!
//! A miss here asks teammates' hubs before giving up, and keeps what they return. Third-party
//! tools reach it through `/api/cache/kv/<key>` (plain GET/PUT: ccache, sccache's WebDAV
//! backend, Bazel and Gradle HTTP caches), and gittem's own `gm cache run` wraps any command.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::state::SharedHub;
use super::team;
use crate::sysdetect::now_ms;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Output {
    pub path: String,
    pub digest: String,
    pub size: u64,
    #[serde(default)]
    pub exec: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcEntry {
    pub key: String,
    pub outputs: Vec<Output>,
    /// What ran: command, platform, tool versions, duration. Shown, never executed.
    #[serde(default)]
    pub meta: Value,
    #[serde(default)]
    pub at: u64,
    #[serde(default)]
    pub signer: String,
    #[serde(default)]
    pub sig: String,
}

impl AcEntry {
    fn signing_bytes(&self) -> Vec<u8> {
        let mut e = self.clone();
        e.sig = String::new();
        // In one order whoever wrote it: hubs up to 0.1.1 sort the keys when they read it.
        e.meta.sort_all_objects();
        serde_json::to_vec(&e).unwrap_or_default()
    }
}

#[derive(Default)]
struct Stats {
    local_hits: AtomicU64,
    peer_hits: AtomicU64,
    misses: AtomicU64,
    puts: AtomicU64,
    bytes_from_peers: AtomicU64,
    /// Entries refused: signed by a hub not trusted for builds, or a bad signature/hash.
    refused: AtomicU64,
    by_peer: Mutex<HashMap<String, (u64, u64)>>,
    parse_packs: Mutex<Vec<Value>>,
}

pub struct Cache {
    dir: PathBuf,
    stats: Stats,
}

pub fn valid_hash(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Cache {
    pub fn new() -> Cache {
        Cache { dir: crate::sysdetect::gittem_dir().join("cache"), stats: Default::default() }
    }

    fn cas_path(&self, h: &str) -> PathBuf {
        self.dir.join("cas").join(&h[..2]).join(h)
    }
    fn ac_path(&self, k: &str) -> PathBuf {
        self.dir.join("ac").join(&k[..2]).join(format!("{k}.json"))
    }

    pub async fn cas_read_local(&self, h: &str) -> Option<Vec<u8>> {
        if !valid_hash(h) {
            return None;
        }
        let file = self.cas_path(h);
        tokio::fs::read(&file).await.ok().inspect(|_| crate::disk::touch(&file))
    }

    pub fn cas_has_local(&self, h: &str) -> bool {
        valid_hash(h) && self.cas_path(h).exists()
    }

    pub async fn cas_write(&self, bytes: &[u8]) -> std::io::Result<String> {
        let h = blake3::hash(bytes).to_hex().to_string();
        let p = self.cas_path(&h);
        if !p.exists() {
            let bytes = bytes.to_vec();
            tokio::task::spawn_blocking(move || crate::files::write_atomic(&p, &bytes))
                .await
                .map_err(std::io::Error::other)??;
        }
        Ok(h)
    }

    pub fn ac_read_local(&self, k: &str) -> Option<AcEntry> {
        if !valid_hash(k) {
            return None;
        }
        std::fs::read(self.ac_path(k)).ok().and_then(|b| serde_json::from_slice(&b).ok())
    }

    fn ac_write(&self, e: &AcEntry) -> std::io::Result<()> {
        crate::files::write_atomic(&self.ac_path(&e.key), &serde_json::to_vec(e).unwrap_or_default())
    }

    fn peer_hit(&self, user: &str, bytes: u64) {
        self.stats.peer_hits.fetch_add(1, Ordering::Relaxed);
        self.stats.bytes_from_peers.fetch_add(bytes, Ordering::Relaxed);
        let mut m = self.stats.by_peer.lock().unwrap();
        let e = m.entry(user.to_string()).or_default();
        e.0 += 1;
        e.1 += bytes;
    }

    pub fn note_parse_pack(&self, v: Value) {
        self.stats.parse_packs.lock().unwrap().push(v);
    }

    pub fn stats(&self) -> Value {
        let s = &self.stats;
        let (mut files, mut bytes) = (0u64, 0u64);
        for tier in ["cas", "ac"] {
            if let Ok(rd) = std::fs::read_dir(self.dir.join(tier)) {
                for d in rd.flatten() {
                    if let Ok(rd2) = std::fs::read_dir(d.path()) {
                        for f in rd2.flatten() {
                            files += 1;
                            bytes += f.metadata().map(|m| m.len()).unwrap_or(0);
                        }
                    }
                }
            }
        }
        let by_peer: Vec<Value> =
            s.by_peer.lock().unwrap().iter().map(|(u, (n, b))| json!({ "user": u, "hits": n, "bytes": b })).collect();
        json!({
            "local_hits": s.local_hits.load(Ordering::Relaxed),
            "peer_hits": s.peer_hits.load(Ordering::Relaxed),
            "misses": s.misses.load(Ordering::Relaxed),
            "puts": s.puts.load(Ordering::Relaxed),
            "refused": s.refused.load(Ordering::Relaxed),
            "bytes_from_peers": s.bytes_from_peers.load(Ordering::Relaxed),
            "by_peer": by_peer,
            "entries": files,
            "bytes": bytes,
            "parse_packs": *s.parse_packs.lock().unwrap(),
        })
    }
}

/// A blob, from here or any teammate (checked by hash).
pub async fn cas_get(hub: &SharedHub, h: &str) -> Option<Vec<u8>> {
    if let Some(b) = hub.cache.cas_read_local(h).await {
        return Some(b);
    }
    if !valid_hash(h) {
        return None;
    }
    let peers = hub.team.peers.lock().unwrap().clone();
    for p in peers.iter().filter(|p| p.last_error.is_none()) {
        let Ok(r) = team::signed(&hub.team, reqwest::Method::GET, &p.id, &p.url, &format!("/team/cas/{h}"), None).await
        else {
            continue;
        };
        let Ok(b) = r.bytes().await else { continue };
        if blake3::hash(&b).to_hex().as_str() != h {
            hub.cache.stats.refused.fetch_add(1, Ordering::Relaxed);
            tracing::warn!("cache: {} sent a blob that doesn't match its hash", p.user);
            continue;
        }
        let _ = hub.cache.cas_write(&b).await;
        hub.cache.peer_hit(&p.user, b.len() as u64);
        return Some(b.to_vec());
    }
    None
}

/// An entry, from here or a teammate trusted for builds (checked by signature), with every
/// blob it names fetched too, so a hit is complete.
pub async fn ac_get(hub: &SharedHub, k: &str) -> Option<AcEntry> {
    if !valid_hash(k) {
        return None;
    }
    let trusted = hub.team.trusted_builders();
    if let Some(e) = hub.cache.ac_read_local(k)
        && trusted.contains(&e.signer)
        && team::verify(&e.signer, &e.signing_bytes(), &e.sig)
        && e.outputs.iter().all(|o| hub.cache.cas_has_local(&o.digest))
    {
        hub.cache.stats.local_hits.fetch_add(1, Ordering::Relaxed);
        return Some(e);
    }
    let peers = hub.team.peers.lock().unwrap().clone();
    for p in peers.iter().filter(|p| p.last_error.is_none()) {
        let Ok(r) = team::signed(&hub.team, reqwest::Method::GET, &p.id, &p.url, &format!("/team/ac/{k}"), None).await
        else {
            continue;
        };
        let Ok(e) = r.json::<AcEntry>().await else { continue };
        if e.key != k || !team::verify(&e.signer, &e.signing_bytes(), &e.sig) || !trusted.contains(&e.signer) {
            hub.cache.stats.refused.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        let mut bytes = 0;
        let mut complete = true;
        for o in &e.outputs {
            match cas_get(hub, &o.digest).await {
                Some(b) => bytes += b.len() as u64,
                None => {
                    complete = false;
                    break;
                }
            }
        }
        if !complete {
            continue;
        }
        let _ = hub.cache.ac_write(&e);
        hub.cache.peer_hit(&p.user, bytes);
        return Some(e);
    }
    hub.cache.stats.misses.fetch_add(1, Ordering::Relaxed);
    None
}

/// Store an entry signed by this hub. Its blobs must already be here.
pub fn ac_put(hub: &SharedHub, mut e: AcEntry) -> Result<AcEntry, String> {
    if !valid_hash(&e.key) {
        return Err("key must be a lowercase blake3/sha256 hex digest".into());
    }
    if let Some(o) = e.outputs.iter().find(|o| !hub.cache.cas_has_local(&o.digest)) {
        return Err(format!("upload {} ({}) first", o.path, o.digest));
    }
    e.at = now_ms();
    e.signer = hub.team.me.id.clone();
    e.sig = String::new();
    e.sig = hub.team.me.sign(&e.signing_bytes());
    hub.cache.ac_write(&e).map_err(|x| x.to_string())?;
    hub.cache.stats.puts.fetch_add(1, Ordering::Relaxed);
    Ok(e)
}

/// The key a third-party tool's path maps to.
pub fn kv_key(path: &str) -> String {
    blake3::hash(format!("kv\0{path}").as_bytes()).to_hex().to_string()
}

/// On start: for each shared repo with no parse cache here, take a teammate's, so the first
/// index is warm. Runs before indexing; gives up after `timeout`.
pub async fn pull_parse_packs(hub: &SharedHub, timeout: std::time::Duration) {
    let peers = hub.team.peers.lock().unwrap().clone();
    if peers.is_empty() {
        return;
    }
    let work = async {
        for p in hub.projects() {
            let Some(repo) = hub.team.repo_of(&p) else { continue };
            let file = crate::parse_cache::pack_file(&repo);
            if file.exists() {
                continue;
            }
            let name = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            for peer in &peers {
                let t = std::time::Instant::now();
                let Ok(r) = team::signed(
                    &hub.team,
                    reqwest::Method::GET,
                    &peer.id,
                    &peer.url,
                    &format!("/team/parse/{name}"),
                    None,
                )
                .await
                else {
                    continue;
                };
                let Ok(b) = r.bytes().await else { continue };
                // Parse results are data, not code: a pack that decodes is safe to use, and a
                // wrong entry only mislabels symbols until the file is parsed again.
                let Ok(pack) = crate::parse_cache::decode(&b) else { continue };
                if crate::files::write_atomic(&file, &b).is_ok() {
                    let ms = t.elapsed().as_millis();
                    tracing::info!("parse cache: {} parses for {repo} from {} in {ms} ms", pack.len(), peer.user);
                    hub.cache.peer_hit(&peer.user, b.len() as u64);
                    hub.cache.note_parse_pack(json!({ "repo": repo, "from": peer.user, "parses": pack.len(), "bytes": b.len(), "ms": ms, "at": now_ms() }));
                    break;
                }
            }
        }
    };
    let _ = tokio::time::timeout(timeout, work).await;
}
