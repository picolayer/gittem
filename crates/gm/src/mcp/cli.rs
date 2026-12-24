//! The same answers from a shell: `gm ci` (why CI failed, and its reports), `gm verify --record`,
//! `gm verified` and `gm wait`, through the server's hub client.

use std::time::Duration;

use serde_json::{Value, json};

use super::checkout::{checkout_paths, project_holding, watch_body};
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
        calls: Default::default(),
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
        calls: Default::default(),
    };
    let cwd = std::env::current_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let sep = if what.ends_with('?') || what.ends_with('&') { "" } else { "?" };
    let mut url = format!("{}/api/ci/{what}{sep}days={days}&cwd={}", c.hub, urlencode(&cwd));
    let what = what.split('?').next().unwrap_or(what);
    if let Some(p) = project {
        url.push_str(&format!("&project={}", urlencode(&p)));
    }
    let r = c.http.get(url).bearer_auth(&c.token).timeout(Duration::from_secs(300)).send().await;
    let r = r.map_err(|e| crate::nohub::explain(&c.hub, e))?;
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
        .await
        .map_err(|e| crate::nohub::explain(hub, e))?;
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
    let r = http.get(url).bearer_auth(token).timeout(Duration::from_secs(30)).send().await;
    let r = r.map_err(|e| crate::nohub::explain(hub, e))?;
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
    /// What to wait for: ready, merged, closed, reopened, ci, ci_failed, ci_passed, review,
    /// approved, changes_requested, conflict, base_moved, job_failed, job_succeeded, message,
    /// board, diagnostics, any. Comma-separated. `ready`: ready to merge as the repository defines
    /// it, or something that needs you first.
    #[arg(long, default_value = "merged,closed,ci,review,conflict")]
    until: String,
    #[arg(long)]
    project: Option<String>,
    /// Give up after this many seconds; 0 waits until it happens.
    #[arg(long, default_value_t = 3600)]
    timeout: u64,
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
        calls: Default::default(),
    };
    let mut events: Vec<&str> = Vec::new();
    for u in until.split(',').map(str::trim).filter(|u| !u.is_empty()) {
        match u {
            "ci" => events.extend(["ci_failed", "ci_passed"]),
            "review" => events.extend(["approved", "changes_requested"]),
            "ready" => events.extend(READY_EVENTS),
            other => events.push(other),
        }
    }
    let mut seen = std::collections::HashSet::new();
    events.retain(|e| seen.insert(*e));
    let project = match project {
        Some(p) => p,
        None => own_project(&c.get("/projects").await?, &checkout_paths())?,
    };
    let args = json!({ "pr": pr, "branch": branch, "events": events, "project": project, "label": "gm wait" });
    let mut body = watch_body(&args, true);
    if events.contains(&"ready")
        && let Some(code) = ready_now(&c, &body, as_json).await?
    {
        return Ok(code);
    }
    let seq = c.get("/watches").await?["seq"].as_u64().unwrap_or(0);
    // The watch lives as long as the wait: past it, or soon after this process is killed (each
    // long-poll keeps it alive), the hub drops it.
    body["seconds"] = json!(if timeout > 0 { timeout + 120 } else { 1800 });
    let w = c.post("/watches", body).await?;
    let id = w["id"].as_str().unwrap_or("").to_string();
    let target = format!("{} in {}", target_of(&w), w["project"].as_str().unwrap_or(&project));
    let r = tokio::select! {
        r = wait_events(&c, &id, &events, &target, seq, timeout, as_json) => r,
        _ = stopped() => Ok(130),
    };
    if !matches!(r, Ok(0 | 2)) {
        // Timed out, interrupted or failed: take the watch away.
        let _ = c.http.delete(format!("{}/api/watches/{id}", c.hub)).bearer_auth(&c.token).send().await;
    }
    if matches!(r, Ok(124)) {
        eprintln!("gm: timed out after {timeout} s");
    }
    r
}

/// What `ready` waits for: readiness, what blocks it, or the end of the pull request.
pub const READY_EVENTS: [&str; 4] = ["ready", "not_ready", "merged", "closed"];

/// For `--until ready`: the answer now when there is one (ready, blocked, merged or closed),
/// as the exit code; else says what the wait is for and returns None.
async fn ready_now(c: &Client, body: &Value, as_json: bool) -> anyhow::Result<Option<i32>> {
    let mut q = Vec::new();
    for k in ["pr", "branch", "project"] {
        match &body[k] {
            Value::Null => {}
            Value::String(v) => q.push(format!("{k}={}", urlencode(v))),
            v => q.push(format!("{k}={v}")),
        }
    }
    let v = c
        .get(&format!("/ready?{}", q.join("&")))
        .await
        .map_err(|e| anyhow::anyhow!("can't tell whether it's ready: {e}"))?;
    let state = v["verdict"]["state"].as_str().unwrap_or("waiting");
    if state == "waiting" {
        eprintln!("gm: {}", v["title"].as_str().unwrap_or(""));
        return Ok(None);
    }
    if as_json {
        println!("{}", v["verdict"]);
    } else {
        println!("{}", v["title"].as_str().unwrap_or(""));
        println!("{}", v["detail"].as_str().unwrap_or(""));
    }
    Ok(Some(if state == "blocked" { 2 } else { 0 }))
}

/// Ctrl-C, or the process being told to stop (a background command cancelled).
async fn stopped() {
    #[cfg(unix)]
    {
        let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) else {
            let _ = tokio::signal::ctrl_c().await;
            return;
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

/// The hub project that holds the folder the command runs in. Not the hub's default instead: pull
/// request 7 there is another one.
fn own_project(projects: &Value, here: &[std::path::PathBuf]) -> anyhow::Result<String> {
    if let Some(id) = project_holding(projects, here) {
        return Ok(id);
    }
    let ids: Vec<&str> =
        projects["projects"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str()).collect();
    let place = match here.first() {
        Some(p) => format!("no project on this hub holds {}", p.display()),
        None => "this folder isn't in a git checkout".into(),
    };
    anyhow::bail!("{place}: pass --project ({}), or add the repository with `gm onboard`", ids.join(", "))
}

fn target_of(w: &Value) -> String {
    w["pr"]
        .as_u64()
        .map(|p| format!("#{p}"))
        .or_else(|| w["branch"].as_str().map(String::from))
        .unwrap_or_else(|| "any branch".into())
}

/// Long-poll a wait's watch until it fires: 0 on the event, 2 on a failure, 124 on timeout.
async fn wait_events(
    c: &Client,
    id: &str,
    events: &[&str],
    target: &str,
    seq: u64,
    timeout: u64,
    as_json: bool,
) -> anyhow::Result<i32> {
    eprintln!("gm: waiting for {} on {target} (watch {id})", events.join(", "));
    let deadline = (timeout > 0).then(|| std::time::Instant::now() + Duration::from_secs(timeout));
    let mut since = seq;
    loop {
        let left =
            deadline.map(|d| d.saturating_duration_since(std::time::Instant::now()).as_secs()).unwrap_or(300).min(300);
        if deadline.is_some() && left == 0 {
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
                if matches!(
                    e["kind"].as_str(),
                    Some("ci_failed" | "changes_requested" | "conflict" | "job_failed" | "not_ready")
                ) {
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
