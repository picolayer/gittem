//! Routes for a worktree by its folder: what a rebase onto the default branch would bring, and
//! verified results (`gm verify` run by the hub, signed and kept).

use axum::{
    Json,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::err;
use crate::hub::projects::Project;
use crate::hub::state::SharedHub;

#[derive(Deserialize)]
pub(super) struct VerifyReq {
    cwd: String,
    base: Option<String>,
    #[serde(default)]
    all: bool,
    job: Option<String>,
    timeout: Option<u64>,
    #[serde(default)]
    publish: bool,
}

/// The repository root of `dir`, when it's in a project the hub knows (under its path, or one
/// of its git worktrees).
fn known_root(hub: &SharedHub, dir: &str) -> Result<std::path::PathBuf, Response> {
    known_project(hub, dir).map(|(r, _)| r)
}

fn known_project(hub: &SharedHub, dir: &str) -> Result<(std::path::PathBuf, std::sync::Arc<Project>), Response> {
    let git = |d: &std::path::Path, args: &[&str]| {
        crate::git::read_command(d)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let root = git(std::path::Path::new(dir), &["rev-parse", "--show-toplevel"])
        .map(std::path::PathBuf::from)
        .ok_or_else(|| err(StatusCode::BAD_REQUEST, format!("{dir} is not in a git repository")))?;
    let common = |d: &std::path::Path| git(d, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let mine = common(&root);
    let projects = hub.projects();
    let known = projects
        .iter()
        .filter(|p| root.starts_with(&p.path))
        .max_by_key(|p| p.path.as_os_str().len())
        .or_else(|| projects.iter().find(|p| mine.is_some() && common(&p.path) == mine));
    match known {
        Some(p) => Ok((root, p.clone())),
        None => Err(err(
            StatusCode::NOT_FOUND,
            format!("{} isn't in a project this hub knows: add it with `gm up`, run there", root.display()),
        )),
    }
}

#[derive(Deserialize)]
pub(super) struct CwdQ {
    cwd: String,
}

/// What a rebase onto the default branch would bring to the worktree at `cwd`: whether it reaches
/// the change's tests, files changed on both sides, and which tests to run again.
pub(super) async fn base_impact(State(hub): State<SharedHub>, Query(q): Query<CwdQ>) -> Response {
    let (root, p) = match known_project(&hub, &q.cwd) {
        Ok(x) => x,
        Err(e) => return e,
    };
    let Some(idx) = p.index() else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "the project is still being indexed");
    };
    let Some(base) = crate::hub::worktrees::default_branch(&p.path) else {
        return err(StatusCode::NOT_FOUND, "no default branch");
    };
    let Some(head) = crate::hub::worktrees::rev(&p.path, &base) else {
        return err(StatusCode::NOT_FOUND, format!("can't read {base}"));
    };
    let short = base.rsplit('/').next().unwrap_or(&base).to_string();
    match tokio::task::spawn_blocking(move || crate::basemove::assess(&root, &idx, &short, &head)).await {
        Ok(Some(b)) => {
            let (title, detail) = crate::basemove::describe(&b);
            Json(json!({ "impact": b, "text": format!("{title}. {detail}") })).into_response()
        }
        Ok(None) => {
            Json(json!({ "impact": null, "text": format!("Up to date with {base}, or no change of its own.") }))
                .into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

static VERIFYING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>>> =
    std::sync::LazyLock::new(Default::default);

/// Verifications that run at once: a quarter of the cores (at least one), or `GITTEM_VERIFY_SLOTS`.
/// The others wait their turn, so several agents' verifications don't slow each other down.
fn verify_slots() -> usize {
    std::env::var("GITTEM_VERIFY_SLOTS")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get() / 4).unwrap_or(1).max(1))
}

static VERIFY_SLOTS: std::sync::LazyLock<tokio::sync::Semaphore> =
    std::sync::LazyLock::new(|| tokio::sync::Semaphore::new(verify_slots()));

/// Runs `gm verify` on the worktree's committed tree, as the hub, and keeps the signed result.
/// Agents can ask for this; nothing lets them write a result.
pub(super) async fn verify_record(State(hub): State<SharedHub>, Json(q): Json<VerifyReq>) -> Response {
    use crate::verified;
    let root = match known_root(&hub, &q.cwd) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let dirty = verified::uncommitted(&root);
    if !dirty.is_empty() {
        let n = dirty.len();
        return (
            StatusCode::CONFLICT,
            Json(json!({ "error": format!("{n} uncommitted file{}: a verified result is bound to a commit, so commit first", if n == 1 { "" } else { "s" }), "uncommitted": dirty.into_iter().take(20).collect::<Vec<_>>() })),
        )
            .into_response();
    }
    let Some((commit, tree)) = verified::resolve(&root, "HEAD") else {
        return err(StatusCode::BAD_REQUEST, "the worktree has no commit");
    };
    if !VERIFYING.lock().unwrap().insert(root.clone()) {
        return err(StatusCode::CONFLICT, "a verification is already running in this worktree");
    }
    struct Done(std::path::PathBuf);
    impl Drop for Done {
        fn drop(&mut self) {
            VERIFYING.lock().unwrap().remove(&self.0);
        }
    }
    let _done = Done(root.clone());
    let waited = std::time::Instant::now();
    let Ok(_slot) = VERIFY_SLOTS.acquire().await else {
        return err(StatusCode::SERVICE_UNAVAILABLE, "the hub is shutting down");
    };
    let queued_s = (waited.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    let now =
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let started = crate::cireport::timestamp(now);
    let logs = verified::dir().join("logs").join(format!("{}-{now}", &commit[..12]));
    let Ok(exe) = std::env::current_exe() else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, "can't find the gm binary");
    };
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("verify")
        .arg("--repo")
        .arg(&root)
        .arg("--json")
        .arg("--logs")
        .arg(&logs)
        .arg("--timeout")
        .arg(q.timeout.unwrap_or(900).clamp(10, 7200).to_string());
    if let Some(b) = &q.base {
        cmd.arg("--base").arg(b);
    }
    if q.all {
        cmd.arg("--all");
    }
    if let Some(j) = &q.job {
        cmd.arg("--job").arg(j);
    }
    // A re-push runs only what changed since the newest passing result on this branch.
    if !q.all && q.job.is_none() {
        cmd.arg("--since").arg("auto");
    }
    cmd.stdin(std::process::Stdio::null()).kill_on_drop(true);
    let out = match cmd.output().await {
        Ok(o) => o,
        Err(e) => return err(StatusCode::INTERNAL_SERVER_ERROR, format!("gm verify didn't start: {e}")),
    };
    let v: Value = match serde_json::from_slice(&out.stdout) {
        Ok(v) => v,
        Err(_) => {
            let e = String::from_utf8_lossy(&out.stderr);
            return err(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!(
                    "gm verify failed: {}",
                    e.chars().rev().take(600).collect::<String>().chars().rev().collect::<String>()
                ),
            );
        }
    };
    if verified::resolve(&root, "HEAD").map(|(c, _)| c) != Some(commit.clone()) {
        return err(StatusCode::CONFLICT, "HEAD moved while it ran, so the result isn't recorded");
    }
    let mut rec = verified::from_outcome(&v, &root, &commit, &tree, &started, Some(&logs));
    rec.job = q.job.clone();
    rec.all = q.all;
    verified::sign(&mut rec, &hub.team.me);
    if let Err(e) = verified::save(&rec) {
        return err(StatusCode::INTERNAL_SERVER_ERROR, format!("can't save the result: {e}"));
    }
    let published = if q.publish {
        let status = match verified::publish(&rec, &root, &hub.team.http).await {
            Ok(s) => s,
            Err(e) => format!("not posted to GitHub: {e}"),
        };
        // The record travels with the commit, for `gm ci verified` in CI.
        let (r2, root2) = (rec.clone(), root.clone());
        let pushed = tokio::task::spawn_blocking(move || {
            verified::store_ref(&root2, &r2).and_then(|_| verified::push_ref(&root2, "origin", &r2.commit))
        })
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
        Some(match pushed {
            Ok(p) => format!("{status}; {p}"),
            Err(e) => format!("{status}; the record wasn't pushed: {e}"),
        })
    } else {
        None
    };
    let mut text = verified::render(&rec, true, "this hub");
    if queued_s >= 1.0 {
        text.push_str(&format!(
            "Waited {queued_s} s for a free slot ({} verification{} run at once on this machine).\n",
            verify_slots(),
            if verify_slots() == 1 { "" } else { "s" }
        ));
    }
    if let Some(p) = &published {
        text.push_str(&format!("\n{p}\n"));
    }
    Json(json!({ "record": rec, "valid": true, "signer": "this hub", "text": text, "published": published, "queued_s": queued_s })).into_response()
}

#[derive(Deserialize)]
pub(super) struct VerifiedQ {
    cwd: String,
    rev: Option<String>,
}

/// The kept result for a commit, whether its signature checks out, and whose key signed it.
pub(super) async fn verified_get(State(hub): State<SharedHub>, Query(q): Query<VerifiedQ>) -> Response {
    use crate::verified;
    let root = match known_root(&hub, &q.cwd) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let rev = q.rev.unwrap_or_else(|| "HEAD".into());
    let Some((commit, tree)) = verified::resolve(&root, &rev) else {
        return err(StatusCode::NOT_FOUND, format!("no commit {rev}"));
    };
    let Some(rec) = verified::load(&commit) else {
        return err(StatusCode::NOT_FOUND, format!("{} has no verified result: run gm verify --record", &commit[..12]));
    };
    let valid = verified::valid(&rec) && rec.tree == tree;
    let signer = if rec.machine.hub == hub.team.me.id {
        "this hub".to_string()
    } else if let Some(p) = hub.team.peers.lock().unwrap().iter().find(|p| p.id == rec.machine.hub) {
        format!("teammate {} ({})", p.user, p.hub_name)
    } else {
        "a key this hub doesn't know".to_string()
    };
    let text = verified::render(&rec, valid, &signer);
    Json(json!({ "record": rec, "valid": valid, "signer": signer, "text": text })).into_response()
}
