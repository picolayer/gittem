//! Secrets: synced from the team's secret manager into an encrypted store on this machine, and
//! handed to commands at run time (`gm run`) instead of being written to .env files.
//!
//! What it guarantees, and what it doesn't:
//! - No plaintext secret files: values live encrypted (XChaCha20-Poly1305); the key is in the
//!   macOS keychain (readable by gm without a prompt, by other programs only with one) or, where
//!   there is no keychain, a 0600 key file.
//! - Agents get secrets only as the reviewed policy allows: the policy is read from the default
//!   branch as merged (or a copy a human trusted with `gm secrets trust`), so an agent can't grant
//!   itself more by editing .gittem/secrets.yaml. Denied names are left out of its environment,
//!   commands can be limited to a list, and every use is in the audit log.
//! - Agents don't see values in command output: it is scanned and each value replaced with
//!   [secret:NAME]. This is best-effort, not a boundary: a program an agent wrote can still
//!   encode a value it was given. Only the API proxy (planned) keeps values out of the process.
//!
//! Nothing here prints a value, except `gm secrets get` for a person at a terminal.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};

pub const POLICY_FILE: &str = ".gittem/secrets.yaml";

// ---------------------------------------------------------------- policy

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Policy {
    pub source: Source,
    /// Stages (environments) the source holds, e.g. development, test, production.
    pub stages: Vec<String>,
    pub default_stage: Option<String>,
    pub naming: Naming,
    /// Secrets with any of these tags are synced only in CI (CI=true), never to laptops.
    pub skip_tags: BTreeMap<String, String>,
    /// Secrets that belong to one person. Only the caller's own are synced.
    pub personal: Vec<Personal>,
    /// Per stage: another stage's secret exposed under a name of its own.
    pub cross_stage: BTreeMap<String, Vec<Cross>>,
    /// Per stage: plain values (placeholders, local URLs) that win over synced ones.
    pub values: BTreeMap<String, BTreeMap<String, String>>,
    /// Folders that get their own set (e.g. a web app), when a command runs inside them.
    pub apps: Vec<App>,
    pub agents: Agents,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(default)]
pub struct Source {
    /// aws-secrets-manager (more to come: 1Password, Vault, Infisical, Doppler).
    pub kind: String,
    pub region: Option<String>,
    /// AWS profile; AWS_PROFILE wins when set.
    pub profile: Option<String>,
}

