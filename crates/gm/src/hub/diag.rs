//! Diagnostics kept current for active worktrees: when an agent's edits go quiet, the project's
//! type checkers and linters check the worktree, and the problems its change introduced (vs the
//! base, see `crate::diagnostics`) are ready before anyone asks.
//!
//! Type checkers with a watch mode (tsc) stay resident for the most recently active worktrees, so
//! a check after an edit is incremental instead of a cold start; they hold gigabytes on a big
//! project, so only `MAX_WARM` run at once and each stops after `WARM_IDLE` without edits.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::state::SharedHub;
use crate::diagnostics::{Diag, Report};

const MAX_WARM: usize = 2;
const WARM_IDLE: Duration = Duration::from_secs(20 * 60);
const MAX_CONCURRENT: usize = 2;
/// How long a check waits for a resident checker's pass before running the tool itself.
const WARM_WAIT: Duration = Duration::from_secs(180);

#[derive(Debug, Clone, Serialize, Default)]
pub struct WtState {
    pub project: String,
    pub worktree: String,
    pub report: Option<Report>,
    /// When the report was made, ms.
    pub at: u64,
    pub running: bool,
    /// Edited since the report started.
    pub stale: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

struct Warm {
    child: Child,
    last_used: Instant,
    shared: Arc<(Mutex<WarmOut>, Condvar)>,
}

#[derive(Default)]
struct WarmOut {
    /// When the pass being run started (ms), and the last finished pass: (started ms, diags).
    current_start: Option<u64>,
    last: Option<(u64, Vec<Diag>)>,
    dead: bool,
}

#[derive(Default)]
pub struct Diags {
    state: Mutex<HashMap<PathBuf, WtState>>,
    warm: Mutex<HashMap<(PathBuf, String), Warm>>,
    running: Mutex<usize>,
    slots: Condvar,
}

impl Diags {
    pub fn get(&self, wt: &Path) -> Option<WtState> {
        self.state.lock().unwrap().get(wt).cloned()
    }
    pub fn all(&self) -> Vec<WtState> {
        self.state.lock().unwrap().values().cloned().collect()
    }
}

impl Drop for Diags {
    fn drop(&mut self) {
        for (_, mut w) in self.warm.lock().unwrap().drain() {
            let _ = w.child.kill();
        }
    }
}

/// Whether edits trigger checks: on unless `.gittem/project.yaml` says `diagnostics: off`
/// (or GITTEM_DIAGNOSTICS=off for the whole hub).
pub fn auto_enabled(root: &Path) -> bool {
    if std::env::var("GITTEM_DIAGNOSTICS").is_ok_and(|v| v == "off") {
        return false;
    }
    let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    !y.lines().any(|l| l.trim().replace(' ', "") == "diagnostics:off")
}

/// The report for a worktree, checking it first if there is none or edits came after it.
/// Waits for a check in progress.
pub fn report(hub: &SharedHub, project: &str, wt: &Path, timeout: Duration) -> Option<WtState> {
    let need = match hub.diag.get(wt) {
        Some(s) => !s.running && (s.report.is_none() || s.stale || dirty_since(wt, s.at)),
        None => true,
    };
    if need {
        changed(hub, project, wt);
    }
    let deadline = Instant::now() + timeout;
    loop {
        let s = hub.diag.get(wt)?;
        if !s.running || Instant::now() >= deadline {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Any changed file was modified after `at_ms` (the watcher may not have reported it yet).
fn dirty_since(wt: &Path, at_ms: u64) -> bool {
    last_edit_ms(wt) > at_ms
}

/// A worktree's files changed: check it again (one check at a time per worktree; edits during a
/// check queue one more).
pub fn changed(hub: &SharedHub, project: &str, wt: &Path) {
    let start = {
        let mut st = hub.diag.state.lock().unwrap();
        let s = st.entry(wt.to_path_buf()).or_insert_with(|| WtState { project: project.into(), worktree: wt.to_string_lossy().into(), ..Default::default() });
        if s.running {
            s.stale = true;
            false
        } else {
            s.running = true;
            s.stale = false;
            true
        }
    };
    if start {
        let (hub, project, wt) = (hub.clone(), project.to_string(), wt.to_path_buf());
        std::thread::spawn(move || run_loop(hub, project, wt));
    }
}

fn run_loop(hub: SharedHub, project: String, wt: PathBuf) {
    loop {
        {
            let mut n = hub.diag.running.lock().unwrap();
            while *n >= MAX_CONCURRENT {
                n = hub.diag.slots.wait(n).unwrap();
            }
            *n += 1;
        }
        let result = check_now(&hub, &project, &wt);
        *hub.diag.running.lock().unwrap() -= 1;
        hub.diag.slots.notify_one();
        let again = {
            let mut st = hub.diag.state.lock().unwrap();
            let s = st.get_mut(&wt).unwrap();
            let before = s.report.as_ref().map(|r| errors(r)).unwrap_or(0);
            match result {
                Ok(r) => {
                    let after = errors(&r);
                    if after > before {
                        let first = r.new.iter().find(|d| d.severity == "error").map(|d| format!("{}:{} {}", d.path, d.line, d.message)).unwrap_or_default();
                        let mut e = super::watches::event(&project, "diagnostics", format!("{after} new type or lint errors in {}", wt.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()), first);
                        e.involves = vec![wt.to_string_lossy().to_string()];
                        super::watches::fire(&hub, e);
                    }
                    s.report = Some(r);
                    s.error = None;
                }
                Err(e) => s.error = Some(e.to_string()),
            }
            s.at = crate::sysdetect::now_ms();
            if s.stale {
                s.stale = false;
                true
            } else {
                s.running = false;
                false
            }
        };
        hub.emit("diagnostics", &serde_json::json!({ "project": project, "worktree": wt }));
        if !again {
            break;
        }
    }
}

fn errors(r: &Report) -> usize {
    r.new.iter().filter(|d| d.severity == "error").count()
}

fn check_now(hub: &SharedHub, project: &str, wt: &Path) -> anyhow::Result<Report> {
    let p = hub.project(Some(project)).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let langs = p.index().map(|i| i.summary().languages.into_iter().collect()).unwrap_or_default();
    let tc = crate::toolchain::resolve(wt, &langs);
    // A resident checker's pass counts if it started after the last edit of a file it checks.
    let dirty = dirty_files(wt);
    let warm = |tool: &str, unit: &str| -> Option<Vec<Diag>> {
        let def = crate::toolchain::def(tool)?;
        if def.watch.is_empty() {
            return None;
        }
        let edited = dirty
            .iter()
            .filter(|(p, _)| (unit.is_empty() || p.starts_with(&format!("{unit}/"))) && (crate::diagnostics::file_lang(p) == Some(def.lang) || p.ends_with(".json")))
            .map(|(_, t)| *t)
            .max()
            .unwrap_or(0);
        warm_result(hub, wt, tool, unit, edited)
    };
    crate::diagnostics::check_with(wt, &tc, None, &["typecheck", "lint"], &warm)
}

/// Files that differ from HEAD, with their modification time (ms).
fn dirty_files(wt: &Path) -> Vec<(String, u64)> {
    let Ok(out) = Command::new("git").arg("-C").arg(wt).args(["-c", "core.fsmonitor=false", "status", "--porcelain", "-uall"]).env("GIT_OPTIONAL_LOCKS", "0").output() else { return Vec::new() };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.get(3..))
        .map(|p| p.rsplit(" -> ").next().unwrap_or(p).trim_matches('"').to_string())
        .map(|p| {
            let t = std::fs::metadata(wt.join(&p)).and_then(|m| m.modified()).map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64).unwrap_or(crate::sysdetect::now_ms());
            (p, t)
        })
        .collect()
}

fn last_edit_ms(wt: &Path) -> u64 {
    dirty_files(wt).into_iter().map(|(_, t)| t).max().unwrap_or(0)
}

/// The resident checker's result for a pass that started after `since` (starting the checker if
/// it isn't running, and stopping the least recently used one past `MAX_WARM`).
fn warm_result(hub: &SharedHub, wt: &Path, tool: &str, unit: &str, since_ms: u64) -> Option<Vec<Diag>> {
    let key = (wt.to_path_buf(), format!("{tool}\0{unit}"));
    let shared = {
        let mut warm = hub.diag.warm.lock().unwrap();
        warm.retain(|_, w| {
            let alive = !w.shared.0.lock().unwrap().dead && w.last_used.elapsed() < WARM_IDLE;
            if !alive {
                let _ = w.child.kill();
            }
            alive
        });
        if !warm.contains_key(&key) {
            while warm.len() >= MAX_WARM {
                let oldest = warm.iter().min_by_key(|(_, w)| w.last_used).map(|(k, _)| k.clone())?;
                if let Some(mut w) = warm.remove(&oldest) {
                    let _ = w.child.kill();
                }
            }
            let w = start_warm(wt, tool, unit)?;
            warm.insert(key.clone(), w);
        }
        let w = warm.get_mut(&key)?;
        w.last_used = Instant::now();
        w.shared.clone()
    };
    let (lock, cv) = &*shared;
    let deadline = Instant::now() + WARM_WAIT;
    let mut out = lock.lock().unwrap();
    loop {
        // The last finished pass, if it started after the newest edit and no newer pass is
        // running. (The checker sees an edit a few ms before or after git status reads its mtime.)
        if let Some((start, d)) = &out.last {
            if out.current_start.is_none() && *start + 300 >= since_ms {
                return Some(d.clone());
            }
        }
        if out.dead {
            return None;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        out = cv.wait_timeout(out, left).unwrap().0;
    }
}

fn start_warm(wt: &Path, tool: &str, unit: &str) -> Option<Warm> {
    let def = crate::toolchain::def(tool)?;
    let bin = crate::toolchain::locate(wt, unit, def.bin)?;
    let mut child = Command::new(bin).args(def.watch).current_dir(wt.join(unit)).envs(def.env.iter().copied()).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let stdout = child.stdout.take()?;
    tracing::info!("diagnostics: {tool} --watch started in {}", wt.join(unit).display());
    let shared: Arc<(Mutex<WarmOut>, Condvar)> = Default::default();
    let (s2, root, unit, def) = (shared.clone(), wt.to_path_buf(), unit.to_string(), def);
    std::thread::spawn(move || {
        let mut buf = String::new();
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if line.contains("Starting compilation") || line.contains("File change detected") {
                buf.clear();
                s2.0.lock().unwrap().current_start = Some(crate::sysdetect::now_ms());
                continue;
            }
            if line.contains("Watching for file changes") {
                let mut diags = crate::diagnostics::parse(def, &buf, &root, &unit);
                crate::diagnostics::fill_text(&root, &mut diags);
                let mut o = s2.0.lock().unwrap();
                let start = o.current_start.take().unwrap_or_else(crate::sysdetect::now_ms);
                o.last = Some((start, diags));
                s2.1.notify_all();
                buf.clear();
                continue;
            }
            buf.push_str(&line);
            buf.push('\n');
        }
        s2.0.lock().unwrap().dead = true;
        s2.1.notify_all();
    });
    Some(Warm { child, last_used: Instant::now(), shared })
}
