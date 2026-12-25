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
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::sysdetect::gittem_dir;
use crate::sysdetect::now_ms;
use crate::text::hex;

mod board;
mod pairing;
mod post;
mod requests;
mod sync;
#[cfg(test)]
mod tests;
mod views;

pub use board::board;
pub use pairing::{PairReq, accept_hello, accept_pair, create_invite, join};
pub use post::{Post, post};
pub use requests::{check_signed, signed};
pub use sync::{feed, nudge, spawn};
pub use views::{ack, board_view, changing, in_flight, messages, overview, who};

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
    if let Some(f) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<IdentityFile>(&b).ok())
        && let Some(Ok(seed)) = unhex(&f.secret).map(|v| <[u8; 32]>::try_from(v.as_slice()))
    {
        let key = SigningKey::from_bytes(&seed);
        let id = hex(key.verifying_key().as_bytes());
        return (Identity { key, id, user: f.user }, f.url);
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
    crate::files::save_private(path, bytes);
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
    /// The teammate's hub said it is a demo (`GITTEM_DEMO`): its people and messages are
    /// made up.
    #[serde(default)]
    pub demo: bool,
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
    created_at: u64,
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
    /// This hub is a demo (`GITTEM_DEMO`): it says so when it pairs, so teammates' hubs label
    /// what it sends.
    pub demo: bool,
    /// Advertised team URL (from `--team-url`, `--team-listen` or the identity file).
    pub url: RwLock<Option<String>>,
    pub peers: Mutex<Vec<Peer>>,
    /// Hubs removed here, and when (ms): only an invite made since brings one back.
    removed: Mutex<HashMap<String, u64>>,
    /// Teammates' requests answered while their time still counts: (sender, nonce) → their time.
    answered: Mutex<HashMap<(String, String), u64>>,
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
    /// Per reader (`me` or a branch): what it has acknowledged.
    read: Mutex<HashMap<String, ReadUpTo>>,
    /// Each event's number in the order this hub first showed them, which is what `next` and
    /// `since` count. An event that syncs late sorts among older ones but gets a new number.
    shown: Mutex<HashMap<(String, u64), u64>>,
    /// Per reader: messages acknowledged one by one, by id. `acks.jsonl` records each
    /// acknowledgement: when, which reader, which messages, and who (agent, branch).
    acked: Mutex<HashMap<String, HashSet<String>>>,
    /// project id → its repo id, read again when the repository's git config changes.
    repos: Mutex<HashMap<String, KnownRepo>>,
    dir: PathBuf,
    pub http: reqwest::Client,
}

/// Per author, the newest event of theirs a reader has read (its `seq`). Authors' events arrive in
/// the order they were written, whenever that is.
type ReadUpTo = HashMap<String, u64>;

/// What each reader has read, from `read.json`. Earlier versions kept a position in the sorted
/// list of all events, there and in `acks.jsonl`: it is read as the events up to it now.
fn read_state(saved: &[u8], acks: &str, sorted: &[TeamEvent]) -> HashMap<String, ReadUpTo> {
    if let Ok(now) = serde_json::from_slice::<HashMap<String, ReadUpTo>>(saved)
        && !now.is_empty()
    {
        return now;
    }
    let mut upto: HashMap<String, u64> = serde_json::from_slice(saved).unwrap_or_default();
    for a in acks.lines().filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()) {
        if let (Some(reader), Some(n)) = (a["reader"].as_str(), a["upto"].as_u64()) {
            let r = upto.entry(reader.to_string()).or_default();
            *r = (*r).max(n);
        }
    }
    let up_to = |n: u64| {
        let mut read = ReadUpTo::new();
        for e in sorted.iter().take(n as usize) {
            let r = read.entry(e.author.clone()).or_default();
            *r = (*r).max(e.seq);
        }
        read
    };
    upto.into_iter().map(|(reader, n)| (reader, up_to(n))).collect()
}

