//! The extensions that are running: started on first use, one process per extension and version,
//! stopped when they aren't used, when another version takes over, or with gm. One that crashes is
//! started again on the next call, after a wait that grows with every crash.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde_json::Value;
use tokio::sync::watch;

use super::session::{Failure, Launch, Session};
use super::trust::Usable;
use super::{Place, trust};

/// How long a process nobody calls keeps running.
const IDLE: Duration = Duration::from_secs(10 * 60);
const BUILD: Duration = Duration::from_secs(10 * 60);
const MAX_WAIT: Duration = Duration::from_secs(60);
/// A call waits this long for a crashed extension's turn; a longer wait is an error.
const PATIENCE: Duration = Duration::from_secs(5);
/// Running this long without a crash clears its record.
const STABLE: Duration = Duration::from_secs(60);

/// Where trust and copies are kept, the extension, and the version's hash.
type Key = (PathBuf, String, String);
type Started = Option<Result<Arc<Session>, String>>;

enum State {
    Starting(watch::Receiver<Started>),
    Running(Arc<Session>),
    Down { error: String, until: Instant },
}

struct Slot {
    state: State,
    place: Place,
    crashes: u32,
    since: Instant,
    used: Instant,
    /// Calls it is answering.
    busy: usize,
}

#[derive(Default, Clone)]
pub struct Pool {
    slots: Arc<Mutex<HashMap<Key, Slot>>>,
}

/// What a list of extensions says about a process.
#[derive(serde::Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum Process {
    Stopped,
    Starting,
    Running { pid: Option<u32>, seconds: u64 },
    Crashed { error: String, crashes: u32 },
}

/// 1 s after the first crash, then twice as long each time.
fn backoff(crashes: u32) -> Duration {
    Duration::from_secs(1 << crashes.saturating_sub(1).min(6)).min(MAX_WAIT)
}

struct Busy<'a>(&'a Pool, Key);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        if let Some(s) = self.0.slots.lock().unwrap().get_mut(&self.1) {
            s.busy = s.busy.saturating_sub(1);
            s.used = Instant::now();
        }
    }
}

impl Pool {
    /// Call a tool, starting the extension if it isn't running. The manifest's timeout covers the
    /// call; starting has limits of its own.
    pub async fn call(&self, place: &Place, u: &Usable, params: Value) -> Result<Value, Failure> {
        let key = (place.dir.clone(), u.id.clone(), u.hash.clone());
        let s = self.session(place, u).await?;
        if let Some(slot) = self.slots.lock().unwrap().get_mut(&key) {
            slot.busy += 1;
        }
        let _busy = Busy(self, key);
        let r = s.request("tools/call", params, Duration::from_secs(u.manifest.runtime.timeout)).await;
        if matches!(r, Err(Failure::Timeout(_))) {
            let s = s.clone();
            tokio::spawn(async move { s.check().await });
        }
        r
    }

    /// Its tools, from the running process.
    pub async fn tools(&self, place: &Place, u: &Usable) -> Result<Vec<Value>, Failure> {
        Ok(self.session(place, u).await?.tools.clone())
    }

    async fn session(&self, place: &Place, u: &Usable) -> Result<Arc<Session>, Failure> {
        let key = (place.dir.clone(), u.id.clone(), u.hash.clone());
        loop {
            enum Next {
                Wait(watch::Receiver<Started>),
                Sleep(Duration),
            }
            let next = {
                let mut slots = self.slots.lock().unwrap();
                let now = Instant::now();
                let crashes = match slots.get_mut(&key) {
                    None => Some(0),
                    Some(slot) => {
                        slot.used = now;
                        match &slot.state {
                            State::Running(s) if s.is_alive() => return Ok(s.clone()),
                            State::Running(_) => {
                                let crashes = if slot.since.elapsed() > STABLE { 1 } else { slot.crashes + 1 };
                                slot.crashes = crashes;
                                let until = now + backoff(crashes);
                                slot.state = State::Down { error: "it stopped".into(), until };
                                None
                            }
                            State::Down { until, .. } if *until <= now => Some(slot.crashes),
                            _ => None,
                        }
                    }
                };
                if let Some(crashes) = crashes {
                    // One process per extension: a version that takes over ends the others.
                    slots.retain(|k, s| {
                        let other = k.0 == key.0 && k.1 == key.1 && k.2 != key.2 && s.busy == 0;
                        if other && let State::Running(s) = &s.state {
                            s.stop();
                        }
                        !other || matches!(s.state, State::Starting(_))
                    });
                    let (tx, rx) = watch::channel(None);
                    let state = State::Starting(rx);
                    slots.insert(
                        key.clone(),
                        Slot { state, place: place.clone(), crashes, since: now, used: now, busy: 0 },
                    );
                    tokio::spawn(self.clone().start(key.clone(), place.clone(), u.clone(), tx));
                }
                match &slots[&key].state {
                    State::Starting(rx) => Next::Wait(rx.clone()),
                    State::Down { error, until } => {
                        let left = until.saturating_duration_since(now);
                        if left > PATIENCE {
                            return Err(Failure::Ended(format!(
                                "{error}. It failed {} times in a row: the next try is in {} s",
                                slots[&key].crashes,
                                left.as_secs().max(1)
                            )));
                        }
                        Next::Sleep(left)
                    }
                    State::Running(s) => return Ok(s.clone()),
                }
            };
            match next {
                Next::Sleep(d) => tokio::time::sleep(d).await,
                Next::Wait(mut rx) => {
                    let r = rx.wait_for(Option::is_some).await.ok().and_then(|r| r.clone());
                    return match r {
                        Some(r) => r.map_err(Failure::Ended),
                        None => Err(Failure::Ended("gm was stopping".into())),
                    };
                }
            }
        }
    }

