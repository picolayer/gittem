//! Diagnostics kept current for active worktrees: when an agent's edits go quiet, the project's
//! type checkers and linters check the worktree, and the problems its change introduced (vs the
//! base, see `crate::diagnostics`) are ready before anyone asks.
//!
//! Type checkers with a watch mode (tsc) stay resident for the most recently active worktrees, so
//! a check after an edit is incremental instead of a cold start. They hold gigabytes on a big
//! project: each stops after `WARM_IDLE` without edits, and `super::helpers` limits their memory.
//!
//! What an edit starts runs in the background (see `crate::background`): few threads, low
//! priority, stopped when the next edit comes. What someone asks for runs at full speed.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use super::helpers::Who;
use super::state::SharedHub;
use crate::background::{self, Background, How};
use crate::diagnostics::{Diag, Report};

/// Resident checkers at once (a worktree typically has one per language and TypeScript config).
const MAX_WARM: usize = 6;
const WARM_IDLE: Duration = Duration::from_secs(5 * 60);
const MAX_CONCURRENT: usize = 2;
/// How long a check waits for a resident checker's pass before running the tool itself.
const WARM_WAIT: Duration = Duration::from_secs(180);
/// A resident checker has noticed a new file by then, if it checks it.
const SOON: Duration = Duration::from_secs(6);

/// Edits stop a check this many times in a row, then one finishes: whoever edits without a pause
/// still gets reports.
const MAX_CUTS: u32 = 2;
/// Someone who asks while a background check runs gets one at full speed instead, unless this one
/// is well on its way: past this, and half of what the last one took.
const YOUNG: Duration = Duration::from_secs(10);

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

/// The check of a worktree that runs now, and what the next one needs to know.
#[derive(Default)]
struct Run {
    /// Set while a check runs in the background.
    background: Option<Arc<Background>>,
    since: Option<Instant>,
    /// It runs at full speed: whoever asks joins it.
    full: bool,
    /// Someone waits: the next pass runs at full speed.
    asked: bool,
    /// Checks in a row an edit stopped.
    cuts: u32,
    /// What the last report was made from, if every tool ran.
    checked: Option<String>,
    /// How long it took.
    took: Duration,
}

struct Warm {
    child: Child,
    /// Started by [`background::bound`], in a session of its own.
    quiet: bool,
    last_used: Instant,
    shared: Arc<(Mutex<WarmOut>, Condvar)>,
}

#[derive(Default)]
struct WarmOut {
    /// When the pass being run started (ms), and the last finished pass: (started ms, ended ms,
    /// diags). A checker that doesn't announce passes (ty) has no start.
    current_start: Option<u64>,
    last: Option<(Option<u64>, u64, Vec<Diag>)>,
    /// The files of the last pass, when the checker lists them.
    files: HashSet<PathBuf>,
    /// How long the last pass took, ms, when its start is known.
    took: u64,
    dead: bool,
}

#[derive(Default)]
pub struct Diags {
    state: Mutex<HashMap<PathBuf, WtState>>,
    warm: Mutex<HashMap<(PathBuf, String), Warm>>,
    /// Checkers that don't fit the memory budget: run once per check, not kept running.
    too_big: Mutex<HashSet<(PathBuf, String)>>,
    /// Checks running, and how many of them someone waits for.
    running: Mutex<(usize, usize)>,
    slots: Condvar,
    runs: Mutex<HashMap<PathBuf, Run>>,
}

impl Warm {
    fn stop(&mut self) {
        if self.quiet {
            background::end(self.child.id());
            let _ = self.child.wait();
        } else {
            super::helpers::stop(&mut self.child);
        }
    }
}

impl Diags {
    /// Stop every resident checker (the hub is stopping).
    pub fn stop_all(&self) {
        for (_, mut w) in self.warm.lock().unwrap().drain() {
            w.stop();
        }
        self.end_runs();
        let _ = std::fs::remove_file(pid_file());
    }

    /// Stop the resident checkers that ended or that no edit has used for a while.
    pub fn stop_idle(&self) {
        self.stop_where(|w| w.shared.0.lock().unwrap().dead || w.last_used.elapsed() >= WARM_IDLE);
    }

    /// Stop what runs in the background and isn't resident.
    fn end_runs(&self) {
        self.runs.lock().unwrap().values().filter_map(|r| r.background.as_ref()).for_each(|b| b.hurry());
    }

