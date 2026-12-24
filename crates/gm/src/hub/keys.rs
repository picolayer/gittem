//! Keys that let an agent elsewhere read code from this hub over MCP (`/mcp`). Each is for one
//! machine, opens the projects it was made for, and can be taken back on its own. The hub's
//! token, which can do everything, never leaves the machine for this.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::projects::Project;
use crate::sysdetect::now_ms;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Key {
    pub id: String,
    /// The machine or container it was made for.
    pub name: String,
    /// blake3 of the key: the key itself is shown once and kept nowhere.
    hash: String,
    /// None: every project, also those added later.
    projects: Option<Vec<Opens>>,
    pub created_at: u64,
}

/// A project by id and folder: the id alone could be another project's one day.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Opens {
    id: String,
    path: PathBuf,
}

impl Key {
    pub fn opens(&self, p: &Project) -> bool {
        self.projects.as_ref().is_none_or(|l| l.iter().any(|o| o.id == p.id && o.path == p.path))
    }
}

pub struct Keys {
    file: Option<PathBuf>,
    /// Held while the file is changed.
    change: Mutex<()>,
    /// When each key was last used (ms), since the hub started.
    used: Mutex<HashMap<String, u64>>,
    /// Where the hub's own API answers, and where agents reach `/mcp` when that is elsewhere.
    pub api: OnceLock<std::net::SocketAddr>,
    pub listen: OnceLock<std::net::SocketAddr>,
    /// For the calls the hub makes to its own API to answer a tool.
    pub http: reqwest::Client,
}

fn hash(key: &str) -> String {
    blake3::hash(key.as_bytes()).to_hex().to_string()
}

impl Keys {
    pub fn open(file: Option<PathBuf>) -> Keys {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert("x-gittem-agent", reqwest::header::HeaderValue::from_static("agent"));
        Keys {
            file,
            change: Mutex::new(()),
            used: Mutex::default(),
            api: OnceLock::new(),
            listen: OnceLock::new(),
            // Straight to this machine, whatever proxy the environment names.
            http: reqwest::Client::builder().default_headers(h).no_proxy().build().unwrap_or_default(),
        }
    }

    /// The keys there are. A file that can't be read opens nothing.
    fn read(&self) -> Result<Vec<Key>, String> {
        let Some(file) = &self.file else { return Ok(Vec::new()) };
        match std::fs::read(file) {
            Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("{}: {e}", file.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(format!("{}: {e}", file.display())),
        }
    }

    fn write(file: &Path, keys: &[Key]) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(keys).map_err(|e| e.to_string())?;
        crate::files::write_private(file, &text).map_err(|e| format!("{}: {e}", file.display()))
    }

    /// The key that was sent, when it is one. Read from the file each time, so one taken back
    /// stops at once.
    pub fn find(&self, key: &str) -> Option<Key> {
        let keys = self.read().unwrap_or_else(|e| {
            tracing::warn!("no MCP key is accepted: {e}");
            Vec::new()
        });
        let h = hash(key);
        let k = keys.into_iter().find(|k| k.hash == h)?;
        self.used.lock().unwrap().insert(k.id.clone(), now_ms());
        Some(k)
    }

    /// Make a key for these projects (None: all). The second value is the key itself.
    pub fn add(&self, name: &str, projects: Option<&[&Project]>) -> Result<(Key, String), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
            return Err("give the key a name of up to 60 characters: the machine it is for".into());
        }
        let file = self.file.as_ref().ok_or("this hub keeps no files")?;
        let _one = self.change.lock().unwrap();
        let mut keys = self.read()?;
        if keys.iter().any(|k| k.name == name) {
            return Err(format!("there is a key named `{name}` already: revoke it first, or pick another name"));
        }
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).map_err(|e| e.to_string())?;
        let secret = format!("gmk_{}", raw.iter().map(|b| format!("{b:02x}")).collect::<String>());
        let hash = hash(&secret);
        let opens = |p: &&Project| Opens { id: p.id.clone(), path: p.path.clone() };
        let key = Key {
            id: hash[..10].to_string(),
            name: name.to_string(),
            hash,
            projects: projects.map(|l| l.iter().map(opens).collect()),
            created_at: now_ms(),
        };
        keys.push(key.clone());
        Self::write(file, &keys)?;
        Ok((key, secret))
    }

    /// Take a key back, by id or name. Whether there was one.
    pub fn revoke(&self, which: &str) -> Result<bool, String> {
        let Some(file) = &self.file else { return Ok(false) };
        let _one = self.change.lock().unwrap();
        let mut keys = self.read()?;
        let before = keys.len();
        keys.retain(|k| k.id != which && k.name != which);
        if keys.len() == before {
            return Ok(false);
        }
        Self::write(file, &keys)?;
        Ok(true)
    }

    /// The keys as people see them: never their hashes.
    pub fn view(&self) -> Result<Vec<Value>, String> {
        let used = self.used.lock().unwrap().clone();
        let row = |k: Key| {
            let projects = k.projects.map(|l| l.into_iter().map(|o| o.id).collect::<Vec<_>>());
            json!({ "id": k.id, "name": k.name, "projects": projects, "created_at": k.created_at, "used_at": used.get(&k.id) })
        };
        Ok(self.read()?.into_iter().map(row).collect())
    }

    /// Where the hub reaches its own API.
    pub fn own_address(&self) -> String {
        let mut a = self.api.get().copied().unwrap_or_else(|| ([127, 0, 0, 1], 7420).into());
        if a.ip().is_unspecified() {
            a.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
        }
        format!("http://{a}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_kept_as_a_hash_and_stops_when_revoked() {
        let dir = std::env::temp_dir().join(format!("gm-keys-{}", uuid::Uuid::new_v4().simple()));
        let keys = Keys::open(Some(dir.join("keys.json")));
        let (k, secret) = keys.add("build box", None).unwrap();
        assert!(!std::fs::read_to_string(dir.join("keys.json")).unwrap().contains(&secret));
        assert!(!json!(keys.view().unwrap()).to_string().contains(&k.hash));
        assert!(keys.add("build box", None).unwrap_err().contains("already"));
        assert_eq!(keys.find(&secret).map(|k| k.name).as_deref(), Some("build box"));
        for wrong in ["", "gmk_", &secret[..60], &k.hash] {
            assert!(keys.find(wrong).is_none(), "{wrong}");
        }
        assert_eq!(keys.revoke("nobody"), Ok(false));
        assert_eq!(keys.revoke("build box"), Ok(true));
        assert!(keys.find(&secret).is_none());
        // A damaged file opens nothing, and isn't written over.
        std::fs::write(dir.join("keys.json"), "{").unwrap();
        assert!(keys.find(&secret).is_none() && keys.add("x", None).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
