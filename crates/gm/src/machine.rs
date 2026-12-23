//! How busy this machine is, and how much of that is gittem: what a node reports to its hub, and
//! what a hub reports about the machine it runs on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sysinfo::{Pid, Process, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::protocol::{Metrics, NodeHello};
use crate::sysdetect;

/// Time between two samples.
pub const EVERY: Duration = Duration::from_secs(2);
/// Looking at every process and at the disk costs more than the rest: once in this many samples.
const PROCESSES: u32 = 5;
const DISK: u32 = 15;
/// Gittem's own folder can hold many thousands of files.
const FOLDER: u32 = 300;

/// What a machine says of itself when it connects.
pub fn hello(name: String, kind: Option<String>, workdir: Option<&Path>, labels: Vec<String>) -> NodeHello {
    let total = System::new().map(|mut s| {
        s.refresh_memory();
        s.total_memory() / 1024 / 1024
    });
    NodeHello {
        name,
        kind: kind.unwrap_or_else(sysdetect::guess_kind),
        hostname: sysdetect::host_name(),
        os: sysdetect::os_name(),
        arch: std::env::consts::ARCH.into(),
        cpus: cpus(),
        mem_total_mb: total.unwrap_or(0),
        tools: sysdetect::detect(sysdetect::TOOLS),
        agents: sysdetect::detect(sysdetect::AGENTS),
        workdir: workdir.map(|p| p.display().to_string()),
        version: crate::VERSION.into(),
        labels,
        caps: Vec::new(),
    }
}

fn cpus() -> u32 {
    std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1)
}

/// Takes a sample of this machine's load each time it is asked. Asking blocks for a moment.
pub struct Sampler {
    sys: System,
    /// The folder gittem keeps its data in.
    home: PathBuf,
    tick: u32,
    cpu: Option<f32>,
    disk: (u64, u64),
    folder: u64,
    ours: Option<(f32, u64)>,
}

impl Sampler {
    pub fn new() -> Option<Sampler> {
        let sys = System::new().ok()?;
        Some(Sampler { sys, home: sysdetect::gittem_dir(), tick: 0, cpu: None, disk: (0, 0), folder: 0, ours: None })
    }

    pub fn sample(&mut self) -> Metrics {
        let t = self.tick;
        self.tick = t.wrapping_add(1);
        if t.is_multiple_of(FOLDER) {
            self.folder = folder_mb(&self.home);
        }
        if t.is_multiple_of(DISK) {
            self.disk = disk_mb(&self.home);
        }
        // The first look has nothing to compare CPU time with: the second comes right after it.
        if t.is_multiple_of(PROCESSES) || t == 1 {
            let what = ProcessRefreshKind::nothing().with_cpu().with_memory();
            self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, what);
            let (cpu, bytes) = ours(&self.sys, &crate::hub::helpers::published());
            self.ours = (t > 0).then_some((cpu / cpus() as f32, bytes / 1024 / 1024));
        }
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        // A short moving average keeps the meter readable (and the placement policy steady) while
        // still following real load within a few seconds.
        let now = self.sys.global_cpu_usage();
        let smooth = self.cpu.map_or(now, |c| c * 0.6 + now * 0.4);
        self.cpu = Some(smooth);
        Metrics {
            cpu_usage: smooth,
            mem_used_mb: self.sys.used_memory() / 1024 / 1024,
            load: System::load_average().map(|l| l.one).unwrap_or(0.0),
            disk_total_mb: self.disk.0,
            disk_used_mb: self.disk.1,
            gittem_used_mb: self.folder,
            gittem_cpu: self.ours.map(|o| o.0),
            gittem_mem_mb: self.ours.map(|o| o.1),
        }
    }
}

/// CPU (100 is one core) and memory in bytes of gittem's processes.
fn ours(sys: &System, helpers: &[u32]) -> (f32, u64) {
    // Linux lists threads too, each with the memory of its process.
    let all: HashMap<Pid, &Process> =
        sys.processes().iter().filter(|(_, p)| p.thread_kind().is_none()).map(|(i, p)| (*i, p)).collect();
    let seen = |pid: u32| {
        let p = all.get(&Pid::from_u32(pid))?;
        Some((p.name() == "gm" || p.name() == "gittem", p.parent().map(Pid::as_u32)))
    };
    let mine = all.values().filter(|p| is_ours(p.pid().as_u32(), helpers, &seen));
    mine.fold((0.0, 0), |(c, m), p| (c + p.cpu_usage(), m + p.memory()))
}

/// Whether a process is gittem's: a `gm`, or a checker or language server a hub started, with its
/// children. Not what `gm run`, a job or a service runs: that is the project's own work.
/// `seen` says of a process whether it is a `gm`, and its parent.
fn is_ours(pid: u32, helpers: &[u32], seen: &dyn Fn(u32) -> Option<(bool, Option<u32>)>) -> bool {
    let (mut at, mut helper) = (Some(pid), false);
    for _ in 0..8 {
        let Some((x, (gm, parent))) = at.and_then(|x| Some((x, seen(x)?))) else { return false };
        // A helper's number can be another program's by now: it has to be under a gm still.
        if gm {
            return helper || x == pid;
        }
        helper |= helpers.contains(&x);
        at = parent;
    }
    false
}

/// (total, used) MB of the disk that holds `dir`.
fn disk_mb(dir: &Path) -> (u64, u64) {
    let _ = std::fs::create_dir_all(dir);
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else { return (0, 0) };
    let holding = disks.iter().filter(|d| dir.starts_with(d.mount_point()));
    let best = holding.max_by_key(|d| d.mount_point().as_os_str().len());
    best.map_or((0, 0), |d| {
        (d.total_space() / 1024 / 1024, (d.total_space().saturating_sub(d.available_space())) / 1024 / 1024)
    })
}

/// Size of the files under `dir`, in MB.
fn folder_mb(dir: &Path) -> u64 {
    let mut bytes = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else {
                bytes += m.len();
            }
        }
    }
    bytes / 1024 / 1024
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_busy_the_machine_is() {
        let mut s = Sampler::new().unwrap();
        s.home = std::env::temp_dir().join(format!("gm-machine-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(s.home.join("a/b")).unwrap();
        std::fs::write(s.home.join("a/b/c"), vec![0; 3 << 20]).unwrap();
        let first = s.sample();
        assert!(first.gittem_cpu.is_none(), "nothing to compare with yet");
        let m = s.sample();
        assert!(m.mem_used_mb > 0 && m.disk_total_mb >= m.disk_used_mb && m.disk_total_mb > 0, "{m:?}");
        assert_eq!(m.gittem_used_mb, 3);
        assert!(m.gittem_cpu.is_some_and(|c| (0.0..=101.0).contains(&c)) && m.gittem_mem_mb.is_some(), "{m:?}");
        std::fs::remove_dir_all(&s.home).unwrap();
    }

    #[test]
    fn what_gm_runs_for_you_is_not_gittems() {
        // 1 starts a hub (10) with a checker (11, 12), a service (13), and `gm run` (20) of a build (21).
        let seen = |pid: u32| {
            Some(match pid {
                1 => (false, None),
                10 | 20 => (true, Some(1)),
                11 | 13 => (false, Some(10)),
                12 => (false, Some(11)),
                21 => (false, Some(20)),
                30 => (false, Some(1)),
                _ => return None,
            })
        };
        // 30 has the number of a checker that ended.
        let mine: Vec<u32> = (0..40).filter(|p| is_ours(*p, &[11, 30], &seen)).collect();
        assert_eq!(mine, [10, 11, 12, 20]);
    }
}
