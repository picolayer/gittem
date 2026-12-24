//! Local services: the long-running processes a checkout needs while you work (an API, a web
//! app, a worker), declared in `gittem.toml`. The hub starts and stops them, keeps
//! their recent output, and runs each with its secrets stage through `gm run`, so neither a
//! person nor an agent has to hold the values. Started from `gm services`, MCP or the GUI.
//!
//! Each runs in its own process group (stopping it stops everything it started) and is keyed
//! by checkout, so two worktrees can each run their own copy.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::sysdetect::now_ms;

mod failed;

/// How messages name where services are declared.
pub const FILE: &str = "`services` in gittem.toml";
const KEEP_LINES: usize = 3000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceDef {
    /// Shell command that runs in the foreground until stopped.
    pub run: String,
    /// Folder to run in, relative to the checkout (default: its root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Secrets stage to run with (`gm run --stage`); none: no secrets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    /// Port it listens on: it is ready once the port accepts connections.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Plain (non-secret) environment.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Services to start first (and wait for, when they have a port).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// When it ends on its own: `on-failure` (the default) starts it again after a crash, `always`
    /// after any exit, `no` never. Backs off from 1 s to 30 s and gives up after 5 crashes in 2
    /// minutes. A person's services also start again when the hub does, unless `no`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<Restart>,
    /// Turns a line of its output into the lines to keep, for an agent's event stream.
    #[serde(skip)]
    pub read: Option<fn(&str) -> Vec<String>>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Restart {
    #[default]
    OnFailure,
    Always,
    No,
}

/// Crashes within this window count toward giving up.
const CRASH_WINDOW_MS: u64 = 120_000;
const MAX_CRASHES: usize = 5;
/// Set when the hub stops: services ending then aren't restarted, and stay on the list to start
/// again with the hub.
static SHUTTING_DOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Where the services a person had running are kept, to start them again with the hub, and those
/// that failed, to show them as failed.
fn running_file() -> PathBuf {
    crate::sysdetect::gittem_dir().join("services-running.json")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    services: BTreeMap<String, ServiceDef>,
}

/// The checkout's services; empty when it has no services file.
pub fn load(root: &Path) -> Result<BTreeMap<String, ServiceDef>, String> {
    match crate::config::section(root, None, crate::config::Section::Services)? {
        Some(t) => crate::config::yaml::<File>(&t)
            .map(|f| f.services)
            .map(|d| {
                if d.values().any(|d| d.port.is_some()) {
                    shift(d, crate::worktree::port_offset_cached(root))
                } else {
                    d
                }
            })
            .map_err(|e| format!("{FILE}: {e}")),
        None => Ok(BTreeMap::new()),
    }
}

/// Ports for one worktree: each service's port moves up by the worktree's offset (0 in the main
/// checkout), so the same services run side by side in several worktrees. `{port}` (the service's
/// own) and `{port:<name>}` (another's) in `run` and `env` become the shifted numbers, and every
/// service gets GITTEM_PORT_<NAME> for each one with a port.
fn shift(mut defs: BTreeMap<String, ServiceDef>, offset: u16) -> BTreeMap<String, ServiceDef> {
    let ports: BTreeMap<String, u16> =
        defs.iter().filter_map(|(n, d)| Some((n.clone(), d.port?.saturating_add(offset)))).collect();
    let fill = |text: &str, own: Option<u16>| {
        let mut t = text.to_string();
        if let Some(p) = own {
            t = t.replace("{port}", &p.to_string());
        }
        for (n, p) in &ports {
            t = t.replace(&format!("{{port:{n}}}"), &p.to_string());
        }
        t
    };
    for (n, d) in defs.iter_mut() {
        d.port = ports.get(n).copied();
        d.run = fill(&d.run, d.port);
        for v in d.env.values_mut() {
            *v = fill(v, d.port);
        }
        d.env.insert("GITTEM_PORT_OFFSET".into(), offset.to_string());
        for (o, p) in &ports {
            d.env.insert(format!("GITTEM_PORT_{}", o.to_uppercase().replace(['-', '.', ' '], "_")), p.to_string());
        }
    }
    defs
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub name: String,
    pub checkout: String,
    /// stopped | starting | running | ready | stopping | exited | failed
    pub state: String,
    pub pid: Option<u32>,
    pub started_at: Option<u64>,
    pub ready_at: Option<u64>,
    pub ended_at: Option<u64>,
    pub exit_code: Option<i32>,
    /// Who started it: an agent's name, or None for a person.
    pub agent: Option<String>,
    pub stage: Option<String>,
    pub port: Option<u16>,
    pub log_lines: u64,
    /// Times it was started again after ending on its own, in the current run of crashes.
    #[serde(skip_serializing_if = "is_zero")]
    pub restarts: u32,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize)]
