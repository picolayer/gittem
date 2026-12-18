//! Where the time goes between push and merge (L1): for the pull requests merged in a period,
//! how long each waited on CI, how many runs it took, which failed, which passed only on a
//! re-run of the same commit, and which merged while checks were still running or red. Read from
//! GitHub's REST API with the hub's credentials.
//!
//! "Waiting on CI" is the wall-clock time while at least one of the PR's runs was going, over every
//! commit pushed to it. A PR's runs are those of its head repository and branch from when it was
//! opened to when it merged. GitHub stops linking runs to a PR once its branch is deleted, and it
//! moves such a run's `updated_at` to that moment, so the end of a run updated just after the merge
//! is read from its jobs.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use serde::Serialize;
use serde_json::Value;

/// Runs read at most: GitHub answers a filtered run list up to 1,000.
const MAX_RUNS_PER_DAY: usize = 1000;
const MAX_PULLS: usize = 500;
/// Runs whose end is read from their jobs, at most; and earlier attempts of re-runs read.
const MAX_JOB_READS: usize = 600;
const MAX_ATTEMPT_READS: usize = 600;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Report {
    pub repo: String,
    pub since: String,
    pub prs: usize,
    pub runs_read: usize,
    /// The ids of the runs counted for the PRs.
    #[serde(skip)]
    pub pr_runs: Vec<u64>,
    /// GitHub had more runs in the period than were read: the oldest PRs may miss some.
    pub truncated: bool,
    /// Runs whose end or earlier attempt wasn't read (past the limits): counted as finished by
    /// the merge, and not as flaky.
    pub unread: usize,
    pub wait_median_s: u64,
    pub wait_p90_s: u64,
    pub wait_total_s: u64,
    pub runs_per_pr_median: f64,
    pub prs_with_failure: usize,
    /// Runs that failed and then passed on a re-run of the same commit: flakiness, not a fix.
    pub passed_on_rerun: usize,
    pub merged_while_running: usize,
    pub merged_while_red: usize,
    /// Pushes to a PR's base branch between its first run and its merge: median over the PRs.
    pub base_moves_median: f64,
    /// PRs whose branch took in the base during the wait (a merge of the base, or a rebase).
    pub prs_updated_from_base: usize,
    /// Runs started for those updates.
    pub runs_after_base_updates: usize,
    pub by_author: Vec<AuthorRow>,
    /// Every PR, longest wait first.
    pub pulls: Vec<PrRow>,
    pub workflows: Vec<WorkflowRow>,
    /// The slowest runs, and the job each waited on last.
    pub slowest: Vec<SlowRun>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthorRow {
    pub author: String,
    /// person, bot, or the agent that wrote the PR (from its branch or description).
    pub kind: String,
    pub prs: usize,
    pub wait_median_s: u64,
    pub runs: usize,
    pub prs_with_failure: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrRow {
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
    pub wait_s: u64,
    /// From opening to merge.
    pub open_s: u64,
    pub runs: usize,
    pub failed_runs: usize,
    pub reruns: usize,
    pub merged_while_running: bool,
    pub merged_while_red: bool,
    /// Pushes to the base branch between the first run and the merge.
    pub base_moves: usize,
    /// Times the branch took in the base during the wait.
    pub base_updates: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkflowRow {
    pub workflow: String,
    pub runs: usize,
    pub failed: usize,
    pub duration_median_s: u64,
    pub passed_on_rerun: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct SlowRun {
    pub workflow: String,
    pub url: String,
    pub duration_s: u64,
    /// The job the run waited on: the longest on its critical path (the job that finished last,
    /// and before it the job that finished last before that one started, and so on).
    pub job: String,
    pub job_s: u64,
    /// The job's time in steps that check out, set up, install, or restore and save caches.
    pub job_setup_s: u64,
    /// The jobs on the critical path, first to last.
    pub path: Vec<String>,
}

/// Seconds since 1970 from GitHub's `2026-12-01T10:00:00Z`.
pub fn epoch(ts: &str) -> Option<i64> {
    let b = ts.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    // Days from the civil date (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// `YYYY-MM-DDTHH:MM:SSZ` for seconds since 1970.
pub fn timestamp(secs: i64) -> String {
    let s = secs.rem_euclid(86_400);
    format!("{}T{:02}:{:02}:{:02}Z", date(secs), s / 3600, s % 3600 / 60, s % 60)
}

/// `YYYY-MM-DD` for seconds since 1970.
pub fn date(secs: i64) -> String {
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

/// The wall-clock length of a union of intervals.
pub fn union_len(mut iv: Vec<(i64, i64)>) -> i64 {
    iv.retain(|(a, b)| b > a);
    iv.sort();
    let mut total = 0;
    let mut cur: Option<(i64, i64)> = None;
    for (a, b) in iv {
        match cur {
            Some((ca, cb)) if a <= cb => cur = Some((ca, cb.max(b))),
            Some((ca, cb)) => {
                total += cb - ca;
                cur = Some((a, b));
            }
            None => cur = Some((a, b)),
        }
    }
    total + cur.map(|(a, b)| b - a).unwrap_or(0)
}

fn pct(v: &mut [u64], p: f64) -> u64 {
    if v.is_empty() {
        return 0;
    }
    v.sort_unstable();
    v[((v.len() - 1) as f64 * p).round() as usize]
}

/// Who wrote a PR: a bot, an agent (its branch or description says which), or a person.
fn kind_of(pr: &Value) -> String {
    let login = pr["user"]["login"].as_str().unwrap_or("");
    if pr["user"]["type"].as_str() == Some("Bot") || login.ends_with("[bot]") {
        return "bot".into();
    }
    let branch = pr["head"]["ref"].as_str().unwrap_or("").to_lowercase();
    let body = pr["body"].as_str().unwrap_or("");
    for (agent, branch_prefix, marker) in [
        ("Claude Code", "claude/", "Claude Code"),
        ("Codex", "codex/", "Codex"),
        ("Copilot", "copilot/", "Copilot coding agent"),
        ("Cursor", "cursor/", "Cursor Agent"),
        ("Devin", "devin/", "Devin"),
    ] {
        if branch.starts_with(branch_prefix)
            || body.contains(&format!("Generated with [{marker}]"))
            || body.contains(&format!("Generated with {marker}"))
        {
            return agent.into();
        }
    }
    "person".into()
}

struct Run {
    id: u64,
    workflow: String,
    file: String,
    url: String,
    sha: String,
    branch: String,
    head_repo: String,
    prs: Vec<u64>,
    event: String,
    /// The head commit's message, first line.
    message: String,
    created: i64,
    started: i64,
    updated: i64,
    attempt: u64,
    conclusion: Option<String>,
    /// What the attempt before this one concluded, when read.
    previous: Option<String>,
    completed: bool,
    /// `updated` was read from the run's jobs.
    checked: bool,
}

impl Run {
    /// Re-run by hand or by a bot, not after a maintainer approved a first-time contributor's run.
    fn rerun(&self) -> bool {
        self.attempt > 1 && self.previous.as_deref() != Some("action_required")
    }
    fn passed_after_failing(&self) -> bool {
        self.conclusion.as_deref() == Some("success")
            && matches!(self.previous.as_deref(), Some("failure" | "timed_out"))
    }
}

fn run_of(v: &Value) -> Option<Run> {
    let created = epoch(v["created_at"].as_str()?)?;
    Some(Run {
        id: v["id"].as_u64()?,
        workflow: v["name"].as_str().unwrap_or("").to_string(),
        file: v["path"].as_str().unwrap_or("").to_string(),
        url: v["html_url"].as_str().unwrap_or("").to_string(),
        sha: v["head_sha"].as_str().unwrap_or("").to_string(),
        branch: v["head_branch"].as_str().unwrap_or("").to_string(),
        head_repo: v["head_repository"]["full_name"].as_str().unwrap_or("").to_string(),
        prs: v["pull_requests"]
            .as_array()
            .map(|a| a.iter().filter_map(|p| p["number"].as_u64()).collect())
            .unwrap_or_default(),
        event: v["event"].as_str().unwrap_or("").to_string(),
        message: v["head_commit"]["message"].as_str().and_then(|m| m.lines().next()).unwrap_or("").to_string(),
        created,
        started: v["run_started_at"].as_str().and_then(epoch).unwrap_or(created),
        updated: v["updated_at"].as_str().and_then(epoch).unwrap_or(created),
        attempt: v["run_attempt"].as_u64().unwrap_or(1),
        conclusion: v["conclusion"].as_str().map(String::from),
        previous: v["previous_conclusion"].as_str().map(String::from),
        completed: v["status"].as_str() == Some("completed"),
        checked: v["end_from_jobs"].as_bool().unwrap_or(false),
    })
}

/// Waiting for a maintainer to approve, or never started: not CI time.
fn ran(r: &Run) -> bool {
    !matches!(r.conclusion.as_deref(), Some("action_required" | "skipped" | "stale"))
}

struct Pr<'a> {
    v: &'a Value,
    number: u64,
    opened: i64,
    merged: i64,
    head_repo: &'a str,
    head_ref: &'a str,
}

fn pr_of(v: &Value) -> Option<Pr<'_>> {
    let merged = v["merged_at"].as_str().and_then(epoch)?;
    Some(Pr {
        v,
        number: v["number"].as_u64()?,
        opened: v["created_at"].as_str().and_then(epoch).unwrap_or(merged),
        merged,
        head_repo: v["head"]["repo"]["full_name"].as_str().unwrap_or(""),
        head_ref: v["head"]["ref"].as_str().unwrap_or(""),
    })
}

/// The runs of a PR: linked by GitHub, or of its head repository and branch while it was open.
fn runs_of<'r>(pr: &Pr, runs: &'r [Run], base: &str) -> Vec<&'r Run> {
    // A fork's PR from its default branch can't be told apart by branch once the fork is gone.
    let by_branch = !pr.head_repo.is_empty() && !(pr.head_repo != base && pr.head_ref.is_empty());
    runs.iter()
        .filter(|r| r.created >= pr.opened - 600 && r.created <= pr.merged)
        .filter(|r| r.prs.contains(&pr.number) || (by_branch && r.head_repo == pr.head_repo && r.branch == pr.head_ref))
        .filter(|r| ran(r))
        .collect()
}

/// A run's `updated_at` may not be its end: GitHub moves it when the PR merges or its branch goes,
/// and when anything else touches the run later.
fn end_doubtful(r: &Run, merged: i64) -> bool {
    r.completed && !r.checked && (r.updated >= merged - 2 || r.updated - r.started > 3 * 3600)
}

/// The runs whose end has to be read from their jobs.
fn ends_unknown(pulls: &[Value], runs: &[Value], base: &str) -> Vec<u64> {
    let rs: Vec<Run> = runs.iter().filter_map(run_of).collect();
    let mut out = Vec::new();
    for pr in pulls.iter().filter_map(pr_of) {
        for r in runs_of(&pr, &rs, base) {
            if end_doubtful(r, pr.merged) {
                out.push(r.id);
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// A commit that merges `base` into a branch, by its message: GitHub's "Update branch", `git merge
/// main`, `git pull origin main`.
pub fn merges_base(message: &str, base: &str) -> bool {
    let m = message.trim();
    let b = regex::escape(base);
    static CACHE: std::sync::LazyLock<std::sync::Mutex<HashMap<String, regex::Regex>>> =
        std::sync::LazyLock::new(Default::default);
    let mut c = CACHE.lock().unwrap();
    let re = c.entry(base.to_string()).or_insert_with(|| regex::Regex::new(&format!(r"^Merge (?:remote-tracking )?branch '(?:[\w.-]+/)?{b}'|^Merge (?:upstream/|origin/)?{b} into |^Merge branch '{b}' of ")).unwrap());
    re.is_match(m)
}

/// Pushes to `base` between `from` and `to`, and how often the PR's branch took them in: a new
/// head that merges the base, or the same commit message pushed again after the base moved (a
/// rebase). `mine` is the PR's runs.
fn base_moves(mine: &[&Run], pushes: &[(i64, &str)], base: &str, from: i64, to: i64) -> (usize, usize, usize) {
    let moved = |a: i64, b: i64| {
        pushes
            .iter()
            .filter(|(t, _)| *t > a && *t < b)
            .map(|(_, s)| *s)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    let mut heads: Vec<(i64, &str, &str)> = Vec::new();
    let mut by_time: Vec<&&Run> = mine.iter().collect();
    by_time.sort_by_key(|r| r.created);
    for r in by_time {
        if !heads.iter().any(|(_, s, _)| *s == r.sha) {
            heads.push((r.created, &r.sha, &r.message));
        }
    }
    let mut updates = Vec::new();
    for w in heads.windows(2) {
        let ((t0, _, m0), (t1, sha, m1)) = (w[0], w[1]);
        if merges_base(m1, base) || (!m1.is_empty() && m1 == m0 && moved(t0, t1) > 0) {
            updates.push(sha);
        }
    }
    let runs = mine.iter().filter(|r| updates.contains(&r.sha.as_str())).count();
    (moved(from, to), updates.len(), runs)
}

/// The report from what GitHub returned: merged PRs (newest first) and workflow runs.
pub fn compute(repo: &str, since: i64, pulls: &[Value], runs: &[Value], truncated: bool) -> Report {
    let runs: Vec<Run> = runs.iter().filter_map(run_of).collect();
    // Pushes to each branch of the repository itself, from its push runs: (when, commit).
    let mut pushes: HashMap<&str, Vec<(i64, &str)>> = HashMap::new();
    for r in runs.iter().filter(|r| r.event == "push" && r.head_repo == repo) {
        pushes.entry(r.branch.as_str()).or_default().push((r.created, r.sha.as_str()));
    }
    let mut update_runs = 0;
    let mut rows: Vec<(PrRow, String, String)> = Vec::new();
    let mut pr_runs: Vec<u64> = Vec::new();
    for p in pulls.iter().filter_map(pr_of) {
        if p.merged < since {
            continue;
        }
        let (pr, n, opened, merged) = (p.v, p.number, p.opened, p.merged);
        let head_sha = pr["head"]["sha"].as_str().unwrap_or("");
        let mine = runs_of(&p, &runs, repo);
        pr_runs.extend(mine.iter().map(|r| r.id));
        // A run whose end wasn't read counts as done by the merge.
        let end = |r: &Run| if end_doubtful(r, merged) { r.updated.min(merged) } else { r.updated };
        let wait = union_len(mine.iter().filter(|r| r.completed).map(|r| (r.started, end(r))).collect()) as u64;
        let failed = mine.iter().filter(|r| matches!(r.conclusion.as_deref(), Some("failure" | "timed_out"))).count();
        let reruns = mine.iter().filter(|r| r.rerun()).count();
        let last: Vec<&&Run> = mine.iter().filter(|r| r.sha == head_sha).collect();
        let running = last.iter().any(|r| !r.completed || end(r) > merged + 30);
        let red = last.iter().any(|r| {
            r.completed && end(r) <= merged + 30 && matches!(r.conclusion.as_deref(), Some("failure" | "timed_out"))
        });
        let login = pr["user"]["login"].as_str().unwrap_or("").to_string();
        let base_ref = pr["base"]["ref"].as_str().unwrap_or("");
        let first = mine.iter().map(|r| r.created).min().unwrap_or(merged);
        let (moves, updates, upd_runs) =
            base_moves(&mine, pushes.get(base_ref).map(Vec::as_slice).unwrap_or(&[]), base_ref, first, merged);
        update_runs += upd_runs;
        rows.push((
            PrRow {
                number: n,
                title: pr["title"].as_str().unwrap_or("").to_string(),
                author: login.clone(),
                url: pr["html_url"].as_str().unwrap_or("").to_string(),
                wait_s: wait,
                open_s: (merged - opened).max(0) as u64,
                runs: mine.len(),
                failed_runs: failed,
                reruns,
                merged_while_running: running,
                merged_while_red: red,
                base_moves: moves,
                base_updates: updates,
            },
            login,
            kind_of(pr),
        ));
    }
    let mut waits: Vec<u64> = rows.iter().map(|r| r.0.wait_s).collect();
    let mut rpp: Vec<u64> = rows.iter().map(|r| r.0.runs as u64).collect();
    let mut moves: Vec<u64> = rows.iter().filter(|r| r.0.runs > 0).map(|r| r.0.base_moves as u64).collect();
    let mut rep = Report {
        repo: repo.to_string(),
        since: date(since),
        prs: rows.len(),
        runs_read: runs.len(),
        pr_runs,
        truncated,
        wait_median_s: pct(&mut waits, 0.5),
        wait_p90_s: pct(&mut waits, 0.9),
        wait_total_s: waits.iter().sum(),
        runs_per_pr_median: pct(&mut rpp, 0.5) as f64,
        prs_with_failure: rows.iter().filter(|r| r.0.failed_runs > 0).count(),
        passed_on_rerun: runs.iter().filter(|r| r.created >= since && r.passed_after_failing()).count(),
        merged_while_running: rows.iter().filter(|r| r.0.merged_while_running).count(),
        merged_while_red: rows.iter().filter(|r| r.0.merged_while_red).count(),
        base_moves_median: pct(&mut moves, 0.5) as f64,
        prs_updated_from_base: rows.iter().filter(|r| r.0.base_updates > 0).count(),
        runs_after_base_updates: update_runs,
        ..Default::default()
    };
    // By author.
    let mut authors: BTreeMap<(String, String), Vec<&PrRow>> = BTreeMap::new();
    for (row, login, kind) in &rows {
        authors.entry((login.clone(), kind.clone())).or_default().push(row);
    }
    rep.by_author = authors
        .into_iter()
        .map(|((author, kind), rs)| {
            let mut w: Vec<u64> = rs.iter().map(|r| r.wait_s).collect();
            AuthorRow {
                author,
                kind,
                prs: rs.len(),
                wait_median_s: pct(&mut w, 0.5),
                runs: rs.iter().map(|r| r.runs).sum(),
                prs_with_failure: rs.iter().filter(|r| r.failed_runs > 0).count(),
            }
        })
        .collect();
    rep.by_author.sort_by(|a, b| b.prs.cmp(&a.prs).then(b.wait_median_s.cmp(&a.wait_median_s)));
    rep.by_author.truncate(15);
    let mut all: Vec<PrRow> = rows.into_iter().map(|r| r.0).collect();
    all.sort_by(|a, b| b.wait_s.cmp(&a.wait_s));
    rep.pulls = all;
    // By workflow file, over every run in the period. Runs GitHub makes for its own features
    // (Dependabot, Copilot) have a file each; they're counted together.
    let mut wf: BTreeMap<String, Vec<&Run>> = BTreeMap::new();
    for r in runs.iter().filter(|r| r.created >= since && ran(r)) {
        let key = if r.file.starts_with("dynamic/") {
            r.file.split('/').take(2).collect::<Vec<_>>().join("/")
        } else {
            r.file.clone()
        };
        wf.entry(key).or_default().push(r);
    }
    rep.workflows = wf
        .into_iter()
        .map(|(file, rs)| {
            let name = if file.starts_with("dynamic/") {
                format!("{} (GitHub)", file.trim_start_matches("dynamic/"))
            } else {
                rs.iter().max_by_key(|r| r.created).map(|r| r.workflow.clone()).unwrap_or(file)
            };
            let mut d: Vec<u64> = rs
                .iter()
                .filter(|r| r.completed && matches!(r.conclusion.as_deref(), Some("success" | "failure")))
                .map(|r| (r.updated - r.started).max(0) as u64)
                .collect();
            WorkflowRow {
                workflow: name,
                runs: rs.len(),
                failed: rs.iter().filter(|r| matches!(r.conclusion.as_deref(), Some("failure" | "timed_out"))).count(),
                duration_median_s: pct(&mut d, 0.5),
                passed_on_rerun: rs.iter().filter(|r| r.passed_after_failing()).count(),
            }
        })
        .collect();
    rep.workflows.sort_by(|a, b| b.runs.cmp(&a.runs));
    rep.workflows.truncate(12);
    rep
}

/// The runs to look into for the critical path: the slowest of the PRs' successful runs.
fn slowest_ids(runs: &[Value], of: &[u64], since: i64, n: usize) -> Vec<(u64, String, String, u64)> {
    let mut v: Vec<(u64, String, String, u64)> = runs
        .iter()
        .filter_map(run_of)
        .filter(|r| {
            r.created >= since
                && r.completed
                && r.conclusion.as_deref() == Some("success")
                && of.binary_search(&r.id).is_ok()
        })
        .map(|r| (r.id, r.workflow.clone(), r.url.clone(), (r.updated - r.started).max(0) as u64))
        .collect();
    v.sort_by(|a, b| b.3.cmp(&a.3));
    v.truncate(n);
    v
}

/// A GitHub API read, tried three times: connections drop and GitHub answers 5xx or a secondary
/// rate limit now and then under many reads.
pub(crate) async fn gh_get(http: reqwest::Client, token: String, url: String) -> Result<Value, String> {
    let mut last = String::new();
    for attempt in 0..3u64 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(1500 * attempt * attempt)).await;
        }
        let r = match http.get(&url).bearer_auth(&token).header("Accept", "application/vnd.github+json").send().await {
            Ok(r) => r,
            Err(e) => {
                last = format!("GitHub: {e}");
                continue;
            }
        };
        let status = r.status();
        let v: Value = match r.json().await {
            Ok(v) => v,
            Err(e) => {
                last = format!("GitHub: {e}");
                continue;
            }
        };
        if let Some(m) = v.get("message").and_then(|m| m.as_str()) {
            last = format!("GitHub: {m}");
            if status.is_server_error() || m.contains("secondary rate limit") {
                continue;
            }
            return Err(last);
        }
        return Ok(v);
    }
    Err(last)
}

async fn tagged<F: std::future::Future>(id: u64, f: F) -> (u64, F::Output) {
    (id, f.await)
}

/// A branch's runs from one head repository, back to `since` (at most 300 read).
async fn branch_runs(http: reqwest::Client, token: String, url: String, head_repo: String, since: i64) -> Vec<Value> {
    let mut out = Vec::new();
    for page in 1..=3 {
        let Ok(v) = gh_get(http.clone(), token.clone(), format!("{url}&per_page=100&page={page}")).await else { break };
        let arr = v["workflow_runs"].as_array().cloned().unwrap_or_default();
        let n = arr.len();
        let older = arr.last().and_then(|r| r["created_at"].as_str()).and_then(epoch).is_some_and(|t| t < since - 600);
        out.extend(arr.into_iter().filter(|r| r["head_repository"]["full_name"].as_str() == Some(head_repo.as_str())));
        if n < 100 || older {
            break;
        }
    }
    out
}

/// The runs created on one day (UTC), and whether GitHub had more than it returns.
async fn runs_on(http: reqwest::Client, token: String, url: String, day: i64) -> Result<(Vec<Value>, bool), String> {
    let d = date(day);
    let mut out: Vec<Value> = Vec::new();
    for page in 1..=(MAX_RUNS_PER_DAY / 100) {
        let v = gh_get(http.clone(), token.clone(), format!("{url}?created={d}&per_page=100&page={page}")).await?;
        let total = v["total_count"].as_u64().unwrap_or(0) as usize;
        let arr = v["workflow_runs"].as_array().cloned().unwrap_or_default();
        let n = arr.len();
        out.extend(arr);
        if n < 100 {
            return Ok((out, false));
        }
        if page == MAX_RUNS_PER_DAY / 100 {
            return Ok((out, total > MAX_RUNS_PER_DAY));
        }
    }
    Ok((out, false))
}

/// The critical path of a run from its jobs: the job that finished last, then the one that
/// finished last before that one started, and so on. Returns (names first to last, the longest).
pub fn critical_path(jobs: &[Value]) -> Option<(Vec<String>, &Value)> {
    let t = |j: &Value, k: &str| j[k].as_str().and_then(epoch);
    let done: Vec<&Value> = jobs
        .iter()
        .filter(|j| {
            j["conclusion"].as_str() != Some("skipped")
                && t(j, "completed_at").is_some()
                && t(j, "started_at").is_some()
        })
        .collect();
    let mut cur = *done.iter().max_by_key(|j| t(j, "completed_at"))?;
    let mut path = vec![cur];
    while path.len() < 8 {
        let start = t(cur, "started_at").unwrap_or(0);
        match done
            .iter()
            .filter(|j| {
                t(j, "completed_at").unwrap_or(i64::MAX) <= start + 2 && !path.iter().any(|p| std::ptr::eq(*p, **j))
            })
            .max_by_key(|j| t(j, "completed_at"))
        {
            Some(p) => {
                cur = p;
                path.push(p);
            }
            None => break,
        }
    }
    path.reverse();
    let longest = *path.iter().max_by_key(|j| t(j, "completed_at").unwrap_or(0) - t(j, "started_at").unwrap_or(0))?;
    Some((path.iter().map(|j| j["name"].as_str().unwrap_or("").to_string()).collect(), longest))
}

/// Read the period from GitHub and report.
/// GitHub for the project at `path`: (owner/name, API base, client, token).
pub(crate) async fn github(path: &Path) -> Result<(String, String, reqwest::Client, String), String> {
    let p = path.to_path_buf();
    let repo = tokio::task::spawn_blocking(move || crate::forge::detect(&p))
        .await
        .ok()
        .flatten()
        .ok_or("the project's `origin` isn't on GitHub")?;
    let host = repo.host.clone();
    let (token, _) = tokio::task::spawn_blocking(move || crate::forge::github_token(&host))
        .await
        .ok()
        .flatten()
        .ok_or("not signed in to GitHub")?;
    let api = if repo.host == "github.com" {
        "https://api.github.com".to_string()
    } else {
        format!("https://{}/api/v3", repo.host)
    };
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .user_agent("gittem (https://gittem.com)")
        .build()
        .map_err(|e| e.to_string())?;
    Ok((format!("{}/{}", repo.owner, repo.name), api, http, token))
}

/// Every run created from `from` until now, a day at a time; and whether some day had more than
/// GitHub returns.
pub(crate) async fn runs_from(
    http: &reqwest::Client,
    token: &str,
    api: &str,
    owner_name: &str,
    from: i64,
    now: i64,
) -> Result<(Vec<Value>, bool), String> {
    let days_back: Vec<i64> =
        (0..=((now - from) / 86_400)).map(|d| from - from.rem_euclid(86_400) + d * 86_400).collect();
    let day_runs: Vec<Result<(Vec<Value>, bool), String>> =
        futures_util::stream::iter(days_back.into_iter().map(|day| {
            runs_on(http.clone(), token.to_string(), format!("{api}/repos/{owner_name}/actions/runs"), day)
        }))
        .buffer_unordered(6)
        .collect()
        .await;
    let mut runs: Vec<Value> = Vec::new();
    let mut truncated = false;
    for d in day_runs {
        let (r, cut) = d?;
        runs.extend(r);
        truncated |= cut;
    }
    Ok((runs, truncated))
}

fn now_s() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub async fn report(path: &Path, days: u64) -> Result<Report, String> {
    let (owner_name, api, http, token) = github(path).await?;
    let get = |url: String| gh_get(http.clone(), token.clone(), url);
    let now = now_s();
    let since = now - days as i64 * 86_400;
    // Merged PRs: closed ones by last update, newest first, until older than the period.
    let mut pulls: Vec<Value> = Vec::new();
    'pages: for page in 1..=(MAX_PULLS / 100) {
        let v = get(format!(
            "{api}/repos/{owner_name}/pulls?state=closed&sort=updated&direction=desc&per_page=100&page={page}"
        ))
        .await?;
        let a = v.as_array().cloned().unwrap_or_default();
        let n = a.len();
        for pr in a {
            if pr["updated_at"].as_str().and_then(epoch).is_some_and(|u| u < since) {
                break 'pages;
            }
            if pr["merged_at"].is_string() {
                pulls.push(pr);
            }
        }
        if n < 100 {
            break;
        }
    }
    // Runs from when the oldest PR opened (at most two weeks before the period), a day at a time:
    // GitHub answers a filtered list up to 1,000 runs.
    let oldest = pulls.iter().filter_map(|p| p["created_at"].as_str().and_then(epoch)).min().unwrap_or(since);
    let from = oldest.max(since - 14 * 86_400).min(since);
    let (mut runs, truncated) = runs_from(&http, &token, &api, &owner_name, from, now).await?;
    // PRs opened before that: their branch's runs, newest first, back to when they opened.
    let older: Vec<(String, String, i64)> = pulls
        .iter()
        .filter_map(pr_of)
        .filter(|p| p.merged >= since && p.opened < from && !p.head_repo.is_empty())
        .map(|p| {
            (
                format!("{api}/repos/{owner_name}/actions/runs?branch={}", crate::mcp::urlencode(p.head_ref)),
                p.head_repo.to_string(),
                p.opened,
            )
        })
        .collect();
    let by_branch: Vec<Vec<Value>> = futures_util::stream::iter(
        older
            .into_iter()
            .take(100)
            .map(|(url, head_repo, opened)| branch_runs(http.clone(), token.clone(), url, head_repo, opened)),
    )
    .buffer_unordered(6)
    .collect()
    .await;
    runs.extend(by_branch.into_iter().flatten());
    runs.sort_by_key(|r| r["id"].as_u64());
    runs.dedup_by_key(|r| r["id"].as_u64());
    // Runs GitHub touched when the PR merged: their end from their jobs.
    let unknown = ends_unknown(&pulls, &runs, &owner_name);
    let mut unread = unknown.len().saturating_sub(MAX_JOB_READS);
    let jobs_url = |id: u64| format!("{api}/repos/{owner_name}/actions/runs/{id}/jobs?per_page=100");
    let reads: Vec<(u64, String)> = unknown.into_iter().take(MAX_JOB_READS).map(|id| (id, jobs_url(id))).collect();
    let read: Vec<(u64, Result<Value, String>)> = futures_util::stream::iter(
        reads.into_iter().map(|(id, url)| tagged(id, gh_get(http.clone(), token.clone(), url))),
    )
    .buffer_unordered(8)
    .collect()
    .await;
    let ends: HashMap<u64, Value> = read.into_iter().filter_map(|(id, v)| v.ok().map(|v| (id, v))).collect();
    // Re-runs: what the attempt before concluded.
    let reruns: Vec<(u64, String)> = runs
        .iter()
        .filter(|r| {
            r["run_attempt"].as_u64().unwrap_or(1) > 1 && r["created_at"].as_str().and_then(epoch).unwrap_or(0) >= since
        })
        .filter_map(|r| {
            Some((
                r["id"].as_u64()?,
                format!(
                    "{api}/repos/{owner_name}/actions/runs/{}/attempts/{}",
                    r["id"].as_u64()?,
                    r["run_attempt"].as_u64()? - 1
                ),
            ))
        })
        .collect();
    unread += reruns.len().saturating_sub(MAX_ATTEMPT_READS);
    let read: Vec<(u64, Result<Value, String>)> = futures_util::stream::iter(
        reruns
            .into_iter()
            .take(MAX_ATTEMPT_READS)
            .map(|(id, url)| tagged(id, gh_get(http.clone(), token.clone(), url))),
    )
    .buffer_unordered(8)
    .collect()
    .await;
    let previous: HashMap<u64, String> =
        read.into_iter().filter_map(|(id, v)| Some((id, v.ok()?["conclusion"].as_str()?.to_string()))).collect();
    for r in runs.iter_mut() {
        if let Some(p) = r["id"].as_u64().and_then(|id| previous.get(&id)) {
            r["previous_conclusion"] = Value::String(p.clone());
        }
        let Some(v) = r["id"].as_u64().and_then(|id| ends.get(&id)) else { continue };
        let jobs = v["jobs"].as_array().cloned().unwrap_or_default();
        // No jobs: it failed before any started.
        let end = jobs
            .iter()
            .filter_map(|j| j["completed_at"].as_str())
            .max_by_key(|t| epoch(t))
            .map(String::from)
            .or_else(|| r["run_started_at"].as_str().map(String::from));
        if let Some(end) = end {
            r["updated_at"] = Value::String(end);
            r["end_from_jobs"] = Value::Bool(true);
        }
    }
    let mut rep = compute(&owner_name, since, &pulls, &runs, truncated);
    rep.pr_runs.sort_unstable();
    // The critical path of the five slowest successful PR runs.
    rep.unread = unread;
    for (id, workflow, url, duration) in slowest_ids(&runs, &rep.pr_runs, since, 5) {
        let Ok(v) = get(jobs_url(id)).await else { continue };
        let jobs = v["jobs"].as_array().cloned().unwrap_or_default();
        let Some((path, last)) = critical_path(&jobs) else { continue };
        let span = |a: &Value, b: &Value| -> u64 {
            a.as_str().and_then(epoch).zip(b.as_str().and_then(epoch)).map(|(x, y)| (y - x).max(0) as u64).unwrap_or(0)
        };
        let job_s = span(&last["started_at"], &last["completed_at"]);
        // Setup: steps that check out, install, restore caches or set things up.
        let setup: u64 = last["steps"]
            .as_array()
            .map(|s| {
                s.iter()
                    .filter(|x| {
                        let n = x["name"].as_str().unwrap_or("").to_lowercase();
                        [
                            "set up",
                            "setup",
                            "checkout",
                            "install",
                            "cache",
                            "restore",
                            "download",
                            "post ",
                            "complete job",
                        ]
                        .iter()
                        .any(|w| n.contains(w))
                    })
                    .map(|x| span(&x["started_at"], &x["completed_at"]))
                    .sum()
            })
            .unwrap_or(0);
        rep.slowest.push(SlowRun {
            workflow,
            url,
            duration_s: duration,
            job: last["name"].as_str().unwrap_or("").to_string(),
            job_s,
            job_setup_s: setup,
            path,
        });
    }
    Ok(rep)
}

// ---- flaky tests from CI history (L10) ----

/// A test that failed in a run that then passed on a re-run of the same commit.
#[derive(Debug, Clone, Serialize)]
pub struct CiFlakyTest {
    pub test: String,
    /// Runs it failed in and that passed on a re-run.
    pub times: usize,
    pub jobs: Vec<String>,
    pub last: String,
    /// The failed attempt, last time.
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct CiFlaky {
    pub repo: String,
    pub since: String,
    /// Runs that failed and then passed on a re-run.
    pub runs: usize,
    /// Of those, the ones whose failed jobs' logs were read.
    pub read: usize,
    pub tests: Vec<CiFlakyTest>,
    /// Jobs that failed and passed on a re-run without a test named in their log: (job, times).
    pub jobs: Vec<(String, usize)>,
}

/// The same test as runners print it: vitest's `file.ts:123 > name` and project label dropped.
pub fn test_key(t: &str) -> String {
    static LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:.*?\s{2,})?(\S+?\.[cm]?[jt]sx?)(?::\d+)?( > .*)$").unwrap()
    });
    match LINE.captures(t) {
        Some(c) => format!("{}{}", &c[1], &c[2]),
        None => t.to_string(),
    }
}

/// What one run's failed attempt failed on: (job, tests) per failed job.
async fn failed_attempt(
    http: reqwest::Client,
    token: String,
    api: String,
    owner_name: String,
    run: Value,
) -> Option<(Value, Vec<(String, Vec<String>)>)> {
    let id = run["id"].as_u64()?;
    let prev = run["run_attempt"].as_u64()?.checked_sub(1).filter(|&a| a > 0)?;
    let base = format!("{api}/repos/{owner_name}/actions/runs/{id}/attempts/{prev}");
    let attempt = gh_get(http.clone(), token.clone(), base.clone()).await.ok()?;
    if !matches!(attempt["conclusion"].as_str(), Some("failure" | "timed_out")) {
        return None;
    }
    let jobs = gh_get(http.clone(), token.clone(), format!("{base}/jobs?per_page=100")).await.ok()?;
    let failed: Vec<Value> = jobs["jobs"]
        .as_array()
        .map(|a| {
            a.iter().filter(|j| matches!(j["conclusion"].as_str(), Some("failure" | "timed_out"))).cloned().collect()
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for j in failed.iter().take(3) {
        let name = j["name"].as_str().unwrap_or("").to_string();
        let jid = j["id"].as_u64().unwrap_or(0);
        let mut tests = Vec::new();
        for attempt in 0..2u64 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
            if let Ok(r) =
                http.get(format!("{api}/repos/{owner_name}/actions/jobs/{jid}/logs")).bearer_auth(&token).send().await
            {
                if r.status().is_success() {
                    if let Ok(b) = r.bytes().await {
                        tests = crate::cifail::summarize(&String::from_utf8_lossy(&b), 40).tests;
                        break;
                    }
                }
            }
        }
        out.push((name, tests));
    }
    Some((attempt, out))
}

/// Tests that failed and then passed on a re-run of the same commit in the last `days`, from
/// GitHub Actions. At most `MAX_FLAKY_RUNS` such runs are read, newest first.
pub async fn flaky(path: &Path, days: u64) -> Result<CiFlaky, String> {
    const MAX_FLAKY_RUNS: usize = 80;
    let (owner_name, api, http, token) = github(path).await?;
    let now = now_s();
    let since = now - days as i64 * 86_400;
    let (runs, _) = runs_from(&http, &token, &api, &owner_name, since, now).await?;
    let mut reruns: Vec<Value> = runs
        .into_iter()
        .filter(|r| r["run_attempt"].as_u64().unwrap_or(1) > 1 && r["conclusion"].as_str() == Some("success"))
        .collect();
    reruns.sort_by_key(|r| std::cmp::Reverse(r["id"].as_u64()));
    let read: Vec<Option<(Value, Vec<(String, Vec<String>)>)>> = futures_util::stream::iter(
        reruns
            .iter()
            .take(MAX_FLAKY_RUNS)
            .cloned()
            .map(|r| failed_attempt(http.clone(), token.clone(), api.clone(), owner_name.clone(), r)),
    )
    .buffer_unordered(6)
    .collect()
    .await;
    let mut out = CiFlaky { repo: owner_name, since: date(since), ..Default::default() };
    let mut tests: BTreeMap<String, CiFlakyTest> = BTreeMap::new();
    let mut jobs: BTreeMap<String, usize> = BTreeMap::new();
    for (attempt, failed) in read.into_iter().flatten() {
        out.runs += 1;
        out.read += usize::from(failed.iter().any(|(_, ts)| !ts.is_empty()));
        let at = attempt["run_started_at"].as_str().and_then(epoch).map(date).unwrap_or_default();
        let url = attempt["html_url"].as_str().unwrap_or("").to_string();
        let mut seen = std::collections::HashSet::new();
        for (job, ts) in failed {
            if ts.is_empty() {
                // A job that only checks the others passed failed because they did.
                if !is_gate(&job) {
                    *jobs.entry(job).or_default() += 1;
                }
                continue;
            }
            for t in ts {
                let key = test_key(&t);
                let e = tests.entry(key.clone()).or_insert_with(|| CiFlakyTest {
                    test: key.clone(),
                    times: 0,
                    jobs: Vec::new(),
                    last: String::new(),
                    url: String::new(),
                });
                if seen.insert(key) {
                    e.times += 1;
                }
                if !e.jobs.contains(&job) {
                    e.jobs.push(job.clone());
                }
                if at > e.last {
                    e.last = at.clone();
                    e.url = url.clone();
                }
            }
        }
    }
    out.tests = tests.into_values().collect();
    out.tests.sort_by(|a, b| b.times.cmp(&a.times).then(b.last.cmp(&a.last)));
    out.jobs = jobs.into_iter().collect();
    out.jobs.sort_by(|a, b| b.1.cmp(&a.1));
    Ok(out)
}

type FlakyCache = HashMap<(std::path::PathBuf, u64), (std::time::Instant, CiFlaky)>;
static FLAKY: std::sync::LazyLock<std::sync::Mutex<FlakyCache>> = std::sync::LazyLock::new(Default::default);
static FLAKY_BUSY: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>> =
    std::sync::LazyLock::new(Default::default);
/// The period a CI failure's tests are checked against.
pub const FLAKY_DAYS: u64 = 30;

/// `flaky`, kept for an hour.
pub async fn flaky_cached(path: &Path, days: u64) -> Result<CiFlaky, String> {
    let key = (path.to_path_buf(), days);
    if let Some((_, f)) =
        FLAKY.lock().ok().and_then(|c| c.get(&key).filter(|(at, _)| at.elapsed() < Duration::from_secs(3600)).cloned())
    {
        return Ok(f);
    }
    let f = flaky(path, days).await?;
    if let Ok(mut c) = FLAKY.lock() {
        c.insert(key, (std::time::Instant::now(), f.clone()));
    }
    Ok(f)
}

/// The project's flaky tests in CI over the last `FLAKY_DAYS`, when read in the last 6 hours.
/// Otherwise starts reading them in the background (once at a time) and returns None. A project
/// GitHub can't be read for is remembered as having none, for an hour.
pub fn cached(path: &Path) -> Option<CiFlaky> {
    let known = FLAKY.lock().ok().and_then(|c| {
        c.get(&(path.to_path_buf(), FLAKY_DAYS))
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(6 * 3600))
            .map(|(_, f)| f.clone())
    });
    if known.is_none() {
        let p = path.to_path_buf();
        if FLAKY_BUSY.lock().map(|mut b| b.insert(p.clone())).unwrap_or(false) {
            std::thread::spawn(move || {
                if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
                    if rt.block_on(flaky_cached(&p, FLAKY_DAYS)).is_err() {
                        if let Ok(mut c) = FLAKY.lock() {
                            c.insert(
                                (p.clone(), FLAKY_DAYS),
                                (std::time::Instant::now() - Duration::from_secs(5 * 3600), CiFlaky::default()),
                            );
                        }
                    }
                }
                if let Ok(mut b) = FLAKY_BUSY.lock() {
                    b.remove(&p);
                }
            });
        }
    }
    known
}

