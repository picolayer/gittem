//! The encrypted store on this machine: where it lives, the key (keychain or key file), sealing
//! and opening each stage's file, and the names stored, which are safe to show.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::text::hex;
use anyhow::{Result, anyhow, bail};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};

/// The repo id (from `git remote get-url origin`, a subprocess) for a minute: the hub asks for
/// it on every Secrets page load.
fn repo_id_cached(root: &Path) -> String {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<PathBuf, (Instant, String)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((at, id)) = cache.lock().unwrap().get(root)
        && at.elapsed() < Duration::from_secs(60)
    {
        return id.clone();
    }
    let id = crate::parse_cache::repo_id(root);
    cache.lock().unwrap().insert(root.to_path_buf(), (Instant::now(), id.clone()));
    id
}

pub fn dir(root: &Path) -> PathBuf {
    // A gittem node running a job in a snapshot (no git remote) names the repo.
    let repo =
        std::env::var("GITTEM_SECRETS_REPO").ok().filter(|r| !r.is_empty()).unwrap_or_else(|| repo_id_cached(root));
    crate::sysdetect::gittem_dir().join("secrets").join(&blake3::hash(repo.as_bytes()).to_hex()[..20])
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Item {
    pub value: String,
    /// Where it came from: the source's secret name, or "local" / "policy".
    pub from: String,
    /// stage | shared | personal | cross | value | local
    pub kind: String,
}

/// What is stored for a stage, minus the values: safe to show anywhere.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Meta {
    pub stage: String,
    pub synced_at: Option<u64>,
    pub source: String,
    pub names: BTreeMap<String, NameMeta>,
    pub skipped: Vec<String>,
    /// Secrets the last sync couldn't read.
    pub failed: Vec<String>,
    /// Those of them whose value is from an earlier sync, with when that read it.
    #[serde(default)]
    pub kept: BTreeMap<String, Option<u64>>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NameMeta {
    pub from: String,
    pub kind: String,
}

impl NameMeta {
    /// Whether it is a secret, and not a plain value from the policy: only `agents.deny` counts
    /// for those, the other rules for agents don't.
    pub fn is_secret(&self) -> bool {
        self.kind != "value"
    }
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    s.len()
        .is_multiple_of(2)
        .then(|| (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect())
}

/// Which keystore holds the store key: "keychain" (macOS), "secret-service" (Linux) or "file".
pub fn keystore() -> &'static str {
    if std::env::var("GITTEM_SECRETS_KEYSTORE").is_ok_and(|v| v == "file") {
        return "file";
    }
    #[cfg(target_os = "macos")]
    return "keychain";
    #[cfg(target_os = "linux")]
    return super::keyring::chosen(&key_path());
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    "file"
}

fn key_path() -> PathBuf {
    crate::sysdetect::gittem_dir().join("secrets").join("store.key")
}

pub(super) fn parse_key(hex: &str) -> Option<[u8; 32]> {
    unhex(hex).and_then(|v| v.try_into().ok())
}

/// The key in the file, if there is one.
pub(super) fn key_file(path: &Path) -> Result<Option<[u8; 32]>> {
    match std::fs::read_to_string(path) {
        Ok(h) => parse_key(&h).map(Some).ok_or_else(|| anyhow!("{} is malformed", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(anyhow!("can't read {}: {e}", path.display())),
    }
}

/// A new key, in a file only the user may read.
pub(super) fn new_key(path: &Path) -> Result<[u8; 32]> {
    let mut k = [0u8; 32];
    getrandom::fill(&mut k).map_err(|e| anyhow!("{e}"))?;
    crate::files::write_private(path, hex(&k).as_bytes())?;
    Ok(k)
}

fn store_key() -> Result<[u8; 32]> {
    #[cfg(target_os = "macos")]
    if keystore() == "keychain" {
        // The login keychain, where keyring 3 kept it too: the same item is found after an upgrade.
        let store: std::sync::Arc<keyring_core::CredentialStore> = apple_native_keyring_store::keychain::Store::new()?;
        let entry = keyring_core::Entry::new_in_store(&store, "gittem-secrets", "store-key")?;
        match entry.get_password() {
            Ok(h) => {
                return parse_key(&h).ok_or_else(|| anyhow!("the keychain's gittem key is malformed"));
            }
            Err(keyring_core::Error::NoEntry) => {
                let mut k = [0u8; 32];
                getrandom::fill(&mut k).map_err(|e| anyhow!("{e}"))?;
                entry.set_password(&hex(&k))?;
                return Ok(k);
            }
            Err(e) => return Err(anyhow!("reading gittem's key from the keychain: {e}")),
        }
    }
    let path = key_path();
    #[cfg(target_os = "linux")]
    if std::env::var("GITTEM_SECRETS_KEYSTORE").map_or(true, |v| v != "file") {
        return super::keyring::key(&path, super::keyring::desktop::running);
    }
    key_file(&path)?.map_or_else(|| new_key(&path), Ok)
}

pub fn read_meta(root: &Path, stage: &str) -> Option<Meta> {
    serde_json::from_slice(&std::fs::read(dir(root).join(format!("{stage}.json"))).ok()?).ok()
}

pub fn read_items(root: &Path, stage: &str) -> Result<BTreeMap<String, Item>> {
    let path = dir(root).join(format!("{stage}.enc"));
    let Ok(blob) = std::fs::read(&path) else { return Ok(BTreeMap::new()) };
    if blob.len() < 24 {
        bail!("{} is damaged; run gm secrets sync", path.display());
    }
    let plain = open(&store_key()?, stage, &blob)
        .ok_or_else(|| anyhow!("can't decrypt the {stage} secrets (key changed?); run gm secrets sync"))?;
    Ok(serde_json::from_slice(&plain)?)
}

pub(super) fn seal(key: &[u8; 32], aad: &str, plain: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut nonce).map_err(|e| anyhow!("{e}"))?;
    let ct = XChaCha20Poly1305::new(key.into())
        .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: aad.as_bytes() })
        .map_err(|_| anyhow!("encrypting failed"))?;
    let mut blob = nonce.to_vec();
    blob.extend(ct);
    Ok(blob)
}

