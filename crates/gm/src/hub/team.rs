//! Teams: several people's hubs that see each other, and whose agents talk.
//!
//! Each hub has an ed25519 identity (`~/.gittem/hub-identity.json`). Two hubs pair once with an
//! invite code; after that every request between them is signed and checked against the pinned
//! key, so there are no shared secrets to leak or rotate. A new member is introduced to the
//! rest of the team by the hub that invited them (a signed introduction).
//!
//! What is shared lives in one append-only log per author: messages, board tasks, claims and
//! path leases. Each event is signed by its author; hubs pull each other's logs (and nudge
//! each other after writing, so delivery takes well under a second) and fold them into a board,
//! inboxes and leases. Claims race deterministically: the earliest (lamport, author) wins on
//! every hub. Presence (who is working on what, which agents, which paths) is served live.
//!
//! Peers only ever reach the narrow `/team/*` routes, on their own listener (`--team-listen`);
//! the hub's API stays on localhost. Nothing a peer sends can run a job or approve anything:
//! messages reach agents marked as coming from another person.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::state::{Hub, SharedHub};
use crate::sysdetect::gittem_dir;
use crate::sysdetect::now_ms;

const MAX_CLOCK_SKEW_MS: u64 = 5 * 60 * 1000;
const PULL_EVERY_MS: u64 = 3000;

// ---------- identity ----------

#[derive(Serialize, Deserialize)]
struct IdentityFile {
    secret: String,
    user: String,
    /// Where teammates reach this hub's team listener, e.g. http://100.64.1.2:7421.
    #[serde(default)]
    url: Option<String>,
}

pub struct Identity {
    key: SigningKey,
    /// Hex of the public key.
    pub id: String,
    pub user: String,
}

impl Identity {
    #[cfg(test)]
    pub fn for_test(seed: u8) -> Identity {
        let key = SigningKey::from_bytes(&[seed; 32]);
        Identity { id: hex(key.verifying_key().as_bytes()), key, user: "test".into() }
    }
    pub fn short(&self) -> &str {
        &self.id[..8]
    }
    pub fn sign(&self, msg: &[u8]) -> String {
        hex(&self.key.sign(msg).to_bytes())
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

pub fn verify(id: &str, msg: &[u8], sig: &str) -> bool {
    let (Some(k), Some(s)) = (unhex(id), unhex(sig)) else { return false };
    let (Ok(k), Ok(s)) = (<[u8; 32]>::try_from(k.as_slice()), <[u8; 64]>::try_from(s.as_slice())) else { return false };
    let Ok(vk) = VerifyingKey::from_bytes(&k) else { return false };
    vk.verify(msg, &Signature::from_bytes(&s)).is_ok()
}

fn git_user() -> Option<String> {
    let o =
        std::process::Command::new(crate::sysdetect::git()).args(["config", "--global", "user.name"]).output().ok()?;
    let s = String::from_utf8(o.stdout).ok()?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn identity_file() -> PathBuf {
    gittem_dir().join("hub-identity.json")
}

/// This hub's public key (hex) and user, when it has one. Never creates one.
pub fn my_id() -> Option<(String, String)> {
    let f: IdentityFile = serde_json::from_slice(&std::fs::read(identity_file()).ok()?).ok()?;
    let seed = <[u8; 32]>::try_from(unhex(&f.secret)?.as_slice()).ok()?;
    Some((hex(SigningKey::from_bytes(&seed).verifying_key().as_bytes()), f.user))
}

fn load_identity() -> (Identity, Option<String>) {
    let path = identity_file();
    if let Some(f) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<IdentityFile>(&b).ok()) {
        if let Some(Ok(seed)) = unhex(&f.secret).map(|v| <[u8; 32]>::try_from(v.as_slice())) {
            let key = SigningKey::from_bytes(&seed);
            let id = hex(key.verifying_key().as_bytes());
            return (Identity { key, id, user: f.user }, f.url);
        }
    }
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).expect("system randomness");
    let key = SigningKey::from_bytes(&seed);
    let user = std::env::var("GITTEM_USER")
        .ok()
        .filter(|u| !u.is_empty())
        .or_else(git_user)
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_else(|| "me".into());
    let f = IdentityFile { secret: hex(&seed), user: user.clone(), url: None };
    write_private(&path, &serde_json::to_vec_pretty(&f).unwrap_or_default());
    let id = hex(key.verifying_key().as_bytes());
    (Identity { key, id, user }, None)
}

fn write_private(path: &std::path::Path, bytes: &[u8]) {
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = crate::parse_cache::write_atomic(path, bytes);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
}

// ---------- peers, events ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Peer {
    pub id: String,
    pub user: String,
    pub hub_name: String,
    pub url: String,
    pub added_at: u64,
    /// Use build outputs (action cache entries) this teammate signed. Content-addressed blobs
    /// and parse packs are checked by hash and need no trust.
    #[serde(default)]
    pub trust_builds: bool,
    #[serde(default)]
    pub introduced_by: Option<String>,
    #[serde(default)]
    pub last_seen: Option<u64>,
    #[serde(default)]
    pub last_error: Option<String>,
}

/// Who wrote an event: a person's hub, and which of their agents (and on which branch).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Actor {
    pub user: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TeamEvent {
    /// `<author 8>-<seq>`.
    pub id: String,
    pub author: String,
    pub seq: u64,
    pub lamport: u64,
    pub at: u64,
    /// msg | task | claim | update | lease | release
    pub kind: String,
    /// The repository (normalized origin, e.g. github.com/org/repo), so teammates' clones match.
    #[serde(default)]
    pub repo: Option<String>,
    pub from: Actor,
    /// msg: `all`, `user:<name>`, `branch:<name>`; others: none.
    #[serde(default)]
    pub to: Option<String>,
    /// msg: the first message of the thread; claim/update/release: the task or lease.
    #[serde(default)]
    pub re: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub text: String,
    /// update: open | doing | blocked | done
    #[serde(default)]
    pub status: Option<String>,
    /// lease: paths or globs; task: paths it will touch.
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub sig: String,
}

