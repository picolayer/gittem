//! The report computed from what GitHub returned: each merged PR's runs, its wait on CI, its
//! failures and re-runs, how the base moved under it; and a run's critical path from its jobs.

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;

use super::time::{date, epoch, union_len};
use super::{AuthorRow, PrRow, Report, WorkflowRow};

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
    /// The labels of its jobs that no runner picked up, when only that ended it: in this attempt,
    /// or else in the one before.
    no_runner: Vec<String>,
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
        no_runner: v["no_runner"]
            .as_array()
            .map(|a| a.iter().filter_map(|l| l.as_str().map(String::from)).collect())
            .unwrap_or_default(),
        checked: v["end_from_jobs"].as_bool().unwrap_or(false),
    })
}

/// Waiting for a maintainer to approve, or never started: not CI time.
fn ran(r: &Run) -> bool {
    !matches!(r.conclusion.as_deref(), Some("action_required" | "skipped" | "stale"))
}

pub(super) struct Pr<'a> {
    v: &'a Value,
    number: u64,
    pub(super) opened: i64,
    pub(super) merged: i64,
    pub(super) head_repo: &'a str,
    pub(super) head_ref: &'a str,
}

pub(super) fn pr_of(v: &Value) -> Option<Pr<'_>> {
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
pub(super) fn ends_unknown(pulls: &[Value], runs: &[Value], base: &str) -> Vec<u64> {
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
                wait_s: (!mine.is_empty()).then_some(wait),
                open_s: (merged - opened).max(0) as u64,
                runs: (!mine.is_empty()).then_some(mine.len()),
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
    // A PR none of whose runs were found has an unknown wait, not a wait of 0.
    let mut waits: Vec<u64> = rows.iter().filter_map(|r| r.0.wait_s).collect();
    let mut rpp: Vec<u64> = rows.iter().filter_map(|r| r.0.runs.map(|n| n as u64)).collect();
    let mut moves: Vec<u64> = rows.iter().filter(|r| r.0.runs.is_some()).map(|r| r.0.base_moves as u64).collect();
    let mut rep = Report {
        repo: repo.to_string(),
        since: date(since),
        prs: rows.len(),
        runs_read: runs.len(),
        pr_runs,
        truncated,
        prs_without_runs: rows.iter().filter(|r| r.0.runs.is_none()).count(),
        wait_median_s: pct(&mut waits, 0.5),
        wait_p90_s: pct(&mut waits, 0.9),
        wait_total_s: waits.iter().sum(),
        runs_per_pr_median: pct(&mut rpp, 0.5) as f64,
        prs_with_failure: rows.iter().filter(|r| r.0.failed_runs > 0).count(),
        passed_on_rerun: runs.iter().filter(|r| r.created >= since && r.passed_after_failing()).count(),
        no_runner: runs.iter().filter(|r| r.created >= since && !r.no_runner.is_empty()).count(),
        no_runner_labels: super::runner::by_label(
            runs.iter().filter(|r| r.created >= since).map(|r| r.no_runner.as_slice()),
        ),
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
            let mut w: Vec<u64> = rs.iter().filter_map(|r| r.wait_s).collect();
            AuthorRow {
                author,
                kind,
                prs: rs.len(),
                wait_median_s: pct(&mut w, 0.5),
                runs: rs.iter().filter_map(|r| r.runs).sum(),
                prs_with_failure: rs.iter().filter(|r| r.failed_runs > 0).count(),
            }
        })
        .collect();
    rep.by_author.sort_by(|a, b| b.prs.cmp(&a.prs).then(b.wait_median_s.cmp(&a.wait_median_s)));
    rep.by_author.truncate(15);
    let mut all: Vec<PrRow> = rows.into_iter().map(|r| r.0).collect();
    all.sort_by_key(|a| std::cmp::Reverse(a.wait_s));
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
    rep.workflows.sort_by_key(|a| std::cmp::Reverse(a.runs));
    rep.workflows.truncate(12);
    rep
}

