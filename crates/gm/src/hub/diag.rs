//! Diagnostics kept current for active worktrees: when an agent's edits go quiet, the project's
//! type checkers and linters check the worktree, and the problems its change introduced (vs the
//! base, see `crate::diagnostics`) are ready before anyone asks.
//!
//! Type checkers with a watch mode (tsc) stay resident for the most recently active worktrees, so
//! a check after an edit is incremental instead of a cold start. They hold gigabytes on a big
//! project: each stops after `WARM_IDLE` without edits, and `super::helpers` limits their memory.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::state::SharedHub;
use crate::diagnostics::{Diag, Report};

/// Resident checkers at once (a worktree typically has one per language).
const MAX_WARM: usize = 4;
const WARM_IDLE: Duration = Duration::from_secs(5 * 60);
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
    /// When the pass being run started (ms), and the last finished pass: (started ms, ended ms,
    /// diags). A checker that doesn't announce passes (ty) has no start.
    current_start: Option<u64>,
    last: Option<(Option<u64>, u64, Vec<Diag>)>,
    dead: bool,
}

#[derive(Default)]
pub struct Diags {
    state: Mutex<HashMap<PathBuf, WtState>>,
    warm: Mutex<HashMap<(PathBuf, String), Warm>>,
    /// Checkers that don't fit the memory budget: run once per check, not kept running.
    too_big: Mutex<HashSet<(PathBuf, String)>>,
    running: Mutex<usize>,
    slots: Condvar,
}

impl Diags {
    /// Stop every resident checker (the hub is stopping).
    pub fn stop_all(&self) {
        for (_, mut w) in self.warm.lock().unwrap().drain() {
            super::helpers::stop(&mut w.child);
        }
        let _ = std::fs::remove_file(pid_file());
    }

    /// Stop the resident checkers that ended or that no edit has used for a while.
    pub fn stop_idle(&self) {
        self.stop_where(|w| w.shared.0.lock().unwrap().dead || w.last_used.elapsed() >= WARM_IDLE);
    }

    pub fn stop_pid(&self, pid: u32, too_big: bool) {
        if too_big
            && let Some(k) = self.warm.lock().unwrap().iter().find(|(_, w)| w.child.id() == pid).map(|(k, _)| k.clone())
        {
            self.too_big.lock().unwrap().insert(k);
        }
        self.stop_where(|w| w.child.id() == pid);
    }

    fn stop_where(&self, stop: impl Fn(&Warm) -> bool) {
        let gone: Vec<Warm> = self.warm.lock().unwrap().extract_if(|_, w| stop(w)).map(|(_, w)| w).collect();
        if gone.is_empty() {
            return;
        }
        for mut w in gone {
            super::helpers::stop(&mut w.child);
        }
        self.record_pids();
    }

    pub fn helpers(&self) -> Vec<super::helpers::Helper> {
        let warm = self.warm.lock().unwrap();
        let of = |w: &Warm| {
            let out = w.shared.0.lock().unwrap();
            let busy = !out.dead && (out.last.is_none() || out.current_start.is_some());
            super::helpers::Helper { pid: w.child.id(), idle: w.last_used.elapsed(), busy }
        };
        warm.values().map(of).collect()
    }

    fn record_pids(&self) {
        let pids: Vec<String> = self.warm.lock().unwrap().values().map(|w| w.child.id().to_string()).collect();
        let _ = std::fs::write(pid_file(), pids.join("\n"));
    }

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
            super::helpers::stop(&mut w.child);
        }
    }
}

fn pid_file() -> PathBuf {
    pid_file_named("warm-checkers")
}

/// `~/.gittem/run/<what>-<port>.pids`: processes a hub started, for cleanup after a crash.
pub fn pid_file_named(what: &str) -> PathBuf {
    let dir = crate::sysdetect::gittem_dir().join("run");
    let _ = std::fs::create_dir_all(&dir);
    dir.join(format!("{what}-{}.pids", HUB_PORT.get().copied().unwrap_or(0)))
}

/// The hub's port, so two hubs sharing a data dir keep separate pid files.
pub static HUB_PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();

