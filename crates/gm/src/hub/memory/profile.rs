//! What gittem's memory goes to, as the hub sees it every few seconds: its own process, the
//! checkers and language servers, the commands it runs, and the files the system keeps in memory
//! for them. The most of each day stays on disk, with the programs that took it, so a peak can be
//! explained later. Programs are named, never their arguments.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use sysinfo::{Pid, System};

use super::MB;
use crate::sysdetect::now_ms;

const DAY_MS: u64 = 24 * 3_600_000;
/// Days kept.
const DAYS: usize = 14;
/// Programs named with a peak.
const NAMED: usize = 4;

/// Memory by what holds it, MB.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parts {
    /// ms.
    pub at: u64,
    pub hub_mb: u64,
    /// Type checkers, linters and language servers.
    pub checkers_mb: u64,
    /// Everything else the hub started: git, builds, tests, jobs, and what they started.
    pub commands_mb: u64,
    /// The largest programs besides the hub.
    pub programs: Vec<Program>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub name: String,
    pub count: usize,
    pub mb: u64,
}

impl Parts {
    pub fn total_mb(&self) -> u64 {
        self.hub_mb + self.checkers_mb + self.commands_mb
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Day {
    /// When it took the most.
    pub peak: Parts,
    /// The most of the hub's own process that day.
    pub hub_mb: u64,
    /// The most files kept in memory. The system takes that back when it needs it. Known where
    /// the hub runs as a service of its own on Linux.
    pub cache_mb: Option<u64>,
}

#[derive(Default)]
struct State {
    now: Parts,
    cache_mb: Option<u64>,
    /// The latest last; read from disk with the first look.
    days: Option<Vec<Day>>,
}

#[derive(Default)]
pub struct Profile(Mutex<State>);

/// What a view of the hub's memory says of all it started.
#[derive(Debug, Clone, Serialize)]
pub struct Profiled {
    /// The last look, seconds ago at most.
    pub now: Parts,
    pub cache_mb: Option<u64>,
    /// The latest day first.
    pub days: Vec<Day>,
}

fn file() -> PathBuf {
    let port = crate::hub::diag::HUB_PORT.get().copied().unwrap_or(0);
    crate::sysdetect::gittem_dir().join("run").join(format!("memory-{port}.json"))
}

/// The most of each day with this look. Whether it changed enough to be saved.
fn note(days: &mut Vec<Day>, now: &Parts, cache_mb: Option<u64>) -> bool {
    let new = days.last().is_none_or(|d| d.peak.at / DAY_MS != now.at / DAY_MS);
    if new {
        days.push(Day::default());
        days.drain(..days.len().saturating_sub(DAYS));
    }
    let d = days.last_mut().unwrap();
    let much = |old: u64, new: u64| new > old + (old / 20).max(16);
    let save = new
        || much(d.peak.total_mb(), now.total_mb())
        || much(d.hub_mb, now.hub_mb)
        || much(d.cache_mb.unwrap_or(0), cache_mb.unwrap_or(0));
    if new || now.total_mb() > d.peak.total_mb() {
        d.peak = now.clone();
    }
    d.hub_mb = d.hub_mb.max(now.hub_mb);
    d.cache_mb = d.cache_mb.max(cache_mb);
    save
}

/// Whether process `pid` belongs to `me`, and to one of `helpers`; `parent` says of a process who
/// started it.
fn under(pid: u32, me: u32, helpers: &HashMap<u32, u64>, parent: &dyn Fn(u32) -> Option<u32>) -> (bool, bool) {
    let (mut at, mut helper) = (pid, false);
    for _ in 0..32 {
        if at == me {
            return (true, helper);
        }
        helper |= helpers.contains_key(&at);
        match parent(at) {
            Some(p) if p != at => at = p,
            _ => break,
        }
    }
    (false, helper)
}

impl Profile {
    /// Takes note of the processes in `sys`. `helpers`: the checkers and language servers.
    pub fn record(&self, sys: &System, helpers: &HashMap<u32, u64>) {
        let me = std::process::id();
        let service = service();
        let own: HashSet<u32> = service.as_deref().map(processes).unwrap_or_default();
        let parent = |p: u32| sys.process(Pid::from_u32(p))?.parent().map(Pid::as_u32);
        let mut now = Parts { at: now_ms(), hub_mb: super::system::used().unwrap_or(0) / MB, ..Default::default() };
        let (mut checkers, mut commands) = (0, 0);
        let mut by: HashMap<String, (usize, u64)> = HashMap::new();
        for p in sys.processes().values().filter(|p| p.thread_kind().is_none()) {
            let pid = p.pid().as_u32();
            let (mine, helper) = under(pid, me, helpers, &parent);
            // A process whose parent ended stays in the service.
            if pid == me || !(mine || helper || own.contains(&pid)) {
                continue;
            }
            *(if helper { &mut checkers } else { &mut commands }) += p.memory();
            let e = by.entry(p.name().to_string_lossy().into_owned()).or_default();
            *e = (e.0 + 1, e.1 + p.memory());
        }
        (now.checkers_mb, now.commands_mb) = (checkers / MB, commands / MB);
        now.programs =
            by.into_iter().map(|(name, (count, b))| Program { name, count, mb: b / MB }).filter(|p| p.mb > 0).collect();
        now.programs.sort_by(|a, b| b.mb.cmp(&a.mb).then_with(|| a.name.cmp(&b.name)));
        now.programs.truncate(NAMED);
        let cache = service.as_deref().and_then(cache).map(|b| b / MB);
        let mut st = self.0.lock().unwrap();
        let days = st.days.get_or_insert_with(read);
        if note(days, &now, cache)
            && let Ok(text) = serde_json::to_string(days)
        {
            crate::files::save(&file(), text);
        }
        (st.now, st.cache_mb) = (now, cache);
    }

    /// None before the first look.
    pub fn view(&self) -> Option<Profiled> {
        let st = self.0.lock().unwrap();
        let days = st.days.as_ref()?.iter().rev().cloned().collect();
        Some(Profiled { now: st.now.clone(), cache_mb: st.cache_mb, days })
    }
}

fn read() -> Vec<Day> {
    std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The control group of the service this process is, on Linux: what is in it was started here.
fn service() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    service_of(&std::fs::read_to_string("/proc/self/cgroup").ok()?)
}

/// A shell or a container also has a group, with programs of others in it.
fn service_of(cgroup: &str) -> Option<PathBuf> {
    let path = cgroup.lines().find_map(|l| l.strip_prefix("0::/"))?;
    let name = path.rsplit('/').next()?;
    (name.ends_with(".service") && name.contains("gittem")).then(|| PathBuf::from("/sys/fs/cgroup").join(path))
}

fn processes(group: &std::path::Path) -> HashSet<u32> {
    let text = std::fs::read_to_string(group.join("cgroup.procs")).unwrap_or_default();
    text.lines().filter_map(|l| l.parse().ok()).collect()
}

fn cache(group: &std::path::Path) -> Option<u64> {
    let text = std::fs::read_to_string(group.join("memory.stat")).ok()?;
    let of = |what: &str| text.lines().find_map(|l| l.strip_prefix(what)?.trim().parse::<u64>().ok());
    // Shared memory is listed as files, but it isn't given back.
    Some(of("file ")?.saturating_sub(of("shmem ").unwrap_or(0)))
}

fn named(ps: &[Program]) -> String {
    let one = |p: &Program| {
        let n = if p.count > 1 { format!("{} × ", p.count) } else { String::new() };
        format!("{n}{} {} MB", p.name, p.mb)
    };
    ps.iter().map(one).collect::<Vec<_>>().join(", ")
}

pub fn text(p: &Profiled) -> String {
    let parts = |x: &Parts| {
        let mut s = format!(
            "{} MB: the hub {}, checkers and language servers {}, commands {}",
            x.total_mb(),
            x.hub_mb,
            x.checkers_mb,
            x.commands_mb
        );
        if !x.programs.is_empty() {
            s.push_str(&format!(" ({})", named(&x.programs)));
        }
        s
    };
    let mut out = format!("With all it started, it takes {}.", parts(&p.now));
    if let Some(c) = p.cache_mb {
        out.push_str(&format!(
            " The system keeps {c} MB of files in memory for them, and takes that back when needed."
        ));
    }
    out.push('\n');
    if let Some(d) = p.days.iter().max_by_key(|d| d.peak.total_mb()) {
        let n = p.days.len();
        let days = if n == 1 { "today".to_string() } else { format!("in {n} days") };
        out.push_str(&format!("The most {days}, {}: {}.\n", crate::testruns::ago(d.peak.at), parts(&d.peak)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(day: u64, hub_mb: u64, checkers_mb: u64) -> Parts {
        Parts { at: day * DAY_MS + 5, hub_mb, checkers_mb, ..Default::default() }
    }

    #[test]
    fn keeps_the_most_of_each_day() {
        let mut days = Vec::new();
        assert!(note(&mut days, &look(1, 500, 100), Some(50)));
        assert!(note(&mut days, &look(1, 400, 4000), None));
        assert!(!note(&mut days, &look(1, 510, 0), Some(10)), "nothing worth a write");
        assert_eq!(days.len(), 1);
        assert_eq!((days[0].peak.checkers_mb, days[0].hub_mb, days[0].cache_mb), (4000, 510, Some(50)));
        for d in 2..40 {
            assert!(note(&mut days, &look(d, 1, 1), None));
        }
        assert_eq!((days.len(), days[13].peak.at / DAY_MS), (DAYS, 39));
    }

    #[test]
    fn knows_whose_a_process_is() {
        // 1 → 10 (the hub) → 20 (a checker) → 21; 10 → 30 (git); 1 → 40.
        let parent = |p: u32| [(10, 1), (20, 10), (21, 20), (30, 10), (40, 1)].iter().find(|x| x.0 == p).map(|x| x.1);
        let helpers = HashMap::from([(20, 0)]);
        let of = |p| under(p, 10, &helpers, &parent);
        assert_eq!([of(21), of(30), of(40)], [(true, true), (true, false), (false, false)]);
    }

    #[test]
    fn only_a_service_of_its_own_counts() {
        let own = "0::/user.slice/user@1000.service/app.slice/gittem-hub.service\n";
        assert!(service_of(own).unwrap().ends_with("app.slice/gittem-hub.service"));
        assert_eq!(service_of("0::/user.slice/user-1000.slice/session-3.scope\n"), None);
        assert_eq!(service_of("0::/system.slice/ssh.service\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_command_it_runs_is_seen_by_name() {
        let mut c = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let mut sys = System::new().unwrap();
        let what = sysinfo::ProcessRefreshKind::nothing().with_memory();
        sys.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, what);
        let p = Profile::default();
        assert!(p.view().is_none());
        // As a checker, so what other tests run meanwhile doesn't count.
        let size = sys.process(Pid::from_u32(c.id())).unwrap().memory();
        p.record(&sys, &HashMap::from([(c.id(), size)]));
        c.kill().unwrap();
        c.wait().unwrap();
        let v = p.view().unwrap();
        assert!(v.now.hub_mb > 0);
        assert_eq!(v.now.checkers_mb, size / MB);
        assert!(text(&v).contains("With all it started, it takes "), "{}", text(&v));
    }
}
