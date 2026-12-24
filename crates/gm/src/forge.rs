//! Forges: where a project's origin lives (GitHub today; GitLab, Bitbucket and others later).
//!
//! gittem can sit next to a forge that stays the origin ("mirror mode"): it reads the project's
//! pull requests, CI/CD runs, issues and project boards and shows them beside the code. Every
//! provider maps into the same provider-neutral types below, so the GUI, MCP tools and agents
//! don't care which forge a project uses.
//!
//! Auth never leaves the machine: the token comes from `GITHUB_TOKEN` / `GH_TOKEN` or the
//! signed-in `gh` CLI, is used only for requests to the forge, and is never returned or stored.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Value, json};

use crate::github::{GitHub, Need};

/// A project's remote on a forge.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RepoRef {
    /// `github` (later: `gitlab`, `bitbucket`, `gitea`).
    pub provider: &'static str,
    pub host: String,
    pub owner: String,
    pub name: String,
    pub web_url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangeRequest {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    /// open, draft, merged or closed.
    pub state: String,
    pub branch: String,
    pub base: String,
    pub created_at: String,
    pub updated_at: String,
    pub additions: u64,
    pub deletions: u64,
    /// approved, changes_requested, review_required or none.
    pub review: String,
    /// success, failure, pending or none: the combined checks of the last commit.
    pub checks: String,
    pub labels: Vec<String>,
    /// The last commit.
    #[serde(default)]
    pub head_sha: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PipelineRun {
    pub id: u64,
    pub workflow: String,
    pub title: String,
    pub url: String,
    pub branch: String,
    pub event: String,
    /// queued, in_progress or completed.
    pub status: String,
    /// success, failure, cancelled, skipped… when completed.
    pub conclusion: Option<String>,
    /// It failed only because no runner picked up a job: nothing in the change did.
    pub no_runner: bool,
    pub actor: String,
    pub sha: String,
    pub started_at: String,
    pub updated_at: String,
    pub number: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Issue {
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    pub created_at: String,
    pub updated_at: String,
    pub labels: Vec<String>,
    pub assignees: Vec<String>,
    pub comments: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct BoardItem {
    pub title: String,
    /// issue, pull_request or draft.
    pub kind: String,
    pub number: Option<u64>,
    pub url: Option<String>,
    /// open, closed or merged.
    pub state: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct BoardColumn {
    pub name: String,
    pub items: Vec<BoardItem>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Board {
    pub title: String,
    pub url: String,
    pub number: u64,
    pub columns: Vec<BoardColumn>,
    pub items: u64,
}

/// Everything gittem shows from the forge for one project.
#[derive(Debug, Clone, Serialize, Default)]
pub struct ForgeView {
    pub repo: Option<RepoRef>,
    /// Where the credentials came from (`env` or `gh`); never the token itself.
    pub auth: Option<&'static str>,
    /// Why the last refresh failed, or what of it couldn't be read.
    pub error: Option<String>,
    /// GitHub was read: the lists hold its answer.
    #[serde(skip)]
    pub read: bool,
    /// Whose sign-in read it: the person's login, None for a GitHub App.
    #[serde(skip)]
    pub viewer: Option<String>,
    pub fetched_at: u64,
    pub duration_ms: u64,
    pub open_pulls: Vec<ChangeRequest>,
    pub open_pulls_total: u64,
    pub recent_pulls: Vec<ChangeRequest>,
    pub runs: Vec<PipelineRun>,
    pub issues: Vec<Issue>,
    pub issues_total: u64,
    pub boards: Vec<Board>,
}

/// The forge repo of the project at `path`: its `origin` remote. A clone of a local checkout
/// (origin is a path) follows that checkout's origin.
pub fn detect(path: &Path) -> Option<RepoRef> {
    let mut url = crate::gitstate::origin(path)?;
    // A clone of a local checkout: follow its origin, a few hops at most.
    for _ in 0..3 {
        if let Some(r) = parse_remote(&url) {
            return Some(r);
        }
        let local = if url.starts_with('/') { url.clone() } else { url.strip_prefix("file://")?.to_string() };
        url = crate::gitstate::origin(Path::new(&local))?;
    }
    parse_remote(&url)
}

/// `git@github.com:o/r.git`, `ssh://git@github.com/o/r`, `https://github.com/o/r.git`.
pub fn parse_remote(url: &str) -> Option<RepoRef> {
    let rest = if let Some(r) = url.strip_prefix("git@") {
        r.replacen(':', "/", 1)
    } else {
        let r = url.split_once("://").map(|(_, r)| r)?;
        r.rsplit_once('@').map(|(_, h)| h).unwrap_or(r).to_string()
    };
    let mut parts = rest.trim_end_matches('/').trim_end_matches(".git").split('/');
    let host = parts.next()?.split(':').next()?.to_lowercase();
    let owner = parts.next()?.to_string();
    let name = parts.next()?.to_string();
    let provider = match host.as_str() {
        "github.com" => "github",
        h if h.starts_with("github.") => "github",
        // Other forges are recognized, but not read yet.
        _ => return None,
    };
    Some(RepoRef { provider, web_url: format!("https://{host}/{owner}/{name}"), host, owner, name })
}

/// The variables whose token is for `host`. `GITHUB_TOKEN` is github.com's: a remote can name any
/// host, and must not get it. An Enterprise token says nothing of its host, so `GH_HOST` has to.
fn token_vars(host: &str, gh_host: Option<&str>) -> &'static [&'static str] {
    if host == "github.com" {
        &["GITHUB_TOKEN", "GH_TOKEN"]
    } else if gh_host.is_some_and(|h| h.trim().eq_ignore_ascii_case(host)) {
        ENTERPRISE_VARS
    } else {
        &[]
    }
}

const ENTERPRISE_VARS: &[&str] = &["GH_ENTERPRISE_TOKEN", "GITHUB_ENTERPRISE_TOKEN"];

/// A GitHub token for this host: from the environment, else the `gh` CLI's sign-in to it.
pub(crate) fn github_token(host: &str) -> Option<(String, &'static str)> {
    for var in token_vars(host, std::env::var("GH_HOST").ok().as_deref()) {
        if let Ok(t) = std::env::var(var)
            && !t.trim().is_empty()
        {
            return Some((t.trim().to_string(), "env"));
        }
    }
    let mut gh = Command::new("gh");
    gh.args(["auth", "token", "--hostname", host]);
    // `gh` answers with these for any host but github.com, signed in to it or not.
    for var in ENTERPRISE_VARS {
        gh.env_remove(var);
    }
    let out = gh.output().ok()?;
    let t = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !t.is_empty()).then_some((t, "gh"))
}

/// Where GitHub credentials would come from (`env` or `gh`), without reading them out.
pub fn auth_source(host: &str) -> Option<&'static str> {
    github_token(host).map(|(_, s)| s)
}

/// Forge views per project. A view older than a minute is served as is while a fresh one is
/// fetched in the background (forges rate-limit, and a busy repo takes ~2 s to read).
#[derive(Clone)]
pub struct ForgeCache {
    entries: std::sync::Arc<Mutex<HashMap<String, (Instant, ForgeView)>>>,
    loading: std::sync::Arc<Mutex<std::collections::HashSet<String>>>,
    /// Pull requests by branch, for worktrees: (fetched, branches asked, result).
    branches: std::sync::Arc<Mutex<HashMap<String, BranchPulls>>>,
}

type BranchPulls = (Instant, Vec<String>, HashMap<String, ChangeRequest>);

const TTL: Duration = Duration::from_secs(60);

impl ForgeCache {
    pub fn new() -> Self {
        ForgeCache { entries: Default::default(), loading: Default::default(), branches: Default::default() }
    }

    /// Pull requests for these branches. Cached a minute; a stale or partial answer is served while
    /// a fresh one loads, and only the very first lookup waits for GitHub.
    pub async fn branch_pulls(
        &self,
        project: &str,
        path: &Path,
        branches: Vec<String>,
    ) -> HashMap<String, ChangeRequest> {
        let cached = self.branches.lock().unwrap().get(project).cloned();
        let key = format!("branches:{project}");
        match cached {
            Some((at, asked, m)) => {
                let covers = branches.iter().all(|b| asked.contains(b));
                if (at.elapsed() >= TTL || !covers) && self.loading.lock().unwrap().insert(key.clone()) {
                    let this = self.clone();
                    let (project, path) = (project.to_string(), path.to_path_buf());
                    tokio::spawn(async move { this.load_branches(&project, &path, branches, &key).await });
                }
                m
            }
            None => {
                if self.loading.lock().unwrap().insert(key.clone()) {
                    self.load_branches(project, path, branches, &key).await;
                }
                self.branches.lock().unwrap().get(project).map(|(_, _, m)| m.clone()).unwrap_or_default()
            }
        }
    }

    /// Read the pull requests of these branches again if what is known is older than the hub
    /// keeps it while someone uses it; 3 s at most. Returns whether they were read.
    pub async fn catch_up(&self, project: &str, path: &Path, branches: Vec<String>) -> bool {
        let late = |g: &HashMap<String, BranchPulls>| g.get(project).is_some_and(|(at, ..)| at.elapsed() > TTL * 2);
        let key = format!("branches:{project}");
        if !late(&self.branches.lock().unwrap()) || !self.loading.lock().unwrap().insert(key.clone()) {
            return false;
        }
        let (this, project, path) = (self.clone(), project.to_string(), path.to_path_buf());
        let load = tokio::spawn(async move { this.load_branches(&project, &path, branches, &key).await });
        tokio::time::timeout(Duration::from_secs(3), load).await.is_ok()
    }

    async fn load_branches(&self, project: &str, path: &Path, branches: Vec<String>, key: &str) {
        if let Ok(m) = pulls_for_branches(path, &branches).await {
            self.branches.lock().unwrap().insert(project.to_string(), (Instant::now(), branches, m));
        }
        self.loading.lock().unwrap().remove(key);
    }

    /// Every pull request known for a project without fetching: open ones, then by-branch lookups
    /// (later entries win when linking).
    pub fn known_pulls(&self, project: &str) -> Vec<ChangeRequest> {
        let mut v = self.peek(project).map(|f| f.open_pulls).unwrap_or_default();
        if let Some((_, _, m)) = self.branches.lock().unwrap().get(project) {
            v.extend(m.values().cloned());
        }
        v
    }

    /// The cached view, without fetching (None until the first fetch finished).
    pub fn peek(&self, project: &str) -> Option<ForgeView> {
        self.entries.lock().unwrap().get(project).map(|(_, v)| v.clone())
    }

    /// Read the cached view in place, without copying or fetching it.
    pub fn with<T>(&self, project: &str, f: impl FnOnce(&ForgeView) -> T) -> Option<T> {
        self.entries.lock().unwrap().get(project).map(|(_, v)| f(v))
    }

    #[cfg(test)]
    pub fn put(&self, project: &str, v: ForgeView) {
        self.entries.lock().unwrap().insert(project.into(), (Instant::now(), v));
    }

    pub async fn view(&self, project: &str, path: &Path, refresh: bool) -> ForgeView {
        let cached = self.entries.lock().unwrap().get(project).cloned();
        match cached {
            Some((at, v)) if !refresh => {
                // A failure with nothing to show is retried soon, not after a full minute.
                let ttl = if v.error.is_some() && v.open_pulls.is_empty() && v.runs.is_empty() {
                    Duration::from_secs(10)
                } else {
                    TTL
                };
                if at.elapsed() >= ttl {
                    self.spawn_refresh(project, path);
                }
                v
            }
            _ => self.load(project, path).await,
        }
    }

    /// Fetch now, in the background (e.g. when the hub starts), so the first page view is instant.
    pub fn spawn_refresh(&self, project: &str, path: &Path) {
        if !self.loading.lock().unwrap().insert(project.to_string()) {
            return;
        }
        let (me, project, path) = (self.clone(), project.to_string(), path.to_path_buf());
        tokio::spawn(async move {
            me.load(&project, &path).await;
        });
    }

    async fn load(&self, project: &str, path: &Path) -> ForgeView {
        self.loading.lock().unwrap().insert(project.to_string());
        let v = fetch(path).await;
        self.loading.lock().unwrap().remove(project);
        let mut entries = self.entries.lock().unwrap();
        let v = after(entries.get(project).map(|(_, old)| old), v);
        entries.insert(project.to_string(), (Instant::now(), v.clone()));
        v
    }
}

/// What to show after a refresh: one that failed keeps the last good data, with the error, however
/// many fail in a row; one that couldn't read the runs keeps those.
fn after(old: Option<&ForgeView>, new: ForgeView) -> ForgeView {
    let Some(old) = old.filter(|o| o.read && new.error.is_some()) else { return new };
    if new.read { ForgeView { runs: old.runs.clone(), ..new } } else { ForgeView { error: new.error, ..old.clone() } }
}

async fn fetch(path: &Path) -> ForgeView {
    let started = Instant::now();
    let p = path.to_path_buf();
    let repo = tokio::task::spawn_blocking(move || detect(&p)).await.ok().flatten();
    let mut view = ForgeView { repo: repo.clone(), fetched_at: crate::sysdetect::now_ms(), ..Default::default() };
    let Some(repo) = repo else {
        view.error = Some("No GitHub remote: the project's `origin` isn't on GitHub.".into());
        return view;
    };
    let gh = match GitHub::of(repo, "pull requests, runs and issues", Need::Now).await {
        Ok(g) => g,
        Err(e) => {
            view.error = Some(e);
            return view;
        }
    };
    view.auth = Some(gh.source());
    // One retry: the first request after start-up or sleep can fail to connect.
    let mut res = github(&gh).await;
    if matches!(&res, Err(e) if e.contains("error sending request") || e.contains("timed out")) {
        tokio::time::sleep(Duration::from_millis(800)).await;
        res = github(&gh).await;
    }
    match res {
        Ok(v) => {
            view = ForgeView { repo: view.repo, auth: view.auth, fetched_at: view.fetched_at, ..v };
        }
        Err(e) => view.error = Some(e),
    }
    view.duration_ms = started.elapsed().as_millis() as u64;
    view
}

const PULL_FIELDS: &str = "number title url isDraft state createdAt updatedAt additions deletions reviewDecision \
    headRefName headRefOid baseRefName author { login } labels(first: 6) { nodes { name } } \
    commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }";

fn parse_pull(p: &Value) -> ChangeRequest {
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let names = |v: &Value, key: &str| -> Vec<String> {
        v["nodes"].as_array().map(|a| a.iter().map(|x| s(&x[key])).collect()).unwrap_or_default()
    };
    ChangeRequest {
        number: n(&p["number"]),
        title: s(&p["title"]),
        url: s(&p["url"]),
        author: p["author"]["login"].as_str().unwrap_or("ghost").to_string(),
        state: if p["isDraft"].as_bool() == Some(true) && p["state"] == "OPEN" {
            "draft".into()
        } else {
            s(&p["state"]).to_lowercase()
        },
        branch: s(&p["headRefName"]),
        base: s(&p["baseRefName"]),
        created_at: s(&p["createdAt"]),
        updated_at: s(&p["updatedAt"]),
        additions: n(&p["additions"]),
        deletions: n(&p["deletions"]),
        review: p["reviewDecision"].as_str().map(|x| x.to_lowercase()).unwrap_or_else(|| "none".into()),
        checks: p["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"]
            .as_str()
            .map(|x| match x {
                "SUCCESS" => "success",
                "FAILURE" | "ERROR" => "failure",
                _ => "pending",
            })
            .unwrap_or("none")
            .to_string(),
        labels: names(&p["labels"], "name"),
        head_sha: s(&p["headRefOid"]),
    }
}

/// The latest pull request (open, merged or closed) for each branch: one GraphQL request per 40
/// branches. Branches without a pull request are left out.
pub async fn pulls_for_branches(path: &Path, branches: &[String]) -> Result<HashMap<String, ChangeRequest>, String> {
    let gh = GitHub::open(path, "pull requests by branch", Need::Now).await?;
    let mut out = HashMap::new();
    for chunk in branches.chunks(40) {
        let fields: String = chunk
            .iter()
            .enumerate()
            .map(|(i, b)| {
                // By head branch name: still finds a merged PR after its branch was deleted.
                let qn = serde_json::to_string(b).unwrap_or_default();
                format!("b{i}: pullRequests(headRefName: {qn}, first: 1, orderBy: {{field: CREATED_AT, direction: DESC}}) {{ nodes {{ {PULL_FIELDS} }} }} ")
            })
            .collect();
        let query = format!("query($o: String!, $n: String!) {{ repository(owner: $o, name: $n) {{ {fields} }} }}");
        let v = gh.graphql(&query, &json!({ "o": gh.repo().owner, "n": gh.repo().name })).await?;
        for (i, b) in chunk.iter().enumerate() {
            if let Some(p) = v["data"]["repository"][format!("b{i}")]["nodes"].get(0) {
                out.insert(b.clone(), parse_pull(p));
            }
        }
    }
    Ok(out)
}

/// Pull requests by number, whatever their state, in one request per 40. Numbers that are none are
/// left out.
pub async fn pulls_by_number(path: &Path, numbers: &[u64]) -> Result<Vec<(u64, ChangeRequest)>, String> {
    let gh = GitHub::open(path, "pull requests by number", Need::Now).await?;
    let mut out = Vec::new();
    for chunk in numbers.chunks(40) {
        let fields: String =
            chunk.iter().map(|n| format!("p{n}: pullRequest(number: {n}) {{ {PULL_FIELDS} }} ")).collect();
        let query = format!("query($o: String!, $n: String!) {{ repository(owner: $o, name: $n) {{ {fields} }} }}");
        let v = gh.graphql(&query, &json!({ "o": gh.repo().owner, "n": gh.repo().name })).await?;
        let found = |n: &u64| Some(&v["data"]["repository"][format!("p{n}")]).filter(|p| p.is_object());
        out.extend(chunk.iter().filter_map(|n| Some((*n, parse_pull(found(n)?)))));
    }
    Ok(out)
}

async fn github(gh: &GitHub) -> Result<ForgeView, String> {
    // One request per section, in parallel: GitHub resolves a combined query's fields one after
    // another (~6 s on a busy repo), separately they take as long as the slowest (~2 s).
    let vars = json!({ "o": gh.repo().owner, "n": gh.repo().name });
    let q =
        |body: String| format!("query($o: String!, $n: String!) {{ repository(owner: $o, name: $n) {{ {body} }} }}");
    let vars = &vars;
    let ask = |query: String| async move { gh.graphql(&query, vars).await };
    // Who is asking costs nothing next to the pull requests: the inbox tells yours by it.
    let open = ask(format!(
        "query($o: String!, $n: String!) {{ viewer {{ login }} repository(owner: $o, name: $n) {{ open: pullRequests(states: OPEN, first: 100, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ totalCount nodes {{ {PULL_FIELDS} }} }} }} }}"
    ));
    let recent = ask(q(format!(
        "recent: pullRequests(states: [MERGED, CLOSED], first: 20, orderBy: {{field: UPDATED_AT, direction: DESC}}) {{ nodes {{ {PULL_FIELDS} }} }}"
    )));
    let issues =
        ask(q("issues(states: OPEN, first: 50, orderBy: {field: UPDATED_AT, direction: DESC}) { totalCount nodes { \
        number title url createdAt updatedAt author { login } comments { totalCount } \
        labels(first: 6) { nodes { name } } assignees(first: 3) { nodes { login } } } }"
            .into()));
    // Open items only: a long-lived board holds thousands of done ones.
    let boards = ask(q(
        "projectsV2(first: 10, orderBy: {field: UPDATED_AT, direction: DESC}) { nodes { title url number closed \
        items(first: 100, query: \"is:open\") { totalCount nodes { \
            status: fieldValueByName(name: \"Status\") { ... on ProjectV2ItemFieldSingleSelectValue { name } } \
            content { __typename ... on Issue { title number url state } ... on PullRequest { title number url state } \
                ... on DraftIssue { title } } } } } }"
            .into(),
    ));
    let runs = gh.get_if_allowed("/actions/runs?per_page=50");
    let (open, recent, issues, boards, runs) = tokio::join!(open, recent, issues, boards, runs);
    let viewer = open.as_ref().ok().and_then(|v| v["data"]["viewer"]["login"].as_str());
    let viewer = viewer.filter(|l| !l.ends_with("[bot]")).map(String::from);
    let body = |v: Result<Value, String>| -> Result<Value, String> {
        let v = v?;
        if let Some(errs) = v.get("errors").and_then(|e| e.as_array())
            && v["data"]["repository"].is_null()
        {
            let msg = errs.iter().filter_map(|e| e["message"].as_str()).collect::<Vec<_>>().join("; ");
            return Err(format!("GitHub: {msg}"));
        }
        Ok(v["data"]["repository"].clone())
    };
    let (open, recent, issues) = (body(open)?, body(recent)?, body(issues)?);
    // Boards need the `read:project` scope; without it the rest still works.
    let boards = body(boards).unwrap_or(Value::Null);
    let mut r = serde_json::Map::new();
    for v in [open, recent, issues, boards] {
        if let Value::Object(m) = v {
            r.extend(m);
        }
    }
    let r = Value::Object(r);
    let s = |v: &Value| v.as_str().unwrap_or("").to_string();
    let n = |v: &Value| v.as_u64().unwrap_or(0);
    let names = |v: &Value, key: &str| -> Vec<String> {
        v["nodes"].as_array().map(|a| a.iter().map(|x| s(&x[key])).collect()).unwrap_or_default()
    };
    let pull = parse_pull;
    let list = |v: &Value| v["nodes"].as_array().cloned().unwrap_or_default();
    let r = &r;
    let mut view = ForgeView {
        read: true,
        viewer,
        open_pulls: list(&r["open"]).iter().map(pull).collect(),
        open_pulls_total: n(&r["open"]["totalCount"]),
        recent_pulls: list(&r["recent"]).iter().map(pull).collect(),
        issues: list(&r["issues"])
            .iter()
            .map(|i| Issue {
                number: n(&i["number"]),
                title: s(&i["title"]),
                url: s(&i["url"]),
                author: i["author"]["login"].as_str().unwrap_or("ghost").to_string(),
                created_at: s(&i["createdAt"]),
                updated_at: s(&i["updatedAt"]),
                labels: names(&i["labels"], "name"),
                assignees: names(&i["assignees"], "login"),
                comments: n(&i["comments"]["totalCount"]),
            })
            .collect(),
        issues_total: n(&r["issues"]["totalCount"]),
        ..Default::default()
    };
    for b in list(&r["projectsV2"]).iter().filter(|b| b["closed"].as_bool() != Some(true)) {
        let mut columns: Vec<BoardColumn> = Vec::new();
        for it in list(&b["items"]) {
            let c = &it["content"];
            let col = it["status"]["name"].as_str().unwrap_or("No status").to_string();
            let item = BoardItem {
                title: s(&c["title"]),
                kind: match c["__typename"].as_str() {
                    Some("PullRequest") => "pull_request",
                    Some("Issue") => "issue",
                    _ => "draft",
                }
                .into(),
                number: c["number"].as_u64(),
                url: c["url"].as_str().map(String::from),
                state: c["state"].as_str().map(|x| x.to_lowercase()),
            };
            match columns.iter_mut().find(|x| x.name == col) {
                Some(x) => x.items.push(item),
                None => columns.push(BoardColumn { name: col, items: vec![item] }),
            }
        }
        view.boards.push(Board {
            title: s(&b["title"]),
            url: s(&b["url"]),
            number: n(&b["number"]),
            items: n(&b["items"]["totalCount"]),
            columns,
        });
    }
    // Actions may be disabled or unreadable: then there are just no runs.
    let runs = runs.unwrap_or_else(|e| {
        view.error = Some(format!("The CI runs couldn't be read. {e}"));
        None
    });
    if let Some(mut v) = runs {
        // Finished attempts' jobs are kept, so each is read once.
        if let Some(list) = v["workflow_runs"].as_array_mut() {
            crate::cireport::mark_no_runner(gh, list, 10).await;
        }
        view.runs = v["workflow_runs"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|w| PipelineRun {
                        id: n(&w["id"]),
                        workflow: s(&w["name"]),
                        title: s(&w["display_title"]),
                        url: s(&w["html_url"]),
                        branch: s(&w["head_branch"]),
                        event: s(&w["event"]),
                        status: s(&w["status"]),
                        no_runner: w["conclusion"].as_str() == Some(crate::cireport::NO_RUNNER),
                        conclusion: w["conclusion"]
                            .as_str()
                            .map(|c| if c == crate::cireport::NO_RUNNER { "failure" } else { c }.to_string()),
                        actor: w["actor"]["login"].as_str().unwrap_or("").to_string(),
                        sha: s(&w["head_sha"]).chars().take(7).collect(),
                        started_at: w["run_started_at"]
                            .as_str()
                            .map(String::from)
                            .unwrap_or_else(|| s(&w["created_at"])),
                        updated_at: s(&w["updated_at"]),
                        number: n(&w["run_number"]),
                    })
                    .collect()
            })
            .unwrap_or_default();
    }
    Ok(view)
}