pub struct Line {
    pub seq: u64,
    pub at: u64,
    pub stream: &'static str,
    pub text: String,
}

struct Entry {
    status: Status,
    logs: VecDeque<Line>,
    stop: Option<oneshot::Sender<()>>,
    /// When it ended on its own lately (ms), for the back-off and giving up.
    crashes: Vec<u64>,
}

type Key = (String, String);

#[derive(Default)]
pub struct Procs {
    inner: Arc<Mutex<HashMap<Key, Entry>>>,
}

fn key(checkout: &Path, name: &str) -> Key {
    (checkout.display().to_string(), name.to_string())
}

fn push(map: &Mutex<HashMap<Key, Entry>>, k: &Key, stream: &'static str, text: String) {
    let mut g = map.lock().unwrap();
    if let Some(e) = g.get_mut(k) {
        e.status.log_lines += 1;
        let seq = e.status.log_lines;
        e.logs.push_back(Line { seq, at: now_ms(), stream, text });
        while e.logs.len() > KEEP_LINES {
            e.logs.pop_front();
        }
    }
}

fn stopped(checkout: &Path, name: &str, def: &ServiceDef) -> Status {
    Status {
        name: name.into(),
        checkout: checkout.display().to_string(),
        state: "stopped".into(),
        pid: None,
        started_at: None,
        ready_at: None,
        ended_at: None,
        exit_code: None,
        agent: None,
        stage: def.stage.clone(),
        port: def.port,
        log_lines: 0,
        restarts: 0,
    }
}

fn live(state: &str) -> bool {
    matches!(state, "starting" | "running" | "ready" | "stopping")
}

impl Procs {
    pub fn status(&self, checkout: &Path, name: &str, def: &ServiceDef) -> Status {
        self.inner
            .lock()
            .unwrap()
            .get(&key(checkout, name))
            .map(|e| e.status.clone())
            .unwrap_or_else(|| stopped(checkout, name, def))
    }

    /// Every service the hub has started, in any checkout.
    pub fn all(&self) -> Vec<Status> {
        let mut v: Vec<Status> = self.inner.lock().unwrap().values().map(|e| e.status.clone()).collect();
        v.sort_by(|a, b| (&a.checkout, &a.name).cmp(&(&b.checkout, &b.name)));
        v
    }

    pub fn logs(&self, checkout: &Path, name: &str, since: u64, last: usize) -> (Vec<Line>, u64) {
        let g = self.inner.lock().unwrap();
        let Some(e) = g.get(&key(checkout, name)) else { return (Vec::new(), 0) };
        let lines: Vec<Line> = e.logs.iter().filter(|l| l.seq > since).cloned().collect();
        let skip = lines.len().saturating_sub(last);
        (lines[skip..].to_vec(), e.status.log_lines)
    }

    pub fn is_live(&self, checkout: &Path, name: &str) -> bool {
        self.inner.lock().unwrap().get(&key(checkout, name)).is_some_and(|e| live(&e.status.state))
    }