/// Whether a test id from a local run and one from CI name the same test. CI may run from a
/// subdirectory, so its ids can be a suffix of the local ones, or the other way round.
pub fn same_test(local: &str, ci: &str) -> bool {
    let (a, b) = (test_key(local), test_key(ci));
    a == b
        || a.ends_with(&format!("/{b}"))
        || a.ends_with(&format!("::{b}"))
        || b.ends_with(&format!("/{a}"))
        || b.ends_with(&format!("::{a}"))
}

/// A note for a CI failure whose failing tests are known to be flaky in CI. When the project's
/// flaky tests haven't been read in the last 6 hours, starts reading them and says nothing yet.
pub fn flaky_note(path: &Path, tests: &[String]) -> String {
    if tests.is_empty() {
        return String::new();
    }
    let Some(f) = cached(path) else { return String::new() };
    f.known(tests)
        .iter()
        .map(|(t, n)| format!("\nKnown flaky in CI: `{t}` failed and then passed on a re-run of the same commit {n} time{} since {}. Re-run the job before changing code for it.", if *n == 1 { "" } else { "s" }, f.since))
        .collect()
}

/// A job that only checks that the others passed (`alls-green`, "all required checks").
pub(crate) fn is_gate(job: &str) -> bool {
    let j = job.to_lowercase();
    j.contains("required")
        || j.contains("alls-green")
        || (j.contains("all") && ["check", "pass", "green", "status"].iter().any(|w| j.contains(w)))
}