// ---- why a CI run failed (L8) ----

/// A failed job of a run: where it stopped and why, in the lines an agent needs.
#[derive(Debug, Clone, Serialize)]
pub struct JobFailure {
    pub job: String,
    pub url: String,
    /// The step that failed.
    pub step: Option<String>,
    pub summary: crate::cifail::Summary,
    /// The whole log, kept on this machine.
    pub log: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct RunFailure {
    pub run: u64,
    pub jobs: Vec<JobFailure>,
    /// The jobs no runner picked up, when that is all that ended the run.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub no_runner: Vec<String>,
    pub error: Option<String>,
}

impl RunFailure {
    pub fn render(&self) -> String {
        let mut out = String::new();
        if let Some(e) = &self.error {
            out.push_str(&format!("Couldn't read why run {} failed: {e}\n", self.run));
        }
        if !self.no_runner.is_empty() {
            let names: Vec<String> = self.no_runner.iter().take(5).map(|j| format!("`{j}`")).collect();
            let more = self.no_runner.len().saturating_sub(5);
            out.push_str(&format!(
                "No runner picked up {}{}. Nothing in the change failed. Run it again: `gh run rerun {} --failed`\n",
                names.join(", "),
                if more > 0 { format!(" and {more} more") } else { String::new() },
                self.run
            ));
        }
        let mut shown: Vec<(String, String)> = Vec::new();
        // A job that only checks the others passed says nothing new when they're listed.
        let gate = |j: &JobFailure| {
            let n = j.job.to_lowercase();
            j.summary.text.contains("alls-green")
                || j.summary.text.contains("required to succeed jobs failed")
                || n.contains("required")
                || (n.contains("all") && ["check", "pass", "green", "status"].iter().any(|w| n.contains(w)))
        };
        let others = self.jobs.iter().filter(|j| !gate(j)).count();
        for j in &self.jobs {
            if others > 0 && gate(j) {
                out.push_str(&format!("Job `{}` failed because the jobs above did ({})\n", j.job, j.url));
                continue;
            }
            // Jobs that failed the same way: once, then by name.
            let body = j.summary.text.lines().skip_while(|l| l.starts_with("$ ")).collect::<Vec<_>>().join("\n");
            if let Some((first, _)) = shown.iter().find(|(_, b)| *b == body) {
                out.push_str(&format!(
                    "Job `{}` failed{} the same way as `{first}` ({})\n",
                    j.job,
                    j.step.as_deref().map(|s| format!(" at step `{s}`")).unwrap_or_default(),
                    j.url
                ));
                continue;
            }
            shown.push((j.job.clone(), body));
            out.push_str(&format!(
                "Job `{}` failed{} ({})\n",
                j.job,
                j.step.as_deref().map(|s| format!(" at step `{s}`")).unwrap_or_default(),
                j.url
            ));
            if !j.summary.tests.is_empty() {
                let n = j.summary.tests.len();
                out.push_str(&format!(
                    "Failing test{}: {}{}\n",
                    if n == 1 { "" } else { "s" },
                    j.summary.tests.iter().take(10).map(|t| format!("`{t}`")).collect::<Vec<_>>().join(", "),
                    if n > 10 { format!(" and {} more", n - 10) } else { String::new() }
                ));
            }
            if !j.summary.broken.is_empty() {
                out.push_str(&format!("Failed, and not a test: {}\n", j.summary.broken.join("; ")));
            }
            out.push_str("```\n");
            out.push_str(&j.summary.text);
            out.push_str("\n```\n");
            if let Some(l) = &j.log {
                out.push_str(&format!(
                    "The whole log: {l} ({} lines; the failed step is {} of them)\n",
                    j.summary.log_lines, j.summary.step_lines
                ));
            }
        }
        out.trim_end().to_string()
    }
}

/// Why runs failed, per repository and run, read in the last hour.
static FAILURES: std::sync::LazyLock<crate::ttl::Cache<(String, u64), RunFailure>> =
    std::sync::LazyLock::new(|| crate::ttl::Cache::new(Duration::from_secs(3600)));

/// Why run `run` of the project at `path` failed: its failed jobs (three at most), each
/// summarized from its log. Kept for an hour.
pub async fn run_failure(path: &Path, run: u64) -> RunFailure {
    let p = path.to_path_buf();
    let repo = tokio::task::spawn_blocking(move || detect(&p)).await.ok().flatten();
    let key = (repo.as_ref().map(|r| format!("{}/{}/{}", r.host, r.owner, r.name)).unwrap_or_default(), run);
    if let Some(f) = FAILURES.get(&key).filter(|f| f.error.is_none()) {
        return f;
    }
    let mut f = RunFailure { run, jobs: Vec::new(), no_runner: Vec::new(), error: None };
    match read_failure(repo, run, &mut f).await {
        Ok(()) => {}
        Err(e) => f.error = Some(e),
    }
    FAILURES.put(key, f.clone());
    f
}

async fn read_failure(repo: Option<RepoRef>, run: u64, f: &mut RunFailure) -> Result<(), String> {
    let repo = repo.ok_or("the project's `origin` isn't on GitHub")?;
    let gh = GitHub::of(repo.clone(), "why CI failed", Need::Now).await?;
    read_failed_jobs(&gh, &repo, run, f).await
}

async fn read_failed_jobs(gh: &GitHub, repo: &RepoRef, run: u64, f: &mut RunFailure) -> Result<(), String> {
    let jobs = gh.get(&format!("/actions/runs/{run}/jobs?filter=latest&per_page=100")).await?;
    let all = jobs["jobs"].as_array().cloned().unwrap_or_default();
    if all.is_empty() {
        return Err(format!(
            "the run failed before any job started, which usually means its workflow file is invalid: {}/actions/runs/{run}",
            repo.web_url
        ));
    }
    let none = crate::cireport::unclaimed(&jobs);
    if !none.is_empty() {
        // A run someone cancelled while it was queued has such jobs too.
        let r = gh.get(&format!("/actions/runs/{run}")).await?;
        if r["conclusion"].as_str() == Some("failure") {
            f.no_runner = none.iter().map(|j| j["name"].as_str().unwrap_or("?").to_string()).collect();
            return Ok(());
        }
    }
    let failed: Vec<&Value> =
        all.iter().filter(|j| matches!(j["conclusion"].as_str(), Some("failure" | "timed_out"))).collect();
    if failed.is_empty() {
        let mut c: Vec<String> = all
            .iter()
            .map(|j| {
                format!("{}: {}", j["name"].as_str().unwrap_or("?"), j["conclusion"].as_str().unwrap_or("not finished"))
            })
            .collect();
        c.truncate(6);
        return Err(format!("no job failed in the run's latest attempt ({})", c.join(", ")));
    }
    let dir = crate::sysdetect::gittem_dir().join("ci-logs");
    let _ = std::fs::create_dir_all(&dir);
    let budget = if failed.len() == 1 { 150 } else { 70 };
    for j in failed.iter().take(3) {
        let id = j["id"].as_u64().unwrap_or(0);
        let step = j["steps"]
            .as_array()
            .and_then(|s| s.iter().find(|x| matches!(x["conclusion"].as_str(), Some("failure" | "timed_out"))))
            .and_then(|x| x["name"].as_str())
            .map(String::from);
        let text = gh.log(id).await?;
        let file = dir.join(format!("{}-{}-{id}.log", repo.owner, repo.name));
        let log = std::fs::write(&file, &text).ok().map(|_| file.to_string_lossy().into_owned());
        f.jobs.push(JobFailure {
            job: j["name"].as_str().unwrap_or("").to_string(),
            url: j["html_url"].as_str().unwrap_or("").to_string(),
            step,
            summary: crate::cifail::summarize(&text, budget),
            log,
        });
    }
    // Keep the newest 50 logs.
    if let Ok(rd) = std::fs::read_dir(&dir) {
        let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> =
            rd.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        files.sort();
        let n = files.len();
        for (_, p) in files.into_iter().take(n.saturating_sub(50)) {
            let _ = std::fs::remove_file(p);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_goes_to_its_own_host_only() {
        assert_eq!(token_vars("github.com", None), ["GITHUB_TOKEN", "GH_TOKEN"]);
        assert!(token_vars("github.example.com", None).is_empty());
        assert!(token_vars("github.example.com", Some("github.example.org")).is_empty());
        assert_eq!(token_vars("github.example.com", Some("GitHub.example.com")), ENTERPRISE_VARS);
        assert_eq!(token_vars("github.com", Some("github.example.com")), ["GITHUB_TOKEN", "GH_TOKEN"]);
    }

    #[tokio::test]
    async fn a_run_without_a_runner_is_run_again_not_fixed() {
        // Run 1 lacked a runner; someone cancelled run 2 while its job was queued.
        async fn answer(uri: axum::http::Uri) -> axum::Json<Value> {
            let ended = if uri.path().contains("/runs/1") { "failure" } else { "cancelled" };
            axum::Json(if uri.path().ends_with("/jobs") {
                serde_json::json!({ "total_count": 2, "jobs": [
                    { "id": 1, "name": "web", "conclusion": "success", "runner_id": 7, "runner_name": "r", "steps": [{ "name": "Set up job" }] },
                    { "id": 2, "name": "shop (macos-latest)", "conclusion": "cancelled", "runner_id": 0, "runner_name": "", "steps": [], "labels": ["macos-latest"] },
                ] })
            } else {
                serde_json::json!({ "conclusion": ended })
            })
        }
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, axum::Router::new().fallback(answer)).await.unwrap() });
        let gh = GitHub::test(&api, &[("me", crate::github::Kind::Person)], Need::Now);
        let repo = parse_remote("https://github.com/o/r").unwrap();
        let empty = |run| RunFailure { run, jobs: Vec::new(), no_runner: Vec::new(), error: None };
        let mut f = empty(1);
        read_failed_jobs(&gh, &repo, 1, &mut f).await.unwrap();
        assert_eq!(
            f.render(),
            "No runner picked up `shop (macos-latest)`. Nothing in the change failed. Run it again: `gh run rerun 1 --failed`"
        );
        let e = read_failed_jobs(&gh, &repo, 2, &mut empty(2)).await.unwrap_err();
        assert!(e.starts_with("no job failed in the run's latest attempt"), "{e}");
    }

