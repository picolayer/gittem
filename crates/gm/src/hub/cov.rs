//! Coverage in the hub: what an agent's change leaves untested (patch coverage of its checkout,
//! from the tests the change affects), and the project's coverage over time (a full run each
//! time the default branch moves, when the project opts in with `coverage: track` in
//! .gittem/project.yaml — a full suite can be heavy, so it is never on by default).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

use super::state::SharedHub;

#[derive(Debug, Clone, Serialize, Default)]
pub struct PatchState {
    pub running: bool,
    pub at: u64,
    pub tests: usize,
    pub ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<crate::coverage::Patch>,
    pub runs: Vec<crate::coverage::ToolRun>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Cov {
    patch: Mutex<HashMap<PathBuf, PatchState>>,
    tracking: Mutex<HashSet<String>>,
}

pub fn tracking_enabled(root: &Path) -> bool {
    let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    y.lines().any(|l| l.replace(' ', "") == "coverage:track")
}

pub fn running_full(hub: &SharedHub, project: &str) -> bool {
    hub.cov.tracking.lock().unwrap().contains(project)
}

/// Run the whole suite under coverage now (a button in the GUI), unless a run is going.
pub fn start_full(hub: &SharedHub, project: &str, root: &Path) -> bool {
    if !hub.cov.tracking.lock().unwrap().insert(project.to_string()) {
        return false;
    }
    let (hub, project, root) = (hub.clone(), project.to_string(), root.to_path_buf());
    std::thread::spawn(move || {
        let tc = toolchain_for(&hub, &project, &root);
        let r = crate::coverage::run(&root, &tc, None);
        if !r.files.is_empty()
            && let Err(e) = crate::coverage::store(&root, &r)
        {
            tracing::warn!("couldn't store coverage for {}: {e:#}", root.display());
        }
        hub.cov.tracking.lock().unwrap().remove(&project);
        hub.emit("coverage", &serde_json::json!({ "project": project, "runs": r.runs }));
    });
    true
}

/// The default branch is at `head`: if the project tracks coverage and its main checkout is
/// there with no changes, run the whole suite under coverage once for that commit.
pub fn base_moved(hub: &SharedHub, project: &str, root: &Path, head: &str) {
    if !tracking_enabled(root)
        || crate::coverage::history(root).iter().any(|p| p.commit == head && p.scope == "full" && !p.dirty)
    {
        return;
    }
    if !hub.cov.tracking.lock().unwrap().insert(project.to_string()) {
        return;
    }
    let (hub, project, root, head) = (hub.clone(), project.to_string(), root.to_path_buf(), head.to_string());
    std::thread::spawn(move || {
        let at_head = super::worktrees::rev(&root, "HEAD").as_deref() == Some(head.as_str());
        let clean = crate::git::read_command(&root)
            .args(["status", "--porcelain", "-uno"])
            .output()
            .is_ok_and(|o| o.stdout.is_empty());
        if at_head && clean {
            let tc = toolchain_for(&hub, &project, &root);
            let r = crate::coverage::run(&root, &tc, None);
            if !r.files.is_empty() {
                if let Err(e) = crate::coverage::store(&root, &r) {
                    tracing::warn!("couldn't store coverage for {}: {e:#}", root.display());
                }
                tracing::info!(
                    "coverage of {project} at {}: {:.1}% of {} lines ({} ms)",
                    &head[..8.min(head.len())],
                    r.pct(),
                    r.lines,
                    r.ms
                );
                hub.emit("coverage", &serde_json::json!({ "project": project }));
            }
        }
        hub.cov.tracking.lock().unwrap().remove(&project);
    });
}

fn toolchain_for(hub: &SharedHub, project: &str, root: &Path) -> crate::toolchain::Toolchain {
    let langs = hub
        .project(Some(project))
        .ok()
        .and_then(|p| p.index().map(|i| i.summary().languages.into_iter().collect()))
        .unwrap_or_default();
    crate::toolchain::resolve(root, &langs)
}

/// Patch coverage for a checkout: run (once at a time) the tests its change affects under
/// coverage, and wait up to `wait` for the result.
pub fn patch(hub: &SharedHub, project: &str, wt: &Path, wait: Duration) -> PatchState {
    let start = {
        let mut m = hub.cov.patch.lock().unwrap();
        let s = m.entry(wt.to_path_buf()).or_default();
        let fresh = s.at > 0 && !s.running && last_edit_ms(wt) < s.at;
        if s.running || fresh {
            false
        } else {
            s.running = true;
            true
        }
    };
    if start {
        let (hub, project, wt) = (hub.clone(), project.to_string(), wt.to_path_buf());
        std::thread::spawn(move || {
            let t = Instant::now();
            let res = (|| -> anyhow::Result<(usize, crate::coverage::Run, crate::coverage::Patch)> {
                let idx = crate::index::CodeIndex::build(&wt)?;
                let req = crate::impact::Request {
                    base: None,
                    configured_base: None,
                    rev: None,
                    depth: 3,
                    sources_only: false,
                    mentions: true,
                    exact_base: false,
                    tree_index: false,
                };
                let report = crate::impact::analyze(&wt, &idx, &req)?;
                let tests = crate::coverage::tests_for_patch(&wt, &idx, &report);
                let base = crate::diagnostics::merge_base(&wt, None)?;
                let tc = toolchain_for(&hub, &project, &wt);
                let r = if tests.is_empty() {
                    crate::coverage::Run::default()
                } else {
                    crate::coverage::run(&wt, &tc, Some(&tests))
                };
                if !r.files.is_empty()
                    && let Err(e) = crate::coverage::store(&wt, &r)
                {
                    tracing::warn!("couldn't store coverage for {}: {e:#}", wt.display());
                }
                let p = crate::coverage::patch(&wt, &base, &r);
                Ok((tests.len(), r, p))
            })();
            let mut m = hub.cov.patch.lock().unwrap();
            let s = m.entry(wt.clone()).or_default();
            match res {
                Ok((n, r, p)) => {
                    s.tests = n;
                    s.runs = r.runs;
                    s.patch = Some(p);
                    s.error = None;
                }
                Err(e) => s.error = Some(e.to_string()),
            }
            s.ms = t.elapsed().as_millis() as u64;
            s.at = crate::sysdetect::now_ms();
            s.running = false;
        });
    }
    let deadline = Instant::now() + wait;
    loop {
        let s = hub.cov.patch.lock().unwrap().get(wt).cloned().unwrap_or_default();
        if !s.running || Instant::now() >= deadline {
            return s;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn last_edit_ms(wt: &Path) -> u64 {
    let Ok(out) = crate::git::read_command(wt).args(["status", "--porcelain", "-uall"]).output() else {
        return u64::MAX;
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.get(3..))
        .filter_map(|p| {
            std::fs::metadata(wt.join(p.rsplit(" -> ").next().unwrap_or(p))).and_then(|m| m.modified()).ok()
        })
        .map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64)
        .max()
        .unwrap_or(0)
}
