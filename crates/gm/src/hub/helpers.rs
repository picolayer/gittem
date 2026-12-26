//! Memory limits for the programs the hub keeps running to answer fast: type checkers in watch
//! mode and language servers. On a big project each holds gigabytes, and nobody asked for them, so
//! they stop soon after the last use, stay within a budget together, and give way when the machine
//! runs low. On Linux the kernel is told to end them first.

mod room;
pub use room::{Room, Who};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use super::state::SharedHub;

const GB: u64 = 1024 * 1024 * 1024;
const EVERY: Duration = Duration::from_secs(10);
/// With no helper running, a look at the processes comes once in this many turns.
const ALONE: u32 = 3;

/// What the helpers may hold together: an eighth of the machine's memory.
fn budget(total: u64) -> u64 {
    std::env::var("GITTEM_HELPERS_MEMORY_MB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map_or((total / 8).clamp(GB, 8 * GB), |mb| mb * 1024 * 1024)
}

/// Whether too little memory is left to start work nobody asked for. A second check at the same
/// time needs more room.
fn low(available: u64, total: u64, others_running: bool) -> bool {
    available < if others_running { total / 3 } else { total / 6 }
}

/// Why a background check doesn't start now, if memory is short.
pub fn short_of_memory(others_running: bool) -> Option<String> {
    let mut sys = System::new().ok()?;
    sys.refresh_memory();
    let (free, total) = (sys.available_memory(), sys.total_memory());
    (total > 0 && low(free, total, others_running)).then(|| {
        format!(
            "not checked in the background: {:.1} of this machine's {:.0} GB of memory are free",
            free as f64 / GB as f64,
            total as f64 / GB as f64
        )
    })
}

/// A running helper: its process, what it is for, and how long since it was used.
pub struct Helper {
    pub pid: u32,
    pub who: Who,
    pub idle: Duration,
    /// In the middle of a pass: it finishes first, unless the machine is low on memory.
    pub busy: bool,
}

/// Checks someone waits for, each with the folder it runs in.
static ASKED: Mutex<Vec<(u32, PathBuf)>> = Mutex::new(Vec::new());

/// Counts a check someone waits for, while it runs. It isn't stopped for memory, and leaves less
/// to the others.
pub struct Asked(u32);

impl Asked {
    pub fn new(pid: u32, dir: Option<&Path>) -> Asked {
        ASKED.lock().unwrap().push((pid, dir.map(Path::to_path_buf).unwrap_or_default()));
        Asked(pid)
    }
}

impl Drop for Asked {
    fn drop(&mut self) {
        ASKED.lock().unwrap().retain(|(p, _)| *p != self.0);
    }
}

fn list_file() -> std::path::PathBuf {
    crate::sysdetect::gittem_dir().join("run").join("helpers.json")
}

/// Keep the list of running helpers where a node on this machine finds it, to count them as
/// gittem's. Written when it changes.
fn publish(mut pids: Vec<u32>, last: &mut Vec<u32>) {
    pids.sort_unstable();
    if pids != *last {
        if let Ok(text) = serde_json::to_string(&pids) {
            crate::files::save(&list_file(), text);
        }
        *last = pids;
    }
}

/// The helpers of the hub on this machine. A hub that was killed leaves its list behind.
pub fn published() -> Vec<u32> {
    std::fs::read_to_string(list_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Stopping one that holds less frees nothing worth its next start.
const SMALL: u64 = 64 * 1024 * 1024;

/// Which helpers to stop so the rest fit `budget`: the longest unused first.
fn over_budget(mut held: Vec<(Helper, u64)>, budget: u64) -> Vec<u32> {
    held.sort_by_key(|(h, _)| (!h.busy, h.idle));
    let mut sum = 0;
    let mut stop = Vec::new();
    for (h, bytes) in held {
        if sum + bytes > budget && (budget == 0 || !h.busy && bytes >= SMALL) {
            stop.push(h.pid);
        } else {
            sum += bytes;
        }
    }
    stop
}

/// Memory of each process with everything it started (`.bin/tsc` runs the compiler as a child).
fn with_children(sys: &System, pids: &[u32]) -> HashMap<u32, u64> {
    let mut out: HashMap<u32, u64> = pids.iter().map(|p| (*p, 0)).collect();
    for p in sys.processes().values().filter(|p| p.thread_kind().is_none()) {
        let mut at = Some(p.pid());
        for _ in 0..8 {
            let Some(pid) = at else { break };
            if let Some(sum) = out.get_mut(&pid.as_u32()) {
                *sum += p.memory();
                break;
            }
            at = sys.process(pid).and_then(|x| x.parent());
        }
    }
    out
}

/// Tell the kernel to end this process, not an agent's session, when memory runs out.
pub fn end_first(pid: u32) {
    if cfg!(target_os = "linux") {
        let _ = std::fs::write(format!("/proc/{pid}/oom_score_adj"), "900");
    }
}

/// Stop a helper and what it started, and collect it so no zombie stays.
pub fn stop(child: &mut std::process::Child) {
    if let Ok(mut sys) = System::new() {
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
        let me = Pid::from_u32(child.id());
        for p in sys.processes().values().filter(|p| p.parent() == Some(me)) {
            p.kill();
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

pub fn spawn(hub: SharedHub) {
    let run = move || {
        let (mut last, mut turn) = (published(), 0u32);
        loop {
            // Looks sooner at what it knows nothing of: most checks take seconds.
            for _ in 0..EVERY.as_secs() {
                std::thread::sleep(Duration::from_secs(1));
                if hub.room.learns() {
                    break;
                }
            }
            hub.diag.stop_idle();
            hub.lsp.stop_idle();
            let held: Vec<Helper> = hub.diag.helpers().into_iter().chain(hub.lsp.helpers()).collect();
            let asked = ASKED.lock().unwrap().clone();
            let pids: Vec<u32> = held.iter().map(|h| h.pid).chain(asked.iter().map(|(p, _)| *p)).collect();
            publish(pids.clone(), &mut last);
            turn += 1;
            // With nothing to limit, only the record of what gittem takes needs a look.
            if pids.is_empty() && hub.room.is_empty() && !turn.is_multiple_of(ALONE) {
                continue;
            }
            let Ok(mut sys) = System::new() else { continue };
            sys.refresh_memory();
            sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory());
            let sizes = with_children(&sys, &pids);
            hub.memory.profile.record(&sys, &sizes);
            let (mut by, mut loose) = (HashMap::new(), 0);
            for h in &held {
                *by.entry(h.who.clone()).or_insert(0) += sizes[&h.pid];
            }
            for (pid, dir) in &asked {
                match hub.room.at(dir) {
                    Some(w) => *by.entry(w).or_insert(0) += sizes[pid],
                    None => loose += sizes[pid],
                }
            }
            hub.room.measured(&by, loose);
            if held.is_empty() {
                continue;
            }
            let total = sys.total_memory();
            // What someone waits for goes on, and the others get what it leaves; 0 stops them all.
            let theirs: u64 = asked.iter().map(|(p, _)| sizes[p]).sum();
            let low = low(sys.available_memory(), total, false);
            let limit = if low { 0 } else { budget(total).saturating_sub(theirs).max(1) };
            let sized = held.into_iter().map(|h| (sizes[&h.pid], h)).map(|(b, h)| (h, b)).collect();
            for pid in over_budget(sized, limit) {
                // Alone over the budget: starting it again would only repeat this.
                let too_big = !low && sizes[&pid] > budget(total);
                if hub.diag.stop_pid(pid, too_big) || hub.lsp.stop_pid(pid) {
                    tracing::info!(
                        "stopped a checker or language server holding {} MB: {}",
                        sizes[&pid] / 1024 / 1024,
                        if low { "the machine is low on memory" } else { "over the memory budget" }
                    );
                }
            }
        }
    };
    std::thread::Builder::new().name("gm-helpers".into()).spawn(run).ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn helper(pid: u32, idle: u64, gb: u64) -> (Helper, u64) {
        (Helper { pid, who: Who::Checks("/shop".into()), idle: Duration::from_secs(idle), busy: false }, gb * GB)
    }

    #[test]
    fn the_longest_unused_helpers_stop_first() {
        assert!(over_budget(vec![helper(1, 5, 2), helper(2, 9, 1)], 4 * GB).is_empty());
        assert_eq!(over_budget(vec![helper(1, 60, 4), helper(2, 1, 6)], 8 * GB), [1]);
        // One that doesn't fit alone stops when its pass is over.
        assert_eq!(over_budget(vec![helper(1, 1, 9), helper(2, 60, 1)], 8 * GB), [1]);
        let busy = || (Helper { busy: true, ..helper(1, 1, 9).0 }, 9 * GB);
        assert_eq!(over_budget(vec![busy(), helper(2, 0, 1)], 8 * GB), [2]);
        let small = || (helper(3, 60, 0).0, 20 << 20);
        assert!(over_budget(vec![busy(), small()], 8 * GB).is_empty(), "it would free nothing");
        assert_eq!(over_budget(vec![small()], 0), [3]);
        assert_eq!(over_budget(vec![busy()], 0), [1]);
        assert_eq!(over_budget(vec![helper(1, 1, 1)], 0), [1]);
    }

    #[test]
    fn a_second_check_needs_more_free_memory() {
        assert!(low(5 * GB, 32 * GB, false));
        assert!(!low(8 * GB, 32 * GB, false));
        assert!(low(8 * GB, 32 * GB, true));
        assert!(!low(12 * GB, 32 * GB, true));
    }

    #[cfg(unix)]
    #[test]
    fn stopping_a_helper_ends_what_it_started() {
        let mut c = std::process::Command::new("sh").args(["-c", "sleep 60 & wait"]).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let mut sys = System::new().unwrap();
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing().with_memory());
        let me = Pid::from_u32(c.id());
        let kids: Vec<Pid> = sys.processes().values().filter(|p| p.parent() == Some(me)).map(|p| p.pid()).collect();
        assert_eq!(kids.len(), 1);
        let alone = sys.process(me).unwrap().memory();
        assert!(with_children(&sys, &[c.id()])[&c.id()] > alone);
        stop(&mut c);
        std::thread::sleep(Duration::from_millis(200));
        sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
        assert!(sys.process(kids[0]).is_none_or(|p| p.status() == sysinfo::ProcessStatus::Zombie));
    }
}
