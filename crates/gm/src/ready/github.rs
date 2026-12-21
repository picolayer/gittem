//! The facts readiness is judged on, from GitHub's GraphQL API in one request: the last
//! commit's checks, reviews, comments, review threads and changed files.

use std::path::Path;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Check, Comment, Facts, Outcome, Review, Thread};
use crate::cireport::epoch;

const QUERY: &str = r#"query($o: String!, $n: String!, $num: Int!) { repository(owner: $o, name: $n) { pullRequest(number: $num) {
  number url title state isDraft baseRefName headRefName headRefOid mergeable mergeStateStatus reviewDecision createdAt author { login }
  commits(last: 1) { nodes { commit { committedDate statusCheckRollup { state contexts(first: 100) { CONTEXTS } } } } }
  timelineItems(itemTypes: [READY_FOR_REVIEW_EVENT], last: 1) { nodes { ... on ReadyForReviewEvent { createdAt } } }
  reviews(last: 50) { nodes { author { login } state submittedAt commit { oid } } }
  comments(last: 50) { nodes { author { login } createdAt } }
  reviewThreads(first: 100) { nodes { isResolved isOutdated path line comments(first: 30) { nodes { author { login } body createdAt url } } } }
  files(first: 100) { nodes { path } pageInfo { hasNextPage } }
} } }"#;

/// A page of a commit's checks.
const CONTEXTS: &str = "pageInfo { hasNextPage endCursor } nodes { __typename \
    ... on CheckRun { name status conclusion isRequired(pullRequestNumber: $num) } \
    ... on StatusContext { context state isRequired(pullRequestNumber: $num) } }";

/// The checks after the first page, by commit.
const MORE: &str = r#"query($o: String!, $n: String!, $num: Int!, $oid: GitObjectID!, $after: String!) {
  repository(owner: $o, name: $n) { object(oid: $oid) { ... on Commit { statusCheckRollup { contexts(first: 100, after: $after) { CONTEXTS } } } } } }"#;

/// Pages of checks read at most: a commit with more is judged on GitHub's summary of them.
const PAGES: usize = 5;