/// Checkers a previous hub left running (it was killed, or crashed): stop them. Only processes
/// whose command line is still a checker's watch mode, so a reused pid is never hit.
pub fn reap_leftovers() {
    for f in [pid_file(), pid_file_named("language-servers")] {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        for pid in text.lines().filter_map(|l| l.trim().parse::<u32>().ok()) {
            let Ok(o) = Command::new("ps").args(["-o", "command=", "-p", &pid.to_string()]).output() else { continue };
            let cmd = String::from_utf8_lossy(&o.stdout);
            let checker = cmd.contains("--watch") && (cmd.contains("tsc") || cmd.contains("ty check"));
            let server = cmd.contains("tsserver.js") || cmd.contains("ty server") || cmd.contains("rust-analyzer");
            if checker || server {
                let _ = Command::new("kill").arg(pid.to_string()).status();
                tracing::info!(
                    "stopped a {} left by a previous hub (pid {pid})",
                    if checker { "checker" } else { "language server" }
                );
            }
        }
        let _ = std::fs::remove_file(&f);
    }
}

/// Share base results through the team cache (signed entries; see `hub::cache`).
pub fn share_through_team_cache(hub: &SharedHub, rt: tokio::runtime::Handle) {
    let (h1, h2, rt1, rt2) = (hub.clone(), hub.clone(), rt.clone(), rt);
    let _ = crate::diagnostics::SHARED.set(crate::diagnostics::SharedStore {
        get: Box::new(move |key| {
            let e = rt1.block_on(super::cache::ac_get(&h1, key))?;
            let o = e.outputs.first()?;
            rt1.block_on(h1.cache.cas_read_local(&o.digest))
        }),
        put: Box::new(move |key, bytes| {
            let Ok(digest) = rt2.block_on(h2.cache.cas_write(bytes)) else { return };
            let e = super::cache::AcEntry {
                key: key.to_string(),
                outputs: vec![super::cache::Output {
                    path: "diagnostics.json".into(),
                    digest,
                    size: bytes.len() as u64,
                    exec: false,
                }],
                meta: serde_json::json!({ "kind": "diagnostics base" }),
                at: 0,
                signer: String::new(),
                sig: String::new(),
            };
            let _ = super::cache::ac_put(&h2, e);
        }),
    });
}

/// Whether edits trigger checks: on unless `.gittem/project.yaml` says `diagnostics: off`
/// (or GITTEM_DIAGNOSTICS=off for the whole hub).
pub fn auto_enabled(root: &Path) -> bool {
    if std::env::var("GITTEM_DIAGNOSTICS").is_ok_and(|v| v == "off") {
        return false;
    }
    let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    !crate::text::yaml_switch(&y, "diagnostics", "off")
}