    /// What runs in the background and isn't resident, with the worktree it is for.
    fn background_pids(&self) -> Vec<(PathBuf, u32)> {
        let runs = self.runs.lock().unwrap();
        let of = |(wt, r): (&PathBuf, &Run)| {
            let pids = r.background.as_ref().map(|b| b.pids()).unwrap_or_default();
            pids.into_iter().map(|p| (wt.clone(), p)).collect::<Vec<_>>()
        };
        runs.iter().flat_map(of).collect()
    }

    /// Stop the resident checkers of a worktree.
    pub fn stop_worktree(&self, wt: &Path) {
        let gone: Vec<Warm> = self.warm.lock().unwrap().extract_if(|(at, _), _| at == wt).map(|(_, w)| w).collect();
        self.stop_these(gone);
    }

    /// Whether it was one of these, and stopped.
    pub fn stop_pid(&self, pid: u32, too_big: bool) -> bool {
        if self.background_pids().iter().any(|(_, p)| *p == pid) {
            background::end(pid);
            return true;
        }
        if too_big
            && let Some(k) = self.warm.lock().unwrap().iter().find(|(_, w)| w.child.id() == pid).map(|(k, _)| k.clone())
        {
            self.too_big.lock().unwrap().insert(k);
        }
        self.stop_where(|w| w.child.id() == pid)
    }

    fn stop_where(&self, stop: impl Fn(&Warm) -> bool) -> bool {
        let gone: Vec<Warm> = self.warm.lock().unwrap().extract_if(|_, w| stop(w)).map(|(_, w)| w).collect();
        self.stop_these(gone)
    }

    fn stop_these(&self, gone: Vec<Warm>) -> bool {
        if gone.is_empty() {
            return false;
        }
        for mut w in gone {
            w.stop();
        }
        self.record_pids();
        true
    }