    /// Its output after line `since`, waiting up to `wait` for some.
    pub async fn follow(
        &self,
        checkout: &Path,
        name: &str,
        since: u64,
        last: usize,
        wait: Duration,
    ) -> (Vec<Line>, u64) {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let (lines, seq) = self.logs(checkout, name, since, last);
            if !lines.is_empty() || tokio::time::Instant::now() >= deadline {
                return (lines, seq);
            }
            if since > seq {
                // A number of the hub before this one: nothing to wait for. Not at once, for a
                // reader that asks again with the same.
                tokio::time::sleep(wait.min(Duration::from_secs(1))).await;
                return self.logs(checkout, name, since, last);
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    /// Start `name` and what it depends on (dependencies with a port are waited for, up to a
    /// minute). Already running: nothing to do.
    pub async fn start(
        &self,
        hub: &super::state::SharedHub,
        checkout: &Path,
        name: &str,
        agent: Option<String>,
    ) -> Result<Status, String> {
        let defs = load(checkout)?;
        let mut order = Vec::new();
        visit(&defs, name, &mut order, &mut Vec::new())?;
        for dep in &order[..order.len() - 1] {
            let st = self.start_one(hub, checkout, dep, &defs[dep], agent.clone())?;
            if defs[dep].port.is_some() && st.state != "ready" {
                self.wait_ready(checkout, dep, Duration::from_secs(60)).await;
            }
        }
        self.start_one(hub, checkout, name, &defs[name], agent)
    }

    async fn wait_ready(&self, checkout: &Path, name: &str, max: Duration) {
        let k = key(checkout, name);
        let deadline = tokio::time::Instant::now() + max;
        while tokio::time::Instant::now() < deadline {
            match self.inner.lock().unwrap().get(&k).map(|e| e.status.state.clone()) {
                Some(s) if s == "starting" || s == "running" => {}
                _ => return,
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    pub(super) fn start_one(
        &self,
        hub: &super::state::SharedHub,
        checkout: &Path,
        name: &str,
        def: &ServiceDef,
        agent: Option<String>,
    ) -> Result<Status, String> {
        let k = key(checkout, name);
        // Before the lock: it may start the cache's server. With a stage, `gm run` decides.
        let cache = if def.stage.is_none() { crate::build_cache::env(checkout) } else { BTreeMap::new() };
        let mut g = self.inner.lock().unwrap();
        if let Some(e) = g.get(&k).filter(|e| live(&e.status.state)) {
            return Ok(e.status.clone());
        }
        let cwd = match &def.cwd {
            Some(c) => checkout.join(c),
            None => checkout.to_path_buf(),
        };
        if !cwd.is_dir() {
            return Err(format!("{name}: folder {} doesn't exist", cwd.display()));
        }
        // With a stage, gm run starts it with the secrets (agent rules apply to an agent's
        // services) and always redacts: these logs are readable over MCP.
        let mut cmd = match &def.stage {
            Some(st) => {
                let gm = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("gm"));
                let mut c = Command::new(gm);
                c.args(["run", "--redact", "--stage", st, "--", "sh", "-c", &def.run]);
                c
            }
            None => {
                let mut c = Command::new("sh");
                c.arg("-c").arg(&def.run);
                c
            }
        };
        cmd.envs(cache);
        cmd.current_dir(&cwd)
            .envs(&def.env)
            .env("PATH", crate::toolchain::path_env())
            .env("GITTEM_SERVICE", name)
            .env(crate::secrets::KEPT_OUTPUT, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if let Some(p) = def.port {
            cmd.env("PORT", p.to_string());
        }
        // A person's service must not inherit the hub's own agent markers (a hub started from
        // an agent's terminal); an agent's is marked as that agent's.
        for v in
            ["GITTEM_AGENT", "CLAUDECODE", "CODEX_SANDBOX", "CURSOR_AGENT", "GEMINI_CLI", "OPENCODE", "AIDER_MODEL"]
        {
            cmd.env_remove(v);
        }
        if let Some(a) = &agent {
            cmd.env("GITTEM_AGENT", a);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd.spawn().map_err(|e| format!("{name}: {e}"))?;
        let pid = child.id();
        let marker = match (&agent, pid) {
            (Some(a), Some(p)) => crate::secrets::mark_agent_process(p, a),
            _ => None,
        };
        let (stop_tx, stop_rx) = oneshot::channel();
        let mut status = stopped(checkout, name, def);
        status.state = "starting".into();
        status.pid = pid;
        status.started_at = Some(now_ms());
        status.agent = agent.clone();
        if def.port.is_none() {
            status.state = "running".into();
        }
        let prev = g.remove(&k);
        status.log_lines = prev.as_ref().map(|e| e.status.log_lines).unwrap_or(0);
        // A restart after a crash carries the count on; any other start begins afresh.
        let (logs, crashes) = match prev {
            Some(e) if e.status.state == "restarting" => {
                status.restarts = e.status.restarts + 1;
                (e.logs, e.crashes)
            }
            Some(e) => (e.logs, Vec::new()),
            None => (VecDeque::new(), Vec::new()),
        };
        g.insert(k.clone(), Entry { status: status.clone(), logs, stop: Some(stop_tx), crashes });
        drop(g);
        self.save();

        let map = self.inner.clone();
        let by = agent.as_deref().map(|a| format!(" for {a}")).unwrap_or_default();
        push(
            &map,
            &k,
            "system",
            format!(
                "started{by}: {}{}",
                def.run,
                def.stage.as_deref().map(|s| format!(" (with {s} secrets)")).unwrap_or_default()
            ),
        );
        if let Some(p) = def.port
            && std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], p).into(), Duration::from_millis(150)).is_ok()
        {
            push(
                &map,
                &k,
                "system",
                format!("port {p} is already in use (another checkout's {name}?): this one may fail to bind"),
            );
        }
        for (stream, r) in [
            ("stdout", child.stdout.take().map(|s| Box::new(s) as Box<dyn tokio::io::AsyncRead + Unpin + Send>)),
            ("stderr", child.stderr.take().map(|s| Box::new(s) as _)),
        ] {
            let (map, k) = (map.clone(), k.clone());
            let read = def.read.filter(|_| stream == "stdout");
            if let Some(r) = r {
                tokio::spawn(async move {
                    let mut lines = BufReader::new(r).lines();
                    while let Ok(Some(l)) = lines.next_line().await {
                        match read {
                            Some(f) => f(&l).into_iter().for_each(|l| push(&map, &k, stream, l)),
                            None => push(&map, &k, stream, l),
                        }
                    }
                });
            }
        }
        if let Some(port) = def.port {
            let (map, k, hub) = (map.clone(), k.clone(), hub.clone());
            tokio::spawn(async move {
                for _ in 0..600 {
                    let up = tokio::time::timeout(
                        Duration::from_millis(300),
                        tokio::net::TcpStream::connect(("127.0.0.1", port)),
                    )
                    .await
                    .is_ok_and(|r| r.is_ok());
                    let st = {
                        let mut g = map.lock().unwrap();
                        let Some(e) = g.get_mut(&k) else { return };
                        if e.status.state != "starting" {
                            return;
                        }
                        if !up {
                            None
                        } else {
                            e.status.state = "ready".into();
                            e.status.ready_at = Some(now_ms());
                            Some(e.status.clone())
                        }
                    };
                    if let Some(st) = st {
                        push(&map, &k, "system", format!("ready on http://localhost:{port}"));
                        hub.emit("local_service", &st);
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            });
        }
        {
            let (map, k, hub) = (map, k, hub.clone());
            let (checkout, name, policy) = (checkout.to_path_buf(), name.to_string(), def.restart.unwrap_or_default());
            tokio::spawn(async move {
                let stopping = tokio::select! {
                    _ = child.wait() => false,
                    _ = stop_rx => true,
                };
                if stopping && let Some(e) = map.lock().unwrap().get_mut(&k) {
                    e.status.state = "stopping".into();
                }
                crate::node::stop_group(pid).await;
                let code = child.wait().await.ok().and_then(|s| s.code());
                if let Some(m) = marker {
                    let _ = std::fs::remove_file(m);
                }
                let st = {
                    let mut g = map.lock().unwrap();
                    let Some(e) = g.get_mut(&k) else { return };
                    e.status.state = if stopping {
                        "stopped"
                    } else if code == Some(0) {
                        "exited"
                    } else {
                        "failed"
                    }
                    .into();
                    e.status.exit_code = code;
                    e.status.ended_at = Some(now_ms());
                    e.status.pid = None;
                    e.stop = None;
                    e.status.clone()
                };
                push(
                    &map,
                    &k,
                    "system",
                    if stopping {
                        "stopped".into()
                    } else {
                        format!("exited with code {}", code.map(|c| c.to_string()).unwrap_or_else(|| "?".into()))
                    },
                );
                hub.emit("local_service", &st);
                let procs = Procs { inner: map.clone() };
                if stopping || SHUTTING_DOWN.load(std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                let again = match policy {
                    Restart::No => false,
                    Restart::OnFailure => code != Some(0),
                    Restart::Always => true,
                };
                if !again {
                    procs.save();
                    return;
                }
                // Up for a minute or more: the earlier crashes were something else.
                let now = now_ms();
                let up_ms = now.saturating_sub(st.started_at.unwrap_or(now));
                let n = {
                    let mut g = map.lock().unwrap();
                    let Some(e) = g.get_mut(&k) else { return };
                    if up_ms >= 60_000 {
                        e.crashes.clear();
                        e.status.restarts = 0;
                    }
                    e.crashes.retain(|t| now.saturating_sub(*t) < CRASH_WINDOW_MS);
                    e.crashes.push(now);
                    e.crashes.len()
                };
                if n > MAX_CRASHES {
                    push(
                        &map,
                        &k,
                        "system",
                        format!("ended {n} times in 2 minutes: not starting it again (gm services start {name})"),
                    );
                    procs.save();
                    return;
                }
                let delay = Duration::from_secs((1u64 << (n - 1)).min(30));
                let st = {
                    let mut g = map.lock().unwrap();
                    let Some(e) = g.get_mut(&k) else { return };
                    e.status.state = "restarting".into();
                    e.status.clone()
                };
                push(
                    &map,
                    &k,
                    "system",
                    format!("starting it again in {} s ({n} of {MAX_CRASHES} in 2 minutes)", delay.as_secs()),
                );
                hub.emit("local_service", &st);
                tokio::time::sleep(delay).await;
                // Stopped, or started by hand, meanwhile: leave it.
                if map.lock().unwrap().get(&k).map(|e| e.status.state.as_str()) != Some("restarting") {
                    return;
                }
                let defs = match load(&checkout) {
                    Ok(d) => d,
                    Err(e) => {
                        push(&map, &k, "system", format!("not started again: {e}"));
                        return;
                    }
                };
                let Some(def) = defs.get(&name) else {
                    push(&map, &k, "system", format!("not started again: {name} is no longer in {FILE}"));
                    return;
                };
                if let Err(e) = procs.start_one(&hub, &checkout, &name, def, st.agent.clone()) {
                    push(&map, &k, "system", format!("not started again: {e}"));
                    if let Some(e) = map.lock().unwrap().get_mut(&k) {
                        e.status.state = "failed".into();
                    }
                }
            });
        }
        hub.emit("local_service", &status);
        Ok(status)
    }

    /// Stop it (its whole process group). Not running: nothing to do.
    pub async fn stop(&self, checkout: &Path, name: &str) -> bool {
        let k = key(checkout, name);
        let tx = {
            let mut g = self.inner.lock().unwrap();
            let Some(e) = g.get_mut(&k) else { return false };
            // Waiting to start again after a crash, or given up on: it stays stopped.
            if e.status.state == "restarting" || (e.status.state == "failed" && name != super::agents::NAME) {
                e.status.state = "stopped".into();
                drop(g);
                self.save();
                return true;
            }
            e.stop.take()
        };
        let Some(tx) = tx else { return false };
        let _ = tx.send(());
        for _ in 0..80 {
            match self.inner.lock().unwrap().get(&k).map(|e| e.status.state.clone()) {
                Some(s) if live(&s) => {}
                _ => break,
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.save();
        true
    }

    /// Keep the list of services a person has running (agents' aren't kept), to start them
    /// again with the hub, and of those that failed, with how they ended.
    fn save(&self) {
        if SHUTTING_DOWN.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let list: Vec<serde_json::Value> = self
            .inner
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(k, e)| {
                let state = e.status.state.as_str();
                let runs = live(state) && state != "stopping" || state == "restarting";
                let failed = failed::Failed::of(k, e);
                ((runs && e.status.agent.is_none()) || failed.is_some())
                    .then(|| serde_json::json!({ "checkout": k.0, "name": k.1, "failed": failed }))
            })
            .collect();
        // Only its owner's to read: it has output.
        crate::files::save_private(&running_file(), serde_json::to_vec_pretty(&list).unwrap_or_default());
    }

    /// Start again the services a person had running when the hub last stopped. Their names.
    pub async fn restore(&self, hub: &super::state::SharedHub) -> Vec<String> {
        let list: Vec<serde_json::Value> =
            std::fs::read(running_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let mut started = Vec::new();
        for (checkout, name) in self.restore_failed(list) {
            let (c, n) = (checkout.display(), name.as_str());
            let Ok(defs) = load(&checkout) else { continue };
            if !defs.get(n).is_some_and(|d| d.restart != Some(Restart::No)) {
                continue;
            }
            if self.start(hub, &checkout, n, None).await.is_ok() {
                push(&self.inner, &key(&checkout, n), "system", "started again with the hub".into());
                started.push(format!("{n} ({c})"));
            }
        }
        self.save();
        started
    }

    /// Stop the services of checkouts whose folder is gone (another tool deleted a worktree without
    /// a teardown). Each checkout with what was stopped.
    pub async fn stop_gone(&self) -> Vec<(String, Vec<String>)> {
        let gone: std::collections::BTreeSet<String> = self
            .inner
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, e)| live(&e.status.state) && !Path::new(&k.0).is_dir())
            .map(|(k, _)| k.0.clone())
            .collect();
        let mut out = Vec::new();
        for c in gone {
            let names = self.stop_in(Path::new(&c)).await;
            out.push((c, names));
        }
        out
    }

    /// Stop every service running in `checkout` (before the worktree is removed). Their names.
    pub async fn stop_in(&self, checkout: &Path) -> Vec<String> {
        let c = checkout.display().to_string();
        let names: Vec<String> = self
            .inner
            .lock()
            .unwrap()
            .iter()
            .filter(|(k, e)| k.0 == c && live(&e.status.state))
            .map(|(k, _)| k.1.clone())
            .collect();
        for n in &names {
            self.stop(checkout, n).await;
        }
        names
    }

    /// On hub shutdown: stop every service's process group. The list of what ran is kept.
    pub fn stop_all(&self) {
        SHUTTING_DOWN.store(true, std::sync::atomic::Ordering::SeqCst);
        // Only Unix has the process groups to signal.
        #[cfg(unix)]
        for e in self.inner.lock().unwrap().values() {
            if let Some(g) = e.status.pid.and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 1) {
                // SAFETY: kill(2) on a process group this hub started.
                unsafe { libc::kill(-g, libc::SIGTERM) };
            }
        }
    }
}

/// Dependencies first, then `name`.
fn visit(
    defs: &BTreeMap<String, ServiceDef>,
    name: &str,
    out: &mut Vec<String>,
    path: &mut Vec<String>,
) -> Result<(), String> {
    let def = defs.get(name).ok_or_else(|| {
        if defs.is_empty() {
            "no services here: add one as `[services.<name>]` in gittem.toml".to_string()
        } else {
            format!("no service `{name}` in {FILE} (have: {})", defs.keys().cloned().collect::<Vec<_>>().join(", "))
        }
    })?;
    if path.iter().any(|p| p == name) {
        return Err(format!("{FILE}: depends_on loops through {name}"));
    }
    if out.iter().any(|o| o == name) {
        return Ok(());
    }
    path.push(name.into());
    for d in &def.depends_on {
        visit(defs, d, out, path)?;
    }
    path.pop();
    out.push(name.into());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defs(y: &str) -> BTreeMap<String, ServiceDef> {
        serde_yaml_ng::from_str::<File>(y).unwrap().services
    }

    #[test]
    fn dependency_order_and_loops() {
        let d = defs(
            "services:\n  web: { run: x, depends_on: [api] }\n  api: { run: y, depends_on: [db] }\n  db: { run: z }\n",
        );
        let mut o = Vec::new();
        visit(&d, "web", &mut o, &mut Vec::new()).unwrap();
        assert_eq!(o, ["db", "api", "web"]);
        let d = defs("services:\n  a: { run: x, depends_on: [b] }\n  b: { run: y, depends_on: [a] }\n");
        assert!(visit(&d, "a", &mut Vec::new(), &mut Vec::new()).unwrap_err().contains("loops"));
        assert!(visit(&d, "c", &mut Vec::new(), &mut Vec::new()).unwrap_err().contains("have: a, b"));
    }

    #[test]
    fn ports_shift_per_worktree() {
        let d = shift(
            defs(
                "services:\n  api:\n    run: serve --port {port}\n    port: 8000\n  web:\n    run: vite --port {port}\n    port: 3000\n    env: { API_URL: 'http://localhost:{port:api}' }\n",
            ),
            20,
        );
        assert_eq!(d["api"].port, Some(8020));
        assert_eq!(d["api"].run, "serve --port 8020");
        assert_eq!(d["web"].env["API_URL"], "http://localhost:8020");
        assert_eq!(d["web"].env["GITTEM_PORT_API"], "8020");
        assert_eq!(d["web"].env["GITTEM_PORT_OFFSET"], "20");
    }

    #[test]
    fn a_failed_service_is_still_failed_after_a_restart() {
        let dir = std::env::temp_dir().join(format!("gm-procs-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("gittem.toml"), "[services.till]\nrun = 'exit 3'\n[services.web]\nrun = 'x'\n")
            .unwrap();
        let old = Procs::default();
        let mut status = stopped(&dir, "till", &load(&dir).unwrap()["till"]);
        (status.state, status.exit_code, status.ended_at) = ("failed".into(), Some(3), Some(77));
        let k = key(&dir, "till");
        let entry = Entry { status, logs: VecDeque::new(), stop: None, crashes: vec![] };
        old.inner.lock().unwrap().insert(k.clone(), entry);
        for n in 0..60 {
            push(&old.inner, &k, "stderr", format!("line {n}"));
        }
        let saved = serde_json::json!({
            "checkout": k.0, "name": k.1, "failed": failed::Failed::of(&k, &old.inner.lock().unwrap()[&k]),
        });
        let c = dir.to_str().unwrap();
        let new = Procs::default();
        // A list the last version wrote has only the ones to start.
        let list = vec![saved, serde_json::json!({ "checkout": c, "name": "web" })];
        assert_eq!(new.restore_failed(list), [(dir.clone(), "web".to_string())]);
        let all = new.all();
        assert_eq!(
            (all.len(), all[0].state.as_str(), all[0].exit_code, all[0].ended_at),
            (1, "failed", Some(3), Some(77))
        );
        let (lines, seq) = new.logs(&dir, "till", 0, 1000);
        assert_eq!((lines.len(), lines[49].text.as_str(), lines[49].seq, seq), (50, "line 59", 60, 60));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn output_after_a_number_never_reached_is_not_waited_for() {
        let p = Procs::default();
        let at = std::time::Instant::now();
        let r = p.follow(Path::new("/shop"), "web", 40, 10, Duration::from_secs(25)).await;
        assert_eq!((r.0.len(), r.1), (0, 0));
        assert!(at.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn unknown_keys_are_errors() {
        assert!(serde_yaml_ng::from_str::<File>("services:\n  a: { run: x, stagee: dev }\n").is_err());
    }
}
