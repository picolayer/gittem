//! GitHub Apps an organization (or a person) made for its hub: each has a request limit of its
//! own, apart from anyone's sign-in, and reads only the repositories it is installed on.
//!
//! gittem has no app of its own to install: an app's key has to stay with who runs it, so each
//! hub makes one from a manifest, with read access, and keeps the key in a file only its owner
//! can read.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use base64::Engine;
use base64::prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::forge::RepoRef;

/// GitHub keeps a manifest's code for an hour.
const PENDING: Duration = Duration::from_secs(3600);
/// How long "not installed there" is believed: someone may be installing it now.
const ABSENT: Duration = Duration::from_secs(60);
/// A token is renewed this long before it ends.
const EARLY: Duration = Duration::from_secs(300);
/// GitHub's longest app name.
const NAME_MOST: usize = 34;

/// What an app may do: read what gittem shows, and nothing else.
const PERMISSIONS: &[&str] = &[
    "actions",
    "checks",
    // Which commits landed between two CI runs.
    "contents",
    "issues",
    "metadata",
    "pull_requests",
    "statuses",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct App {
    pub id: u64,
    pub slug: String,
    pub name: String,
    pub host: String,
    /// The organization or person it belongs to.
    pub owner: String,
    /// The owner is a person and not an organization.
    pub personal: bool,
    /// Its page on GitHub.
    pub url: String,
    pub added_at: u64,
}

/// An app and where it is installed, for people.
#[derive(Debug, Clone, Serialize)]
pub struct AppView {
    #[serde(flatten)]
    pub app: App,
    /// Whether it is installed anywhere; null when GitHub couldn't be asked.
    pub installed: Option<bool>,
    pub install_url: String,
    /// Where its owner changes or deletes it.
    pub settings_url: String,
}

/// An app someone is making on GitHub.
#[derive(Debug, Clone)]
pub struct Wanted {
    pub host: String,
    pub owner: String,
    /// The owner is a person and not an organization.
    pub personal: bool,
    /// Where the hub's browser finds it (`http://127.0.0.1:7420`).
    pub origin: String,
    /// Asked for beside one the owner has.
    pub extra: bool,
}

type Installed = Option<(u64, String)>;

pub struct Apps {
    dir: PathBuf,
    /// Another API than the host's, in tests.
    api: Option<String>,
    pending: Mutex<HashMap<String, (Instant, Wanted)>>,
    /// The installation and its token, by app and repository, until a time.
    tokens: Mutex<HashMap<(u64, String), (Instant, Installed)>>,
}

pub static APPS: LazyLock<Apps> = LazyLock::new(|| Apps::new(crate::sysdetect::gittem_dir().join("github-apps"), None));

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A name GitHub or a person gave, safe in a URL's path.
fn plain(s: &str) -> bool {
    !s.is_empty() && s.len() <= 100 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

impl Apps {
    pub fn new(dir: PathBuf, api: Option<String>) -> Self {
        Self { dir, api, pending: Mutex::default(), tokens: Mutex::default() }
    }

    fn api(&self, host: &str) -> String {
        self.api.clone().unwrap_or_else(|| super::api_of(host))
    }

    pub fn list(&self) -> Vec<App> {
        std::fs::read(self.dir.join("apps.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn key_file(&self, app: &App) -> PathBuf {
        self.dir.join(format!("{}-{}.pem", app.host, app.id))
    }

    /// Start making an app: the state that names it, for [`Self::form`].
    pub fn begin(&self, w: Wanted) -> anyhow::Result<String> {
        if !plain(&w.owner) || !plain(&w.host) {
            bail!("`{}` on `{}` isn't an account on GitHub", w.owner, w.host);
        }
        if !(w.origin.starts_with("http://") || w.origin.starts_with("https://")) {
            bail!("the hub's address must start with http:// or https://");
        }
        let same = |a: &&App| a.host == w.host && a.owner.eq_ignore_ascii_case(&w.owner);
        if let Some(a) = self.list().iter().find(same).filter(|_| !w.extra) {
            bail!(
                "{} already has the app {}. Another one has a limit of its own, but GitHub's terms don't allow sharing \
                 tokens to exceed its limits, and it may suspend access for excessive use: ask for an extra one only if \
                 that is right for you",
                w.owner,
                a.name
            );
        }
        let mut raw = [0u8; 24];
        getrandom::fill(&mut raw).map_err(|e| anyhow!("{e}"))?;
        let state = BASE64_URL_SAFE_NO_PAD.encode(raw);
        let mut p = lock(&self.pending);
        p.retain(|_, (at, _)| at.elapsed() < PENDING);
        p.insert(state.clone(), (Instant::now(), w));
        Ok(state)
    }

    /// Where the browser posts the manifest, and the manifest.
    pub fn form(&self, state: &str) -> Option<(String, Value)> {
        let w = lock(&self.pending).get(state).filter(|(at, _)| at.elapsed() < PENDING)?.1.clone();
        let account = if w.personal { String::new() } else { format!("/organizations/{}", w.owner) };
        let action = format!("https://{}{account}/settings/apps/new?state={state}", w.host);
        // Names are unique on all of GitHub; the person can change it on the page.
        let number =
            1 + self.list().iter().filter(|a| a.host == w.host && a.owner.eq_ignore_ascii_case(&w.owner)).count();
        let end = if number > 1 { format!(" {number}") } else { String::new() };
        let mut name = format!("gittem {}", w.owner);
        name.truncate(NAME_MOST - end.len());
        let permissions: serde_json::Map<String, Value> =
            PERMISSIONS.iter().map(|p| (p.to_string(), json!("read"))).collect();
        let mut manifest = json!({
            "name": name + &end,
            "url": "https://gittem.com",
            "description": "Lets this gittem hub read pull requests, CI runs and issues.",
            "redirect_url": format!("{}/github-app/created", w.origin.trim_end_matches('/')),
            "setup_url": format!("{}/settings", w.origin.trim_end_matches('/')),
            "public": false,
            "default_events": [],
            "default_permissions": permissions,
            // Off: a hub on a laptop can't be reached. GitHub wants an address all the same.
            "hook_attributes": { "url": "https://example.com/unused", "active": false },
        });
        if !w.personal {
            manifest["default_permissions"]["organization_projects"] = json!("read");
        }
        Some((action, manifest))
    }

    /// GitHub made the app `state` asked for: exchange `code` for its key, and keep it.
    pub async fn created(&self, state: &str, code: &str) -> anyhow::Result<App> {
        let w = lock(&self.pending)
            .remove(state)
            .filter(|(at, _)| at.elapsed() < PENDING)
            .context("this link was used or is over an hour old, so connect the app again")?
            .1;
        if !plain(code) {
            bail!("GitHub sent no code");
        }
        let r = http()?.post(format!("{}/app-manifests/{code}/conversions", self.api(&w.host))).send().await?;
        let status = r.status();
        let v: Value = r.json().await.unwrap_or_default();
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let (Some(id), pem) = (v["id"].as_u64(), text("pem")) else {
            bail!("GitHub didn't give the app's key (HTTP {status}): {}", text("message"));
        };
        signer(&pem)?;
        let app = App {
            id,
            slug: text("slug"),
            name: text("name"),
            owner: v["owner"]["login"].as_str().unwrap_or(&w.owner).to_string(),
            personal: w.personal,
            url: text("html_url"),
            host: w.host,
            added_at: crate::sysdetect::now_ms(),
        };
        if !plain(&app.slug) || !app.url.starts_with(&format!("https://{}/", app.host)) {
            bail!("GitHub's answer doesn't name the app");
        }
        private_dir(&self.dir)?;
        crate::files::write_private(&self.key_file(&app), pem.as_bytes())?;
        let mut all = self.list();
        all.retain(|a| (a.id, &a.host) != (app.id, &app.host));
        all.push(app.clone());
        crate::files::write_private(&self.dir.join("apps.json"), &serde_json::to_vec_pretty(&all)?)?;
        Ok(app)
    }

    /// Forget an app and its key. It stays on GitHub until its owner deletes it there.
    pub fn remove(&self, id: u64) -> anyhow::Result<App> {
        let mut all = self.list();
        let at = all.iter().position(|a| a.id == id).with_context(|| format!("no app {id} on this hub"))?;
        let app = all.remove(at);
        crate::files::write_private(&self.dir.join("apps.json"), &serde_json::to_vec_pretty(&all)?)?;
        std::fs::remove_file(self.key_file(&app)).or_else(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Ok(()),
            _ => Err(e),
        })?;
        lock(&self.tokens).retain(|(app, _), _| *app != id);
        Ok(app)
    }

    pub async fn views(&self) -> Vec<AppView> {
        futures_util::future::join_all(self.list().into_iter().map(|app| async move {
            let asked = self.ask(&app, reqwest::Method::GET, "/app/installations?per_page=1").await;
            let account = if app.personal { String::new() } else { format!("/organizations/{}", app.owner) };
            AppView {
                installed: asked.ok().and_then(|v| v.as_array().map(|a| !a.is_empty())),
                install_url: format!("{}/installations/new", app.url),
                settings_url: format!("https://{}{account}/settings/apps/{}", app.host, app.slug),
                app,
            }
        }))
        .await
    }

    /// The apps installed on `repo`, each with its installation and a token for it.
    pub async fn on(&self, repo: &RepoRef) -> Vec<(App, u64, String)> {
        let mut out = Vec::new();
        for app in self.list().into_iter().filter(|a| a.host == repo.host) {
            let key = (app.id, format!("{}/{}", repo.owner, repo.name).to_lowercase());
            let known = lock(&self.tokens).get(&key).filter(|(until, _)| *until > Instant::now()).cloned();
            let found = match known {
                Some((_, found)) => found,
                None => {
                    let (keep, found) = match self.token(&app, repo).await {
                        Ok(Some((id, token, lasts))) => (lasts.saturating_sub(EARLY), Some((id, token))),
                        Ok(None) => (ABSENT, None),
                        Err(e) => {
                            tracing::warn!("the GitHub App {} can't be used: {e:#}", app.name);
                            (ABSENT, None)
                        }
                    };
                    lock(&self.tokens).insert(key, (Instant::now() + keep, found.clone()));
                    found
                }
            };
            out.extend(found.map(|(id, token)| (app, id, token)));
        }
        out
    }

    /// The app's installation on `repo` with a token and how long it lasts; None when it isn't
    /// installed there.
    async fn token(&self, app: &App, repo: &RepoRef) -> anyhow::Result<Option<(u64, String, Duration)>> {
        let at = format!("/repos/{}/{}/installation", repo.owner, repo.name);
        let v = self.ask(app, reqwest::Method::GET, &at).await?;
        let Some(id) = v["id"].as_u64() else { return Ok(None) };
        let v = self.ask(app, reqwest::Method::POST, &format!("/app/installations/{id}/access_tokens")).await?;
        let token = v["token"].as_str().context("GitHub gave no token for the installation")?.to_string();
        let lasts = v["expires_at"]
            .as_str()
            .and_then(crate::cireport::epoch)
            .map_or(0, |t| t - (crate::sysdetect::now_ms() / 1000) as i64);
        Ok(Some((id, token, Duration::from_secs(lasts.max(0) as u64))))
    }

    /// Ask GitHub as the app itself. Null for what isn't there.
    async fn ask(&self, app: &App, method: reqwest::Method, path: &str) -> anyhow::Result<Value> {
        let pem = std::fs::read_to_string(self.key_file(app)).context("its key can't be read")?;
        let jwt = jwt(app.id, &pem, (crate::sysdetect::now_ms() / 1000) as i64)?;
        let r = http()?
            .request(method, format!("{}{path}", self.api(&app.host)))
            .bearer_auth(jwt)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await?;
        let status = r.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Ok(Value::Null);
        }
        let v: Value = r.json().await?;
        if !status.is_success() {
            bail!("GitHub: {}", v["message"].as_str().unwrap_or(status.as_str()));
        }
        Ok(v)
    }
}

fn private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

fn http() -> reqwest::Result<reqwest::Client> {
    reqwest::Client::builder().timeout(Duration::from_secs(15)).user_agent("gittem (https://gittem.com)").build()
}

/// The key GitHub gives: PKCS#1 in PEM.
fn signer(pem: &str) -> anyhow::Result<ring::signature::RsaKeyPair> {
    let b64: String = pem.lines().filter(|l| !l.starts_with("-----")).map(str::trim).collect();
    let der = BASE64_STANDARD.decode(b64).context("the app's key isn't PEM")?;
    ring::signature::RsaKeyPair::from_der(&der)
        .or_else(|_| ring::signature::RsaKeyPair::from_pkcs8(&der))
        .map_err(|e| anyhow!("the app's key can't be used: {e}"))
}

/// What proves a request is the app's: good for ten minutes at most, by GitHub's rule.
fn jwt(app: u64, pem: &str, now: i64) -> anyhow::Result<String> {
    let part = |v: Value| BASE64_URL_SAFE_NO_PAD.encode(v.to_string());
    let claims = json!({ "iat": now - 60, "exp": now + 540, "iss": app.to_string() });
    let text = format!("{}.{}", part(json!({ "alg": "RS256", "typ": "JWT" })), part(claims));
    let key = signer(pem)?;
    let mut sig = vec![0; key.public().modulus_len()];
    key.sign(&ring::signature::RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), text.as_bytes(), &mut sig)
        .map_err(|_| anyhow!("the app's key can't sign"))?;
    Ok(format!("{text}.{}", BASE64_URL_SAFE_NO_PAD.encode(sig)))
}

#[cfg(test)]
mod tests;