    #[test]
    fn failed_refreshes_keep_the_last_good_data() {
        let run = PipelineRun {
            id: 1,
            workflow: "ci".into(),
            title: String::new(),
            url: String::new(),
            branch: String::new(),
            event: String::new(),
            status: String::new(),
            conclusion: None,
            no_runner: false,
            actor: String::new(),
            sha: String::new(),
            started_at: String::new(),
            updated_at: String::new(),
            number: 1,
        };
        let good = ForgeView { read: true, open_pulls_total: 3, runs: vec![run], ..Default::default() };
        let failed = ForgeView { error: Some("limit".into()), ..Default::default() };
        let once = after(Some(&good), failed.clone());
        let twice = after(Some(&once), failed.clone());
        assert_eq!((twice.open_pulls_total, twice.runs.len(), twice.error.as_deref()), (3, 1, Some("limit")));
        let part = ForgeView { read: true, open_pulls_total: 4, error: Some("no runs".into()), ..Default::default() };
        let v = after(Some(&twice), part);
        assert_eq!((v.open_pulls_total, v.runs.len(), v.error.as_deref()), (4, 1, Some("no runs")));
        let v = after(Some(&v), ForgeView { read: true, ..Default::default() });
        assert_eq!((v.runs.len(), v.error), (0, None), "an answer replaces it");
        assert!(after(None, failed).error.is_some());
    }

    #[test]
    fn parses_remotes() {
        for url in [
            "git@github.com:acme/app.git",
            "https://github.com/acme/app.git",
            "ssh://git@github.com/acme/app",
            "https://x:y@github.com/acme/app",
        ] {
            let r = parse_remote(url).unwrap();
            assert_eq!((r.provider, r.owner.as_str(), r.name.as_str()), ("github", "acme", "app"), "{url}");
            assert_eq!(r.web_url, "https://github.com/acme/app");
        }
        assert!(parse_remote("/Users/me/src/app").is_none());
        assert!(parse_remote("git@gitlab.com:acme/app.git").is_none());
    }
}