impl TeamEvent {
    fn signing_bytes(&self) -> Vec<u8> {
        let mut e = self.clone();
        e.sig = String::new();
        serde_json::to_vec(&e).unwrap_or_default()
    }
    fn verified(&self) -> bool {
        verify(&self.author, &self.signing_bytes(), &self.sig)
    }
}

/// What a person's hub says it is working on, served live.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Presence {
    pub id: String,
    pub user: String,
    pub hub_name: String,
    pub at: u64,
    pub work: Vec<WorkItem>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkItem {
    pub repo: String,
    pub project: String,
    pub branch: Option<String>,
    pub pr: Option<u64>,
    pub agent: Option<String>,
    pub active: bool,
    pub ahead: u32,
    pub changed: usize,
    /// Changed paths (relative to the repo root), when sharing paths is on. Never contents.
    pub paths: Vec<String>,
    pub last_activity: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Invite {
    code: String,
    expires_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Settings {
    /// Share changed paths of in-flight work (not contents). Branch names, PRs and agents are
    /// always shared with teammates; paths are what makes cross-person conflict warnings work.
    #[serde(default = "yes")]
    pub share_paths: bool,
    /// Repos (normalized origins) not shared at all.
    #[serde(default)]
    pub private_repos: Vec<String>,
}

fn yes() -> bool {
    true
}

pub struct Team {
    pub me: Identity,
    /// Advertised team URL (from `--team-url`, `--team-listen` or the identity file).
    pub url: RwLock<Option<String>>,
    pub peers: Mutex<Vec<Peer>>,
    /// Every author's log, by author id, in seq order.
    logs: Mutex<HashMap<String, Vec<TeamEvent>>>,
    lamport: AtomicU64,
    presence: Mutex<HashMap<String, Presence>>,
    invites: Mutex<Vec<Invite>>,
    pub settings: Mutex<Settings>,
    /// Bumped on every change, for SSE and long-polls.
    pub version: AtomicU64,
    pub notify: tokio::sync::Notify,
    /// Peers to pull from now (nudged), by id.
    pull_now: tokio::sync::Notify,
    /// Per reader (`me` or a branch): the newest local event index it has acknowledged.
    read: Mutex<HashMap<String, u64>>,
    /// project id → repo id, computed once per project.
    repos: Mutex<HashMap<String, String>>,
    dir: PathBuf,
    pub http: reqwest::Client,
}

fn team_dir() -> PathBuf {
    gittem_dir().join("team")
}

impl Team {
    pub fn load() -> Team {
        let (me, url) = load_identity();
        let dir = team_dir();
        let peers: Vec<Peer> = std::fs::read(dir.join("peers.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let settings: Settings = std::fs::read(dir.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Settings { share_paths: true, private_repos: vec![] });
        let read: HashMap<String, u64> =
            std::fs::read(dir.join("read.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut logs: HashMap<String, Vec<TeamEvent>> = HashMap::new();
        let mut lamport = 0;
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for f in rd.flatten() {
                let name = f.file_name().to_string_lossy().to_string();
                if !(name.starts_with("log-") && name.ends_with(".jsonl")) {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(f.path()) else { continue };
                for line in text.lines() {
                    if let Ok(e) = serde_json::from_str::<TeamEvent>(line) {
                        lamport = lamport.max(e.lamport);
                        logs.entry(e.author.clone()).or_default().push(e);
                    }
                }
            }
        }
        for v in logs.values_mut() {
            v.sort_by_key(|e| e.seq);
            v.dedup_by_key(|e| e.seq);
        }
        Team {
            me,
            url: RwLock::new(url),
            peers: Mutex::new(peers),
            logs: Mutex::new(logs),
            lamport: AtomicU64::new(lamport),
            presence: Default::default(),
            invites: Default::default(),
            settings: Mutex::new(settings),
            version: AtomicU64::new(1),
            notify: Default::default(),
            pull_now: Default::default(),
            read: Mutex::new(read),
            repos: Default::default(),
            dir,
            http: reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().unwrap_or_default(),
        }
    }

    fn save_peers(&self) {
        let p = self.peers.lock().unwrap().clone();
        write_private(&self.dir.join("peers.json"), &serde_json::to_vec_pretty(&p).unwrap_or_default());
    }

    pub fn save_settings(&self) {
        let s = self.settings.lock().unwrap().clone();
        write_private(&self.dir.join("settings.json"), &serde_json::to_vec_pretty(&s).unwrap_or_default());
    }

    fn bump(&self) {
        self.version.fetch_add(1, Ordering::Relaxed);
        self.notify.notify_waiters();
    }

    pub fn is_peer(&self, id: &str) -> bool {
        self.peers.lock().unwrap().iter().any(|p| p.id == id)
    }

    pub fn peer(&self, id: &str) -> Option<Peer> {
        self.peers.lock().unwrap().iter().find(|p| p.id == id).cloned()
    }

    fn add_peer(&self, p: Peer) {
        if p.id == self.me.id {
            return;
        }
        {
            let mut ps = self.peers.lock().unwrap();
            match ps.iter_mut().find(|x| x.id == p.id) {
                Some(x) => {
                    x.user = p.user;
                    x.hub_name = p.hub_name;
                    if !p.url.is_empty() {
                        x.url = p.url;
                    }
                }
                None => ps.push(p),
            }
        }
        self.save_peers();
        self.bump();
        self.pull_now.notify_waiters();
    }

    pub fn remove_peer(&self, id: &str) -> bool {
        let removed = {
            let mut ps = self.peers.lock().unwrap();
            let n = ps.len();
            ps.retain(|p| p.id != id);
            ps.len() != n
        };
        if removed {
            self.presence.lock().unwrap().remove(id);
            self.save_peers();
            self.bump();
        }
        removed
    }

    pub fn set_trust(&self, id: &str, trust_builds: bool) -> bool {
        let ok = {
            let mut ps = self.peers.lock().unwrap();
            ps.iter_mut().find(|p| p.id == id).map(|p| p.trust_builds = trust_builds).is_some()
        };
        if ok {
            self.save_peers();
            self.bump();
        }
        ok
    }

    pub fn trusted_builders(&self) -> HashSet<String> {
        let mut s: HashSet<String> =
            self.peers.lock().unwrap().iter().filter(|p| p.trust_builds).map(|p| p.id.clone()).collect();
        s.insert(self.me.id.clone());
        s
    }

    /// The repo id of a hub project (normalized origin); None for projects without an origin,
    /// which are never shared.
    pub fn repo_of(&self, project: &super::projects::Project) -> Option<String> {
        let mut m = self.repos.lock().unwrap();
        let r = m.entry(project.id.clone()).or_insert_with(|| crate::parse_cache::repo_id(&project.path)).clone();
        (!r.starts_with('/')).then_some(r)
    }

    // ----- the log -----

    fn append_local(&self, mut e: TeamEvent) -> TeamEvent {
        let mut logs = self.logs.lock().unwrap();
        let mine = logs.entry(self.me.id.clone()).or_default();
        e.author = self.me.id.clone();
        e.seq = mine.last().map(|x| x.seq).unwrap_or(0) + 1;
        e.id = format!("{}-{}", self.me.short(), e.seq);
        e.lamport = self.lamport.fetch_add(1, Ordering::Relaxed) + 1;
        e.at = now_ms();
        e.sig = String::new();
        e.sig = self.me.sign(&e.signing_bytes());
        mine.push(e.clone());
        self.persist(&e);
        e
    }

    fn persist(&self, e: &TeamEvent) {
        use std::io::Write;
        let _ = std::fs::create_dir_all(&self.dir);
        let path = self.dir.join(format!("log-{}.jsonl", &e.author[..16]));
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{}", serde_json::to_string(e).unwrap_or_default());
        }
    }

    /// Events a peer sent: only that author's own, verified, in order, without gaps.
    fn ingest(&self, author: &str, events: Vec<TeamEvent>) -> Vec<TeamEvent> {
        let mut added = Vec::new();
        let mut logs = self.logs.lock().unwrap();
        let log = logs.entry(author.to_string()).or_default();
        let mut head = log.last().map(|x| x.seq).unwrap_or(0);
        for e in events {
            if e.author != author || e.seq != head + 1 || !e.verified() {
                if e.seq > head {
                    tracing::warn!("team: dropped event {} from {}: bad order or signature", e.id, &author[..8]);
                }
                continue;
            }
            head = e.seq;
            self.lamport.fetch_max(e.lamport, Ordering::Relaxed);
            self.persist(&e);
            log.push(e.clone());
            added.push(e);
        }
        added
    }

    pub fn head(&self, author: &str) -> u64 {
        self.logs.lock().unwrap().get(author).and_then(|l| l.last()).map(|e| e.seq).unwrap_or(0)
    }

    fn own_since(&self, since: u64, limit: usize) -> Vec<TeamEvent> {
        self.logs
            .lock()
            .unwrap()
            .get(&self.me.id)
            .map(|l| l.iter().filter(|e| e.seq > since).take(limit).cloned().collect())
            .unwrap_or_default()
    }

    /// All events, ordered the same way on every hub.
    pub fn all_events(&self) -> Vec<TeamEvent> {
        let mut v: Vec<TeamEvent> = self.logs.lock().unwrap().values().flatten().cloned().collect();
        v.sort_by(|a, b| (a.lamport, &a.author, a.seq).cmp(&(b.lamport, &b.author, b.seq)));
        v
    }

    fn user_of(&self, author: &str) -> String {
        if author == self.me.id {
            return self.me.user.clone();
        }
        self.peer(author).map(|p| p.user).unwrap_or_else(|| author[..8].to_string())
    }
}

// ---------- folding: board, inbox, leases ----------

#[derive(Debug, Clone, Serialize)]
pub struct Task {
    pub id: String,
    pub repo: Option<String>,
    pub title: String,
    pub text: String,
    pub paths: Vec<String>,
    pub by: Actor,
    pub by_hub: String,
    pub at: u64,
    pub status: String,
    /// Who holds it: the winning claim.
    pub claimed_by: Option<Actor>,
    pub claimed_hub: Option<String>,
    pub claimed_at: Option<u64>,
    /// Claims that lost the race (they arrived after the winner on every hub).
    pub lost_claims: Vec<Actor>,
    pub updated_at: u64,
    pub notes: Vec<Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Lease {
    pub id: String,
    pub repo: Option<String>,
    pub paths: Vec<String>,
    pub by: Actor,
    pub hub: String,
    pub mine: bool,
    pub text: String,
    pub at: u64,
    pub expires_at: u64,
}

pub fn board(events: &[TeamEvent]) -> Vec<Task> {
    let mut tasks: Vec<Task> = Vec::new();
    let mut ix: HashMap<String, usize> = HashMap::new();
    for e in events {
        match e.kind.as_str() {
            "task" => {
                ix.insert(e.id.clone(), tasks.len());
                tasks.push(Task {
                    id: e.id.clone(),
                    repo: e.repo.clone(),
                    title: e.title.clone().unwrap_or_else(|| e.text.lines().next().unwrap_or("").to_string()),
                    text: e.text.clone(),
                    paths: e.paths.clone(),
                    by: e.from.clone(),
                    by_hub: e.author.clone(),
                    at: e.at,
                    status: "open".into(),
                    claimed_by: None,
                    claimed_hub: None,
                    claimed_at: None,
                    lost_claims: vec![],
                    updated_at: e.at,
                    notes: vec![],
                });
            }
            "claim" => {
                let Some(t) = e.re.as_ref().and_then(|r| ix.get(r)).map(|&i| &mut tasks[i]) else { continue };
                if t.claimed_by.is_none() && t.status != "done" {
                    t.claimed_by = Some(e.from.clone());
                    t.claimed_hub = Some(e.author.clone());
                    t.claimed_at = Some(e.at);
                    t.status = "doing".into();
                } else if t.claimed_by.as_ref() != Some(&e.from) {
                    t.lost_claims.push(e.from.clone());
                }
                t.updated_at = e.at;
            }
            "update" => {
                let Some(t) = e.re.as_ref().and_then(|r| ix.get(r)).map(|&i| &mut tasks[i]) else { continue };
                // The holder or the creator may move a task; anyone may comment.
                let allowed = t.claimed_hub.as_deref() == Some(e.author.as_str()) || t.by_hub == e.author;
                if let Some(s) = e.status.as_deref().filter(|_| allowed) {
                    t.status = s.to_string();
                    if s == "open" {
                        t.claimed_by = None;
                        t.claimed_hub = None;
                        t.claimed_at = None;
                    }
                }
                if !e.text.is_empty() {
                    t.notes.push(json!({ "by": e.from, "at": e.at, "text": e.text, "status": e.status }));
                }
                t.updated_at = e.at;
            }
            _ => {}
        }
    }
    tasks
}

pub fn leases(events: &[TeamEvent], me: &str, now: u64) -> Vec<Lease> {
    let released: HashSet<&str> =
        events.iter().filter(|e| e.kind == "release").filter_map(|e| e.re.as_deref()).collect();
    events
        .iter()
        .filter(|e| e.kind == "lease" && !released.contains(e.id.as_str()) && e.expires_at.unwrap_or(0) > now)
        .map(|e| Lease {
            id: e.id.clone(),
            repo: e.repo.clone(),
            paths: e.paths.clone(),
            by: e.from.clone(),
            hub: e.author.clone(),
            mine: e.author == me,
            text: e.text.clone(),
            at: e.at,
            expires_at: e.expires_at.unwrap_or(0),
        })
        .collect()
}

/// Does `path` fall under `pat` (a path, a folder, or a glob)?
pub fn path_matches(pat: &str, path: &str) -> bool {
    let pat = pat.trim_start_matches("./").trim_end_matches('/');
    if pat.contains(['*', '?', '[']) {
        return globset::Glob::new(pat).map(|g| g.compile_matcher().is_match(path)).unwrap_or(false);
    }
    path == pat || path.starts_with(&format!("{pat}/"))
}

/// Is a message for this reader? `branches` are the reader's own branches (empty: the person).
fn addressed(e: &TeamEvent, me: &Identity, branches: &[String]) -> bool {
    if e.author == me.id && e.kind == "msg" {
        return false;
    }
    match e.to.as_deref() {
        None | Some("all") => true,
        Some(t) => {
            if let Some(u) = t.strip_prefix("user:") {
                return u.eq_ignore_ascii_case(&me.user) || u == me.short();
            }
            if let Some(b) = t.strip_prefix("branch:") {
                return branches.is_empty() || branches.iter().any(|x| x == b);
            }
            false
        }
    }
}

// ---------- local actions ----------

#[derive(Debug, Clone, Deserialize, Default)]
pub struct Post {
    pub kind: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub to: Option<String>,
    #[serde(default)]
    pub re: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    /// lease: minutes (default 60, max 24 h).
    #[serde(default)]
    pub minutes: Option<u64>,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub branch: Option<String>,
}

pub fn post(hub: &SharedHub, p: Post) -> Result<TeamEvent, String> {
    let t = &hub.team;
    if !matches!(p.kind.as_str(), "msg" | "task" | "claim" | "update" | "lease" | "release") {
        return Err("kind must be msg, task, claim, update, lease or release".into());
    }
    if matches!(p.kind.as_str(), "msg" | "task")
        && p.text.trim().is_empty()
        && p.title.as_deref().unwrap_or("").trim().is_empty()
    {
        return Err("text is required".into());
    }
    if matches!(p.kind.as_str(), "claim" | "update" | "release") && p.re.is_none() {
        return Err("re (the task or lease id) is required".into());
    }
    if p.kind == "lease" && p.paths.is_empty() {
        return Err("paths are required for a lease".into());
    }
    if p.text.len() > 8000 {
        return Err("text is too long (8000 bytes max)".into());
    }
    if let Some(s) = &p.status {
        if !matches!(s.as_str(), "open" | "doing" | "blocked" | "done") {
            return Err("status must be open, doing, blocked or done".into());
        }
    }
    let project = hub.project(p.project.as_deref()).ok();
    let repo = project.as_ref().and_then(|pr| t.repo_of(pr));
    let e = TeamEvent {
        id: String::new(),
        author: String::new(),
        seq: 0,
        lamport: 0,
        at: 0,
        kind: p.kind.clone(),
        repo,
        from: Actor { user: t.me.user.clone(), agent: p.agent, branch: p.branch },
        to: if p.kind == "msg" { Some(p.to.unwrap_or_else(|| "all".into())) } else { None },
        re: p.re,
        title: p.title,
        text: p.text,
        status: p.status,
        paths: p.paths,
        expires_at: (p.kind == "lease").then(|| now_ms() + p.minutes.unwrap_or(60).clamp(1, 24 * 60) * 60_000),
        sig: String::new(),
    };
    let e = t.append_local(e);
    t.bump();
    hub.emit("team", &json!({ "event": e.id }));
    // Tell teammates to pull now.
    let peers = t.peers.lock().unwrap().clone();
    for peer in peers {
        let hub = hub.clone();
        tokio::spawn(async move {
            let _ = signed(&hub.team, reqwest::Method::POST, &peer.url, "/team/nudge", None).await;
        });
    }
    Ok(e)
}

// ---------- signed peer requests ----------

fn request_bytes(method: &str, path: &str, ts: u64, body: &[u8]) -> Vec<u8> {
    format!("{method}\n{path}\n{ts}\n{}", blake3::hash(body).to_hex()).into_bytes()
}

/// A request to a teammate's hub, signed with this hub's key.
pub async fn signed(
    t: &Team,
    method: reqwest::Method,
    base: &str,
    path: &str,
    body: Option<Vec<u8>>,
) -> anyhow::Result<reqwest::Response> {
    let ts = now_ms();
    let b = body.unwrap_or_default();
    let sig = t.me.sign(&request_bytes(method.as_str(), path, ts, &b));
    let url = format!("{}{}", base.trim_end_matches('/'), path);
    let mut rq = t
        .http
        .request(method, url)
        .header("x-gittem-id", &t.me.id)
        .header("x-gittem-ts", ts.to_string())
        .header("x-gittem-sig", sig);
    if !b.is_empty() {
        rq = rq.header("content-type", "application/json").body(b);
    }
    let r = rq.send().await?;
    anyhow::ensure!(
        r.status().is_success(),
        "{} {}",
        r.status(),
        r.text().await.unwrap_or_default().chars().take(200).collect::<String>()
    );
    Ok(r)
}

/// Checks a teammate's signed request; returns their id.
pub fn check_signed(
    t: &Team,
    method: &str,
    path_and_query: &str,
    headers: &axum::http::HeaderMap,
    body: &[u8],
    must_be_peer: bool,
) -> Result<String, String> {
    let h = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let (id, ts, sig) = (h("x-gittem-id"), h("x-gittem-ts"), h("x-gittem-sig"));
    let ts: u64 = ts.parse().map_err(|_| "missing signature".to_string())?;
    if now_ms().abs_diff(ts) > MAX_CLOCK_SKEW_MS {
        return Err("request too old (check the clocks)".into());
    }
    if !verify(&id, &request_bytes(method, path_and_query, ts, body), &sig) {
        return Err("bad signature".into());
    }
    if must_be_peer && !t.is_peer(&id) {
        return Err("not a teammate of this hub".into());
    }
    Ok(id)
}

// ---------- invites and pairing ----------

/// `gittem-invite:<url>#<code>.<inviter id>`
pub fn create_invite(hub: &Hub) -> Result<Value, String> {
    let t = &hub.team;
    let url = t.url.read().unwrap().clone().ok_or("This hub has no team address. Start it with --team-listen <ip:port> (and --team-url if teammates reach it by another name).")?;
    let mut raw = [0u8; 12];
    getrandom::fill(&mut raw).map_err(|e| e.to_string())?;
    let code = hex(&raw);
    let expires_at = now_ms() + 24 * 3600 * 1000;
    {
        let mut inv = t.invites.lock().unwrap();
        inv.retain(|i| i.expires_at > now_ms());
        inv.push(Invite { code: code.clone(), expires_at });
    }
    Ok(json!({ "invite": format!("gittem-invite:{url}#{code}.{}", t.me.id), "expires_at": expires_at, "url": url }))
}

fn parse_invite(s: &str) -> Option<(String, String, String)> {
    let rest = s.trim().strip_prefix("gittem-invite:")?;
    let (url, tail) = rest.rsplit_once('#')?;
    let (code, id) = tail.split_once('.')?;
    Some((url.to_string(), code.to_string(), id.to_string()))
}

#[derive(Serialize, Deserialize)]
pub struct PairReq {
    pub code: String,
    pub id: String,
    pub user: String,
    pub hub_name: String,
    pub url: String,
}

/// The inviter's answer, signed so the joiner knows it came from the key in the invite.
#[derive(Serialize, Deserialize)]
pub struct PairResp {
    pub id: String,
    pub user: String,
    pub hub_name: String,
    pub url: String,
    /// Inviter's signature over `introduce:<joiner id>`, shown to the rest of the team.
    pub intro: String,
    pub team: Vec<Peer>,
    #[serde(default)]
    pub sig: String,
}

fn pair_resp_bytes(r: &PairResp) -> Vec<u8> {
    let v = json!({ "id": r.id, "user": r.user, "hub_name": r.hub_name, "url": r.url, "intro": r.intro, "team": r.team.iter().map(|p| json!([p.id, p.user, p.hub_name, p.url])).collect::<Vec<_>>() });
    serde_json::to_vec(&v).unwrap_or_default()
}

/// Joiner: redeem an invite with the inviter's hub, then say hello to the rest of the team.
pub async fn join(hub: &SharedHub, invite: &str) -> Result<Value, String> {
    let t = &hub.team;
    let (url, code, inviter) =
        parse_invite(invite).ok_or("That isn't a gittem invite (it starts with gittem-invite:).")?;
    let my_url = t.url.read().unwrap().clone().unwrap_or_default();
    let req = PairReq { code, id: t.me.id.clone(), user: t.me.user.clone(), hub_name: hub.name.clone(), url: my_url };
    let body = serde_json::to_vec(&req).map_err(|e| e.to_string())?;
    let r = signed(t, reqwest::Method::POST, &url, "/team/pair", Some(body))
        .await
        .map_err(|e| format!("Couldn't reach {url}: {e}"))?;
    let resp: PairResp = r.json().await.map_err(|e| e.to_string())?;
    if resp.id != inviter || !verify(&inviter, &pair_resp_bytes(&resp), &resp.sig) {
        return Err("The hub that answered isn't the one that made the invite.".into());
    }
    t.add_peer(Peer {
        id: resp.id.clone(),
        user: resp.user.clone(),
        hub_name: resp.hub_name.clone(),
        url: url.clone(),
        added_at: now_ms(),
        trust_builds: false,
        introduced_by: None,
        last_seen: Some(now_ms()),
        last_error: None,
    });
    let mut introduced = 0;
    for p in resp.team.into_iter().filter(|p| p.id != t.me.id) {
        let hello = json!({ "id": t.me.id, "user": t.me.user, "hub_name": hub.name, "url": t.url.read().unwrap().clone().unwrap_or_default(), "introduced_by": inviter, "intro": resp.intro });
        match signed(
            t,
            reqwest::Method::POST,
            &p.url,
            "/team/hello",
            Some(serde_json::to_vec(&hello).unwrap_or_default()),
        )
        .await
        {
            Ok(_) => introduced += 1,
            Err(e) => tracing::warn!("team: hello to {} failed: {e}", p.user),
        }
        t.add_peer(Peer {
            introduced_by: Some(inviter.clone()),
            added_at: now_ms(),
            trust_builds: false,
            last_seen: None,
            last_error: None,
            ..p
        });
    }
    Ok(json!({ "joined": resp.user, "hub": resp.hub_name, "introduced_to": introduced }))
}

/// Inviter: a joiner redeemed a code.
pub fn accept_pair(hub: &Hub, signer: &str, req: PairReq) -> Result<PairResp, String> {
    let t = &hub.team;
    if signer != req.id {
        return Err("the pairing request is signed by another key".into());
    }
    {
        let mut inv = t.invites.lock().unwrap();
        let now = now_ms();
        let Some(i) = inv.iter().position(|i| i.code == req.code && i.expires_at > now) else {
            return Err("invite not found or expired".into());
        };
        inv.remove(i);
    }
    let team = t.peers.lock().unwrap().clone();
    t.add_peer(Peer {
        id: req.id.clone(),
        user: req.user,
        hub_name: req.hub_name,
        url: req.url,
        added_at: now_ms(),
        trust_builds: false,
        introduced_by: None,
        last_seen: Some(now_ms()),
        last_error: None,
    });
    let mut resp = PairResp {
        id: t.me.id.clone(),
        user: t.me.user.clone(),
        hub_name: hub.name.clone(),
        url: t.url.read().unwrap().clone().unwrap_or_default(),
        intro: t.me.sign(format!("introduce:{}", req.id).as_bytes()),
        team,
        sig: String::new(),
    };
    resp.sig = t.me.sign(&pair_resp_bytes(&resp));
    Ok(resp)
}

/// A teammate's teammate says hello with an introduction from someone we trust.
pub fn accept_hello(hub: &Hub, signer: &str, v: &Value) -> Result<(), String> {
    let t = &hub.team;
    let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
    if s("id") != signer {
        return Err("hello signed by another key".into());
    }
    let by = s("introduced_by");
    if !t.is_peer(&by) || !verify(&by, format!("introduce:{signer}").as_bytes(), &s("intro")) {
        return Err("no valid introduction from a teammate".into());
    }
    t.add_peer(Peer {
        id: signer.to_string(),
        user: s("user"),
        hub_name: s("hub_name"),
        url: s("url"),
        added_at: now_ms(),
        trust_builds: false,
        introduced_by: Some(by),
        last_seen: Some(now_ms()),
        last_error: None,
    });
    Ok(())
}

// ---------- presence and sync ----------

pub fn my_presence(hub: &Hub) -> Presence {
    let t = &hub.team;
    let share_paths = t.settings.lock().unwrap().share_paths;
    let private: HashSet<String> = t.settings.lock().unwrap().private_repos.iter().cloned().collect();
    let mut work = Vec::new();
    for p in hub.projects() {
        let Some(repo) = t.repo_of(&p) else { continue };
        if private.contains(&repo) {
            continue;
        }
        let wts = hub.worktrees.lock().unwrap().get(&p.id).cloned().unwrap_or_default();
        for w in wts {
            // Work in flight: something changed or committed ahead of the base.
            if w.changed == 0 && w.ahead == 0 {
                continue;
            }
            if w.pr.as_ref().is_some_and(|pr| pr.state == "merged" || pr.state == "closed") && w.changed == 0 {
                continue;
            }
            let rel_root = std::path::Path::new(&w.path);
            let _ = rel_root;
            work.push(WorkItem {
                repo: repo.clone(),
                project: p.name.clone(),
                branch: w.branch.clone(),
                pr: w.pr.as_ref().map(|x| x.number),
                agent: w.agent.clone(),
                active: w.active,
                ahead: w.ahead,
                changed: w.changed,
                paths: if share_paths { w.files.iter().map(|f| f.path.clone()).take(200).collect() } else { vec![] },
                last_activity: w.last_activity,
            });
        }
    }
    work.sort_by_key(|w| std::cmp::Reverse(w.last_activity.unwrap_or(0)));
    Presence { id: t.me.id.clone(), user: t.me.user.clone(), hub_name: hub.name.clone(), at: now_ms(), work }
}

/// What a teammate gets when they pull: our presence and our own events after `since`.
pub fn feed(hub: &Hub, since: u64) -> Value {
    let t = &hub.team;
    json!({ "presence": my_presence(hub), "events": t.own_since(since, 500), "head": t.head(&t.me.id) })
}

async fn pull_one(hub: &SharedHub, peer: &Peer) -> anyhow::Result<usize> {
    let t = &hub.team;
    let since = t.head(&peer.id);
    let r = signed(t, reqwest::Method::GET, &peer.url, &format!("/team/feed?since={since}"), None).await?;
    let v: Value = r.json().await?;
    let presence: Presence = serde_json::from_value(v["presence"].clone()).unwrap_or_default();
    anyhow::ensure!(presence.id == peer.id, "the hub at {} answered with another identity", peer.url);
    // Presence counts as a change when their work changed (not just its timestamp).
    let moved = {
        let mut m = t.presence.lock().unwrap();
        let before = m.get(&peer.id).map(|p| serde_json::to_string(&p.work).unwrap_or_default());
        let after = serde_json::to_string(&presence.work).unwrap_or_default();
        m.insert(peer.id.clone(), presence);
        before.as_deref() != Some(after.as_str())
    };
    let events: Vec<TeamEvent> = serde_json::from_value(v["events"].clone()).unwrap_or_default();
    let added = t.ingest(&peer.id, events);
    for e in &added {
        wake(hub, e);
    }
    Ok(added.len() + usize::from(moved))
}

/// New events from a teammate: wake the agents they are for.
fn wake(hub: &SharedHub, e: &TeamEvent) {
    let t = &hub.team;
    // The local project for the event's repo (or the default one).
    let project = hub
        .projects()
        .into_iter()
        .find(|p| e.repo.is_some() && t.repo_of(p) == e.repo)
        .or_else(|| hub.project(None).ok());
    let Some(project) = project else { return };
    let who = t.user_of(&e.author);
    let (kind, title) = match e.kind.as_str() {
        "msg" if addressed(e, &t.me, &[]) => {
            ("message", format!("{who}: {}", e.text.lines().next().unwrap_or("").chars().take(120).collect::<String>()))
        }
        "task" => (
            "board",
            format!("{who} added a task: {}", e.title.clone().unwrap_or_else(|| e.text.chars().take(100).collect())),
        ),
        "claim" | "update" => {
            // Only tasks this hub created or holds.
            let mine = board(&t.all_events()).into_iter().any(|x| {
                Some(&x.id) == e.re.as_ref() && (x.by_hub == t.me.id || x.claimed_hub.as_deref() == Some(&t.me.id))
            });
            if !mine {
                return;
            }
            ("board", format!("{who} {} your task", if e.kind == "claim" { "claimed" } else { "updated" }))
        }
        _ => return,
    };
    let mut ev = super::watches::event(&project.id, kind, title, e.text.chars().take(2000).collect());
    if let Some(b) = e.to.as_deref().and_then(|t| t.strip_prefix("branch:")) {
        ev.branch = Some(b.to_string());
        ev.involves.push(b.to_string());
    }
    ev.url = Some(format!("/team?tab={}&event={}", if kind == "message" { "messages" } else { "board" }, e.id));
    super::watches::fire(hub, ev);
}

pub fn spawn(hub: SharedHub) {
    tokio::spawn(async move {
        loop {
            let peers = hub.team.peers.lock().unwrap().clone();
            let mut changed = false;
            let results = futures_util::future::join_all(peers.iter().map(|p| {
                let hub = hub.clone();
                async move { (p.id.clone(), pull_one(&hub, p).await) }
            }))
            .await;
            {
                let mut ps = hub.team.peers.lock().unwrap();
                for (id, r) in results {
                    let Some(p) = ps.iter_mut().find(|p| p.id == id) else { continue };
                    match r {
                        Ok(n) => {
                            changed |=
                                n > 0 || p.last_error.is_some() || p.last_seen.is_none_or(|s| now_ms() - s > 15_000);
                            p.last_seen = Some(now_ms());
                            p.last_error = None;
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            changed |= p.last_error.as_deref() != Some(msg.as_str());
                            p.last_error = Some(msg);
                        }
                    }
                }
            }
            if changed {
                hub.team.bump();
                hub.emit("team", &json!({}));
            }
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_millis(PULL_EVERY_MS)) => {}
                _ = hub.team.pull_now.notified() => {}
            }
        }
    });
}

pub fn nudge(hub: &Hub) {
    hub.team.pull_now.notify_waiters();
}

// ---------- views for the GUI, the API and agents ----------

pub fn overview(hub: &Hub) -> Value {
    let t = &hub.team;
    let now = now_ms();
    let presence = t.presence.lock().unwrap().clone();
    let peers: Vec<Value> = t
        .peers
        .lock()
        .unwrap()
        .iter()
        .map(|p| {
            let online = p.last_seen.is_some_and(|s| now - s < 15_000) && p.last_error.is_none();
            json!({ "id": p.id, "short": &p.id[..8], "user": p.user, "hub_name": p.hub_name, "url": p.url, "online": online, "last_seen": p.last_seen, "error": p.last_error, "trust_builds": p.trust_builds, "introduced_by": p.introduced_by.as_ref().map(|i| t.user_of(i)), "work": presence.get(&p.id).map(|x| x.work.clone()).unwrap_or_default() })
        })
        .collect();
    let me = my_presence(hub);
    json!({
        "me": { "id": t.me.id, "short": t.me.short(), "user": t.me.user, "hub_name": hub.name, "url": t.url.read().unwrap().clone(), "work": me.work },
        "peers": peers,
        "settings": *t.settings.lock().unwrap(),
        "version": t.version.load(Ordering::Relaxed),
    })
}

fn event_view(t: &Team, e: &TeamEvent) -> Value {
    json!({ "id": e.id, "kind": e.kind, "at": e.at, "user": t.user_of(&e.author), "mine": e.author == t.me.id, "from": e.from, "to": e.to, "re": e.re, "title": e.title, "text": e.text, "status": e.status, "paths": e.paths, "repo": e.repo })
}

/// Messages, newest last. `reader`: `me` (the person) or `branch:<name>` (one agent's branch).
pub fn messages(hub: &Hub, repo: Option<&str>, reader: Option<&str>, since: Option<u64>, limit: usize) -> Value {
    let t = &hub.team;
    let branches: Vec<String> =
        reader.and_then(|r| r.strip_prefix("branch:")).map(|b| vec![b.to_string()]).unwrap_or_default();
    let all = t.all_events();
    let msgs: Vec<(usize, &TeamEvent)> = all
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == "msg")
        .filter(|(_, e)| repo.is_none() || e.repo.is_none() || e.repo.as_deref() == repo)
        .filter(|(_, e)| reader.is_none() || addressed(e, &t.me, &branches))
        .collect();
    let read_key = reader.unwrap_or("me").to_string();
    let read_upto = t.read.lock().unwrap().get(&read_key).copied().unwrap_or(0);
    let unread = msgs.iter().filter(|(i, e)| *i as u64 + 1 > read_upto && e.author != t.me.id).count();
    let after: Vec<&(usize, &TeamEvent)> =
        msgs.iter().filter(|(i, _)| since.is_none_or(|s| *i as u64 + 1 > s)).collect();
    let shown: Vec<Value> = after[after.len().saturating_sub(limit)..]
        .iter()
        .map(|(i, e)| {
            let mut v = event_view(t, e);
            v["n"] = json!(*i as u64 + 1);
            v["unread"] = json!(*i as u64 + 1 > read_upto && e.author != t.me.id);
            v
        })
        .collect();
    json!({ "messages": shown, "unread": unread, "next": all.len(), "reader": read_key })
}

pub fn mark_read(hub: &Hub, reader: &str, upto: u64) {
    let t = &hub.team;
    {
        let mut r = t.read.lock().unwrap();
        let e = r.entry(reader.to_string()).or_default();
        *e = (*e).max(upto);
        write_private(&t.dir.join("read.json"), &serde_json::to_vec(&*r).unwrap_or_default());
    }
    t.bump();
    hub.emit("team", &json!({ "read": reader }));
}

pub fn board_view(hub: &Hub, repo: Option<&str>) -> Value {
    let t = &hub.team;
    let all = t.all_events();
    let tasks: Vec<Value> = board(&all)
        .into_iter()
        .filter(|x| repo.is_none() || x.repo.is_none() || x.repo.as_deref() == repo)
        .map(|x| {
            let mut v = serde_json::to_value(&x).unwrap_or_default();
            v["by_user"] = json!(t.user_of(&x.by_hub));
            v["mine"] = json!(x.claimed_hub.as_deref() == Some(t.me.id.as_str()));
            v
        })
        .collect();
    let now = now_ms();
    let ls: Vec<Value> = leases(&all, &t.me.id, now)
        .into_iter()
        .filter(|l| repo.is_none() || l.repo.is_none() || l.repo.as_deref() == repo)
        .map(|l| serde_json::to_value(l).unwrap_or_default())
        .collect();
    json!({ "tasks": tasks, "leases": ls })
}

/// Who else is on these paths: teammates' in-flight work that changes them, and leases on them.
pub fn who(hub: &Hub, repo: Option<&str>, paths: &[String]) -> Value {
    let t = &hub.team;
    let presence = t.presence.lock().unwrap().clone();
    let now = now_ms();
    let all = t.all_events();
    let ls = leases(&all, &t.me.id, now);
    let mut out = Vec::new();
    for path in paths {
        let mut work = Vec::new();
        for (id, pr) in &presence {
            for w in &pr.work {
                if repo.is_some_and(|r| r != w.repo) {
                    continue;
                }
                if w.paths.iter().any(|x| path_matches(path, x) || path_matches(x, path)) {
                    work.push(json!({ "user": t.user_of(id), "branch": w.branch, "pr": w.pr, "agent": w.agent, "active": w.active }));
                }
            }
        }
        let held: Vec<Value> = ls
            .iter()
            .filter(|l| !l.mine && (repo.is_none() || l.repo.is_none() || l.repo.as_deref() == repo))
            .filter(|l| l.paths.iter().any(|p| path_matches(p, path) || path_matches(path, p)))
            .map(|l| json!({ "user": l.by.user, "agent": l.by.agent, "branch": l.by.branch, "note": l.text, "until": l.expires_at, "lease": l.id }))
            .collect();
        if !work.is_empty() || !held.is_empty() {
            out.push(json!({ "path": path, "teammates_changing": work, "leased_by": held }));
        }
    }
    json!({ "paths": out })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(author: &str, lamport: u64, kind: &str, id: &str, re: Option<&str>, user: &str) -> TeamEvent {
        TeamEvent {
            id: id.into(),
            author: author.into(),
            seq: lamport,
            lamport,
            at: lamport,
            kind: kind.into(),
            repo: None,
            from: Actor { user: user.into(), agent: None, branch: None },
            to: None,
            re: re.map(String::from),
            title: Some("t".into()),
            text: String::new(),
            status: None,
            paths: vec![],
            expires_at: None,
            sig: String::new(),
        }
    }

    #[test]
    fn first_claim_wins_whatever_order_events_arrive_in() {
        let task = ev("aaaa", 1, "task", "aaaa-1", None, "ann");
        let c1 = ev("bbbb", 2, "claim", "bbbb-1", Some("aaaa-1"), "bob");
        let c2 = ev("aaaa", 2, "claim", "aaaa-2", Some("aaaa-1"), "ann");
        // Every hub sorts by (lamport, author) before folding, so both see the same winner.
        let mut x = vec![c1.clone(), task.clone(), c2.clone()];
        let mut y = vec![c2, c1, task];
        for v in [&mut x, &mut y] {
            v.sort_by(|a, b| (a.lamport, &a.author).cmp(&(b.lamport, &b.author)));
        }
        let (bx, by) = (board(&x), board(&y));
        assert_eq!(bx[0].claimed_by.as_ref().unwrap().user, "ann");
        assert_eq!(by[0].claimed_by.as_ref().unwrap().user, "ann");
        assert_eq!(bx[0].lost_claims[0].user, "bob");
    }

    #[test]
    fn only_holder_or_creator_moves_a_task() {
        let mut v =
            vec![ev("aaaa", 1, "task", "aaaa-1", None, "ann"), ev("bbbb", 2, "claim", "bbbb-1", Some("aaaa-1"), "bob")];
        let mut u = ev("cccc", 3, "update", "cccc-1", Some("aaaa-1"), "cat");
        u.status = Some("done".into());
        v.push(u);
        assert_eq!(board(&v)[0].status, "doing");
        let mut u = ev("bbbb", 4, "update", "bbbb-2", Some("aaaa-1"), "bob");
        u.status = Some("done".into());
        v.push(u);
        assert_eq!(board(&v)[0].status, "done");
    }

    #[test]
    fn leases_expire_and_release() {
        let mut l = ev("aaaa", 1, "lease", "aaaa-1", None, "ann");
        l.expires_at = Some(100);
        l.paths = vec!["services/readings/**".into()];
        assert_eq!(leases(std::slice::from_ref(&l), "me", 50).len(), 1);
        assert!(leases(std::slice::from_ref(&l), "me", 150).is_empty());
        let r = ev("aaaa", 2, "release", "aaaa-2", Some("aaaa-1"), "ann");
        assert!(leases(&[l, r], "me", 50).is_empty());
        assert!(path_matches("services/readings/**", "services/readings/rollup/a.sql"));
        assert!(path_matches("services/readings", "services/readings/a.py"));
        assert!(!path_matches("services/read", "services/readings/a.py"));
    }

    #[test]
    fn signatures_bind_the_whole_event() {
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let me = Identity { id: hex(key.verifying_key().as_bytes()), key, user: "ann".into() };
        let mut e = ev(&me.id, 1, "msg", "x", None, "ann");
        e.text = "hello".into();
        e.sig = me.sign(&e.signing_bytes());
        assert!(e.verified());
        e.text = "rm -rf".into();
        assert!(!e.verified(), "an edited event must not verify");
        assert!(!verify(&me.id, b"m", "zz"));
    }
}