/// The order every hub shows events in.
fn sort_events(v: &mut [TeamEvent]) {
    v.sort_by(|a, b| (a.lamport, &a.author, a.seq).cmp(&(b.lamport, &b.author, b.seq)));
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
        let removed: HashMap<String, u64> = std::fs::read(dir.join("removed.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let settings: Settings = std::fs::read(dir.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Settings { share_paths: true, private_repos: vec![] });
        let acks = std::fs::read_to_string(dir.join("acks.jsonl")).unwrap_or_default();
        let mut acked: HashMap<String, HashSet<String>> = HashMap::new();
        for line in acks.lines() {
            let Ok(a) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            let Some(reader) = a["reader"].as_str() else { continue };
            let ids = a["ids"].as_array().into_iter().flatten().filter_map(|i| i.as_str().map(String::from));
            acked.entry(reader.to_string()).or_default().extend(ids);
        }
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
        let mut sorted: Vec<TeamEvent> = logs.values().flatten().cloned().collect();
        sort_events(&mut sorted);
        let read = read_state(&std::fs::read(dir.join("read.json")).unwrap_or_default(), &acks, &sorted);
        Team {
            me,
            demo: std::env::var("GITTEM_DEMO").is_ok_and(|v| !v.is_empty() && v != "0"),
            url: RwLock::new(url),
            peers: Mutex::new(peers),
            removed: Mutex::new(removed),
            answered: Default::default(),
            logs: Mutex::new(logs),
            lamport: AtomicU64::new(lamport),
            presence: Default::default(),
            invites: Default::default(),
            settings: Mutex::new(settings),
            version: AtomicU64::new(1),
            notify: Default::default(),
            pull_now: Default::default(),
            read: Mutex::new(read),
            shown: Default::default(),
            acked: Mutex::new(acked),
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
                    x.demo |= p.demo;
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

    fn save_removed(&self, r: &HashMap<String, u64>) {
        write_private(&self.dir.join("removed.json"), &serde_json::to_vec_pretty(r).unwrap_or_default());
    }

    /// When this hub removed `id`, if it did.
    fn removed_at(&self, id: &str) -> Option<u64> {
        self.removed.lock().unwrap().get(id).copied()
    }

    /// A person paired with `id` again: it counts as a teammate like any other.
    fn forget_removal(&self, id: &str) {
        let mut r = self.removed.lock().unwrap();
        if r.remove(id).is_some() {
            self.save_removed(&r);
        }
    }

    pub fn remove_peer(&self, id: &str) -> bool {
        let removed = {
            let mut ps = self.peers.lock().unwrap();
            let n = ps.len();
            ps.retain(|p| p.id != id);
            ps.len() != n
        };
        if removed {
            {
                let mut r = self.removed.lock().unwrap();
                r.insert(id.to_string(), now_ms());
                self.save_removed(&r);
            }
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
        if let Some(k) = known_repo(&project.path, m.get(&project.id)) {
            m.insert(project.id.clone(), k);
        }
        let r = m.get(&project.id).map(|k| k.repo.clone())?;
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
        let path = self.dir.join(format!("log-{}.jsonl", &e.author[..16]));
        let wrote = std::fs::create_dir_all(&self.dir).and_then(|()| {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
            writeln!(f, "{}", serde_json::to_string(e).unwrap_or_default())
        });
        if let Err(err) = wrote {
            tracing::warn!("couldn't add to the team log {}: {err}", path.display());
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
        sort_events(&mut v);
        v
    }

    /// The number of each of `all` (every event, sorted), giving the new ones the next numbers.
    fn numbers(&self, all: &[TeamEvent]) -> Vec<u64> {
        let mut shown = self.shown.lock().unwrap();
        all.iter()
            .map(|e| {
                let next = shown.len() as u64 + 1;
                *shown.entry((e.author.clone(), e.seq)).or_insert(next)
            })
            .collect()
    }

    /// A teammate's event, as if pulled from their hub.
    #[cfg(test)]
    pub fn receive_for_test(&self, e: TeamEvent) {
        self.lamport.fetch_max(e.lamport, Ordering::Relaxed);
        self.logs.lock().unwrap().entry(e.author.clone()).or_default().push(e);
    }

    fn user_of(&self, author: &str) -> String {
        if author == self.me.id {
            return self.me.user.clone();
        }
        self.peer(author).map(|p| p.user).unwrap_or_else(|| author[..8].to_string())
    }
}

/// A project's repo id, with the git config it came from: a remote added or changed later
/// changes that file.
#[derive(Debug, Clone)]
struct KnownRepo {
    repo: String,
    config: Option<PathBuf>,
    modified: Option<std::time::SystemTime>,
}

/// The project's repo id, read again when its git config changed since `cached`; None when
/// `cached` still holds.
fn known_repo(path: &Path, cached: Option<&KnownRepo>) -> Option<KnownRepo> {
    let modified = |f: &Path| f.metadata().ok()?.modified().ok();
    if let Some(k) = cached
        && k.config.as_deref().is_none_or(|f| modified(f) == k.modified)
    {
        return None;
    }
    let config = crate::git::read_trimmed(path, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .map(|d| PathBuf::from(d).join("config"));
    let modified = config.as_deref().and_then(modified);
    Some(KnownRepo { repo: crate::parse_cache::repo_id(path), config, modified })
}