    /// Runs on a task of its own, so a caller that gives up doesn't leave it half started.
    async fn start(self, key: Key, place: Place, u: Usable, tx: watch::Sender<Started>) {
        let r = start(&place, &u).await;
        let mut slots = self.slots.lock().unwrap();
        let r = r.map(Arc::new).map_err(|e| e.to_string());
        match (&r, slots.get_mut(&key)) {
            (Ok(s), Some(slot)) => {
                slot.since = Instant::now();
                slot.used = slot.since;
                slot.state = State::Running(s.clone());
            }
            (Err(e), Some(slot)) => {
                slot.crashes += 1;
                slot.state = State::Down { error: e.clone(), until: Instant::now() + backoff(slot.crashes) };
            }
            // Stopped while it was starting.
            (Ok(s), None) => s.stop(),
            (Err(_), None) => {}
        }
        let _ = tx.send(Some(r));
    }

    pub fn process(&self, place: &Place, id: &str, hash: &str) -> Process {
        let key = (place.dir.clone(), id.to_string(), hash.to_string());
        match self.slots.lock().unwrap().get(&key).map(|s| (&s.state, s)) {
            None => Process::Stopped,
            Some((State::Starting(_), _)) => Process::Starting,
            Some((State::Running(s), slot)) if s.is_alive() => {
                Process::Running { pid: s.pid, seconds: slot.since.elapsed().as_secs() }
            }
            Some((State::Running(_), slot)) => {
                Process::Crashed { error: "it stopped".into(), crashes: slot.crashes + 1 }
            }
            Some((State::Down { error, .. }, slot)) => Process::Crashed { error: error.clone(), crashes: slot.crashes },
        }
    }

    /// Stop what nobody has called for a while, and what a person no longer trusts. True when
    /// something was stopped.
    pub fn tidy(&self) -> bool {
        self.tidy_after(IDLE)
    }

    pub(super) fn tidy_after(&self, idle: Duration) -> bool {
        let mut stopped = false;
        self.slots.lock().unwrap().retain(|(_, id, hash), slot| {
            let State::Running(s) = &slot.state else { return true };
            // One that crashed stays, for its record and the wait before the next start.
            let unused = slot.busy == 0 && slot.used.elapsed() >= idle && s.is_alive();
            if unused || !trust::is_trusted(&slot.place, id, hash) {
                s.stop();
                stopped = true;
                return false;
            }
            true
        });
        stopped
    }

    /// Stop everything and wait until it's gone.
    pub async fn shut_down(&self) {
        let all: Vec<Slot> = self.slots.lock().unwrap().drain().map(|(_, s)| s).collect();
        let ends = all.iter().filter_map(|s| match &s.state {
            State::Running(s) => Some(s.stopped()),
            _ => None,
        });
        futures_util::future::join_all(ends).await;
    }
}

/// Build the version if it needs it and wasn't, start it, and check that it has the tools its
/// manifest names: approval for a tool that doesn't exist would leave the real one unguarded.
async fn start(place: &Place, u: &Usable) -> Result<Session> {
    let launch = launch(place, u)?;
    build(u, &launch).await?;
    let s = Session::start(&with_secrets(place, u, launch)?).await.map_err(|e| anyhow::anyhow!("{e}"))?;
    let has = |t: &str| s.tools.iter().any(|x| x["name"] == t);
    let approval = u.manifest.agent.approval.keys().map(|t| ("agent.approval", t));
    let hooks = u.manifest.surfaces.hooks.iter().map(|h| ("surfaces.hooks", &h.tool));
    if let Some((field, t)) = approval.chain(hooks).find(|(_, t)| !has(t)) {
        s.stop();
        let names: Vec<&str> = s.tools.iter().filter_map(|t| t["name"].as_str()).collect();
        bail!("{field} names `{t}`, which the extension doesn't have (it has {})", names.join(", "));
    }
    super::tools::keep(u, &s.tools);
    Ok(s)
}

/// Variables of gm's own environment an extension gets. The rest may hold credentials it never
/// asked for.
const PASSED: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
    "TMPDIR",
    "SYSTEMROOT",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "GITTEM_HOME",
    "GITTEM_SECRETS_KEYSTORE",
];

