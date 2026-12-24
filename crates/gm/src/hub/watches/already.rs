//! What a new wait asks for that has already happened, so it returns at once.

use super::{SharedHub, Watch, event, fire_to, pr_event};

/// What a new wait asks for that has already happened: its PR merged or closed, CI finished on
/// the commit the waiter has checked out, or (for a wait on reviews only) the PR's review. Fired
/// to that watch alone, so `gm wait` and `wait_for` return at once.
pub async fn already(hub: SharedHub, w: Watch, head: Option<String>, head_branch: Option<String>) {
    let Some(path) = hub.projects().into_iter().find(|p| p.id == w.project).map(|p| p.path.clone()) else { return };
    let wants = |k: &str| w.events.iter().any(|e| e == k || e == "any");
    let waits_ci = w.events.iter().any(|e| matches!(e.as_str(), "ci_failed" | "ci_passed" | "any"));
    // A checkout's commit says something only about its own branch.
    let mine = |branch: &str| head_branch.as_deref() == Some(branch);
    let pr = match (w.pr, &w.branch) {
        (Some(n), _) => {
            crate::forge::pulls_by_number(&path, &[n]).await.ok().and_then(|mut v| v.pop()).map(|(_, pr)| pr)
        }
        (None, Some(b)) => {
            crate::forge::pulls_for_branches(&path, std::slice::from_ref(b)).await.ok().and_then(|mut m| m.remove(b))
        }
        _ => None,
    };
    if let Some(pr) = pr {
        let at_head = match &head {
            Some(h) if mine(&pr.branch) => pr.head_sha == *h,
            _ => true,
        };
        // A branch's earlier PR that merged says nothing about new commits on it.
        let this_pr = w.pr.is_some() || at_head;
        let ci = match pr.checks.as_str() {
            "success" => Some("ci_passed"),
            "failure" => Some("ci_failed"),
            _ => None,
        };
        let review = match pr.review.as_str() {
            "approved" => Some("approved"),
            "changes_requested" => Some("changes_requested"),
            _ => None,
        };
        let found = match pr.state.as_str() {
            "merged" if this_pr && wants("merged") => Some(("merged", format!("already merged into {}", pr.base))),
            "closed" if this_pr && wants("closed") => Some(("closed", "already closed".to_string())),
            "open" | "draft" if at_head => match (ci.filter(|k| wants(k)), review.filter(|k| wants(k) && !waits_ci)) {
                (Some(k), _) => Some((k, "the last commit's checks had already finished".to_string())),
                (None, Some(k)) => Some((k, "already".to_string())),
                _ => None,
            },
            _ => None,
        };
        if let Some((kind, detail)) = found {
            fire_to(&hub, pr_event(&w.project, kind, &pr, detail), &w.id);
        }
        return;
    }
    // A branch with no pull request: its runs on the checked-out commit, once all have ended.
    let (Some(b), Some(h), Some(v)) = (w.branch.as_ref(), head.as_ref(), hub.forge.peek(&w.project)) else { return };
    if !mine(b) {
        return;
    }
    // The forge view keeps runs' commits short.
    let runs: Vec<&crate::forge::PipelineRun> =
        v.runs.iter().filter(|r| r.branch == *b && !r.sha.is_empty() && h.starts_with(r.sha.as_str())).collect();
    if runs.is_empty() || runs.iter().any(|r| r.conclusion.is_none()) {
        return;
    }
    let bad: Vec<_> = runs
        .iter()
        .filter(|r| matches!(r.conclusion.as_deref(), Some("failure" | "timed_out" | "startup_failure")))
        .collect();
    let failed = !bad.is_empty();
    let kind = if failed { "ci_failed" } else { "ci_passed" };
    if !wants(kind) {
        return;
    }
    let mut e = event(
        &w.project,
        kind,
        match (failed, bad.iter().all(|r| r.no_runner)) {
            (false, _) => format!("CI had already passed on {b}"),
            (true, false) => format!("CI had already failed on {b}"),
            (true, true) => format!("CI on {b} had no runner: nothing in the change failed, run it again"),
        },
        format!(
            "{} run{} on {}",
            runs.len(),
            if runs.len() == 1 { "" } else { "s" },
            h.chars().take(8).collect::<String>()
        ),
    );
    e.branch = Some(b.clone());
    e.involves.push(b.clone());
    e.url = runs.iter().find(|r| !failed || r.conclusion.as_deref() != Some("success")).map(|r| r.url.clone());
    fire_to(&hub, e, &w.id);
}
