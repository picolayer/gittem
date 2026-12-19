//! The same answers from a shell: `gm ci` (why CI failed, and its reports), `gm verify --record`,
//! `gm verified` and `gm wait`, through the server's hub client.

use std::time::Duration;

use serde_json::{Value, json};

use super::checkout::watch_body;
use super::{Client, http_as, urlencode};

/// Why CI failed: `GET /ci/failure` for a run, a PR, or a branch (default: the one checked out here).
pub(super) async fn ci_failure(
    c: &Client,
    run: Option<u64>,
    pr: Option<u64>,
    branch: Option<String>,
    project: Option<String>,
) -> anyhow::Result<String> {
    let cwd = std::env::current_dir().ok();
    let branch = match (run, pr, branch) {
        (None, None, None) => cwd.as_ref().and_then(|d| {
            let o = crate::git::read_command(d).args(["rev-parse", "--abbrev-ref", "HEAD"]).output().ok()?;
            Some(String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|b| o.status.success() && b != "HEAD")
        }),
        (_, _, b) => b,
    };
    let mut q = String::from("/ci/failure?");
    for (k, v) in [
        ("run", run.map(|r| r.to_string())),
        ("pr", pr.map(|p| p.to_string())),
        ("branch", branch),
        ("project", project),
        ("cwd", cwd.map(|d| d.to_string_lossy().into_owned())),
    ] {
        if let Some(v) = v {
            q.push_str(&format!("{k}={}&", urlencode(&v)));
        }
    }
    let v = c.get(q.trim_end_matches('&')).await?;
    Ok(v["text"].as_str().unwrap_or("").to_string())
}

/// `gm ci`: the same, from a shell.
pub async fn ci_cli(
    hub: &str,
    token: &str,
    run: Option<u64>,
    pr: Option<u64>,
    branch: Option<String>,
    project: Option<String>,
) -> anyhow::Result<i32> {
    let c = Client {
        hub: hub.trim_end_matches('/').to_string(),
        token: token.to_string(),
        http: http_as(crate::secrets::detect_agent()),
        index: Default::default(),
        told_checkout: Default::default(),
        told_unparsed: Default::default(),
        home: Default::default(),
    };
    println!("{}", ci_failure(&c, run, pr, branch, project).await?);
    Ok(0)
}

/// `gm ci report` and `gm ci flaky`: `what` is the route under /api/ci.
pub async fn ci_report_cli(
    hub: &str,
    token: &str,
    what: &str,
    project: Option<String>,
    days: u64,
    as_json: bool,
) -> anyhow::Result<i32> {
    let c = Client {
        hub: hub.trim_end_matches('/').to_string(),
        token: token.to_string(),
        http: http_as(crate::secrets::detect_agent()),
        index: Default::default(),
        told_checkout: Default::default(),
        told_unparsed: Default::default(),
        home: Default::default(),
    };
    let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let sep = if what.ends_with('?') || what.ends_with('&') { "" } else { "?" };
    let mut url = format!("{}/api/ci/{what}{sep}days={days}&cwd={}", c.hub, urlencode(&cwd));
    let what = what.split('?').next().unwrap_or(what);
    if let Some(p) = project {
        url.push_str(&format!("&project={}", urlencode(&p)));
    }
    let r = c.http.get(url).bearer_auth(&c.token).timeout(Duration::from_secs(300)).send().await?;
    let ok = r.status().is_success();
    let v: Value = r.json().await?;
    if !ok {
        eprintln!("gm ci {what}: {}", v["error"].as_str().unwrap_or("the hub refused"));
        return Ok(1);
    }
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &v[match what {
                    "flaky" => "flaky",
                    "times" => "times",
                    "escapes" => "escapes",
                    _ => "report",
                }]
            )?
        );
    } else {
        println!("{}", v["text"].as_str().unwrap_or(""));
    }
    Ok(0)
}

/// `gm verify --record`: the hub runs it and keeps the signed result.
pub async fn verify_record_cli(hub: &str, token: &str, req: Value, as_json: bool) -> anyhow::Result<i32> {
    let http = http_as(crate::secrets::detect_agent());
    eprintln!("gm verify: the hub is running it on the committed tree…");
    let r = http
        .post(format!("{}/api/verify", hub.trim_end_matches('/')))
        .bearer_auth(token)
        .json(&req)
        .timeout(Duration::from_secs(4 * 3600))
        .send()
        .await?;
    let ok = r.status().is_success();
    let v: Value = r.json().await?;
    if !ok {
        eprintln!("gm verify: {}", v["error"].as_str().unwrap_or("the hub refused"));
        for f in v["uncommitted"].as_array().into_iter().flatten().filter_map(|f| f.as_str()) {
            eprintln!("  {f}");
        }
        return Ok(2);
    }
    if as_json {
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        print!("{}", v["text"].as_str().unwrap_or(""));
    }
    Ok(if v["record"]["ok"].as_bool() == Some(true) { 0 } else { 1 })
}