/// The report for a worktree, checking it first if there is none or edits came after it.
/// Waits for a check in progress.
pub fn report(hub: &SharedHub, project: &str, wt: &Path, timeout: Duration) -> Option<WtState> {
    let need = match hub.diag.get(wt) {
        Some(s) => !s.running && (s.report.is_none() || s.stale || dirty_since(wt, s.at)),
        None => true,
    };
    if need {
        check(hub, project, wt, true);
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
    check(hub, project, wt, false);
}

/// `asked`: an agent or a person waits for the result, so it runs even when memory is short.
fn check(hub: &SharedHub, project: &str, wt: &Path, asked: bool) {
    let start = {
        let mut st = hub.diag.state.lock().unwrap();
        let s = st.entry(wt.to_path_buf()).or_insert_with(|| WtState {
            project: project.into(),
            worktree: wt.to_string_lossy().into(),
            ..Default::default()
        });
        if s.running {
            s.stale = true;
            false
        } else {
            s.running = true;
            s.stale = false;
            true
        }
    };
    tracing::debug!(
        "diagnostics: {} changed ({})",
        wt.display(),
        if start { "checking" } else { "queued after the running check" }
    );
    if start {
        let (hub, project, wt) = (hub.clone(), project.to_string(), wt.to_path_buf());
        std::thread::spawn(move || run_loop(hub, project, wt, asked));
    }
}

fn run_loop(hub: SharedHub, project: String, wt: PathBuf, asked: bool) {
    loop {
        if !asked && let Some(why) = wait_for_memory(&hub) {
            let mut st = hub.diag.state.lock().unwrap();
            let s = st.get_mut(&wt).unwrap();
            s.error = Some(why);
            s.running = false;
            // The next question about this worktree checks it.
            s.stale = true;
            drop(st);
            hub.emit("diagnostics", &serde_json::json!({ "project": project, "worktree": wt }));
            break;
        }
        {
            let mut n = hub.diag.running.lock().unwrap();
            while *n >= MAX_CONCURRENT {
                n = hub.diag.slots.wait(n).unwrap();
            }
            *n += 1;
        }
        let t0 = Instant::now();
        let result = check_now(&hub, &project, &wt);
        tracing::debug!("diagnostics: {} checked in {} ms", wt.display(), t0.elapsed().as_millis());
        *hub.diag.running.lock().unwrap() -= 1;
        hub.diag.slots.notify_one();
        let again = {
            let mut st = hub.diag.state.lock().unwrap();
            let s = st.get_mut(&wt).unwrap();
            let before = s.report.as_ref().map(errors).unwrap_or(0);
            match result {
                Ok(r) => {
                    let after = errors(&r);
                    if after > before {
                        let first = r
                            .new
                            .iter()
                            .find(|d| d.severity == "error")
                            .map(|d| format!("{}:{} {}", d.path, d.line, d.message))
                            .unwrap_or_default();
                        let mut e = super::watches::event(
                            &project,
                            "diagnostics",
                            format!(
                                "{after} new type or lint errors in {}",
                                wt.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
                            ),
                            first,
                        );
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

/// Wait a little for memory to come free; why not, when it doesn't.
fn wait_for_memory(hub: &SharedHub) -> Option<String> {
    let mut why = None;
    for _ in 0..12 {
        why = super::helpers::short_of_memory(*hub.diag.running.lock().unwrap() > 0);
        if why.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
    why
}

fn errors(r: &Report) -> usize {
    r.new.iter().filter(|d| d.severity == "error").count()
}

fn check_now(hub: &SharedHub, project: &str, wt: &Path) -> anyhow::Result<Report> {
    let t = Instant::now();
    let p = hub.project(Some(project)).map_err(|e| anyhow::anyhow!("{e:?}"))?;
    let langs = p.index().map(|i| i.summary().languages.into_iter().collect()).unwrap_or_default();
    let t_idx = t.elapsed().as_millis();
    let tc = crate::toolchain::resolve(wt, &langs);
    let t_tc = t.elapsed().as_millis();
    // A resident checker's pass counts if it started after the last edit of a file it checks.
    let dirty = dirty_files(wt);
    tracing::debug!(
        "diagnostics: index {t_idx} ms, toolchain {} ms, git status {} ms",
        t_tc - t_idx,
        t.elapsed().as_millis() - t_tc
    );
    let warm = |tool: &str, unit: &str| -> Option<Vec<Diag>> {
        let def = crate::toolchain::def(tool)?;
        if def.watch.is_empty() {
            return None;
        }
        let edited = dirty
            .iter()
            .filter(|(p, _)| {
                (unit.is_empty() || p.starts_with(&format!("{unit}/")))
                    && (crate::diagnostics::file_lang(p) == Some(def.lang) || p.ends_with(".json"))
            })
            .map(|(_, t)| *t)
            .max()
            .unwrap_or(0);
        warm_result(hub, wt, tool, unit, edited)
    };
    crate::diagnostics::check_with(wt, &tc, None, &["typecheck", "lint"], &warm)
}

/// Files that differ from HEAD, with their modification time (ms).
fn dirty_files(wt: &Path) -> Vec<(String, u64)> {
    let Ok(out) = crate::git::read_command(wt).args(["status", "--porcelain", "-uall"]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.get(3..))
        .map(|p| p.rsplit(" -> ").next().unwrap_or(p).trim_matches('"').to_string())
        .map(|p| {
            let t = std::fs::metadata(wt.join(&p))
                .and_then(|m| m.modified())
                .map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64)
                .unwrap_or(crate::sysdetect::now_ms());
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
    if hub.diag.too_big.lock().unwrap().contains(&key) {
        return None;
    }
    let shared = {
        let mut warm = hub.diag.warm.lock().unwrap();
        warm.retain(|_, w| {
            let dead = w.shared.0.lock().unwrap().dead;
            if dead {
                let _ = w.child.wait();
            }
            !dead
        });
        if !warm.contains_key(&key) {
            while warm.len() >= MAX_WARM {
                let oldest = warm.iter().min_by_key(|(_, w)| w.last_used).map(|(k, _)| k.clone())?;
                if let Some(mut w) = warm.remove(&oldest) {
                    super::helpers::stop(&mut w.child);
                }
            }
            let w = start_warm(wt, tool, unit)?;
            warm.insert(key.clone(), w);
            drop(warm);
            hub.diag.record_pids();
            warm = hub.diag.warm.lock().unwrap();
        }
        let w = warm.get_mut(&key)?;
        w.last_used = Instant::now();
        w.shared.clone()
    };
    let (lock, cv) = &*shared;
    let asked = crate::sysdetect::now_ms();
    let deadline = Instant::now() + WARM_WAIT;
    // Without pass markers: the next pass to end must end after this and after the edit settled.
    let quiet_deadline = Instant::now() + Duration::from_secs(6);
    let mut out = lock.lock().unwrap();
    loop {
        if let Some((start, end, d)) = &out.last {
            match start {
                // The last finished pass, if it started after the newest edit and no newer pass
                // is running. (The checker sees an edit a few ms before or after git status reads
                // its mtime.)
                Some(start) => {
                    if out.current_start.is_none() && *start + 300 >= since_ms {
                        return Some(d.clone());
                    }
                }
                // A pass that ended well after the edit includes it; one that ended after we
                // asked and after the edit settled does too.
                None => {
                    if *end >= since_ms + 1500 || (*end >= asked && *end >= since_ms + 700) {
                        return Some(d.clone());
                    }
                    if Instant::now() >= quiet_deadline {
                        // No pass came: the edit's pass ended before we asked.
                        return (*end >= since_ms).then(|| d.clone());
                    }
                }
            }
        }
        if out.dead {
            return None;
        }
        let left = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(500));
        if deadline <= Instant::now() {
            return None;
        }
        out = cv.wait_timeout(out, left).unwrap().0;
    }
}

fn start_warm(wt: &Path, tool: &str, unit: &str) -> Option<Warm> {
    let def = crate::toolchain::def(tool)?;
    let bin = crate::toolchain::locate(wt, unit, def.bin)?;
    let mut child = Command::new(bin)
        .env("PATH", crate::toolchain::path_env())
        .args(def.watch)
        .current_dir(wt.join(unit))
        .envs(def.env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    super::helpers::end_first(child.id());
    let stdout = child.stdout.take()?;
    tracing::info!("diagnostics: {tool} --watch started in {}", wt.join(unit).display());
    let shared: Arc<(Mutex<WarmOut>, Condvar)> = Default::default();
    let (s2, root, unit, def) = (shared.clone(), wt.to_path_buf(), unit.to_string(), def);
    std::thread::spawn(move || {
        let mut buf = String::new();
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let line = crate::diagnostics::strip_ansi(&line).into_owned();
            // tsc announces each pass; ty only ends one ("Found 3 diagnostics" / "All checks passed!").
            if line.contains("Starting compilation") || line.contains("File change detected") {
                buf.clear();
                s2.0.lock().unwrap().current_start = Some(crate::sysdetect::now_ms());
                continue;
            }
            let ends = line.contains("Watching for file changes")
                || line.starts_with("All checks passed")
                || (line.starts_with("Found ") && line.contains("diagnostic"));
            if ends {
                let mut diags = crate::diagnostics::parse(def, &buf, &root, &unit);
                crate::diagnostics::fill_text(&root, &mut diags);
                let mut o = s2.0.lock().unwrap();
                let start = o.current_start.take();
                o.last = Some((start, crate::sysdetect::now_ms(), diags));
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