    pub fn helpers(&self) -> Vec<super::helpers::Helper> {
        let warm = self.warm.lock().unwrap();
        let of = |((wt, _), w): (&(PathBuf, String), &Warm)| {
            let out = w.shared.0.lock().unwrap();
            let busy = !out.dead && (out.last.is_none() || out.current_start.is_some());
            super::helpers::Helper {
                pid: w.child.id(),
                who: Who::Checks(wt.clone()),
                idle: w.last_used.elapsed(),
                busy,
            }
        };
        let mut all: Vec<_> = warm.iter().map(of).collect();
        // A check that runs to its end counts too; it stops only when the machine is low.
        let run = |(wt, pid)| super::helpers::Helper { pid, who: Who::Checks(wt), idle: Duration::ZERO, busy: true };
        all.extend(self.background_pids().into_iter().map(run));
        all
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
            w.stop();
        }
        self.end_runs();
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
                background::end(pid);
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

/// Whether edits trigger checks: on unless `gittem.toml` says `diagnostics: off`
/// (or GITTEM_DIAGNOSTICS=off for the whole hub).
pub fn auto_enabled(root: &Path) -> bool {
    if std::env::var("GITTEM_DIAGNOSTICS").is_ok_and(|v| v == "off") {
        return false;
    }
    !crate::config::switch(root, "diagnostics", "off")
}

/// The report for a worktree, checking it first if there is none or edits came after it.
/// Waits for a check in progress.
pub fn report(hub: &SharedHub, project: &str, wt: &Path, timeout: Duration) -> Option<WtState> {
    let need = match hub.diag.get(wt) {
        Some(s) if s.running => true, // at full speed from here on
        Some(s) => s.report.is_none() || s.stale || dirty_since(wt, s.at),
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
            let mut runs = hub.diag.runs.lock().unwrap();
            let r = runs.entry(wt.to_path_buf()).or_default();
            if asked {
                if !r.full && r.since.is_none_or(|t| t.elapsed() < YOUNG.max(r.took / 2)) {
                    r.asked = true;
                    r.background.iter().for_each(|b| b.hurry());
                }
            } else {
                s.stale = true;
                // One that still waits for its turn has read nothing yet.
                if let Some(b) = &r.background
                    && r.since.is_some()
                    && r.cuts < MAX_CUTS
                {
                    b.edited();
                }
            }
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

fn run_loop(hub: SharedHub, project: String, wt: PathBuf, mut asked: bool) {
    let (who, like) = (Who::Checks(wt.clone()), format!("checks {project}"));
    loop {
        let background = Arc::new(Background::default());
        {
            let mut runs = hub.diag.runs.lock().unwrap();
            let r = runs.entry(wt.clone()).or_default();
            asked |= std::mem::take(&mut r.asked);
            r.background = (!asked).then(|| background.clone());
            r.full = asked;
            r.since = None;
        }
        // Someone who asks meanwhile doesn't wait for memory or a turn.
        let why = if asked {
            None
        } else {
            wait_for_memory(&hub, &background)
                .or_else(|| hub.room.take(&hub, &who, &like, false, &|| background.over()))
        };
        if let Some(why) = why {
            let mut st = hub.diag.state.lock().unwrap();
            let s = st.get_mut(&wt).unwrap();
            s.error = Some(why);
            s.running = false;
            // The next question about this worktree checks it.
            s.stale = true;
            hub.diag.runs.lock().unwrap().entry(wt.clone()).or_default().background = None;
            drop(st);
            hub.emit("diagnostics", &serde_json::json!({ "project": project, "worktree": wt }));
            break;
        }
        {
            let mut n = hub.diag.running.lock().unwrap();
            // Those in the background are slow on purpose: nobody who asks waits for them.
            while (if asked { n.1 } else { n.0 }) >= MAX_CONCURRENT {
                let turn = Duration::from_millis(500);
                n = hub.diag.slots.wait_timeout(n, turn).unwrap().0;
                if background.over() {
                    break;
                }
            }
            n.0 += 1;
            n.1 += usize::from(asked);
        }
        let t0 = Instant::now();
        let last = {
            let mut runs = hub.diag.runs.lock().unwrap();
            let r = runs.entry(wt.clone()).or_default();
            r.since = Some(t0);
            r.checked.take()
        };
        let state = fingerprint(&wt);
        let same = !asked && state.is_some() && state == last;
        let result = if same {
            Ok(None)
        } else {
            if asked {
                // One in the background took its room before its turn.
                hub.room.take(&hub, &who, &like, true, &|| false);
            }
            check_now(&hub, &project, &wt, (!asked).then_some(&*background)).map(Some)
        };
        let whole = result.as_ref().is_ok_and(|r| r.as_ref().is_some_and(|r| !stopped(r)));
        hub.room.done(&who, whole);
        tracing::debug!("diagnostics: {} checked in {} ms", wt.display(), t0.elapsed().as_millis());
        {
            let mut n = hub.diag.running.lock().unwrap();
            n.0 -= 1;
            n.1 -= usize::from(asked);
        }
        hub.diag.slots.notify_all();
        let again = {
            let mut st = hub.diag.state.lock().unwrap();
            let s = st.get_mut(&wt).unwrap();
            let mut runs = hub.diag.runs.lock().unwrap();
            let run = runs.entry(wt.clone()).or_default();
            (run.background, run.since, run.full) = (None, None, false);
            if result.as_ref().is_ok_and(|r| r.as_ref().is_some_and(stopped)) {
                // Edited since, or someone wants it now: what it found so far is of no use.
                run.cuts += u32::from(!run.asked);
                s.stale = false;
                continue;
            }
            run.cuts = 0;
            // One a tool failed in may turn out otherwise next time.
            let complete = |r: &Report| r.runs.iter().all(|t| t.status != "failed");
            if result.as_ref().is_ok_and(|r| r.as_ref().is_none_or(complete)) {
                run.checked = state;
            }
            if !same {
                run.took = t0.elapsed();
            }
            let again = s.stale || run.asked;
            drop(runs);
            let before = s.report.as_ref().map(errors).unwrap_or(0);
            match result {
                // Written to, and back as it was: the report still holds.
                Ok(None) => s.error = None,
                Ok(Some(r)) => {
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
            s.stale = false;
            s.running = again;
            again
        };
        hub.emit("diagnostics", &serde_json::json!({ "project": project, "worktree": wt }));
        if !again {
            break;
        }
        // Whoever asked has their report; what an edit since then calls for isn't theirs.
        asked = false;
    }
}

/// Whether a tool was stopped before it answered.
fn stopped(r: &Report) -> bool {
    r.runs.iter().any(|t| t.status == "stopped")
}

/// Everything a report depends on: the commit, where it left the base, and the files changed
/// since with their contents. None when that is too much to read.
fn fingerprint(wt: &Path) -> Option<String> {
    let head = crate::gitstate::head(wt)?;
    let base = crate::diagnostics::merge_base(wt, None).ok()?;
    let mut h = blake3::Hasher::new();
    h.update(head.as_bytes()).update(base.as_bytes());
    let mut files = crate::gitstate::dirty(wt)?;
    if files.len() > 500 {
        return None;
    }
    files.sort_unstable();
    for f in files {
        let at = wt.join(&f);
        h.update(&(f.len() as u64).to_le_bytes()).update(f.as_bytes());
        match std::fs::metadata(&at) {
            Ok(m) if m.is_file() && m.len() > 10_000_000 => return None,
            Ok(m) if m.is_file() => {
                let text = std::fs::read(&at).ok()?;
                h.update(&(text.len() as u64).to_le_bytes()).update(&text);
            }
            _ => {
                h.update(b"none");
            }
        }
    }
    Some(h.finalize().to_hex().to_string())
}

/// Wait a little for memory to come free; why not, when it doesn't.
fn wait_for_memory(hub: &SharedHub, check: &Background) -> Option<String> {
    if cfg!(test) {
        return None; // tests don't depend on what the machine has left
    }
    let mut why = None;
    for _ in 0..12 {
        why = super::helpers::short_of_memory(hub.diag.running.lock().unwrap().0 > 0);
        if why.is_none() {
            break;
        }
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(500));
            if check.over() {
                return None;
            }
        }
    }
    why
}

fn errors(r: &Report) -> usize {
    r.new.iter().filter(|d| d.severity == "error").count()
}

/// `background`: nobody waits for it.
fn check_now(hub: &SharedHub, project: &str, wt: &Path, background: Option<&Background>) -> anyhow::Result<Report> {
    let t = Instant::now();
    let p = hub.project(Some(project)).map_err(|e| anyhow::anyhow!("{e}"))?;
    let langs = p.summary().map(|s| s.languages.into_iter().collect()).unwrap_or_default();
    let t_idx = t.elapsed().as_millis();
    let tc = crate::toolchain::resolve(wt, &langs);
    let t_tc = t.elapsed().as_millis();
    // A resident checker's pass counts if it started after the last edit of a file it checks.
    let dirty = dirty_files(wt);
    let real = wt.canonicalize().unwrap_or_else(|_| wt.to_path_buf());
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
        let edited: Vec<(PathBuf, u64)> = dirty
            .iter()
            .filter(|(p, _)| {
                (unit.is_empty() || p.starts_with(&format!("{unit}/")))
                    && (crate::diagnostics::file_lang(p) == Some(def.lang) || p.ends_with(".json"))
            })
            .map(|(p, t)| (real.join(p), *t))
            .collect();
        if tool != "tsc" {
            return warm_result(hub, wt, tool, unit, "", &edited, background);
        }
        let mut all: Vec<Diag> = Vec::new();
        for config in crate::tsconfigs::of(&wt.join(unit)) {
            for d in warm_result(hub, wt, tool, unit, &config, &edited, background)? {
                // A file in two of them has its problems twice.
                if !all.iter().any(|x| (&x.path, x.line, x.col, &x.code) == (&d.path, d.line, d.col, &d.code)) {
                    all.push(d);
                }
            }
        }
        Some(all)
    };
    let how = background.map_or(How::Full, How::Background);
    crate::diagnostics::check_with(wt, &tc, None, &["typecheck", "lint"], &warm, how)
}

/// Files that differ from HEAD, with their modification time (ms).
fn dirty_files(wt: &Path) -> Vec<(String, u64)> {
    crate::gitstate::dirty(wt)
        .unwrap_or_default()
        .into_iter()
        .map(|p| {
            // A deleted file was last changed when its folder was.
            let at = wt.join(&p);
            let there = at.ancestors().take_while(|a| a.starts_with(wt)).find_map(|a| std::fs::metadata(a).ok());
            let t = there
                .and_then(|m| m.modified().ok())
                .map(|t| t.duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis() as u64)
                .unwrap_or_else(crate::sysdetect::now_ms);
            (p, t)
        })
        .collect()
}

fn last_edit_ms(wt: &Path) -> u64 {
    dirty_files(wt).into_iter().map(|(_, t)| t).max().unwrap_or(0)
}

/// When the newest edit was that a checker's pass has to have started after. A pass comes for each
/// edit of a file it lists. For another, one comes only if the file is new to it, and then soon.
fn since(edited: &[(PathBuf, u64)], files: &HashSet<PathBuf>, now: u64) -> u64 {
    let counts = |(p, t): &&(PathBuf, u64)| files.is_empty() || files.contains(p) || now < t + SOON.as_millis() as u64;
    edited.iter().filter(counts).map(|(_, t)| *t).max().unwrap_or(0)
}

/// The resident checker's result for a pass that has seen what was `edited` (starting the checker
/// if it isn't running, and stopping the least recently used one past `MAX_WARM`). `config`: the
/// one it checks, for tsc.
fn warm_result(
    hub: &SharedHub,
    wt: &Path,
    tool: &str,
    unit: &str,
    config: &str,
    edited: &[(PathBuf, u64)],
    background: Option<&Background>,
) -> Option<Vec<Diag>> {
    let key = (wt.to_path_buf(), format!("{tool}\0{unit}\0{config}"));
    if hub.diag.too_big.lock().unwrap().contains(&key) {
        return None;
    }
    let (shared, quiet) = {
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
                    w.stop();
                }
            }
            let w = start_warm(wt, tool, unit, config, background.is_some())?;
            warm.insert(key.clone(), w);
            drop(warm);
            hub.diag.record_pids();
            warm = hub.diag.warm.lock().unwrap();
        }
        let w = warm.get_mut(&key)?;
        w.last_used = Instant::now();
        (w.shared.clone(), w.quiet)
    };
    let (lock, cv) = &*shared;
    let asked = crate::sysdetect::now_ms();
    // Someone who waits doesn't wait long for one that gives way to everything else: twice what
    // its last pass took, then the tool runs at full speed.
    let most = match background {
        None if quiet => YOUNG.max(Duration::from_millis(lock.lock().unwrap().took * 2)).min(WARM_WAIT),
        _ => WARM_WAIT,
    };
    let deadline = Instant::now() + most;
    // Without pass markers: the next pass to end must end after this and after the edit settled.
    let quiet_deadline = Instant::now() + Duration::from_secs(6);
    let mut out = lock.lock().unwrap();
    loop {
        let since_ms = since(edited, &out.files, crate::sysdetect::now_ms());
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
        if out.dead || background.is_some_and(Background::over) {
            return None;
        }
        let left = deadline.saturating_duration_since(Instant::now()).min(Duration::from_millis(500));
        if deadline <= Instant::now() {
            return None;
        }
        out = cv.wait_timeout(out, left).unwrap().0;
    }
}