impl CiFlaky {
    pub fn render(&self) -> String {
        let mut o = format!(
            "{}: {} runs since {} failed and then passed on a re-run of the same commit",
            self.repo, self.runs, self.since
        );
        if self.runs == 0 {
            return o;
        }
        o.push_str(&format!(". In {} of them the failed attempt's logs name the failing tests.\n", self.read));
        if !self.tests.is_empty() {
            o.push_str("\nFlaky tests:\n");
            for t in self.tests.iter().take(20) {
                o.push_str(&format!(
                    "  {}× {} (in {}; last {}: {})\n",
                    t.times,
                    t.test,
                    t.jobs.join(", "),
                    t.last,
                    t.url
                ));
            }
            if self.tests.len() > 20 {
                o.push_str(&format!("  … and {} more, each once (--json lists them all)\n", self.tests.len() - 20));
            }
        }
        if !self.jobs.is_empty() {
            o.push_str("\nJobs that failed then passed with no test named:\n");
            for (j, n) in self.jobs.iter().take(15) {
                o.push_str(&format!("  {n}× {j}\n"));
            }
        }
        o.trim_end().to_string()
    }

    /// The tests of `tests` known to be flaky here, with how often.
    pub fn known(&self, tests: &[String]) -> Vec<(String, usize)> {
        tests
            .iter()
            .filter_map(|t| self.tests.iter().find(|f| same_test(t, &f.test)).map(|f| (t.clone(), f.times)))
            .collect()
    }
}

