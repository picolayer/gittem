//! The resources' live state on this machine: the leases on each, whether gittem started it, what
//! agents' commands started in it, and what gittem did and why. Kept in `resources-state.json` in
//! gittem's data dir, so a hub that restarts still knows what it started.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, MutexGuard, RwLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{Def, Manage};
use crate::sysdetect::now_ms;

const LOG_KEEP: usize = 40;
/// A session that comes back later than this to what gittem stopped doesn't get it started again.
const RESUME_WITHIN_MS: u64 = 12 * 3600 * 1000;
/// How long the definitions are kept before the config and the installed engines are read again.
const DEFS_TTL: Duration = Duration::from_secs(60);
/// A readiness check this recent is trusted.
const FRESH_MS: u64 = 5_000;
const STATE_FILE: &str = "resources-state.json";

/// Who asks: an agent session (its id), or a person through the CLI (`cli`) or the GUI (`gui`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Who {
    pub owner: String,
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

impl Who {
    fn describe(&self) -> String {
        match self.owner.as_str() {
            "cli" if self.agent.is_some() => self.agent.clone().unwrap_or_default(),
            "cli" => "you (CLI)".into(),
            "gui" => "you (GUI)".into(),
            o => {
                let agent = self.agent.clone().unwrap_or_else(|| "an agent".into());
                let short: String = o.chars().take(8).collect();
                match &self.project {
                    Some(p) => format!("{agent} session {short} in {p}"),
                    None => format!("{agent} session {short}"),
                }
            }
        }
    }
}