impl Default for Source {
    fn default() -> Self {
        Source { kind: "aws-secrets-manager".into(), region: None, profile: None }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(default)]
pub struct Naming {
    /// STAGE_NAME belongs to that stage and is used as NAME.
    pub stage_prefix: bool,
    /// Names without any stage's prefix are shared by every stage.
    pub shared: bool,
}

impl Default for Naming {
    fn default() -> Self {
        Naming { stage_prefix: true, shared: true }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Personal {
    /// Regex over the secret name; `{STAGE}` is the stage in capitals; group `user` is whose it is.
    #[serde(rename = "match")]
    pub pattern: String,
    /// Also expose the caller's own under this name; `{group}` fills from the match.
    #[serde(rename = "as", default)]
    pub alias: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Cross {
    pub from: String,
    pub name: String,
    #[serde(rename = "as")]
    pub alias: String,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(default)]
pub struct App {
    pub path: String,
    /// Synced names with this prefix move to the app, without it (DASHBOARD_X -> X).
    pub strip_prefix: Option<String>,
    /// Only these names (after the prefix is stripped) move; empty: all with the prefix.
    pub take: Vec<String>,
    /// Names the app shares with the root set.
    pub share: Vec<String>,
    pub values: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Deserialize, Serialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Agents {
    /// Stages agents may run with (default: only the default stage).
    pub stages: Vec<String>,
    /// Names (globs) never given to agents.
    pub deny: Vec<String>,
    /// If set, agents may run only commands matching one of these globs.
    pub commands: Vec<String>,
}

impl Policy {
    pub fn default_stage(&self) -> String {
        self.default_stage.clone().or_else(|| self.stages.first().cloned()).unwrap_or_else(|| "development".into())
    }
    fn agent_stages(&self) -> Vec<String> {
        if self.agents.stages.is_empty() { vec![self.default_stage()] } else { self.agents.stages.clone() }
    }
}

/// Where the policy in force came from.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum PolicyFrom {
    /// As merged on the default branch.
    Reviewed(String),
    /// The working copy, trusted by a person with `gm secrets trust`.
    Trusted,
    /// The working copy, unreviewed (fine for people, not for agents).
    Working,
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).to_string())
}

fn reviewed_policy(root: &Path) -> Option<(String, String)> {
    let branch = crate::hub::worktrees::default_branch(root).unwrap_or_else(|| "main".into());
    // Only what the remote has: a local branch is something an agent can commit to itself.
    // (default_branch gives `origin/main` when the remote's HEAD is known, `main` otherwise.)
    let r = format!("origin/{}", branch.trim_start_matches("origin/"));
    git(root, &["show", &format!("{r}:{POLICY_FILE}")]).map(|text| (text, r))
}

pub fn load_policy(root: &Path, agent: bool) -> Result<(Policy, PolicyFrom)> {
    let working = std::fs::read_to_string(root.join(POLICY_FILE)).ok();
    let parse = |t: &str| serde_yaml_ng::from_str::<Policy>(t).context("reading .gittem/secrets.yaml");
    if agent {
        if let Some(w) = &working
            && trusted_hash(root).as_deref() == Some(&hash(w))
        {
            return Ok((parse(w)?, PolicyFrom::Trusted));
        }
        let (text, r) = reviewed_policy(root).ok_or_else(|| {
            anyhow!("agents use secrets only under a reviewed policy: merge .gittem/secrets.yaml into the default branch on origin, or ask a person to run `gm secrets trust`")
        })?;
        return Ok((parse(&text)?, PolicyFrom::Reviewed(r)));
    }
    match working {
        Some(w) => {
            let from = if trusted_hash(root).as_deref() == Some(&hash(&w)) {
                PolicyFrom::Trusted
            } else if reviewed_policy(root).is_some_and(|(t, _)| t == w) {
                PolicyFrom::Reviewed("default branch".into())
            } else {
                PolicyFrom::Working
            };
            Ok((parse(&w)?, from))
        }
        None => bail!("no .gittem/secrets.yaml here: see https://gittem.com/docs/guide/secrets"),
    }
}

fn hash(s: &str) -> String {
    blake3::hash(s.as_bytes()).to_hex()[..32].to_string()
}

fn trusted_hash(root: &Path) -> Option<String> {
    std::fs::read_to_string(dir(root).join("trusted-policy")).ok().map(|s| s.trim().to_string())
}

// ---------------------------------------------------------------- who is asking

/// The agent running this, if any: set by gm's MCP server (GITTEM_AGENT), by the agent's own
/// environment markers, or seen among the parent processes. Spoofable by a determined program;
/// it decides defaults and policy, the reviewed policy decides what is allowed.
pub fn detect_agent() -> Option<String> {
    if let Ok(a) = std::env::var("GITTEM_AGENT")
        && !a.is_empty()
        && a != "0"
    {
        return Some(a);
    }
    for (var, name) in [
        ("CLAUDECODE", "claude-code"),
        ("CODEX_SANDBOX", "codex"),
        ("CURSOR_AGENT", "cursor"),
        ("GEMINI_CLI", "gemini"),
        ("OPENCODE", "opencode"),
        ("AIDER_MODEL", "aider"),
    ] {
        if std::env::var_os(var).is_some() {
            return Some(name.into());
        }
    }
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let mut sys = System::new().ok()?;
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
    let mut pid = Some(Pid::from_u32(std::process::id()));
    let marks = agent_marks_dir();
    for _ in 0..12 {
        let p = sys.process(pid?)?;
        // A job a gittem node started for an agent.
        if let Ok(a) = std::fs::read_to_string(marks.join(p.pid().as_u32().to_string())) {
            let a = a.trim();
            return Some(if a.is_empty() { "agent".into() } else { a.to_string() });
        }
        let n = p.name().to_string_lossy().to_lowercase();
        if let Some(a) =
            ["claude", "codex", "cursor-agent", "aider", "gemini", "opencode", "goose", "amp"].iter().find(|a| n == **a)
        {
            return Some(a.to_string());
        }
        pid = p.parent();
    }
    None
}

fn agent_marks_dir() -> PathBuf {
    crate::sysdetect::gittem_dir().join("agent-processes")
}

/// Mark a process as started for an agent: `detect_agent` in it or anything below it then
/// names that agent. Returns the marker, which the caller removes when the process ends.
pub fn mark_agent_process(pid: u32, agent: &str) -> Option<PathBuf> {
    let d = agent_marks_dir();
    std::fs::create_dir_all(&d).ok()?;
    let f = d.join(pid.to_string());
    std::fs::write(&f, agent).ok()?;
    Some(f)
}

/// Remove markers whose process is gone (left by a node that stopped mid-job). Markers of
/// live processes stay: another node on this machine may own them.
pub fn clear_stale_agent_marks() {
    for e in std::fs::read_dir(agent_marks_dir()).into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()) else { continue };
        #[cfg(unix)]
        // SAFETY: signal 0 only checks that the process exists.
        let gone =
            unsafe { libc::kill(pid, 0) } != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        #[cfg(not(unix))]
        let gone = pid < 0;
        if gone {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn in_ci() -> bool {
    std::env::var("CI").is_ok_and(|v| v == "true" || v == "1") || std::env::var_os("GITHUB_ACTIONS").is_some()
}

// ---------------------------------------------------------------- store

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
    pub failed: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct NameMeta {
    pub from: String,
    pub kind: String,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    s.len()
        .is_multiple_of(2)
        .then(|| (0..s.len()).step_by(2).filter_map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect())
}

/// Which keystore holds the store key: "keychain" (macOS) or "file".
pub fn keystore() -> &'static str {
    if cfg!(target_os = "macos") && std::env::var("GITTEM_SECRETS_KEYSTORE").map_or(true, |v| v != "file") {
        "keychain"
    } else {
        "file"
    }
}

fn store_key() -> Result<[u8; 32]> {
    #[cfg(target_os = "macos")]
    if keystore() == "keychain" {
        // The login keychain, where keyring 3 kept it too: the same item is found after an upgrade.
        let store: std::sync::Arc<keyring_core::CredentialStore> = apple_native_keyring_store::keychain::Store::new()?;
        let entry = keyring_core::Entry::new_in_store(&store, "gittem-secrets", "store-key")?;
        match entry.get_password() {
            Ok(h) => {
                return unhex(&h)
                    .and_then(|v| v.try_into().ok())
                    .ok_or_else(|| anyhow!("the keychain's gittem key is malformed"));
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
    let path = crate::sysdetect::gittem_dir().join("secrets").join("store.key");
    if let Ok(h) = std::fs::read_to_string(&path) {
        return unhex(&h).and_then(|v| v.try_into().ok()).ok_or_else(|| anyhow!("{} is malformed", path.display()));
    }
    let mut k = [0u8; 32];
    getrandom::fill(&mut k).map_err(|e| anyhow!("{e}"))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    write_private(&path, hex(&k).as_bytes())?;
    Ok(k)
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(&tmp)?.write_all(bytes)?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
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

fn seal(key: &[u8; 32], aad: &str, plain: &[u8]) -> Result<Vec<u8>> {
    let mut nonce = [0u8; 24];
    getrandom::fill(&mut nonce).map_err(|e| anyhow!("{e}"))?;
    let ct = XChaCha20Poly1305::new(key.into())
        .encrypt(&XNonce::from(nonce), Payload { msg: plain, aad: aad.as_bytes() })
        .map_err(|_| anyhow!("encrypting failed"))?;
    let mut blob = nonce.to_vec();
    blob.extend(ct);
    Ok(blob)
}

fn open(key: &[u8; 32], aad: &str, blob: &[u8]) -> Option<Vec<u8>> {
    let (nonce, msg) = blob.split_first_chunk::<24>()?;
    XChaCha20Poly1305::new(key.into()).decrypt(&XNonce::from(*nonce), Payload { msg, aad: aad.as_bytes() }).ok()
}

fn write_items(root: &Path, stage: &str, items: &BTreeMap<String, Item>, mut meta: Meta) -> Result<()> {
    let d = dir(root);
    std::fs::create_dir_all(&d)?;
    #[cfg(unix)]
    let _ = std::fs::set_permissions(&d, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let blob = seal(&store_key()?, stage, &serde_json::to_vec(items)?)?;
    write_private(&d.join(format!("{stage}.enc")), &blob)?;
    meta.names =
        items.iter().map(|(k, i)| (k.clone(), NameMeta { from: i.from.clone(), kind: i.kind.clone() })).collect();
    write_private(&d.join(format!("{stage}.json")), &serde_json::to_vec_pretty(&meta)?)?;
    Ok(())
}

// ---------------------------------------------------------------- audit

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Event {
    pub at: u64,
    pub who: String,
    pub action: String,
    pub stage: String,
    pub detail: String,
    pub names: usize,
    pub allowed: bool,
}

fn audit(root: &Path, who: &Option<String>, action: &str, stage: &str, detail: &str, names: usize, allowed: bool) {
    let e = Event {
        at: now_ms(),
        who: who.clone().map_or("you".into(), |a| format!("agent:{a}")),
        action: action.into(),
        stage: stage.into(),
        detail: detail.chars().take(300).collect(),
        names,
        allowed,
    };
    let d = dir(root);
    let _ = std::fs::create_dir_all(&d);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(d.join("audit.jsonl")) {
        let _ = writeln!(f, "{}", serde_json::to_string(&e).unwrap_or_default());
    }
}

pub fn read_audit(root: &Path, last: usize) -> Vec<Event> {
    let text = std::fs::read_to_string(dir(root).join("audit.jsonl")).unwrap_or_default();
    let mut v: Vec<Event> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let n = v.len();
    v.drain(..n.saturating_sub(last));
    v
}

// ---------------------------------------------------------------- mapping

#[derive(Clone, Debug, PartialEq)]
enum Place {
    /// Synced under this name, of this kind; and also as `alias` when set.
    Keep {
        name: String,
        kind: &'static str,
        alias: Option<String>,
    },
    Skip(&'static str),
}

pub fn sanitize_user(email: &str) -> String {
    email.trim().to_lowercase().replace(['@', '.', '-'], "_")
}

/// Where a source secret goes in `stage`, decided from its name and tags alone (before any
/// value is read, so other people's secrets are never fetched).
fn place(p: &Policy, stage: &str, name: &str, tags: &BTreeMap<String, String>, user: Option<&str>, ci: bool) -> Place {
    if name.contains('/') || !name.contains('_') {
        return Place::Skip("name");
    }
    if !ci && p.skip_tags.iter().any(|(k, v)| tags.get(k) == Some(v)) {
        return Place::Skip("ci-only");
    }
    let up = name.to_uppercase();
    let st = stage.to_uppercase();
    let prefix = format!("{st}_");
    let ours = up.starts_with(&prefix);
    let other_stage = p.stages.iter().any(|s| up.contains(&format!("{}_", s.to_uppercase())));
    if !ours && (other_stage || !p.naming.shared) {
        return Place::Skip("other stage");
    }
    let mut alias = None;
    let mut kind = if ours { "stage" } else { "shared" };
    for rule in &p.personal {
        let Ok(re) = regex::Regex::new(&rule.pattern.replace("{STAGE}", &st)) else { continue };
        if let Some(c) = re.captures(name) {
            let owner = c.name("user").map(|m| m.as_str().to_lowercase().replace('-', "_"));
            if owner.is_none() || owner.as_deref() != user {
                return Place::Skip("someone else's");
            }
            kind = "personal";
            alias = rule.alias.as_ref().map(|a| {
                let mut a = a.clone();
                for g in re.capture_names().flatten() {
                    if let Some(m) = c.name(g) {
                        a = a.replace(&format!("{{{g}}}"), m.as_str());
                    }
                }
                a
            });
            break;
        }
    }
    let env = if ours && p.naming.stage_prefix { up[prefix.len()..].to_string() } else { up };
    Place::Keep { name: env, kind, alias }
}

// ---------------------------------------------------------------- sync

pub struct SyncReport {
    pub stage: String,
    pub synced: usize,
    pub failed: Vec<String>,
    pub skipped: BTreeMap<&'static str, usize>,
    pub ms: u128,
    pub names: Vec<String>,
}

async fn aws_conf(p: &Policy) -> aws_config::SdkConfig {
    let mut l = aws_config::defaults(aws_config::BehaviorVersion::latest());
    if std::env::var_os("AWS_PROFILE").is_none()
        && let Some(pr) = &p.source.profile
    {
        l = l.profile_name(pr);
    }
    if let Some(r) = &p.source.region {
        l = l.region(aws_config::Region::new(r.clone()));
    }
    l.load().await
}

fn aws_hint(p: &Policy, e: &str) -> String {
    let profile = std::env::var("AWS_PROFILE").ok().or_else(|| p.source.profile.clone());
    let login = match &profile {
        Some(pr) => format!("aws sso login --profile {pr}"),
        None => "aws sso login (or aws configure)".into(),
    };
    let low = e.to_lowercase();
    let why =
        if low.contains("no credentials") || low.contains("could not find profile") || low.contains("profile file") {
            "not signed in to AWS".to_string()
        } else if low.contains("expired") || (low.contains("sso") && low.contains("token")) {
            "your AWS sign-in has expired".to_string()
        } else if low.contains("accessdenied") || low.contains("not authorized") {
            return format!(
                "AWS refused access ({}); ask whoever manages AWS for read access to Secrets Manager",
                e.chars().take(160).collect::<String>()
            );
        } else {
            format!("couldn't reach AWS Secrets Manager: {}", e.chars().take(160).collect::<String>())
        };
    format!("{why}. Sign in with: {login}")
}

/// `who`: the agent asking, or None for a person.
pub async fn sync(root: &Path, p: &Policy, stages: &[String], who: Option<String>) -> Result<Vec<SyncReport>> {
    sync_opts(root, p, stages, who, false).await
}

/// `dry`: list and place names only; read no value and write nothing.
pub async fn sync_opts(
    root: &Path,
    p: &Policy,
    stages: &[String],
    who: Option<String>,
    dry: bool,
) -> Result<Vec<SyncReport>> {
    if p.source.kind != "aws-secrets-manager" {
        bail!("source {:?} isn't supported yet (aws-secrets-manager is)", p.source.kind);
    }
    let started = std::time::Instant::now();
    let conf = aws_conf(p).await;
    let ci = in_ci();
    let user = if p.personal.is_empty() {
        None
    } else {
        let id = aws_sdk_sts::Client::new(&conf)
            .get_caller_identity()
            .send()
            .await
            .map_err(|e| anyhow!(aws_hint(p, &aws_err(&e))))?;
        // IAM Identity Center: UserId is "<id>:<email>"; anything else isn't a person.
        id.user_id().and_then(|u| u.split_once(':')).map(|(_, t)| t).filter(|t| t.contains('@')).map(sanitize_user)
    };
    let sm = aws_sdk_secretsmanager::Client::new(&conf);
    let mut listed: Vec<(String, BTreeMap<String, String>)> = Vec::new();
    let mut pages = sm.list_secrets().max_results(100).into_paginator().send();
    while let Some(page) = pages.next().await {
        let page = page.map_err(|e| anyhow!(aws_hint(p, &aws_err(&e))))?;
        for s in page.secret_list() {
            let Some(n) = s.name() else { continue };
            let tags = s.tags().iter().filter_map(|t| Some((t.key()?.to_string(), t.value()?.to_string()))).collect();
            listed.push((n.to_string(), tags));
        }
    }
    // What each stage takes, then one read per distinct secret.
    /// What one stage takes: (secret, name in the stage, kind, also named) per secret, and the
    /// secrets left out with why.
    struct Plan {
        stage: String,
        keep: Vec<(String, String, &'static str, Option<String>)>,
        skipped: BTreeMap<&'static str, usize>,
    }
    let mut plans: Vec<Plan> = Vec::new();
    let mut wanted: BTreeSet<String> = BTreeSet::new();
    for stage in stages {
        let mut keep = Vec::new();
        let mut skipped = BTreeMap::new();
        for (n, tags) in &listed {
            match place(p, stage, n, tags, user.as_deref(), ci) {
                Place::Keep { name, kind, alias } => {
                    wanted.insert(n.clone());
                    keep.push((n.clone(), name, kind, alias));
                }
                Place::Skip(why) => *skipped.entry(why).or_insert(0) += 1,
            }
        }
        for c in p.cross_stage.get(stage).into_iter().flatten() {
            let src = format!("{}_{}", c.from.to_uppercase(), c.name);
            if listed.iter().any(|(n, _)| *n == src) {
                wanted.insert(src.clone());
                keep.push((src, c.alias.clone(), "cross", None));
            }
        }
        plans.push(Plan { stage: stage.clone(), keep, skipped });
    }
    if dry {
        return Ok(plans
            .into_iter()
            .map(|Plan { stage, keep, skipped }| {
                let mut names: Vec<String> =
                    keep.iter().flat_map(|(_, n, _, a)| std::iter::once(n.clone()).chain(a.clone())).collect();
                names.extend(p.values.get(&stage).into_iter().flatten().map(|(k, _)| k.clone()));
                names.sort();
                names.dedup();
                SyncReport {
                    stage,
                    synced: names.len(),
                    failed: Vec::new(),
                    skipped,
                    ms: started.elapsed().as_millis(),
                    names,
                }
            })
            .collect());
    }
    use futures_util::StreamExt;
    let reads = futures_util::stream::iter(wanted.into_iter().map(|n| {
        let sm = sm.clone();
        async move {
            let r = sm.get_secret_value().secret_id(&n).send().await;
            (n, r.ok().and_then(|o| o.secret_string().map(str::to_string)))
        }
    }))
    .buffer_unordered(24)
    .collect::<Vec<_>>()
    .await;
    let values: BTreeMap<String, Option<String>> = reads.into_iter().collect();

    let mut out = Vec::new();
    for Plan { stage, keep, skipped } in plans {
        let old = read_items(root, &stage).unwrap_or_default();
        let mut items: BTreeMap<String, Item> = old.into_iter().filter(|(_, i)| i.kind == "local").collect();
        let mut failed = Vec::new();
        for (src, name, kind, alias) in keep {
            match values.get(&src).cloned().flatten() {
                Some(v) => {
                    if let Some(a) = alias {
                        items.insert(a, Item { value: v.clone(), from: src.clone(), kind: kind.into() });
                    }
                    items.entry(name).or_insert(Item { value: v, from: src, kind: kind.into() });
                }
                None => failed.push(src),
            }
        }
        for (k, v) in p.values.get(&stage).into_iter().flatten() {
            items.insert(k.clone(), Item { value: v.clone(), from: "policy".into(), kind: "value".into() });
        }
        let n = items.len();
        let meta = Meta {
            stage: stage.clone(),
            synced_at: Some(now_ms()),
            source: p.source.kind.clone(),
            names: BTreeMap::new(),
            skipped: Vec::new(),
            failed: failed.clone(),
        };
        write_items(root, &stage, &items, meta)?;
        audit(root, &who, "sync", &stage, &format!("{} from {}", n, p.source.kind), n, true);
        out.push(SyncReport {
            stage,
            synced: n,
            failed,
            skipped,
            ms: started.elapsed().as_millis(),
            names: items.keys().cloned().collect(),
        });
    }
    Ok(out)
}

fn aws_err<E: std::error::Error>(e: &E) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(x) = src {
        s = format!("{s}: {x}");
        src = x.source();
    }
    s.chars().take(300).collect()
}

// ---------------------------------------------------------------- environment

/// The variables a command run from `cwd` gets in `stage`: the root set, or an app's set when
/// `cwd` is inside that app's folder. Returns (variables, app path).
pub fn env_for(root: &Path, p: &Policy, stage: &str, cwd: &Path) -> Result<(BTreeMap<String, Item>, Option<String>)> {
    let items = read_items(root, stage)?;
    let rel = cwd.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    Ok(scope(items, p, stage, &rel))
}

/// The root set, or the set of the app whose folder `rel` is in.
fn scope(
    mut items: BTreeMap<String, Item>,
    p: &Policy,
    stage: &str,
    rel: &str,
) -> (BTreeMap<String, Item>, Option<String>) {
    let mut app_out = None;
    for app in &p.apps {
        let mut moved = BTreeMap::new();
        if let Some(pre) = &app.strip_prefix {
            let names: Vec<String> = items.keys().filter(|k| k.starts_with(pre.as_str())).cloned().collect();
            for k in names {
                let short = k[pre.len()..].to_string();
                if app.take.is_empty() || app.take.contains(&short) {
                    moved.insert(short, items.remove(&k).unwrap());
                }
            }
        }
        let inside = !app.path.is_empty() && (rel == app.path || rel.starts_with(&format!("{}/", app.path)));
        if inside && app_out.is_none() {
            for s in &app.share {
                if let Some(i) = items.get(s) {
                    moved.insert(s.clone(), i.clone());
                }
            }
            for (k, v) in app.values.get(stage).into_iter().flatten() {
                moved.insert(k.clone(), Item { value: v.clone(), from: "policy".into(), kind: "value".into() });
            }
            app_out = Some((moved, app.path.clone()));
        }
    }
    match app_out {
        Some((m, path)) => (m, Some(path)),
        None => (items, None),
    }
}

fn glob_match(pat: &str, s: &str) -> bool {
    globset::GlobBuilder::new(pat)
        .literal_separator(false)
        .build()
        .map(|g| g.compile_matcher().is_match(s))
        .unwrap_or(false)
}

/// Run a command with the stage's secrets in its environment. Agents: only stages and commands
/// the reviewed policy allows, denied names left out, output redacted.
pub fn run(root: &Path, stage: Option<String>, redact: bool, cmd: &[String]) -> Result<i32> {
    let agent = detect_agent();
    let (p, from) = match load_policy(root, agent.is_some()) {
        Ok(x) => x,
        Err(e) => {
            audit(root, &agent, "run", "", &cmd.join(" "), 0, false);
            return Err(e);
        }
    };
    let stage = stage.unwrap_or_else(|| p.default_stage());
    let line = cmd.join(" ");
    if agent.is_some() {
        let deny = |why: String| -> Result<i32> {
            audit(root, &agent, "run", &stage, &line, 0, false);
            bail!("{why}")
        };
        if !p.agent_stages().contains(&stage) {
            return deny(format!(
                "agents may not use {stage} secrets here ({POLICY_FILE}, agents.stages: {})",
                p.agent_stages().join(", ")
            ));
        }
        if !p.agents.commands.is_empty() && !p.agents.commands.iter().any(|g| glob_match(g, &line)) {
            return deny(format!(
                "this command isn't one agents may run with secrets (agents.commands in {POLICY_FILE}): ask a person to add it, through review"
            ));
        }
    }
    let cwd = std::env::current_dir()?;
    let (mut items, app) = env_for(root, &p, &stage, &cwd)?;
    if items.is_empty() {
        let m = read_meta(root, &stage);
        if m.is_none() {
            bail!("no {stage} secrets on this machine yet: run gm secrets sync --stage {stage}");
        }
    }
    let mut withheld = 0;
    if agent.is_some() {
        let before = items.len();
        items.retain(|k, _| !p.agents.deny.iter().any(|g| glob_match(g, k)));
        withheld = before - items.len();
    }
    let redact = redact || agent.is_some();
    audit(
        root,
        &agent,
        "run",
        &stage,
        &format!("{line}{}", app.as_ref().map(|a| format!(" (in {a})")).unwrap_or_default()),
        items.len(),
        true,
    );
    if agent.is_some() {
        let src = match &from {
            PolicyFrom::Reviewed(r) => format!("reviewed policy on {r}"),
            PolicyFrom::Trusted => "trusted local policy".into(),
            PolicyFrom::Working => "local policy".into(),
        };
        eprintln!(
            "gm: {} {stage} secrets{} ({src}){}; values in output are replaced with [secret:NAME]",
            items.len(),
            app.as_ref().map(|a| format!(" for {a}")).unwrap_or_default(),
            if withheld > 0 { format!(", {withheld} withheld from agents") } else { String::new() }
        );
    }
    let (prog, args) = cmd.split_first().ok_or_else(|| anyhow!("no command: gm run -- <command>"))?;
    let mut c = Command::new(prog);
    c.args(args).env("PATH", crate::toolchain::path_env()).env("GITTEM_SECRETS_STAGE", &stage);
    for (k, i) in &items {
        c.env(k, &i.value);
    }
    if !redact {
        let st = c.status().with_context(|| format!("running {prog}"))?;
        return Ok(st.code().unwrap_or(1));
    }
    c.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().with_context(|| format!("running {prog}"))?;
    let red = std::sync::Arc::new(Redactor::new(&items));
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let r1 = red.clone();
    let t1 = std::thread::spawn(move || r1.pipe(out, std::io::stdout()));
    let r2 = red.clone();
    let t2 = std::thread::spawn(move || r2.pipe(err, std::io::stderr()));
    let st = child.wait()?;
    let _ = t1.join();
    let _ = t2.join();
    Ok(st.code().unwrap_or(1))
}

/// Replaces secret values (and each line of multi-line ones) in text. Values shorter than 6
/// characters are left alone: they'd match ordinary text (ports, "true").
pub struct Redactor {
    ac: Option<aho_corasick::AhoCorasick>,
    names: Vec<String>,
}

impl Redactor {
    pub fn new(items: &BTreeMap<String, Item>) -> Self {
        let mut pats: Vec<(String, String)> = Vec::new();
        for (k, i) in items {
            if i.kind == "value" {
                continue;
            }
            let v = i.value.trim();
            let mut add = |s: &str| {
                if s.len() >= 6 {
                    pats.push((s.to_string(), k.clone()));
                }
            };
            add(v);
            // Encoded forms that turn up by accident: Basic-auth headers, URLs in logs.
            if v.len() >= 8 {
                use base64::Engine;
                let b = base64::engine::general_purpose::STANDARD.encode(v);
                add(b.trim_end_matches('='));
                let u: String = v
                    .bytes()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
                            (c as char).to_string()
                        } else {
                            format!("%{c:02X}")
                        }
                    })
                    .collect();
                if u != v {
                    add(&u);
                }
            }
            if v.contains('\n') {
                v.lines().map(str::trim).for_each(&mut add);
            }
        }
        // Longest first, so a value containing another is replaced whole.
        pats.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        pats.dedup_by(|a, b| a.0 == b.0);
        let ac = (!pats.is_empty())
            .then(|| {
                aho_corasick::AhoCorasick::builder()
                    .match_kind(aho_corasick::MatchKind::LeftmostLongest)
                    .build(pats.iter().map(|p| &p.0))
                    .ok()
            })
            .flatten();
        Redactor { ac, names: pats.into_iter().map(|p| p.1).collect() }
    }

    pub fn redact(&self, s: &str) -> String {
        let Some(ac) = &self.ac else { return s.to_string() };
        let mut out = String::with_capacity(s.len());
        let mut last = 0;
        for m in ac.find_iter(s) {
            out.push_str(&s[last..m.start()]);
            out.push_str(&format!("[secret:{}]", self.names[m.pattern().as_usize()]));
            last = m.end();
        }
        out.push_str(&s[last..]);
        out
    }

    fn pipe<R: Read, W: Write>(&self, r: R, mut w: W) {
        let mut br = std::io::BufReader::new(r);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match br.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let _ = w.write_all(self.redact(&String::from_utf8_lossy(&buf)).as_bytes());
                    let _ = w.flush();
                }
            }
        }
    }
}

// ---------------------------------------------------------------- CLI

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Fetch the stage's secrets from the source (e.g. AWS Secrets Manager) into the encrypted
    /// store on this machine. Other people's personal secrets are never fetched.
    Sync {
        #[arg(long)]
        stage: Vec<String>,
        /// Every stage in the policy.
        #[arg(long)]
        all: bool,
        /// Only list the names each stage would get (reads no value, writes nothing).
        #[arg(long)]
        dry_run: bool,
    },
    /// Names on this machine per stage (never values), when they were synced, and the policy.
    List {
        #[arg(long)]
        stage: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Print one value (people only, at a terminal).
    Get {
        name: String,
        #[arg(long)]
        stage: Option<String>,
    },
    /// Store a value only on this machine (kept across syncs), read from stdin.
    Set {
        name: String,
        #[arg(long)]
        stage: Option<String>,
    },
    /// Remove a value stored with `set`.
    Unset {
        name: String,
        #[arg(long)]
        stage: Option<String>,
    },
    /// Let agents use the working copy of .gittem/secrets.yaml before it is merged (people only).
    Trust,
    /// Who used which secrets, when (agents and you).
    Log {
        #[arg(long, default_value_t = 30)]
        last: usize,
    },
    /// Write the stage's variables to a file for a program that only reads .env files (people
    /// only; prefer gm run). The file is written 0600; delete it when done.
    Export {
        #[arg(long)]
        stage: Option<String>,
        #[arg(long)]
        out: PathBuf,
    },
}

fn person_only(what: &str) -> Result<()> {
    if let Some(a) = detect_agent() {
        bail!("{what} is for people, not agents ({a} detected); agents use secrets through gm run");
    }
    Ok(())
}

pub async fn cli(root: &Path, cmd: Cmd) -> Result<i32> {
    match cmd {
        Cmd::Sync { stage, all, dry_run } => {
            let (p, from) = load_policy(root, detect_agent().is_some())?;
            let stages = if all {
                p.stages.clone()
            } else if stage.is_empty() {
                vec![p.default_stage()]
            } else {
                stage
            };
            for s in &stages {
                if !p.stages.is_empty() && !p.stages.contains(s) {
                    bail!("{s} isn't a stage in {POLICY_FILE} ({})", p.stages.join(", "));
                }
            }
            if from == PolicyFrom::Working {
                eprintln!(
                    "note: {POLICY_FILE} has changes not on the default branch; agents keep using the reviewed one"
                );
            }
            if dry_run {
                for r in sync_opts(root, &p, &stages, detect_agent(), true).await? {
                    let skipped: Vec<String> = r.skipped.iter().map(|(k, n)| format!("{n} {k}")).collect();
                    println!("{}: would get {} names (skipped: {})", r.stage, r.synced, skipped.join(", "));
                    for n in &r.names {
                        println!("  {n}");
                    }
                }
                return Ok(0);
            }
            for r in sync(root, &p, &stages, detect_agent()).await? {
                let skipped: Vec<String> = r.skipped.iter().map(|(k, n)| format!("{n} {k}")).collect();
                println!(
                    "✓ {}: {} secrets synced in {:.1}s (skipped: {})",
                    r.stage,
                    r.synced,
                    r.ms as f64 / 1000.0,
                    if skipped.is_empty() { "none".into() } else { skipped.join(", ") }
                );
                if !r.failed.is_empty() {
                    println!(
                        "· {} couldn't be read (no access?): {}",
                        r.failed.len(),
                        r.failed.iter().take(8).cloned().collect::<Vec<_>>().join(", ")
                    );
                }
            }
            println!("Run commands with them: gm run -- <command>   (stored encrypted, key in the {})", keystore());
            Ok(0)
        }
        Cmd::List { stage, json } => {
            let (p, from) = load_policy(root, false)?;
            let stages = stage
                .map(|s| vec![s])
                .unwrap_or_else(|| if p.stages.is_empty() { vec![p.default_stage()] } else { p.stages.clone() });
            if json {
                let v: Vec<_> = stages.iter().filter_map(|s| read_meta(root, s)).collect();
                println!(
                    "{}",
                    serde_json::to_string_pretty(
                        &serde_json::json!({ "policy": from, "keystore": keystore(), "stages": v })
                    )?
                );
                return Ok(0);
            }
            println!(
                "policy: {}",
                match &from {
                    PolicyFrom::Reviewed(r) => format!("reviewed ({r})"),
                    PolicyFrom::Trusted => "trusted working copy".into(),
                    PolicyFrom::Working => "working copy, not reviewed (agents can't use it)".into(),
                }
            );
            for s in stages {
                match read_meta(root, &s) {
                    Some(m) => {
                        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
                        m.names.values().for_each(|n| *by.entry(n.kind.as_str()).or_insert(0) += 1);
                        let kinds: Vec<String> = by.iter().map(|(k, n)| format!("{n} {k}")).collect();
                        println!(
                            "\n{s}: {} names, synced {} ({})",
                            m.names.len(),
                            m.synced_at.map(crate::sysdetect::fmt_ms_date).unwrap_or_else(|| "never".into()),
                            kinds.join(", ")
                        );
                        let names: Vec<&String> = m.names.keys().collect();
                        for chunk in names.chunks(4) {
                            println!("  {}", chunk.iter().map(|n| format!("{n:<34}")).collect::<String>().trim_end());
                        }
                    }
                    None => println!("\n{s}: not synced (gm secrets sync --stage {s})"),
                }
            }
            Ok(0)
        }
        Cmd::Get { name, stage } => {
            person_only("gm secrets get")?;
            let (p, _) = load_policy(root, false)?;
            let stage = stage.unwrap_or_else(|| p.default_stage());
            let items = read_items(root, &stage)?;
            let i = items.get(&name).ok_or_else(|| anyhow!("no {name} in {stage}"))?;
            audit(root, &None, "get", &stage, &name, 1, true);
            println!("{}", i.value);
            Ok(0)
        }
        Cmd::Set { name, stage } => {
            person_only("gm secrets set")?;
            let (p, _) = load_policy(root, false)?;
            let stage = stage.unwrap_or_else(|| p.default_stage());
            let mut v = String::new();
            std::io::stdin().read_to_string(&mut v)?;
            let v = v.trim_end_matches(['\n', '\r']).to_string();
            let mut items = read_items(root, &stage)?;
            items.insert(name.clone(), Item { value: v, from: "local".into(), kind: "local".into() });
            let meta = read_meta(root, &stage).unwrap_or(Meta {
                stage: stage.clone(),
                source: "local".into(),
                ..Default::default()
            });
            write_items(root, &stage, &items, meta)?;
            audit(root, &None, "set", &stage, &name, 1, true);
            println!("✓ {name} stored for {stage} on this machine");
            Ok(0)
        }
        Cmd::Unset { name, stage } => {
            person_only("gm secrets unset")?;
            let (p, _) = load_policy(root, false)?;
            let stage = stage.unwrap_or_else(|| p.default_stage());
            let mut items = read_items(root, &stage)?;
            if items.get(&name).is_none_or(|i| i.kind != "local") {
                bail!("{name} isn't a local value in {stage}");
            }
            items.remove(&name);
            write_items(root, &stage, &items, read_meta(root, &stage).unwrap_or_default())?;
            audit(root, &None, "unset", &stage, &name, 1, true);
            println!("✓ removed {name} from {stage}");
            Ok(0)
        }
        Cmd::Trust => {
            person_only("gm secrets trust")?;
            let text = std::fs::read_to_string(root.join(POLICY_FILE)).context("no .gittem/secrets.yaml")?;
            serde_yaml_ng::from_str::<Policy>(&text).context("reading .gittem/secrets.yaml")?;
            std::fs::create_dir_all(dir(root))?;
            write_private(&dir(root).join("trusted-policy"), hash(&text).as_bytes())?;
            audit(root, &None, "trust", "", &hash(&text), 0, true);
            println!("✓ agents here now use this copy of {POLICY_FILE}, until it changes");
            Ok(0)
        }
        Cmd::Log { last } => {
            for e in read_audit(root, last) {
                println!(
                    "{}  {:<18} {:<6} {:<12} {:>4} names  {}{}",
                    crate::sysdetect::fmt_ms_date(e.at),
                    e.who,
                    e.action,
                    e.stage,
                    e.names,
                    if e.allowed { "" } else { "DENIED " },
                    e.detail
                );
            }
            Ok(0)
        }
        Cmd::Export { stage, out } => {
            person_only("gm secrets export")?;
            let (p, _) = load_policy(root, false)?;
            let stage = stage.unwrap_or_else(|| p.default_stage());
            let target = if out.is_absolute() { out.clone() } else { std::env::current_dir()?.join(&out) };
            let (items, app) = env_for(root, &p, &stage, target.parent().unwrap_or(root))?;
            let mut s = format!(
                "# written by gm secrets export ({stage}{}); prefer `gm run`, and delete this file when done\n",
                app.map(|a| format!(", {a}")).unwrap_or_default()
            );
            for (k, i) in &items {
                s.push_str(&format!(
                    "{k}=\"{}\"\n",
                    i.value.replace('\\', "\\\\").replace('"', "\\\"").replace('$', "$$").replace('\n', "\\n")
                ));
            }
            write_private(&target, s.as_bytes())?;
            audit(root, &None, "export", &stage, &target.to_string_lossy(), items.len(), true);
            println!("✓ {} variables written to {} (0600)", items.len(), target.display());
            Ok(0)
        }
    }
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

    /// Agents read the policy as merged on origin, whether or not the clone knows origin/HEAD
    /// (with it, the default branch comes back as `origin/main`).
    #[test]
    fn reviewed_policy_is_origins() {
        let base = std::env::temp_dir().join(format!("gm-reviewed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (origin, work) = (base.join("origin.git"), base.join("work"));
        std::fs::create_dir_all(&work).unwrap();
        let sh = |dir: &Path, args: &[&str]| {
            let ok = Command::new(crate::sysdetect::git())
                .arg("-C")
                .arg(dir)
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        sh(&base, &["init", "-q", "--bare", origin.to_str().unwrap()]);
        sh(&work, &["init", "-q"]);
        std::fs::create_dir_all(work.join(".gittem")).unwrap();
        std::fs::write(work.join(POLICY_FILE), "stages: [development]\n").unwrap();
        sh(&work, &["add", "."]);
        sh(&work, &["commit", "-qm", "policy"]);
        // Only local so far: not reviewed.
        assert!(reviewed_policy(&work).is_none());
        sh(&work, &["remote", "add", "origin", origin.to_str().unwrap()]);
        sh(&work, &["push", "-q", "origin", "main"]);
        sh(&work, &["fetch", "-q", "origin"]);
        assert_eq!(reviewed_policy(&work).map(|(_, r)| r).as_deref(), Some("origin/main"));
        sh(&work, &["remote", "set-head", "origin", "main"]);
        assert_eq!(reviewed_policy(&work).map(|(_, r)| r).as_deref(), Some("origin/main"));
        let _ = std::fs::remove_dir_all(&base);
    }

    fn policy() -> Policy {
        serde_yaml_ng::from_str(
            r#"
stages: [development, test, production]
skip_tags: { PullScope: ci-only }
personal:
  - match: '^{STAGE}_DB_(?P<cluster>ADMIN|METRICS)_(?P<field>USERNAME|PASSWORD)_(?P<user>[A-Za-z0-9_-]+)$'
    as: 'DB_{cluster}_EMPLOYEE_{field}'
apps:
  - path: web
    strip_prefix: WEB_
    share: [API_KEY]
agents:
  deny: ['PAYMENTS_*']
"#,
        )
        .unwrap()
    }

    #[test]
    fn placing_names() {
        let p = policy();
        let none = BTreeMap::new();
        let me = Some("ana_example_com");
        let keep = |n: &str| match place(&p, "development", n, &none, me, false) {
            Place::Keep { name, kind, alias } => format!("{name}|{kind}|{}", alias.unwrap_or_default()),
            Place::Skip(w) => format!("skip:{w}"),
        };
        assert_eq!(keep("DEVELOPMENT_API_KEY"), "API_KEY|stage|");
        assert_eq!(keep("SENTRY_ORG"), "SENTRY_ORG|shared|");
        assert_eq!(keep("PRODUCTION_API_KEY"), "skip:other stage");
        assert_eq!(keep("lambda/config"), "skip:name");
        assert_eq!(
            keep("DEVELOPMENT_DB_ADMIN_PASSWORD_ana_example_com"),
            "DB_ADMIN_PASSWORD_ANA_EXAMPLE_COM|personal|DB_ADMIN_EMPLOYEE_PASSWORD"
        );
        assert_eq!(keep("DEVELOPMENT_DB_ADMIN_PASSWORD_bob_example_com"), "skip:someone else's");
        assert_eq!(
            keep("DEVELOPMENT_DB_METRICS_USERNAME_ana-example_com"),
            "DB_METRICS_USERNAME_ANA-EXAMPLE_COM|personal|DB_METRICS_EMPLOYEE_USERNAME"
        );
        let ci_only: BTreeMap<String, String> = [("PullScope".to_string(), "ci-only".to_string())].into();
        assert_eq!(place(&p, "development", "DEVELOPMENT_MIGRATE_PW", &ci_only, me, false), Place::Skip("ci-only"));
        assert!(matches!(place(&p, "development", "DEVELOPMENT_MIGRATE_PW", &ci_only, me, true), Place::Keep { .. }));
        // No caller identity: nobody's personal secrets.
        assert_eq!(
            place(&p, "development", "DEVELOPMENT_DB_ADMIN_PASSWORD_ana_example_com", &none, None, false),
            Place::Skip("someone else's")
        );
    }

    #[test]
    fn redacting() {
        let mut items = BTreeMap::new();
        let it = |v: &str| Item { value: v.into(), from: "x".into(), kind: "stage".into() };
        items.insert("TOKEN".into(), it("tok_1234567890"));
        items.insert("TOKEN_LONG".into(), it("tok_1234567890_extra"));
        items.insert("PORT".into(), it("5432"));
        items.insert("KEY".into(), it("-----BEGIN KEY-----\nAAAABBBBCCCCDDDD\n-----END KEY-----"));
        let r = Redactor::new(&items);
        assert_eq!(
            r.redact("a tok_1234567890 b tok_1234567890_extra c 5432"),
            "a [secret:TOKEN] b [secret:TOKEN_LONG] c 5432"
        );
        assert_eq!(r.redact("line AAAABBBBCCCCDDDD\n"), "line [secret:KEY]\n");
        assert_eq!(r.redact("Basic dG9rXzEyMzQ1Njc4OTA="), "Basic [secret:TOKEN]=");
    }

    #[test]
    fn apps_split_and_sealing() {
        let p = policy();
        let mut items = BTreeMap::new();
        let it = |v: &str| Item { value: v.into(), from: "x".into(), kind: "stage".into() };
        items.insert("WEB_PUBLIC_URL".to_string(), it("u"));
        items.insert("API_KEY".to_string(), it("k"));
        items.insert("DB_URL".to_string(), it("d"));
        let (rootset, app) = scope(items.clone(), &p, "development", "");
        assert_eq!(app, None);
        assert_eq!(rootset.keys().cloned().collect::<Vec<_>>(), vec!["API_KEY", "DB_URL"]);
        let (web, app) = scope(items.clone(), &p, "development", "web/src");
        assert_eq!(app.as_deref(), Some("web"));
        assert_eq!(web.keys().cloned().collect::<Vec<_>>(), vec!["API_KEY", "PUBLIC_URL"]);
        let key = [7u8; 32];
        let blob = seal(&key, "development", b"DB_URL=secret-value").unwrap();
        assert!(!String::from_utf8_lossy(&blob).contains("secret-value"));
        assert_eq!(open(&key, "development", &blob).unwrap(), b"DB_URL=secret-value");
        assert!(open(&key, "production", &blob).is_none(), "a stage's file can't be passed off as another's");
        assert!(open(&[8u8; 32], "development", &blob).is_none());
    }
}
