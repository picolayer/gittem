//! GitHub, as every part of gittem reads it: one client that counts what it sends, asks whether
//! an answer changed before reading it again, keeps under GitHub's limits, and waits when told to.
//!
//! Reads go out as the hub's accounts in turn. A person's own sign-in is shared with their `gh`
//! and other tools, so reports of hundreds of reads leave part of its limit alone.

mod apps;
mod kept;
mod meter;

use std::fmt;
use std::path::Path;
use std::sync::{Arc, LazyLock, OnceLock};
use std::time::Duration;

use reqwest::header::HeaderMap;
use serde_json::{Value, json};

pub use apps::{APPS, Wanted};
use kept::{Answer, Kept};
use meter::{Go, Meter, Said, Stop};
pub use meter::{Kind, Limit, Need, Usage};

use crate::forge::RepoRef;
use crate::sysdetect::now_ms;

/// Requests in flight at once: GitHub allows 100, shared with the account's other tools.
const AT_ONCE: usize = 50;

static METER: LazyLock<Arc<Meter>> = LazyLock::new(Default::default);
static KEPT: LazyLock<Arc<Kept>> =
    LazyLock::new(|| Arc::new(Kept::new(crate::sysdetect::gittem_dir().join("cache/github"))));
static IN_FLIGHT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(AT_ONCE);

/// What this process has used of GitHub's limits, per account.
pub fn usage() -> Vec<Usage> {
    METER.usage(now_ms())
}

/// Who a request goes out as.
#[derive(Clone)]
struct Account {
    /// Names it in the meter.
    id: String,
    kind: Kind,
    /// Names its answers on disk: another account may not see the same.
    sees: String,
    /// Where the sign-in comes from: `env`, `gh` or `app`.
    source: &'static str,
    token: String,
}

/// A repository on GitHub, and the accounts to read it with.
#[derive(Clone)]
pub struct GitHub(Arc<Inner>);

struct Inner {
    repo: RepoRef,
    api: String,
    graphql: String,
    http: reqwest::Client,
    accounts: Vec<Account>,
    what: &'static str,
    need: Need,
    meter: Arc<Meter>,
    kept: Arc<Kept>,
    /// The first read that a limit stopped.
    stopped: OnceLock<String>,
}

#[derive(Debug)]
enum Failed {
    /// Not sent, or refused, for the number of requests.
    Limit(Stop),
    /// This account can't see it: another may.
    Access(String),
    Other(String),
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let left = |until: u64| match until.saturating_sub(now_ms()).div_ceil(60_000) {
            0 | 1 => "in a minute".to_string(),
            m => format!("in {m} min"),
        };
        match self {
            Failed::Limit(Stop::Refused(until)) => {
                write!(f, "GitHub's request limit is reached; gittem asks again {}", left(*until))
            }
            Failed::Limit(Stop::Kept { left: n, until }) => write!(
                f,
                "this hour's GitHub limit has {n} requests left, which gittem leaves for you and for smaller reads; \
                 it starts over {}",
                left(*until)
            ),
            Failed::Access(m) | Failed::Other(m) => write!(f, "GitHub: {m}"),
        }
    }
}

/// How far an answer read before can be used again.
enum Reuse {
    /// Ask whether it changed.
    IfUnchanged,
    /// It can't change.
    Always,
}

impl GitHub {
    /// GitHub for the project at `path`, to read it for `what` (`pull requests`, `CI report`).
    pub async fn open(path: &Path, what: &'static str, need: Need) -> Result<Self, String> {
        let p = path.to_path_buf();
        let repo = tokio::task::spawn_blocking(move || crate::forge::detect(&p))
            .await
            .ok()
            .flatten()
            .ok_or("the project's `origin` isn't on GitHub")?;
        Self::of(repo, what, need).await
    }

    pub async fn of(repo: RepoRef, what: &'static str, need: Need) -> Result<Self, String> {
        let accounts = accounts(&repo).await;
        if accounts.is_empty() {
            return Err(if repo.host == "github.com" {
                "Not signed in to GitHub: run `gh auth login`, or set GITHUB_TOKEN for the hub.".into()
            } else {
                format!("Not signed in to {0}: run `gh auth login --hostname {0}`.", repo.host)
            });
        }
        let (api, graphql) = if repo.host == "github.com" {
            (api_of(&repo.host), format!("{}/graphql", api_of(&repo.host)))
        } else {
            (api_of(&repo.host), format!("https://{}/api/graphql", repo.host))
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .user_agent("gittem (https://gittem.com)")
            .build()
            .map_err(|e| e.to_string())?;
        let (meter, kept) = (METER.clone(), KEPT.clone());
        Ok(Self(Arc::new(Inner {
            repo,
            api,
            graphql,
            http,
            accounts,
            what,
            need,
            meter,
            kept,
            stopped: OnceLock::new(),
        })))
    }

    pub fn repo(&self) -> &RepoRef {
        &self.0.repo
    }

    /// Where the first account's sign-in comes from: `env`, `gh` or `app`; never the token.
    pub fn source(&self) -> &'static str {
        self.0.accounts.first().map_or("", |a| a.source)
    }

