//! The checkout the agent runs in: its root, the paths it changed, and the branch a team message
//! or a watch is about.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

tokio::task_local! {
    /// The checkout on the hub's machine that a call over HTTP is answered from (`http`).
    static AT: PathBuf;
}

/// Answer a call from this checkout instead of the working directory.
pub(super) async fn at<F: Future>(checkout: PathBuf, call: F) -> F::Output {
    AT.scope(checkout, call).await
}

/// The folder a call works in: the one it is answered from, else the working directory. The
/// hub's own working directory is nobody's checkout, so there it is never the answer.
pub(super) fn here() -> Option<PathBuf> {
    if let Ok(dir) = AT.try_with(Clone::clone) {
        return Some(dir);
    }
    if crate::hub::diag::HUB_PORT.get().is_some() {
        return None;
    }
    std::env::current_dir().ok()
}

/// Whether a call may read a file. One over HTTP reads what is in the checkout it is answered
/// from, links followed, and not what git ignores there: that can be a file with secrets. A
/// local agent can read its machine anyway.
pub(super) fn may_read(file: &Path) -> bool {
    let Ok(root) = AT.try_with(Clone::clone) else { return true };
    let (Ok(root), Ok(real)) = (root.canonicalize(), file.canonicalize()) else { return false };
    let ignored = || crate::git::read_command(&root).args(["check-ignore", "-q", "--"]).arg(&real).status();
    // 0: ignored, 1: not, anything else: git couldn't say.
    real.starts_with(&root) && ignored().is_ok_and(|s| s.code() == Some(1))
}

/// The agent's checkout (git top level of the working directory). The directory can change once
/// the client names its roots (`roots/list`), so the answer is kept per directory.
pub(super) fn local_root() -> Option<PathBuf> {
    static ROOT: std::sync::Mutex<Option<(PathBuf, Option<PathBuf>)>> = std::sync::Mutex::new(None);
    let dir = here()?;
    let mut kept = ROOT.lock().unwrap();
    if let Some((d, root)) = kept.as_ref()
        && *d == dir
    {
        return root.clone();
    }
    let root = git_line(&dir, &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
    *kept = Some((dir, root.clone()));
    root
}

/// The checkout a call is about: the one holding its `path`, or the agent's own.
pub(super) fn asked_root(args: &Value) -> anyhow::Result<PathBuf> {
    let Some(path) = args.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()) else {
        return local_root().ok_or_else(|| anyhow::anyhow!("run this from inside a git checkout"));
    };
    let dir = here().ok_or_else(|| anyhow::anyhow!("run this from inside a git checkout"))?.join(path);
    let dir = if dir.is_file() { dir.parent().map(Path::to_path_buf).unwrap_or(dir) } else { dir };
    git_line(&dir, &["rev-parse", "--show-toplevel"])
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("`{path}` isn't in a git checkout"))
}