pub(super) fn open(key: &[u8; 32], aad: &str, blob: &[u8]) -> Option<Vec<u8>> {
    let (nonce, msg) = blob.split_first_chunk::<24>()?;
    XChaCha20Poly1305::new(key.into()).decrypt(&XNonce::from(*nonce), Payload { msg, aad: aad.as_bytes() }).ok()
}

pub(super) fn write_items(root: &Path, stage: &str, items: &BTreeMap<String, Item>, mut meta: Meta) -> Result<()> {
    let d = dir(root);
    std::fs::create_dir_all(&d)?;
    #[cfg(unix)]
    if let Err(e) = std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700)) {
        // The files in it are owner-only and encrypted either way.
        tracing::warn!("couldn't make {} private to you: {e}", d.display());
    }
    let blob = seal(&store_key()?, stage, &serde_json::to_vec(items)?)?;
    crate::files::write_private(&d.join(format!("{stage}.enc")), &blob)?;
    meta.names =
        items.iter().map(|(k, i)| (k.clone(), NameMeta { from: i.from.clone(), kind: i.kind.clone() })).collect();
    crate::files::write_private(&d.join(format!("{stage}.json")), &serde_json::to_vec_pretty(&meta)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store written by an earlier gm must still open after a dependency upgrade: this blob was
    /// sealed by chacha20poly1305 0.10 (XChaCha20-Poly1305, nonce first).
    #[test]
    fn stores_sealed_by_earlier_versions_still_open() {
        let blob = unhex("000102030405060708090a0b0c0d0e0f1011121314151617d335ead5b34310e07ce5bb65888ddb813efb4b7277855205d160baa0e8492bd32e8905094caa5e99cc19").unwrap();
        assert_eq!(open(&[7; 32], "dev", &blob).as_deref(), Some(&b"{\"API_KEY\":\"not-a-secret\"}"[..]));
        assert_eq!(open(&[7; 32], "prod", &blob), None, "the stage is authenticated");
        assert_eq!(open(&[7; 32], "dev", &blob[..20]), None);
        let sealed = seal(&[9; 32], "dev", b"x").unwrap();
        assert_eq!(open(&[9; 32], "dev", &sealed).as_deref(), Some(&b"x"[..]));
    }
}