fn launch(place: &Place, u: &Usable) -> Result<Launch> {
    let data = place.dir.join(&u.id).join("data");
    std::fs::create_dir_all(&data)?;
    let agent = format!("extension {}", u.id);
    let mut env: Vec<(String, std::ffi::OsString)> =
        PASSED.iter().filter_map(|k| Some((k.to_string(), std::env::var_os(k)?))).collect();
    env.push(("PATH".into(), crate::toolchain::path_env()));
    env.push(("GITTEM_AGENT".into(), agent.clone().into()));
    env.push(("GITTEM_EXTENSION".into(), u.id.clone().into()));
    env.push(("GITTEM_EXTENSION_DATA".into(), data.into()));
    if u.manifest.permissions.repo != super::manifest::Repo::None {
        env.push(("GITTEM_REPO".into(), place.main.clone().into()));
    }
    Ok(Launch { command: guarded(u.manifest.runtime.command.clone(), None)?, dir: u.dir.clone(), env, agent })
}

/// The command under `gm ext guard`, so nothing outlives gm. In unit tests this binary isn't gm.
fn guarded(command: Vec<String>, dir: Option<&std::path::Path>) -> Result<Vec<String>> {
    if cfg!(test) {
        return Ok(command);
    }
    let mut c = vec![std::env::current_exe()?.to_string_lossy().into_owned(), "ext".into(), "guard".into()];
    if let Some(d) = dir {
        c.extend(["--dir".into(), d.to_string_lossy().into_owned()]);
    }
    c.push("--".into());
    c.extend(command);
    Ok(c)
}

/// An extension that asks for secrets runs under `gm run`, which gives it the ones it names, as
/// the policy allows an agent, and masks their values in what it answers.
fn with_secrets(place: &Place, u: &Usable, l: Launch) -> Result<Launch> {
    let p = &u.manifest.permissions;
    if p.secrets.is_empty() {
        return Ok(l);
    }
    let mut c = vec![std::env::current_exe()?.to_string_lossy().into_owned(), "run".into()];
    p.secrets.iter().for_each(|s| c.extend(["--only".into(), s.clone()]));
    if let Some(s) = &p.stage {
        c.extend(["--stage".into(), s.clone()]);
    }
    c.push("--".into());
    // `gm run` finds the policy from the folder it runs in: the repository. The extension runs in its own.
    c.extend(guarded(u.manifest.runtime.command.clone(), Some(&u.dir))?);
    Ok(Launch { command: guarded(c, None)?, dir: place.main.clone(), ..l })
}

async fn build(u: &Usable, l: &Launch) -> Result<()> {
    let done = u.dir.with_extension("built");
    if u.manifest.runtime.build.is_empty() || done.exists() {
        return Ok(());
    }
    let until = tokio::time::Instant::now() + BUILD;
    for c in &u.manifest.runtime.build {
        let line = c.join(" ");
        let one = Launch { command: guarded(c.clone(), None)?, ..l.clone() };
        let child = one.process().stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let pid = child.id();
        let mark = pid.and_then(|p| crate::secrets::mark_agent_process(p, &l.agent));
        let out = tokio::time::timeout_at(until, child.wait_with_output()).await;
        crate::node::stop_group(pid).await;
        mark.map(std::fs::remove_file);
        match out {
            Err(_) => bail!("building it (`{line}`) took over {} minutes", BUILD.as_secs() / 60),
            Ok(o) => {
                let o = o?;
                if !o.status.success() {
                    let said = [o.stdout, o.stderr].concat();
                    let said = String::from_utf8_lossy(&said);
                    let last: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
                    bail!("building it (`{line}`) failed: {}", last[last.len().saturating_sub(5)..].join(" | "));
                }
            }
        }
    }
    std::fs::write(&done, "")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_longer_after_every_crash_up_to_a_minute() {
        let s: Vec<u64> = (1..=9).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(s, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
    }

    /// Through `gm run` from the repository, which has the policy, and only by name.
    #[test]
    fn secrets_come_from_gm_run_and_only_those_named() {
        let text = "id: a.b\nversion: 0.1.0\ndescription: x\nruntime: { command: [python3, main.py] }\npermissions: { secrets: [ONE, TWO], stage: test }\n";
        let manifest = super::super::manifest::parse(text).unwrap();
        let (main, dir) = (PathBuf::from("/shop"), PathBuf::from("/copies/a.b/1"));
        let place = Place { checkout: main.clone(), main: main.clone(), dir: "/none".into() };
        let u = Usable { id: "a.b".into(), hash: "1".into(), manifest, from: trust::From::Checkout, dir: dir.clone() };
        let plain = Launch { command: vec!["python3".into()], dir, env: Vec::new(), agent: "extension a.b".into() };
        let l = with_secrets(&place, &u, plain).unwrap();
        assert_eq!(l.dir, main);
        let want = ["run", "--only", "ONE", "--only", "TWO", "--stage", "test", "--", "python3", "main.py"];
        assert_eq!(l.command[1..], want);
    }
}