/// The facts for pull request `number` of the project at `path`.
pub async fn facts(path: &Path, number: u64) -> Result<Facts, String> {
    let p = path.to_path_buf();
    let repo = tokio::task::spawn_blocking(move || crate::forge::detect(&p))
        .await
        .ok()
        .flatten()
        .ok_or("the project's origin isn't on GitHub")?;
    let (token, _) = crate::forge::github_token(&repo.host).ok_or("not signed in to GitHub")?;
    let graphql = if repo.host == "github.com" {
        "https://api.github.com/graphql".to_string()
    } else {
        format!("https://{}/api/graphql", repo.host)
    };
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("gittem (https://gittem.com)")
        .build()
        .map_err(|e| e.to_string())?;
    let ask = |query: String, vars: Value| {
        let (http, graphql, token) = (&http, &graphql, &token);
        async move {
            let v: Value = http
                .post(graphql)
                .bearer_auth(token)
                .json(&json!({ "query": query, "variables": vars }))
                .send()
                .await
                .map_err(|e| e.to_string())?
                .json()
                .await
                .map_err(|e| e.to_string())?;
            match v["errors"][0]["message"].as_str() {
                Some(e) => Err(e.to_string()),
                None => Ok(v),
            }
        }
    };
    let vars = json!({ "o": repo.owner, "n": repo.name, "num": number });
    let v = ask(QUERY.replace("CONTEXTS", CONTEXTS), vars.clone()).await?;
    let p = &v["data"]["repository"]["pullRequest"];
    if p.is_null() {
        return Err(format!("no pull request #{number}"));
    }
    let mut f = parse(p);
    // The rest of the checks, a page at a time.
    let mut page = p["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]["pageInfo"].clone();
    for _ in 1..PAGES {
        let Some(after) = page["endCursor"].as_str().filter(|_| page["hasNextPage"] == true) else { break };
        let mut more = vars.clone();
        more["oid"] = json!(f.head);
        more["after"] = json!(after);
        let v = ask(MORE.replace("CONTEXTS", CONTEXTS), more).await?;
        let c = &v["data"]["repository"]["object"]["statusCheckRollup"]["contexts"];
        f.checks.extend(nodes(c).iter().map(check));
        page = c["pageInfo"].clone();
    }
    f.checks_complete = page["hasNextPage"] != true;
    Ok(f)
}

fn check(c: &Value) -> Check {
    let (name, outcome) = if c["__typename"] == "CheckRun" {
        let outcome = match (c["status"].as_str(), c["conclusion"].as_str().unwrap_or("")) {
            (Some("COMPLETED"), "FAILURE" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE") => Outcome::Failed,
            (Some("COMPLETED"), "CANCELLED") => Outcome::Cancelled,
            (Some("COMPLETED"), _) => Outcome::Passed,
            _ => Outcome::Running,
        };
        (s(&c["name"]), outcome)
    } else {
        let outcome = match c["state"].as_str().unwrap_or("") {
            "FAILURE" | "ERROR" => Outcome::Failed,
            "PENDING" | "EXPECTED" => Outcome::Running,
            _ => Outcome::Passed,
        };
        (s(&c["context"]), outcome)
    };
    Check { name, outcome, required: c["isRequired"] == true }
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn login(v: &Value) -> String {
    v["author"]["login"].as_str().unwrap_or("ghost").to_string()
}

fn nodes(v: &Value) -> &[Value] {
    v["nodes"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

pub(super) fn parse(p: &Value) -> Facts {
    let state = match (p["state"].as_str(), p["isDraft"].as_bool()) {
        (Some("MERGED"), _) => "merged",
        (Some("CLOSED"), _) => "closed",
        (_, Some(true)) => "draft",
        _ => "open",
    };
    let commit = &p["commits"]["nodes"][0]["commit"];
    let checks = nodes(&commit["statusCheckRollup"]["contexts"]).iter().map(check).collect();
    let ready_at = nodes(&p["timelineItems"])
        .last()
        .and_then(|e| e["createdAt"].as_str())
        .or(p["createdAt"].as_str())
        .and_then(epoch);
    Facts {
        number: p["number"].as_u64().unwrap_or(0),
        url: s(&p["url"]),
        title: s(&p["title"]),
        author: login(p),
        state: state.into(),
        base: s(&p["baseRefName"]),
        branch: s(&p["headRefName"]),
        head: s(&p["headRefOid"]),
        head_at: commit["committedDate"].as_str().and_then(epoch),
        ready_at,
        conflicting: p["mergeable"] == "CONFLICTING",
        merge_state: s(&p["mergeStateStatus"]),
        review_decision: s(&p["reviewDecision"]),
        checks,
        checks_rollup: s(&commit["statusCheckRollup"]["state"]),
        checks_complete: commit["statusCheckRollup"]["contexts"]["pageInfo"]["hasNextPage"] != true,
        files: nodes(&p["files"]).iter().map(|f| s(&f["path"])).collect(),
        files_complete: p["files"]["pageInfo"]["hasNextPage"] != true,
        reviews: nodes(&p["reviews"])
            .iter()
            .map(|r| Review {
                login: login(r),
                state: s(&r["state"]),
                at: r["submittedAt"].as_str().and_then(epoch).unwrap_or(0),
                commit: s(&r["commit"]["oid"]),
            })
            .collect(),
        comments: nodes(&p["comments"])
            .iter()
            .map(|c| (login(c), c["createdAt"].as_str().and_then(epoch).unwrap_or(0)))
            .collect(),
        threads: nodes(&p["reviewThreads"])
            .iter()
            .map(|t| Thread {
                resolved: t["isResolved"] == true,
                outdated: t["isOutdated"] == true,
                path: s(&t["path"]),
                line: t["line"].as_u64(),
                comments: nodes(&t["comments"])
                    .iter()
                    .map(|c| Comment {
                        login: login(c),
                        body: s(&c["body"]),
                        at: c["createdAt"].as_str().and_then(epoch).unwrap_or(0),
                        url: s(&c["url"]),
                    })
                    .collect(),
            })
            .collect(),
    }
}