fn git_line(dir: &Path, args: &[&str]) -> Option<String> {
    let o = crate::git::read_command(dir).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

/// Where the agent's repository is: the checkout's top level and, for a linked worktree, the main
/// checkout it belongs to. A hub project holding either is the agent's project.
pub(super) fn checkout_paths() -> Vec<PathBuf> {
    local_root().map(|top| repository_paths(&top)).unwrap_or_default()
}

fn repository_paths(top: &Path) -> Vec<PathBuf> {
    let mut out = vec![top.to_path_buf()];
    if let Some(common) = git_line(top, &["rev-parse", "--path-format=absolute", "--git-common-dir"])
        && let Some(main) = Path::new(&common).parent().filter(|_| common.ends_with(".git"))
        && main != top
    {
        out.push(main.to_path_buf());
    }
    out
}

/// The project in the hub's list (`/projects`) that holds one of `paths`: the innermost one.
pub(super) fn project_holding(projects: &Value, paths: &[PathBuf]) -> Option<String> {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let paths: Vec<PathBuf> = paths.iter().map(|p| canon(p)).collect();
    projects["projects"]
        .as_array()?
        .iter()
        .filter_map(|p| Some((p["id"].as_str()?, canon(Path::new(p["path"].as_str()?)))))
        .filter(|(_, root)| paths.iter().any(|here| here.starts_with(root)))
        .max_by_key(|(_, root)| root.as_os_str().len())
        .map(|(id, _)| id.to_string())
}

/// A directory from an MCP root's `file://` URI.
pub(super) fn root_dir(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(b) = path.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(b);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let p = PathBuf::from(String::from_utf8(out).ok()?);
    p.is_dir().then_some(p)
}

/// Who is writing: this agent (from its environment) on the branch checked out here.
pub(super) fn team_actor(mut body: Value) -> Value {
    let agent = if std::env::var_os("CLAUDECODE").is_some() {
        "Claude Code"
    } else if std::env::vars().any(|(k, _)| k.starts_with("CODEX_")) {
        "Codex"
    } else if std::env::var_os("CURSOR_TRACE_ID").is_some() {
        "Cursor"
    } else {
        "agent"
    };
    body["agent"] = json!(agent);
    if let Some(dir) = here() {
        let br = crate::git::read_command(&dir)
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
        if let Some(b) = br.filter(|b| b != "HEAD") {
            body["branch"] = json!(b);
        }
    }
    body
}

/// Paths changed in the checkout here (working tree and commits ahead of origin's default branch).
pub(super) fn my_changed_paths() -> String {
    // Several tools ask within one agent step; git status on a large repo takes ~100 ms.
    static LAST: std::sync::Mutex<Option<(std::time::Instant, PathBuf, String)>> = std::sync::Mutex::new(None);
    let Some(dir) = here() else { return String::new() };
    if let Some((at, of, v)) = LAST.lock().unwrap().as_ref()
        && *of == dir
        && at.elapsed() < Duration::from_secs(3)
    {
        return v.clone();
    }
    let v = changed_paths_now(&dir);
    *LAST.lock().unwrap() = Some((std::time::Instant::now(), dir, v.clone()));
    v
}

fn changed_paths_now(dir: &Path) -> String {
    let git = |a: &[&str]| {
        crate::git::read_command(dir)
            .args(a)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default()
    };
    let mut paths: Vec<String> = git(&["status", "--porcelain"])
        .lines()
        .filter_map(|l| l.get(3..))
        .map(|p| p.rsplit(" -> ").next().unwrap_or(p).trim_matches('"').to_string())
        .collect();
    let base = git(&["merge-base", "HEAD", "origin/HEAD"]);
    if !base.trim().is_empty() {
        paths.extend(git(&["diff", "--name-only", base.trim(), "HEAD"]).lines().map(String::from));
    }
    paths.sort();
    paths.dedup();
    paths.truncate(200);
    paths.join(",")
}

/// A watch request from tool arguments; with no target, the branch checked out here.
pub(super) fn watch_body(args: &Value, once: bool) -> Value {
    let mut b = json!({});
    for k in ["pr", "branch", "worktree", "events", "wake", "hours", "label", "project", "resume"] {
        if !args[k].is_null() && args[k] != json!("") {
            b[k] = args[k].clone();
        }
    }
    b["once"] = json!(once || args["once"].as_bool() == Some(true));
    if (b["pr"].is_null() && b["branch"].is_null() && b["worktree"].is_null()
        || (args["resume"].as_bool() == Some(true) && b["worktree"].is_null()))
        && let Some(dir) = here()
    {
        let git = |a: &[&str]| {
            crate::git::read_command(&dir)
                .args(a)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        if let Some(br) = git(&["rev-parse", "--abbrev-ref", "HEAD"]).filter(|b| b != "HEAD") {
            b["branch"] = json!(br);
        }
        if let Some(top) = git(&["rev-parse", "--show-toplevel"]) {
            b["worktree"] = json!(top);
        }
    }
    // A wait: the commit checked out here, so CI that already finished on it answers at once.
    if b["once"].as_bool() == Some(true)
        && let Some(dir) = here()
    {
        let git = |a: &[&str]| {
            crate::git::read_command(&dir)
                .args(a)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        };
        if let (Some(h), Some(br)) = (git(&["rev-parse", "HEAD"]), git(&["rev-parse", "--abbrev-ref", "HEAD"])) {
            b["head"] = json!(h);
            b["head_branch"] = json!(br);
        }
    }
    if b["label"].is_null() {
        b["label"] = json!("agent (MCP)");
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gm-checkout-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&d).unwrap();
        d.canonicalize().unwrap()
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git").current_dir(dir).args(args).output().unwrap().status.success();
        assert!(ok, "git {args:?}");
    }

    /// A tool called without `project` answers for the repository the agent works in, also from a
    /// linked worktree of it; the innermost project wins.
    #[test]
    fn finds_the_project_holding_the_checkout() {
        let t = scratch("project");
        let repo = t.join("mono");
        std::fs::create_dir_all(repo.join("apps/web")).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "x"]);
        git(&repo, &["worktree", "add", "-q", t.join("wt").to_str().unwrap(), "-b", "feature"]);
        let projects = json!({ "default": "other", "projects": [
            { "id": "other", "path": t.join("other").display().to_string(), "default": true },
            { "id": "mono", "path": repo.display().to_string() },
            { "id": "web", "path": repo.join("apps/web").display().to_string() },
        ]});
        assert_eq!(project_holding(&projects, &repository_paths(&repo)).as_deref(), Some("mono"));
        let wt = repository_paths(&t.join("wt"));
        assert_eq!(wt.len(), 2, "{wt:?}");
        assert_eq!(project_holding(&projects, &wt).as_deref(), Some("mono"));
        assert_eq!(project_holding(&projects, &[repo.join("apps/web/src")]).as_deref(), Some("web"));
        assert_eq!(project_holding(&projects, &[t.join("elsewhere")]), None);
    }

    #[test]
    fn reads_root_uris() {
        let d = scratch("roots").join("my repo");
        std::fs::create_dir_all(&d).unwrap();
        let uri = format!("file://{}", d.display().to_string().replace(' ', "%20"));
        assert_eq!(root_dir(&uri), Some(d.clone()));
        assert_eq!(root_dir("https://example.com/x"), None);
        assert_eq!(root_dir("file:///no/such/folder"), None);
    }
}