    /// `owner/name`.
    pub fn owner_name(&self) -> String {
        format!("{}/{}", self.0.repo.owner, self.0.repo.name)
    }

    /// Read `path` of the repository (`/actions/runs?per_page=100`).
    pub async fn get(&self, path: &str) -> Result<Value, String> {
        self.read(path, path, Reuse::IfUnchanged).await.and_then(parse_slim)
    }

    /// [`Self::get`] for what may be turned off or out of the accounts' reach: None then.
    pub async fn get_if_allowed(&self, path: &str) -> Result<Option<Value>, String> {
        match self.try_read(path, path, Reuse::IfUnchanged).await {
            Ok(b) => parse_slim(b).map(Some),
            Err(Failed::Access(_)) => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    /// [`Self::get`] for what can't change once it can be read, as `version` of it.
    pub async fn get_fixed(&self, path: &str, version: u64) -> Result<Value, String> {
        self.read(path, &format!("{path}#{version}"), Reuse::Always).await.and_then(parse_slim)
    }

    /// The jobs of a run: a finished attempt's don't change.
    pub async fn jobs(&self, run: &Value) -> Result<Value, String> {
        let path = format!("/actions/runs/{}/jobs?per_page=100", run["id"].as_u64().unwrap_or(0));
        match (run["status"].as_str(), run["run_attempt"].as_u64()) {
            (Some("completed"), Some(attempt)) => self.get_fixed(&path, attempt).await,
            _ => self.get(&path).await,
        }
    }

    /// An error when a limit stopped any read of this client: a report that skips what it couldn't
    /// read must not pass for the whole. What was read is kept, so asking again goes on from there.
    pub fn whole(&self) -> Result<(), String> {
        self.0.stopped.get().map_or(Ok(()), |e| Err(format!("only a part was read: {e}")))
    }

    /// The log of a finished job.
    pub async fn log(&self, job: u64) -> Result<String, String> {
        // A redirect to storage: reqwest drops the token when the host changes.
        let path = format!("/actions/jobs/{job}/logs");
        let b = self.read(&path, &path, Reuse::Always).await?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }

    async fn read(&self, path: &str, key: &str, reuse: Reuse) -> Result<Vec<u8>, String> {
        self.try_read(path, key, reuse).await.map_err(|e| e.to_string())
    }

    async fn try_read(&self, path: &str, key: &str, reuse: Reuse) -> Result<Vec<u8>, Failed> {
        let url = format!("{}/repos/{}{path}", self.0.api, self.owner_name());
        let key = format!("{}/repos/{}{key}", self.0.api, self.owner_name());
        self.each(|a| self.read_as(a, &url, &key, &reuse)).await
    }

    /// Ask GraphQL. `errors` beside `data` are the caller's to judge.
    pub async fn graphql(&self, query: &str, vars: &Value) -> Result<Value, String> {
        let body = json!({ "query": query, "variables": vars });
        self.each(|a| self.graphql_as(a, &body)).await.map_err(|e| e.to_string())
    }

    /// Try each account in turn, until one may read it. One app's used-up limit passes to the
    /// next app, but never to the person's own.
    async fn each<'a, T, F>(&'a self, ask: impl Fn(&'a Account) -> F) -> Result<T, Failed>
    where
        F: Future<Output = Result<T, Failed>>,
    {
        let mut limit = None;
        let mut access = None;
        for a in &self.0.accounts {
            if a.kind == Kind::Person && limit.is_some() {
                break;
            }
            match ask(a).await {
                Err(e @ Failed::Limit(_)) => limit = limit.or(Some(e)),
                Err(e @ Failed::Access(_)) => access = Some(e),
                r => return r,
            }
        }
        if let Some(e) = &limit {
            let _ = self.0.stopped.set(e.to_string());
        }
        Err(limit.or(access).unwrap_or_else(|| Failed::Other("no account to read it with".into())))
    }

    async fn read_as(&self, a: &Account, url: &str, key: &str, reuse: &Reuse) -> Result<Vec<u8>, Failed> {
        let i = &self.0;
        let known = {
            let (kept, sees, key) = (i.kept.clone(), a.sees.clone(), key.to_string());
            tokio::task::spawn_blocking(move || kept.get(&sees, &key)).await.ok().flatten()
        };
        if let (Some(k), Reuse::Always) = (&known, reuse) {
            i.meter.reused(&a.id);
            return Ok(k.body.clone());
        }
        let mut last = Failed::Other(String::new());
        // Connections drop and GitHub answers 5xx now and then under many reads.
        for attempt in 0..3u64 {
            tokio::time::sleep(Duration::from_millis(1500 * attempt * attempt)).await;
            let mut rq = i.http.get(url).bearer_auth(&a.token).header("Accept", "application/vnd.github+json");
            if let Some(k) = known.as_ref().filter(|k| !k.etag.is_empty()) {
                rq = rq.header("If-None-Match", &k.etag);
            }
            let (status, headers, body) = match self.send(a, "core", rq).await {
                Ok(r) => r,
                Err(e @ Failed::Limit(_)) => return Err(e),
                Err(e) => {
                    last = e;
                    continue;
                }
            };
            match status {
                304 if known.is_some() => return Ok(known.map(|k| k.body).unwrap_or_default()),
                200..=299 => {
                    let etag = headers.get("etag").and_then(|h| h.to_str().ok()).unwrap_or("").to_string();
                    if !etag.is_empty() || matches!(reuse, Reuse::Always) {
                        let answer = Answer { etag, body: body.clone() };
                        let (kept, sees, key) = (i.kept.clone(), a.sees.clone(), key.to_string());
                        let _ = tokio::task::spawn_blocking(move || kept.put(&sees, &key, &answer)).await;
                    }
                    return Ok(body);
                }
                500.. => last = Failed::Other(message(&body).unwrap_or_else(|| format!("HTTP {status}"))),
                _ => {
                    let m = message(&body).unwrap_or_else(|| format!("HTTP {status}"));
                    return Err(if matches!(status, 401 | 403 | 404) { Failed::Access(m) } else { Failed::Other(m) });
                }
            }
        }
        Err(last)
    }

    async fn graphql_as(&self, a: &Account, body: &Value) -> Result<Value, Failed> {
        let i = &self.0;
        let rq = i.http.post(&i.graphql).bearer_auth(&a.token).timeout(Duration::from_secs(20)).json(body);
        let (status, _, body) = self.send(a, "graphql", rq).await?;
        let v: Value = serde_json::from_slice(&body).map_err(|_| Failed::Other(format!("HTTP {status}")))?;
        if let Some(m) = v["message"].as_str() {
            let m = m.to_string();
            return Err(if matches!(status, 401 | 403) { Failed::Access(m) } else { Failed::Other(m) });
        }
        // An app that isn't installed on the repository, or may not read a part of it.
        match denied(&v) {
            Some(m) if a.kind == Kind::App && i.accounts.len() > 1 => Err(Failed::Access(m.to_string())),
            _ => Ok(v),
        }
    }

    /// Send a request when the account's limits allow it, and learn from the answer.
    async fn send(
        &self,
        a: &Account,
        resource: &'static str,
        rq: reqwest::RequestBuilder,
    ) -> Result<(u16, HeaderMap, Vec<u8>), Failed> {
        let i = &self.0;
        loop {
            match i.meter.ask(&a.id, resource, i.need, 1, i.what, now_ms()) {
                Go::Now => break,
                Go::In(ms) => tokio::time::sleep(Duration::from_millis(ms)).await,
                Go::Not(stop) => return Err(Failed::Limit(stop)),
            }
        }
        let _one = IN_FLIGHT.acquire().await;
        let lost = |e: reqwest::Error| {
            let cause = std::error::Error::source(&e).map(|c| format!(" ({c})")).unwrap_or_default();
            Failed::Other(format!("{}{cause}", e.without_url()))
        };
        let r = rq.send().await.map_err(lost)?;
        let (status, headers) = (r.status().as_u16(), r.headers().clone());
        let body = r.bytes().await.map_err(lost)?.to_vec();
        let said = said(status, &headers, resource, &body);
        if let Some((until, news)) = i.meter.learn(&a.id, resource, &said, now_ms()) {
            if news {
                tracing::warn!(
                    "GitHub refused a read for {} as {}: {}; waiting {} s",
                    i.what,
                    a.id,
                    said.message.as_deref().unwrap_or("too many requests"),
                    until.saturating_sub(now_ms()) / 1000
                );
            }
            return Err(Failed::Limit(Stop::Refused(until)));
        }
        Ok((status, headers, body))
    }

    /// A client for a GitHub in a test, with a meter and kept answers of its own.
    #[cfg(test)]
    pub fn test(api: &str, accounts: &[(&str, Kind)], need: Need) -> Self {
        let dir = std::env::temp_dir().join(format!("gm-github-{}", uuid::Uuid::new_v4()));
        let meter = Arc::new(Meter::default());
        let accounts = accounts
            .iter()
            .map(|(id, kind)| {
                meter.name(id, id, *kind);
                Account { id: id.to_string(), kind: *kind, sees: id.to_string(), source: "gh", token: id.to_string() }
            })
            .collect();
        Self(Arc::new(Inner {
            repo: crate::forge::parse_remote("https://github.com/o/r").unwrap(),
            api: api.to_string(),
            graphql: format!("{api}/graphql"),
            http: reqwest::Client::new(),
            accounts,
            what: "test",
            need,
            meter,
            kept: Arc::new(Kept::new(dir)),
            stopped: OnceLock::new(),
        }))
    }
}

/// The REST API of a GitHub.
fn api_of(host: &str) -> String {
    if host == "github.com" { "https://api.github.com".into() } else { format!("https://{host}/api/v3") }
}

/// The accounts to read `repo` with, in the order to use them: the apps installed on it, then the
/// person's own sign-in.
async fn accounts(repo: &RepoRef) -> Vec<Account> {
    let mut out: Vec<Account> = APPS
        .on(repo)
        .await
        .into_iter()
        .map(|(app, installation, token)| {
            let id = format!("app:{}:{}:{installation}", app.host, app.id);
            METER.name(&id, &format!("the GitHub App {} of {}", app.name, app.owner), Kind::App);
            Account { sees: id.clone(), id, kind: Kind::App, source: "app", token }
        })
        .collect();
    let host = repo.host.clone();
    let person = tokio::task::spawn_blocking(move || crate::forge::github_token(&host)).await.ok().flatten();
    if let Some((token, source)) = person {
        let host = &repo.host;
        let id = format!("person:{host}");
        METER.name(&id, &format!("your sign-in to {host}"), Kind::Person);
        // By the token: someone else may sign in.
        let sees = blake3::hash(token.as_bytes()).to_hex()[..16].to_string();
        out.push(Account { id, kind: Kind::Person, sees, source, token });
    }
    out
}

/// What a GraphQL answer says the account may not read: a part it has no permission for, or the
/// repository itself. A pull request that isn't there is missing for every account.
fn denied(v: &Value) -> Option<&str> {
    let e = v["errors"].as_array()?.iter().find(|e| match e["type"].as_str() {
        Some("FORBIDDEN") => true,
        Some("NOT_FOUND") => e["path"].as_array().is_none_or(|p| p.len() < 2),
        _ => false,
    })?;
    e["message"].as_str()
}

fn parse(body: Vec<u8>) -> Result<Value, String> {
    serde_json::from_slice(&body).map_err(|e| format!("GitHub: {e}"))
}

fn parse_slim(b: Vec<u8>) -> Result<Value, String> {
    let mut v = parse(b)?;
    slim(&mut v);
    Ok(v)
}

/// Drop what nothing here reads from a REST answer. A list of runs repeats two whole repositories
/// in each, with 40 links apiece: a month of a busy repository's runs took gigabytes.
fn slim(v: &mut Value) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(slim),
        Value::Object(o) => {
            o.retain(|k, _| {
                k == "html_url" || !(k.ends_with("_url") || matches!(k.as_str(), "node_id" | "gravatar_id" | "_links"))
            });
            for (k, x) in o.iter_mut() {
                if matches!(k.as_str(), "repository" | "head_repository" | "repo")
                    && let Value::Object(r) = x
                {
                    r.retain(|k, _| matches!(k.as_str(), "id" | "name" | "full_name" | "default_branch" | "html_url"));
                } else {
                    slim(x);
                }
            }
        }
        _ => {}
    }
}

fn message(body: &[u8]) -> Option<String> {
    serde_json::from_slice::<Value>(body).ok()?["message"].as_str().map(String::from)
}

fn said(status: u16, h: &HeaderMap, resource: &str, body: &[u8]) -> Said {
    let text = |k: &str| h.get(k).and_then(|v| v.to_str().ok());
    let n = |k: &str| text(k).and_then(|v| v.trim().parse::<u64>().ok());
    let limit = n("x-ratelimit-limit").zip(n("x-ratelimit-remaining")).zip(n("x-ratelimit-reset")).map(
        |((limit, remaining), reset)| Limit {
            limit,
            remaining,
            used: n("x-ratelimit-used").unwrap_or(limit.saturating_sub(remaining)),
            resets_at: reset * 1000,
        },
    );
    let message = if status >= 400 {
        message(body)
    } else if resource == "graphql" {
        // GraphQL refuses in a 200, by the error's type.
        serde_json::from_slice::<Value>(body).ok().and_then(|v| {
            v["errors"]
                .as_array()?
                .iter()
                .any(|e| matches!(e["type"].as_str(), Some("RATE_LIMITED" | "RATE_LIMIT")))
                .then(|| "API rate limit exceeded".to_string())
        })
    } else {
        None
    };
    Said {
        status,
        resource: text("x-ratelimit-resource").map(String::from),
        limit,
        retry_after_s: n("retry-after"),
        message,
    }
}

#[cfg(test)]
mod tests;