fn dur(s: u64) -> String {
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min", (s + 30) / 60),
        _ => format!("{:.1} h", s as f64 / 3600.0),
    }
}

impl Report {
    pub fn render(&self) -> String {
        let mut o = String::new();
        o.push_str(&format!("{}: {} pull requests merged since {}\n", self.repo, self.prs, self.since));
        if self.prs == 0 {
            return o.trim_end().to_string();
        }
        o.push_str(&format!(
            "Waiting on CI per PR: median {}, 90th percentile {}, {} in all\nRuns per PR: median {}; {} of {} PRs had a failed run before merging\nFailed, then passed on a re-run of the same commit: {} runs (flaky, not fixed)\nMerged while checks were still running: {}; while a check had failed: {}\n",
            dur(self.wait_median_s),
            dur(self.wait_p90_s),
            dur(self.wait_total_s),
            self.runs_per_pr_median,
            self.prs_with_failure,
            self.prs,
            self.passed_on_rerun,
            self.merged_while_running,
            self.merged_while_red
        ));
        o.push_str(&format!("The base moved during the wait: median {} pushes per PR; {} PRs took it in (a merge of the base or a rebase), starting {} more runs\n", self.base_moves_median, self.prs_updated_from_base, self.runs_after_base_updates));
        if self.unread > 0 {
            o.push_str(&format!("({} runs' ends or earlier attempts weren't read, past the limit of GitHub calls: counted as done by the merge and not flaky.)\n", self.unread));
        }
        if self.truncated {
            o.push_str("(On some day GitHub had more than 1,000 runs and returned the newest 1,000: some PRs may be missing runs.)\n");
        }
        o.push_str("\nBy author:\n");
        for a in &self.by_author {
            o.push_str(&format!(
                "  {:<24} {:<11} {:>3} PRs, median wait {:>7}, {:>3} runs, {} with a failed run\n",
                a.author,
                a.kind,
                a.prs,
                dur(a.wait_median_s),
                a.runs,
                a.prs_with_failure
            ));
        }
        o.push_str("\nLongest waits:\n");
        for p in self.pulls.iter().take(5) {
            o.push_str(&format!(
                "  #{} {} — {} on CI over {} open, {} runs, {} failed, {} re-run{}\n",
                p.number,
                p.title.chars().take(60).collect::<String>(),
                dur(p.wait_s),
                dur(p.open_s),
                p.runs,
                p.failed_runs,
                p.reruns,
                if p.merged_while_running { "; merged while running" } else { "" }
            ));
        }
        o.push_str("\nWorkflows:\n");
        for w in &self.workflows {
            o.push_str(&format!(
                "  {:<32} {:>4} runs, {:>3} failed, median {:>7}, {} passed on re-run\n",
                w.workflow.chars().take(32).collect::<String>(),
                w.runs,
                w.failed,
                dur(w.duration_median_s),
                w.passed_on_rerun
            ));
        }
        if !self.slowest.is_empty() {
            o.push_str("\nWhat the slowest PR runs waited on:\n");
            for s in &self.slowest {
                let via = if s.path.len() > 1 {
                    format!(" (critical path: {})", s.path.join(" → "))
                } else {
                    String::new()
                };
                o.push_str(&format!(
                    "  {} {}: job `{}`, {}, {} of it setup{via}\n    {}\n",
                    s.workflow,
                    dur(s.duration_s),
                    s.job,
                    dur(s.job_s),
                    dur(s.job_setup_s),
                    s.url
                ));
            }
        }
        o.trim_end().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn dates_and_intervals() {
        assert_eq!(epoch("1970-01-02T00:00:01Z"), Some(86_401));
        assert_eq!(timestamp(epoch("2026-12-18T13:05:09Z").unwrap()), "2026-12-18T13:05:09Z");
        assert_eq!(epoch("2026-12-18T10:30:00Z"), Some(1_797_589_800));
        assert_eq!(date(1_797_589_800), "2026-12-18");
        assert_eq!(date(epoch("2024-02-29T23:59:59Z").unwrap()), "2024-02-29");
        assert_eq!(union_len(vec![(0, 10), (5, 15), (20, 25), (30, 30)]), 20);
    }

    #[test]
    fn waits_runs_and_reruns_per_pr() {
        let pr = |n: u64, login: &str, branch: &str, created: &str, merged: &str, sha: &str| json!({ "number": n, "title": format!("PR {n}"), "user": { "login": login, "type": "User" }, "head": { "ref": branch, "sha": sha, "repo": { "full_name": "fork/x" } }, "created_at": created, "merged_at": merged, "html_url": "" });
        let run = |id: u64, prs: &[u64], branch: &str, sha: &str, start: &str, end: &str, attempt: u64, concl: &str| json!({ "id": id, "name": "CI", "path": ".github/workflows/ci.yml", "head_sha": sha, "head_branch": branch, "head_repository": { "full_name": "fork/x" }, "pull_requests": prs.iter().map(|n| json!({ "number": n })).collect::<Vec<_>>(), "created_at": start, "run_started_at": start, "updated_at": end, "run_attempt": attempt, "conclusion": concl, "status": "completed", "html_url": "" });
        let pulls = vec![
            pr(1, "ana", "fix", "2026-12-01T09:00:00Z", "2026-12-01T12:00:00Z", "b"),
            // A fork: no linked runs, matched by branch.
            pr(2, "claude-bot", "claude/x", "2026-12-02T09:00:00Z", "2026-12-02T10:00:00Z", "z"),
        ];
        let runs = vec![
            run(10, &[1], "fix", "a", "2026-12-01T09:00:00Z", "2026-12-01T09:10:00Z", 1, "failure"),
            run(11, &[1], "fix", "b", "2026-12-01T09:05:00Z", "2026-12-01T09:20:00Z", 2, "success"),
            run(12, &[1], "fix", "b", "2026-12-01T10:00:00Z", "2026-12-01T10:05:00Z", 1, "success"),
            run(20, &[], "claude/x", "z", "2026-12-02T09:10:00Z", "2026-12-02T09:30:00Z", 1, "success"),
        ];
        let r = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &runs, false);
        assert_eq!(r.prs, 2);
        let p1 = r.pulls.iter().find(|p| p.number == 1).unwrap();
        // 09:00–09:20 and 10:00–10:05.
        assert_eq!((p1.wait_s, p1.runs, p1.failed_runs, p1.reruns), (25 * 60, 3, 1, 1));
        let p2 = r.pulls.iter().find(|p| p.number == 2).unwrap();
        assert_eq!((p2.wait_s, p2.runs), (20 * 60, 1));
        // The re-run isn't known to have followed a failure.
        assert_eq!((r.prs_with_failure, r.passed_on_rerun), (1, 0));
        let mut with_prev = runs.clone();
        with_prev[1]["previous_conclusion"] = json!("failure");
        assert_eq!(
            compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &with_prev, false).passed_on_rerun,
            1
        );
        with_prev[1]["previous_conclusion"] = json!("action_required");
        let approved = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &with_prev, false);
        assert_eq!((approved.passed_on_rerun, approved.pulls.iter().find(|p| p.number == 1).unwrap().reruns), (0, 0));
        assert!(r.by_author.iter().any(|a| a.author == "claude-bot" && a.kind == "Claude Code"));
        // A run GitHub touched at the merge has its end read from its jobs.
        let mut touched = runs.clone();
        touched.push(run(13, &[], "fix", "b", "2026-12-01T11:00:00Z", "2026-12-01T12:00:01Z", 1, "success"));
        assert_eq!(ends_unknown(&pulls, &touched, "o/x"), vec![13]);
        // Not read: it counts as done at the merge, so PR 1 waited 25 min + 1 h.
        let t = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &touched, false);
        let p1 = t.pulls.iter().find(|p| p.number == 1).unwrap();
        assert_eq!((p1.wait_s, p1.merged_while_running), (85 * 60, false));
        // Read from its jobs: it ended at 11:30.
        touched[4]["updated_at"] = json!("2026-12-01T11:30:00Z");
        touched[4]["end_from_jobs"] = json!(true);
        let t = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &touched, false);
        assert_eq!(t.pulls.iter().find(|p| p.number == 1).unwrap().wait_s, 55 * 60);
    }

    #[test]
    fn base_moves_and_updates_from_the_base() {
        assert!(merges_base("Merge branch 'main' into fix-login", "main"));
        assert!(merges_base("Merge remote-tracking branch 'origin/main' into x", "main"));
        assert!(merges_base("Merge branch 'main' of github.com:o/x", "main"));
        assert!(merges_base("Merge main into feature", "main"));
        assert!(!merges_base("Merge pull request #12 from a/b", "main"));
        assert!(!merges_base("Merge branch 'maintenance' into x", "main"));
        let pr = |n: u64, branch: &str, created: &str, merged: &str, sha: &str| json!({ "number": n, "title": "t", "user": { "login": "ana", "type": "User" }, "base": { "ref": "main" }, "head": { "ref": branch, "sha": sha, "repo": { "full_name": "o/x" } }, "created_at": created, "merged_at": merged, "html_url": "" });
        let run = |id: u64, event: &str, branch: &str, sha: &str, msg: &str, at: &str| json!({ "id": id, "name": "CI", "path": ".github/workflows/ci.yml", "event": event, "head_sha": sha, "head_branch": branch, "head_commit": { "message": msg }, "head_repository": { "full_name": "o/x" }, "pull_requests": [], "created_at": at, "run_started_at": at, "updated_at": at, "run_attempt": 1, "conclusion": "success", "status": "completed", "html_url": "" });
        let pulls = vec![
            pr(1, "fix", "2026-12-01T09:00:00Z", "2026-12-01T15:00:00Z", "d"),
            pr(2, "docs", "2026-12-01T09:00:00Z", "2026-12-01T15:00:00Z", "q"),
        ];
        let runs = vec![
            run(1, "pull_request", "fix", "a", "Fix the login", "2026-12-01T09:00:00Z"),
            run(2, "push", "main", "m1", "Merge pull request #7", "2026-12-01T10:00:00Z"),
            run(3, "push", "main", "m1", "Merge pull request #7", "2026-12-01T10:00:05Z"),
            // Rebased onto the new main: the same message, a new commit.
            run(4, "pull_request", "fix", "b", "Fix the login", "2026-12-01T11:00:00Z"),
            run(5, "push", "main", "m2", "Merge pull request #8", "2026-12-01T12:00:00Z"),
            // Update branch.
            run(6, "pull_request", "fix", "c", "Merge branch 'main' into fix", "2026-12-01T13:00:00Z"),
            run(7, "pull_request", "fix", "c", "Merge branch 'main' into fix", "2026-12-01T13:00:01Z"),
            // A fix of its own: not an update from the base.
            run(8, "pull_request", "fix", "d", "Handle the empty password", "2026-12-01T14:00:00Z"),
            run(9, "pull_request", "docs", "q", "Docs", "2026-12-01T14:30:00Z"),
        ];
        let r = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &runs, false);
        let p1 = r.pulls.iter().find(|p| p.number == 1).unwrap();
        assert_eq!((p1.base_moves, p1.base_updates), (2, 2));
        let p2 = r.pulls.iter().find(|p| p.number == 2).unwrap();
        assert_eq!((p2.base_moves, p2.base_updates), (0, 0));
        assert_eq!((r.prs_updated_from_base, r.runs_after_base_updates), (1, 3));
        assert!(r.render().contains("1 PRs took it in (a merge of the base or a rebase), starting 3 more runs"));
    }

    #[test]
    fn test_keys_drop_vitest_lines_and_projects() {
        assert_eq!(
            test_key("build  playground/a/__tests__/a.spec.ts > build tests > works"),
            "playground/a/__tests__/a.spec.ts > build tests > works"
        );
        assert_eq!(
            test_key("packages/vite/src/node/__tests__/build.spec.ts:2431 > watch mode > x"),
            "packages/vite/src/node/__tests__/build.spec.ts > watch mode > x"
        );
        assert_eq!(test_key("tests/test_a.py::test_x[1]"), "tests/test_a.py::test_x[1]");
        assert_eq!(
            test_key("e2e-browser (chromium)  packages/vue/__tests__/e2e/T.spec.ts > e2e: T > x"),
            "packages/vue/__tests__/e2e/T.spec.ts > e2e: T > x"
        );
        let f = CiFlaky {
            tests: vec![CiFlakyTest {
                test: "a.spec.ts > x".into(),
                times: 3,
                jobs: vec![],
                last: String::new(),
                url: String::new(),
            }],
            ..Default::default()
        };
        assert_eq!(
            f.known(&["a.spec.ts:12 > x".to_string(), "b".to_string()]),
            vec![("a.spec.ts:12 > x".to_string(), 3)]
        );
        assert!(same_test("sklearn/callback/tests/test_c.py::test_a", "callback/tests/test_c.py::test_a"));
        assert!(same_test("nu-command::commands::insert::x", "commands::insert::x"));
        assert!(!same_test("tests/test_c.py::test_a", "tests/test_c.py::test_ab"));
    }

    #[test]
    fn the_critical_path_skips_the_gate_job() {
        let job = |name: &str, s: &str, e: &str| json!({ "name": name, "started_at": s, "completed_at": e });
        let mut jobs = vec![
            job("lint", "2026-12-01T10:00:00Z", "2026-12-01T10:02:00Z"),
            job("build", "2026-12-01T10:00:00Z", "2026-12-01T10:05:00Z"),
            job("test (3)", "2026-12-01T10:05:10Z", "2026-12-01T10:40:00Z"),
            job("test (1)", "2026-12-01T10:05:10Z", "2026-12-01T10:20:00Z"),
            job("check", "2026-12-01T10:40:01Z", "2026-12-01T10:40:05Z"),
        ];
        jobs.push(json!({ "name": "notify", "conclusion": "skipped", "started_at": "2026-12-01T10:40:05Z", "completed_at": "2026-12-01T10:40:05Z" }));
        let (path, longest) = critical_path(&jobs).unwrap();
        assert_eq!(path, vec!["build", "test (3)", "check"]);
        assert_eq!(longest["name"], "test (3)");
    }
}