/// `gm verified`: the kept result for a commit and whether it checks out.
pub async fn verified_cli(
    hub: &str,
    token: &str,
    root: &std::path::Path,
    rev: &str,
    as_json: bool,
) -> anyhow::Result<i32> {
    let http = http_as(crate::secrets::detect_agent());
    let url = format!(
        "{}/api/verified?cwd={}&rev={}",
        hub.trim_end_matches('/'),
        urlencode(&root.to_string_lossy()),
        urlencode(rev)
    );
    let r = http.get(url).bearer_auth(token).timeout(Duration::from_secs(30)).send().await?;
    let found = r.status().is_success();
    let v: Value = r.json().await?;
    if !found {
        eprintln!("gm verified: {}", v["error"].as_str().unwrap_or("not found"));
        return Ok(2);
    }
    if as_json {
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        print!("{}", v["text"].as_str().unwrap_or(""));
    }
    Ok(if v["valid"].as_bool() == Some(true) && v["record"]["ok"].as_bool() == Some(true) { 0 } else { 1 })
}

/// What `gm wait` waits for.
#[derive(clap::Args, Debug)]
pub struct WaitFor {
    /// Pull request number.
    #[arg(long)]
    pr: Option<u64>,
    /// Branch (default: the one checked out here, when no --pr).
    #[arg(long)]
    branch: Option<String>,
    /// What to wait for: merged, closed, ci, ci_failed, ci_passed, review, approved,
    /// changes_requested, conflict, base_moved, any. Comma-separated.
    #[arg(long, default_value = "merged,closed,ci,review,conflict")]
    until: String,
    #[arg(long)]
    project: Option<String>,
    /// Give up after this many seconds (default: wait until it happens).
    #[arg(long)]
    timeout: Option<u64>,
}

/// `gm wait`: one watch, long-polled until it fires.
pub async fn wait(hub: &str, token: &str, what: WaitFor, as_json: bool) -> anyhow::Result<i32> {
    let WaitFor { pr, branch, until, project, timeout } = what;
    let c = Client {
        hub: hub.trim_end_matches('/').to_string(),
        token: token.to_string(),
        http: http_as(crate::secrets::detect_agent()),
        index: Default::default(),
        told_checkout: Default::default(),
        told_unparsed: Default::default(),
        home: Default::default(),
    };
    let mut events: Vec<&str> = Vec::new();
    for u in until.split(',').map(str::trim).filter(|u| !u.is_empty()) {
        match u {
            "ci" => events.extend(["ci_failed", "ci_passed"]),
            "review" => events.extend(["approved", "changes_requested"]),
            other => events.push(other),
        }
    }
    let args = json!({ "pr": pr, "branch": branch, "events": events, "project": project, "label": "gm wait" });
    let seq = c.get("/watches").await?["seq"].as_u64().unwrap_or(0);
    let w = c.post("/watches", watch_body(&args, true)).await?;
    let id = w["id"].as_str().unwrap_or("").to_string();
    let target = w["pr"]
        .as_u64()
        .map(|p| format!("#{p}"))
        .or_else(|| w["branch"].as_str().map(String::from))
        .unwrap_or_else(|| "the project".into());
    eprintln!("gm: waiting for {} on {target} (watch {id})", events.join(", "));
    let deadline = timeout.map(|t| std::time::Instant::now() + Duration::from_secs(t));
    let mut since = seq;
    loop {
        let left =
            deadline.map(|d| d.saturating_duration_since(std::time::Instant::now()).as_secs()).unwrap_or(300).min(300);
        if deadline.is_some() && left == 0 {
            let _ = c.http.delete(format!("{}/api/watches/{id}", c.hub)).bearer_auth(&c.token).send().await;
            eprintln!("gm: timed out");
            return Ok(124);
        }
        let v = match c.get(&format!("/watch/events?watch={id}&since={since}&wait={left}")).await {
            Ok(v) => v,
            Err(e) => {
                // The hub restarting is not the end of the wait: the watch is persisted.
                eprintln!("gm: {e}; retrying");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        if let Some(e) = v["events"].as_array().and_then(|a| a.first()) {
            if as_json {
                println!("{e}");
            } else {
                println!("{}", e["title"].as_str().unwrap_or(""));
                if let Some(d) = e["detail"].as_str().filter(|d| !d.is_empty()) {
                    println!("{d}");
                }
                if let Some(u) = e["url"].as_str() {
                    println!("{u}");
                }
                if let Some(f) = e["failure"].as_str() {
                    println!("{f}");
                }
            }
            return Ok(
                if matches!(e["kind"].as_str(), Some("ci_failed" | "changes_requested" | "conflict" | "job_failed")) {
                    2
                } else {
                    0
                },
            );
        }
        if v["watching"].as_bool() == Some(false) {
            anyhow::bail!("the watch expired or was removed");
        }
        since = v["next"].as_u64().unwrap_or(since);
    }
}