fn start_warm(wt: &Path, tool: &str, unit: &str, config: &str, quiet: bool) -> Option<Warm> {
    let def = crate::toolchain::def(tool)?;
    let bin = crate::toolchain::locate(wt, unit, def.bin)?;
    let mut cmd = Command::new(bin);
    cmd.env("PATH", crate::toolchain::path_env())
        .args(def.watch.iter().map(|a| if *a == "tsconfig.json" { config } else { a }))
        .current_dir(wt.join(unit))
        .envs(def.env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if quiet {
        background::bound(&mut cmd, tool);
    }
    let mut child = cmd.spawn().ok()?;
    if quiet {
        background::started(child.id());
    } else {
        super::helpers::end_first(child.id());
    }
    let stdout = child.stdout.take()?;
    tracing::info!("diagnostics: {tool} --watch started in {}", wt.join(unit).display());
    let shared: Arc<(Mutex<WarmOut>, Condvar)> = Default::default();
    let (s2, root, unit, def) = (shared.clone(), wt.to_path_buf(), unit.to_string(), def);
    let lists = def.watch.contains(&"--listFiles");
    std::thread::spawn(move || {
        let (mut buf, mut files) = (String::new(), HashSet::new());
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            let line = crate::diagnostics::strip_ansi(&line).into_owned();
            // tsc announces each pass; ty only ends one ("Found 3 diagnostics" / "All checks passed!").
            if line.contains("Starting compilation") || line.contains("File change detected") {
                buf.clear();
                files.clear();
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
                let (start, now) = (o.current_start.take(), crate::sysdetect::now_ms());
                o.took = start.map_or(0, |s| now.saturating_sub(s));
                o.last = Some((start, now, diags));
                o.files = std::mem::take(&mut files);
                s2.1.notify_all();
                buf.clear();
                continue;
            }
            if lists && Path::new(&line).is_absolute() && !line.contains("): error ") {
                // A file of the project; those of its packages don't change with an edit.
                if !line.contains("/node_modules/") {
                    files.insert(PathBuf::from(line));
                }
                continue;
            }
            buf.push_str(&line);
            buf.push('\n');
        }
        s2.0.lock().unwrap().dead = true;
        s2.1.notify_all();
    });
    Some(Warm { child, quiet, last_used: Instant::now(), shared })
}

#[cfg(all(test, unix))]
mod tests;