/// The runs to look into for the critical path: the slowest of the PRs' successful runs.
pub(super) fn slowest_ids(runs: &[Value], of: &[u64], since: i64, n: usize) -> Vec<(u64, String, String, u64)> {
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
    v.sort_by_key(|a| std::cmp::Reverse(a.3));
    v.truncate(n);
    v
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

#[cfg(test)]
mod tests {
    use super::super::NO_RUNNER;
    use super::*;
    use serde_json::json;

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
        assert_eq!((p1.wait_s, p1.runs, p1.failed_runs, p1.reruns), (Some(25 * 60), Some(3), 1, 1));
        let p2 = r.pulls.iter().find(|p| p.number == 2).unwrap();
        assert_eq!((p2.wait_s, p2.runs), (Some(20 * 60), Some(1)));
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
        // No runner picked up a job of run 10, nor one in the first attempt of run 11.
        let mut idle = runs.clone();
        idle[0]["conclusion"] = json!(NO_RUNNER);
        idle[0]["no_runner"] = json!(["macos-latest"]);
        idle[1]["previous_conclusion"] = json!(NO_RUNNER);
        idle[1]["no_runner"] = json!(["macos-latest"]);
        let i = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &idle, false);
        assert_eq!((i.prs_with_failure, i.passed_on_rerun, i.workflows[0].failed), (0, 0, 0));
        assert_eq!((i.no_runner, i.no_runner_labels.clone()), (2, vec![("macos-latest".to_string(), 2)]));
        assert!(i.render().contains("No runner picked up a job: 2 runs (macos-latest 2×);"), "{}", i.render());
        // A PR none of whose runs were read: unknown, not 0, and out of the medians.
        let mut more = pulls.clone();
        more.push(pr(3, "ana", "docs", "2026-12-03T09:00:00Z", "2026-12-03T10:00:00Z", "d"));
        let r3 = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &more, &runs, false);
        let p3 = r3.pulls.iter().find(|p| p.number == 3).unwrap();
        assert_eq!((p3.wait_s, p3.runs, r3.prs_without_runs), (None, None, 1));
        assert_eq!((r3.wait_median_s, r3.runs_per_pr_median), (r.wait_median_s, r.runs_per_pr_median));
        assert_eq!(r3.pulls.last().map(|p| p.number), Some(3), "unknown waits sort last");
        let text = r3.render();
        assert!(text.contains("Waiting on CI per PR (the 2 PRs whose runs were found)"), "{text}");
        assert!(text.contains("No runs found for 1 PRs: their wait and runs are unknown, not 0"), "{text}");
        assert!(text.contains("#3 PR 3 — unknown on CI over 1.0 h open, unknown runs"), "{text}");
        let mut partial = r3.clone();
        (partial.runs_listed, partial.runs_counted) = (1000, 1873);
        assert!(partial.render().lines().next().unwrap().ends_with("— partial: 1000 of 1873 runs read (GitHub lists 1,000 at most, even for a quarter of an hour); some PRs may miss runs"));
        assert!(r.by_author.iter().any(|a| a.author == "claude-bot" && a.kind == "Claude Code"));
        // A run GitHub touched at the merge has its end read from its jobs.
        let mut touched = runs.clone();
        touched.push(run(13, &[], "fix", "b", "2026-12-01T11:00:00Z", "2026-12-01T12:00:01Z", 1, "success"));
        assert_eq!(ends_unknown(&pulls, &touched, "o/x"), vec![13]);
        // Not read: it counts as done at the merge, so PR 1 waited 25 min + 1 h.
        let t = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &touched, false);
        let p1 = t.pulls.iter().find(|p| p.number == 1).unwrap();
        assert_eq!((p1.wait_s, p1.merged_while_running), (Some(85 * 60), false));
        // Read from its jobs: it ended at 11:30.
        touched[4]["updated_at"] = json!("2026-12-01T11:30:00Z");
        touched[4]["end_from_jobs"] = json!(true);
        let t = compute("o/x", epoch("2026-12-01T00:00:00Z").unwrap(), &pulls, &touched, false);
        assert_eq!(t.pulls.iter().find(|p| p.number == 1).unwrap().wait_s, Some(55 * 60));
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