/// An agent session's, not a person's.
fn is_session(owner: &str) -> bool {
    !owner.is_empty() && !owner.contains(':') && !matches!(owner, "cli" | "gui")
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Lease {
    #[serde(default)]
    pub agent: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    pub since: u64,
    /// Its session's last hook call.
    pub last: u64,
    /// When its last command needing the resource began: what starts in it after that is its.
    pub asked: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LogEntry {
    pub at: u64,
    pub what: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Live {
    /// When gittem started it, while it runs.
    #[serde(default)]
    started_by_gittem: Option<u64>,
    #[serde(default)]
    leases: BTreeMap<String, Lease>,
    /// What ran in it right after gittem started it (a person's, or earlier work's restart policy).
    #[serde(default)]
    theirs: BTreeSet<String>,
    /// What agents' commands started in it.
    #[serde(default)]
    agents: BTreeSet<String>,
    /// Sessions whose lease ended while it ran: if gittem stops it, they get it back on return.
    #[serde(default)]
    ended: BTreeMap<String, u64>,
    #[serde(default)]
    stopped_for: BTreeMap<String, u64>,
    /// Since when it has run with no lease (`manage: always` on what a person started).
    #[serde(default)]
    idle_since: Option<u64>,
    /// When gittem started it and stopped it, over the last two days.
    #[serde(default)]
    runs: Vec<(u64, Option<u64>)>,
    #[serde(default)]
    log: VecDeque<LogEntry>,
    #[serde(skip)]
    starting: Option<u64>,
    #[serde(skip)]
    checked: Option<(u64, bool)>,
    /// What keeps it running: things in it agents' commands didn't start.
    #[serde(skip)]
    kept: Vec<String>,
    /// What else kept it running at the last idle pass, as the log says it.
    #[serde(skip)]
    held: Option<&'static str>,
    #[serde(skip)]
    stopping: bool,
}

impl Live {
    fn note(&mut self, what: String) {
        self.log.push_back(LogEntry { at: now_ms(), what });
        while self.log.len() > LOG_KEEP {
            self.log.pop_front();
        }
    }
}

/// What asking for a resource found and did.
#[derive(Debug, Clone, Default, Serialize)]
pub struct NeedResult {
    pub name: String,
    pub title: String,
    /// This machine has the resource.
    pub known: bool,
    pub ready: bool,
    /// gittem started it for this request.
    pub started: bool,
    /// gittem is starting it, and it isn't ready yet.
    pub starting: bool,
    pub waited_ms: u64,
    /// What to tell the agent; empty when there's nothing to say.
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LeaseView {
    pub owner: String,
    pub agent: Option<String>,
    pub project: Option<String>,
    pub cwd: Option<String>,
    pub since: u64,
    pub last: u64,
    pub ends_at: u64,
}

/// One resource, for the GUI, the CLI and the MCP tool.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub name: String,
    pub title: String,
    /// None: not checked.
    pub running: Option<bool>,
    pub starting_since: Option<u64>,
    pub started_by_gittem: Option<u64>,
    pub manage: Manage,
    pub idle_minutes: f64,
    pub can_start: bool,
    pub commands: Vec<String>,
    pub leases: Vec<LeaseView>,
    /// What keeps it running although no session uses it.
    pub kept: Vec<String>,
    /// How long gittem had it running over the last 24 hours, ms.
    pub ran_ms_24h: u64,
    pub log: Vec<LogEntry>,
}

struct Defs {
    loaded: Option<Instant>,
    list: Vec<Def>,
    error: Option<String>,
}

pub struct Manager {
    dir: PathBuf,
    /// Definitions given, not read from the machine (tests).
    fixed: bool,
    defs: RwLock<Defs>,
    state: Mutex<BTreeMap<String, Live>>,
}

/// `PATH` for the resources' commands: the hub's own, and where the engines' CLIs install, in
/// case the hub runs as a service with a short one.
pub(crate) fn path_env() -> String {
    let mut p = std::env::var("PATH").unwrap_or_default();
    let home = std::env::var("HOME").unwrap_or_default();
    for d in [
        "/opt/homebrew/bin".to_string(),
        "/usr/local/bin".into(),
        format!("{home}/.orbstack/bin"),
        format!("{home}/.rd/bin"),
        format!("{home}/.docker/bin"),
    ] {
        if !p.split(':').any(|x| x == d) {
            if !p.is_empty() {
                p.push(':');
            }
            p.push_str(&d);
        }
    }
    p
}

fn shell(cmd: &str) -> Command {
    let mut c = Command::new("sh");
    c.arg("-c").arg(cmd).env("PATH", path_env()).stdin(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    c
}

/// Run a shell command: whether it succeeded, and what it printed. None when it didn't finish
/// within `limit`; it's killed, with everything it started.
/// Whether one of a resource's `commands` (`docker`) is building, pulling or pushing an image.
fn building(commands: &[String]) -> bool {
    use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
    let Ok(mut sys) = System::new() else { return false };
    let read = ProcessRefreshKind::nothing().with_cmd(UpdateKind::Always).without_tasks();
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, read);
    sys.processes().values().any(|p| {
        let words: Vec<_> = p.cmd().iter().map(|w| w.to_string_lossy()).collect();
        // `docker …`, or a script its interpreter runs (`python3 …/docker-compose …`).
        let at = words.iter().take(2).position(|w| commands.iter().any(|c| w.rsplit('/').next() == Some(c)));
        at.is_some_and(|i| {
            words[i + 1..]
                .iter()
                .any(|w| matches!(w.as_ref(), "build" | "buildx" | "bake" | "pull" | "push" | "--build"))
        })
    })
}

fn sh(cmd: &str, limit: Duration) -> Option<(bool, String)> {
    let mut child = shell(cmd).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return Some((st.success(), reader.join().unwrap_or_default())),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                #[cfg(unix)]
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn mins(ms: u64) -> String {
    let m = ms as f64 / 60_000.0;
    if m >= 1.0 && m.fract() == 0.0 { format!("{m:.0} min") } else { crate::text::secs(ms as f64 / 1000.0) }
}

impl Manager {
    /// The machine's resources, with their state from gittem's data dir `dir`.
    pub fn open(dir: PathBuf) -> Manager {
        let state = std::fs::read_to_string(dir.join(STATE_FILE))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Manager {
            dir,
            fixed: false,
            defs: RwLock::new(Defs { loaded: None, list: vec![], error: None }),
            state: Mutex::new(state),
        }
    }

    /// These resources only, with no state from before.
    #[cfg(test)]
    pub fn with_defs(dir: PathBuf, defs: Vec<Def>) -> Manager {
        Manager {
            dir,
            fixed: true,
            defs: RwLock::new(Defs { loaded: Some(Instant::now()), list: defs, error: None }),
            state: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn defs(&self) -> Vec<Def> {
        {
            let d = self.defs.read().unwrap();
            if self.fixed || d.loaded.is_some_and(|t| t.elapsed() < DEFS_TTL) {
                return d.list.clone();
            }
        }
        let (cfg, error) = match super::load_config(&self.dir) {
            Ok(c) => (c, None),
            Err(e) => (super::Config::default(), Some(e)),
        };
        let list = super::defs(&cfg);
        *self.defs.write().unwrap() = Defs { loaded: Some(Instant::now()), list: list.clone(), error };
        list
    }

    /// The resources file's error, if it has one; its resources are left out until it's fixed.
    pub fn config_error(&self) -> Option<String> {
        self.defs.read().unwrap().error.clone()
    }

    fn def(&self, name: &str) -> Option<Def> {
        self.defs().into_iter().find(|d| d.name == name)
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Live>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn save(&self, st: &BTreeMap<String, Live>) {
        if self.fixed {
            return;
        }
        let Ok(text) = serde_json::to_string_pretty(st) else { return };
        let tmp = self.dir.join(format!("{STATE_FILE}.tmp"));
        if std::fs::create_dir_all(&self.dir).is_ok() && std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, self.dir.join(STATE_FILE));
        }
    }

    fn log_file(&self, name: &str) -> PathBuf {
        self.dir.join("logs").join(format!("resource-{name}.log"))
    }

    /// Whether it's ready now, and remember the answer.
    fn check(&self, d: &Def) -> bool {
        let ok = !d.ready.is_empty() && sh(&d.ready, Duration::from_secs(10)).is_some_and(|(ok, _)| ok);
        self.lock().entry(d.name.clone()).or_default().checked = Some((now_ms(), ok));
        ok
    }

    /// What runs in it: ids, with when each was created. None when the listing failed or took too
    /// long: something may run in it.
    fn items(&self, d: &Def) -> Option<Vec<(String, Option<u64>)>> {
        let Some(list) = &d.list else { return Some(vec![]) };
        let (true, out) = sh(list, Duration::from_secs(10))? else { return None };
        let items = out.lines().filter_map(|l| {
            let l = l.trim();
            let (id, rest) = l.split_once(char::is_whitespace).unwrap_or((l, ""));
            (!id.is_empty()).then(|| (id.to_string(), super::created_ms(rest)))
        });
        Some(items.collect())
    }

    /// Why it can't be stopped although no session uses it, beyond the things listed in it.
    fn holds(&self, d: &Def, listed: bool) -> Option<&'static str> {
        if !listed {
            return Some("kept running: couldn't list what runs in it");
        }
        // An image build or a pull isn't a container yet.
        building(&d.commands).then_some("kept running: an image is being built or moved with it")
    }

    /// A start gittem began has finished: it's gittem's now, and what came back with it isn't the
    /// agents'. True when this call saw the start finish.
    fn mark_ready(&self, d: &Def) -> bool {
        let began = self.lock().get_mut(&d.name).and_then(|l| l.starting.take());
        let Some(began) = began else { return false };
        let items = self.items(d).unwrap_or_default();
        let now = now_ms();
        let mut st = self.lock();
        let l = st.entry(d.name.clone()).or_default();
        l.started_by_gittem = Some(began);
        l.idle_since = None;
        l.theirs = items.into_iter().map(|(id, _)| id).filter(|id| !l.agents.contains(id)).collect();
        l.runs.retain(|(_, end)| end.is_none_or(|e| now.saturating_sub(e) < 48 * 3600 * 1000));
        l.runs.push((began, None));
        l.note(format!("ready after {}", crate::text::secs(now.saturating_sub(began) as f64 / 1000.0)));
        self.save(&st);
        true
    }

    /// Begin starting it, unless a start is under way.
    fn begin(&self, d: &Def, who: &Who) -> Result<(), String> {
        let now = now_ms();
        {
            let mut st = self.lock();
            let l = st.entry(d.name.clone()).or_default();
            if l.starting.is_some_and(|s| now.saturating_sub(s) < d.start_timeout_ms) {
                return Ok(());
            }
            l.starting = Some(now);
            l.note(format!("starting it for {}", who.describe()));
        }
        let log = self.log_file(&d.name);
        let spawned = (|| {
            std::fs::create_dir_all(log.parent().unwrap_or(Path::new(".")))?;
            let f = std::fs::OpenOptions::new().create(true).append(true).open(&log)?;
            let mut child = shell(&d.start).stdout(f.try_clone()?).stderr(f).spawn()?;
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            Ok::<(), std::io::Error>(())
        })();
        if let Err(e) = spawned {
            let mut st = self.lock();
            let l = st.entry(d.name.clone()).or_default();
            l.starting = None;
            l.note(format!("couldn't run `{}`: {e}", d.start));
            return Err(format!("couldn't start {}: {e}", d.title));
        }
        Ok(())
    }

    /// Make sure a resource runs, for `who`: hold a lease on it, start it if it's down and gittem
    /// may, and wait up to `wait` for it to be ready. `start: false` only holds the lease.
    pub fn need(&self, name: &str, who: &Who, wait: Duration, start: bool) -> NeedResult {
        let Some(d) = self.def(name) else {
            return NeedResult { name: name.into(), title: name.into(), ..Default::default() };
        };
        let t0 = Instant::now();
        let mut r = NeedResult { name: d.name.clone(), title: d.title.clone(), known: true, ..Default::default() };
        let fresh = {
            let now = now_ms();
            let mut st = self.lock();
            let l = st.entry(d.name.clone()).or_default();
            let lease = l.leases.entry(who.owner.clone()).or_insert_with(|| Lease { since: now, ..Default::default() });
            lease.last = now;
            lease.asked = now;
            for (field, v) in
                [(&mut lease.agent, &who.agent), (&mut lease.project, &who.project), (&mut lease.cwd, &who.cwd)]
            {
                if v.is_some() {
                    field.clone_from(v);
                }
            }
            l.ended.remove(&who.owner);
            l.stopped_for.remove(&who.owner);
            l.idle_since = None;
            l.starting.is_none() && l.checked.is_some_and(|(at, ok)| ok && now.saturating_sub(at) < FRESH_MS)
        };
        if fresh || self.check(&d) {
            // Running when asked: if a start just finished, it was for a command that waited, not this one.
            self.mark_ready(&d);
            r.ready = true;
            return finish(r, &d, t0);
        }
        if d.manage == Manage::Never || d.start.is_empty() || !start {
            r.text = if !start {
                String::new()
            } else if d.start.is_empty() {
                format!("{} isn't running, and gittem can't start it here: it's started outside gittem.", d.title)
            } else {
                format!("{} isn't running, and gittem is set not to start it (`manage = \"never\"`).", d.title)
            };
            return finish(r, &d, t0);
        }
        if let Err(e) = self.begin(&d, who) {
            r.text = e;
            return finish(r, &d, t0);
        }
        r.started = true;
        let deadline = t0 + wait;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(300)));
            if self.check(&d) {
                self.mark_ready(&d);
                r.ready = true;
                return finish(r, &d, t0);
            }
        }
        r.starting = true;
        finish(r, &d, t0)
    }

    /// A session did something: its leases go on. With `resume`, what gittem stopped while the
    /// session was idle is started again; the result says what to tell it, and what to start.
    pub fn touch(&self, session: &str, resume: bool) -> (Vec<String>, Vec<String>) {
        if !is_session(session) {
            return (vec![], vec![]);
        }
        let now = now_ms();
        let mut again = Vec::new();
        {
            let mut st = self.lock();
            let mut changed = false;
            for (name, l) in st.iter_mut() {
                if let Some(lease) = l.leases.get_mut(session) {
                    lease.last = now;
                }
                if resume && let Some(at) = l.stopped_for.remove(session) {
                    changed = true;
                    if now.saturating_sub(at) < RESUME_WITHIN_MS {
                        again.push(name.clone());
                    }
                }
            }
            if changed {
                self.save(&st);
            }
        }
        let notes = again
            .iter()
            .map(|name| {
                let title = self.def(name).map_or_else(|| name.clone(), |d| d.title);
                let how = if name == "docker" { " (`docker compose up -d`)" } else { "" };
                format!(
                    "{title} was stopped while this session was idle, since no session had used it for a while; \
                     gittem is starting it again. What ran in it comes back only if its restart policy says so: \
                     start yours again if it doesn't{how}."
                )
            })
            .collect();
        (notes, again)
    }

    /// A session's command that needed the resource has finished: what started in it since the
    /// command began is the agents'.
    pub fn ran(&self, name: &str, session: &str) {
        let Some(d) = self.def(name) else { return };
        let asked = self.lock().get(name).and_then(|l| l.leases.get(session)).map(|x| x.asked);
        let Some(asked) = asked else { return };
        let since = asked.saturating_sub(2_000);
        let items = self.items(&d).unwrap_or_default();
        let mut st = self.lock();
        let l = st.entry(d.name.clone()).or_default();
        let before = l.agents.len();
        for (id, created) in items {
            if !l.theirs.contains(&id) && created.is_some_and(|c| c >= since) {
                l.agents.insert(id);
            }
        }
        if l.agents.len() != before {
            self.save(&st);
        }
    }

    /// The hub's regular pass: end idle leases, follow starts, and stop what no session uses.
    /// True when something changed.
    pub fn tick(&self) -> bool {
        let mut changed = false;
        for d in self.defs() {
            let now = now_ms();
            let (starting, started, leased) = {
                let mut st = self.lock();
                let l = st.entry(d.name.clone()).or_default();
                let ended: Vec<String> = l
                    .leases
                    .iter()
                    .filter(|(_, x)| now.saturating_sub(x.last) >= d.idle_ms)
                    .map(|(o, _)| o.clone())
                    .collect();
                for o in ended {
                    l.leases.remove(&o);
                    if is_session(&o) && (l.started_by_gittem.is_some() || l.starting.is_some()) {
                        l.ended.insert(o, now);
                    }
                    changed = true;
                }
                (l.starting, l.started_by_gittem, !l.leases.is_empty())
            };
            if d.manage == Manage::Never {
                continue;
            }
            if let Some(s) = starting {
                if self.check(&d) {
                    changed |= self.mark_ready(&d);
                } else if now.saturating_sub(s) > d.start_timeout_ms {
                    let mut st = self.lock();
                    let l = st.entry(d.name.clone()).or_default();
                    l.starting = None;
                    let log = self.log_file(&d.name);
                    l.note(format!("didn't become ready within {}: see {}", mins(d.start_timeout_ms), log.display()));
                    changed = true;
                }
                continue;
            }
            if leased || (started.is_none() && d.manage != Manage::Always) {
                continue;
            }
            if !self.check(&d) {
                if started.is_some() {
                    let mut st = self.lock();
                    let l = st.entry(d.name.clone()).or_default();
                    l.started_by_gittem = None;
                    l.ended.clear();
                    close_run(l, now);
                    l.note("stopped outside gittem".into());
                    changed = true;
                }
                continue;
            }
            if started.is_none() {
                // A person's, with `manage: always`: idle time counts from when it was first seen unused.
                let since = *self.lock().entry(d.name.clone()).or_default().idle_since.get_or_insert(now);
                if now.saturating_sub(since) < d.idle_ms {
                    continue;
                }
            }
            if d.manage == Manage::Auto && d.list.is_some() {
                let items = self.items(&d);
                let held = self.holds(&d, items.is_some());
                let mut st = self.lock();
                let l = st.entry(d.name.clone()).or_default();
                if l.held != held {
                    l.held = held;
                    if let Some(why) = held {
                        l.note(why.into());
                        changed = true;
                    }
                }
                if held.is_some() {
                    continue;
                }
                let items = items.unwrap_or_default();
                let others: Vec<String> =
                    items.into_iter().map(|(id, _)| id).filter(|id| !l.agents.contains(id)).collect();
                if !others.is_empty() {
                    if l.kept != others {
                        let n = others.len();
                        l.note(format!(
                            "kept running: {n} {} in it that agents' commands didn't start",
                            if n == 1 { "thing runs" } else { "things run" }
                        ));
                        l.kept = others;
                        changed = true;
                    }
                    continue;
                }
                l.kept.clear();
            }
            let why = format!("no session has used it for {}", mins(d.idle_ms));
            changed |= self.stop(&d, &why);
        }
        if changed {
            let st = self.lock();
            self.save(&st);
        }
        changed
    }

    fn stop(&self, d: &Def, why: &str) -> bool {
        {
            let mut st = self.lock();
            let l = st.entry(d.name.clone()).or_default();
            if l.stopping || d.stop.is_empty() {
                return false;
            }
            l.stopping = true;
        }
        let done = sh(&d.stop, Duration::from_secs(120));
        let still = self.check(d);
        let now = now_ms();
        let mut st = self.lock();
        let l = st.entry(d.name.clone()).or_default();
        l.stopping = false;
        if still {
            let how = if done.is_none() { "it took too long" } else { "it still runs" };
            l.note(format!("tried to stop it ({why}), but {how}"));
            return true;
        }
        l.started_by_gittem = None;
        l.idle_since = None;
        l.kept.clear();
        l.leases.clear();
        close_run(l, now);
        for (s, _) in std::mem::take(&mut l.ended) {
            l.stopped_for.insert(s, now);
        }
        l.stopped_for.retain(|_, at| now.saturating_sub(*at) < RESUME_WITHIN_MS);
        l.note(format!("stopped: {why}"));
        self.save(&st);
        true
    }

    /// Start it now, for a person: gittem stops it again when no session uses it.
    pub fn start_now(&self, name: &str, who: &Who) -> NeedResult {
        self.need(name, who, Duration::ZERO, true)
    }

    /// Stop it now, for a person, whoever started it. Sessions that need it again start it again.
    pub fn stop_now(&self, name: &str, who: &Who) -> Result<String, String> {
        let d = self.def(name).ok_or_else(|| format!("no resource `{name}` on this machine"))?;
        if d.stop.is_empty() {
            return Err(format!("gittem can't stop {}: it's started outside gittem", d.title));
        }
        let why = format!("stopped by {}", who.describe());
        {
            let mut st = self.lock();
            let l = st.entry(d.name.clone()).or_default();
            l.ended.clear();
        }
        if self.stop(&d, &why) && !self.check(&d) {
            Ok(format!("Stopped {}.", d.title))
        } else {
            Err(format!("{} still runs: see the log on the Resources page", d.title))
        }
    }

    /// Every resource, checking whether each runs when `check` is set.
    pub fn view(&self, check: bool) -> Vec<View> {
        let defs = self.defs();
        if check {
            std::thread::scope(|s| {
                for d in &defs {
                    s.spawn(|| {
                        if self.check(d) {
                            self.mark_ready(d);
                        }
                    });
                }
            });
        }
        let now = now_ms();
        let st = self.lock();
        defs.iter()
            .map(|d| {
                let l = st.get(&d.name).cloned().unwrap_or_default();
                let day = now.saturating_sub(24 * 3600 * 1000);
                let ran = l.runs.iter().map(|(a, b)| b.unwrap_or(now).saturating_sub((*a).max(day))).sum();
                View {
                    name: d.name.clone(),
                    title: d.title.clone(),
                    running: l.checked.map(|(_, ok)| ok),
                    starting_since: l.starting,
                    started_by_gittem: l.started_by_gittem,
                    manage: d.manage,
                    idle_minutes: d.idle_ms as f64 / 60_000.0,
                    can_start: !d.start.is_empty() && d.manage != Manage::Never,
                    commands: d.commands.clone(),
                    leases: l
                        .leases
                        .iter()
                        .map(|(o, x)| LeaseView {
                            owner: o.clone(),
                            agent: x.agent.clone(),
                            project: x.project.clone(),
                            cwd: x.cwd.clone(),
                            since: x.since,
                            last: x.last,
                            ends_at: x.last + d.idle_ms,
                        })
                        .collect(),
                    kept: l.kept.clone(),
                    ran_ms_24h: ran,
                    log: l.log.iter().rev().cloned().collect(),
                }
            })
            .collect()
    }
}

fn close_run(l: &mut Live, now: u64) {
    if let Some(r) = l.runs.iter_mut().rev().find(|(_, end)| end.is_none()) {
        r.1 = Some(now);
    }
}

fn finish(mut r: NeedResult, d: &Def, t0: Instant) -> NeedResult {
    r.waited_ms = t0.elapsed().as_millis() as u64;
    if r.text.is_empty() {
        let secs = crate::text::secs(r.waited_ms as f64 / 1000.0);
        r.text = match (r.ready, r.started, r.starting) {
            (true, true, _) => format!(
                "{} wasn't running, so gittem started it ({secs}). gittem stops it again when no session has used \
                 it for {}.",
                d.title,
                mins(d.idle_ms)
            ),
            (false, _, true) => format!(
                "{} wasn't running, so gittem is starting it, and it isn't ready yet. Run `gm resources need {}`, \
                 which waits until it is, then run the command again.",
                d.title, d.name
            ),
            _ => String::new(),
        };
    }
    r
}
