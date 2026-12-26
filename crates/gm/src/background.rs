//! Checks the hub runs that nobody waits for. They take few threads, give way to everything else
//! on the machine (processor and disk), and stop with all they started, once what they check
//! changed or someone wants the result now.

use std::collections::HashMap;
use std::process::{Child, Command, Output, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// How far a background check's priority is lowered (19 is the most).
const NICE: i32 = 15;

/// Threads one tool may use: a quarter of the processor's cores, 4 at most.
pub fn threads() -> usize {
    threads_of(std::thread::available_parallelism().map_or(1, |n| n.get()))
}

fn threads_of(cores: usize) -> usize {
    (cores / 4).clamp(1, 4)
}

/// The settings by which tools bound their threads: ty; ruff, biome and others built on rayon;
/// tools written in Go, such as tsc 7; cargo; the .NET SDK. And no build server for .NET: it
/// outlives the build, shared by the whole machine at normal priority.
const THREADS: &[&str] = &[
    "TY_MAX_PARALLELISM",
    "RAYON_NUM_THREADS",
    "BIOME_THREADS",
    "GOMAXPROCS",
    "CARGO_BUILD_JOBS",
    "DOTNET_PROCESSOR_COUNT",
];

/// Make `cmd`, which runs the tool called `tool`, a background check. Call it after its other
/// arguments are set, except files.
pub fn bound(cmd: &mut Command, tool: &str) {
    let n = threads().to_string();
    // What the person set themselves stays.
    for v in THREADS.iter().filter(|v| std::env::var_os(v).is_none()) {
        cmd.env(v, &n);
    }
    match tool {
        "oxlint" => {
            cmd.arg(format!("--threads={n}"));
        }
        "dotnet-build" => {
            cmd.env("DOTNET_CLI_USE_MSBUILD_SERVER", "0").env("MSBUILDDISABLENODEREUSE", "1");
            cmd.args(["-p:UseSharedCompilation=false", "-nodeReuse:false", &format!("-maxcpucount:{n}")]);
        }
        _ => {}
    }
    lower(cmd);
}

/// Start `cmd` in a session of its own, so it can be stopped with all it started, and at a low
/// priority for processor and disk, which what it starts takes over.
fn lower(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let set = || {
            // SAFETY: plain system calls on the calling process.
            unsafe {
                libc::setsid();
                libc::setpriority(libc::PRIO_PROCESS, 0, NICE);
                #[cfg(target_os = "macos")]
                setiopolicy_np(IOPOL_TYPE_DISK, IOPOL_SCOPE_PROCESS, IOPOL_UTILITY);
                #[cfg(target_os = "linux")]
                libc::syscall(libc::SYS_ioprio_set, 1, 0, IO_LOWEST);
            }
            Ok(())
        };
        // SAFETY: `set` only makes system calls that are allowed between fork and exec.
        unsafe { cmd.pre_exec(set) };
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

#[cfg(target_os = "macos")]
const IOPOL_TYPE_DISK: i32 = 0;
#[cfg(target_os = "macos")]
const IOPOL_SCOPE_PROCESS: i32 = 0;
#[cfg(target_os = "macos")]
const IOPOL_UTILITY: i32 = 4;
#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
}

/// Linux: the "best effort" class (2), at its lowest level (7).
#[cfg(target_os = "linux")]
const IO_LOWEST: libc::c_long = (2 << 13) | 7;

/// What is left to do once a background process runs.
pub fn started(pid: u32) {
    crate::hub::helpers::end_first(pid);
    // Linux may share the processor between sessions first, and only within one by priority.
    if cfg!(target_os = "linux") {
        let _ = std::fs::write(format!("/proc/{pid}/autogroup"), NICE.to_string());
    }
}

/// End a process started by [`bound`] and everything it started.
pub fn end(pid: u32) {
    #[cfg(unix)]
    if let Ok(pid) = i32::try_from(pid)
        && pid > 1
    {
        // SAFETY: only signals the session `lower` made. One that is gone gives an error.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
    #[cfg(not(unix))]
    let _ = pid;
}

/// One background check: the tools it runs, and whether to stop them.
#[derive(Default)]
pub struct Background {
    /// Running tools, and whether an edit makes their answer worthless.
    pids: Mutex<HashMap<u32, bool>>,
    edited: AtomicBool,
    hurry: AtomicBool,
}

/// How a tool runs.
#[derive(Clone, Copy)]
pub enum How<'a> {
    /// Someone waits for it: at full speed.
    Full,
    Background(&'a Background),
    /// In the background, on a commit: an edit doesn't change what it says.
    Commit(&'a Background),
}

impl<'a> How<'a> {
    pub fn on_a_commit(self) -> How<'a> {
        match self {
            How::Background(b) => How::Commit(b),
            how => how,
        }
    }

    /// Run `cmd` to its end. None when the check was stopped before or meanwhile.
    pub fn output(self, cmd: &mut Command) -> std::io::Result<Option<Output>> {
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let (b, stops) = match self {
            How::Full => {
                let c = cmd.spawn()?;
                crate::hub::helpers::end_first(c.id());
                let _counted = crate::hub::helpers::Asked::new(c.id(), cmd.get_current_dir());
                return c.wait_with_output().map(Some);
            }
            How::Background(b) => (b, true),
            How::Commit(b) => (b, false),
        };
        let child: Child = {
            // Held while it starts, so a stop either comes before or finds it.
            let mut pids = b.pids.lock().unwrap();
            if b.stopped(stops) {
                return Ok(None);
            }
            let c = cmd.spawn()?;
            pids.insert(c.id(), stops);
            c
        };
        let pid = child.id();
        started(pid);
        let out = child.wait_with_output();
        b.pids.lock().unwrap().remove(&pid);
        if b.stopped(stops) && out.as_ref().is_ok_and(|o| o.status.code().is_none()) {
            return Ok(None);
        }
        out.map(Some)
    }
}

impl Background {
    fn stopped(&self, stops: bool) -> bool {
        self.hurry.load(Relaxed) || stops && self.edited.load(Relaxed)
    }

    /// Whether what the checkout holds is no longer worth checking this way.
    pub fn over(&self) -> bool {
        self.stopped(true)
    }

    /// The files it checks were edited: what it would say is out of date.
    pub fn edited(&self) {
        let pids = self.pids.lock().unwrap();
        self.edited.store(true, Relaxed);
        pids.iter().filter(|(_, stops)| **stops).for_each(|(pid, _)| end(*pid));
    }

    /// Someone waits for the result now: it is to run again, at full speed.
    pub fn hurry(&self) {
        let pids = self.pids.lock().unwrap();
        self.hurry.store(true, Relaxed);
        pids.keys().for_each(|pid| end(*pid));
    }

    pub fn pids(&self) -> Vec<u32> {
        self.pids.lock().unwrap().keys().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn tools_take_a_quarter_of_the_cores() {
        assert_eq!([1, 4, 8, 12, 22, 96].map(threads_of), [1, 1, 2, 3, 4, 4]);
    }

    #[cfg(unix)]
    #[test]
    fn what_a_check_starts_is_nice_and_bounded_too() {
        let b = Background::default();
        let mut c = sh("sh -c 'ps -o nice= -p $$; echo $TY_MAX_PARALLELISM'");
        bound(&mut c, "ty");
        let out = How::Background(&b).output(&mut c).unwrap().unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let words: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(words, [NICE.to_string(), threads().to_string()]);
        assert!(b.pids().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_stops_the_check_with_all_it_started_but_not_the_bases() {
        let b = Background::default();
        std::thread::scope(|sc| {
            let run = |how: fn(&Background) -> How<'_>, script: &'static str| {
                let b = &b;
                sc.spawn(move || {
                    let mut c = sh(script);
                    bound(&mut c, "ty");
                    how(b).output(&mut c).unwrap()
                })
            };
            let t = Instant::now();
            // The output stays open until the inner one ends too.
            let checkout = run(|b| How::Background(b), "sleep 60 & wait");
            let base = run(|b| How::Commit(b), "sleep 1; echo done");
            while b.pids().len() < 2 {
                std::thread::sleep(Duration::from_millis(5));
            }
            b.edited();
            assert!(checkout.join().unwrap().is_none());
            assert_eq!(base.join().unwrap().unwrap().stdout, b"done\n");
            assert!(t.elapsed() < Duration::from_secs(30));
        });
        assert!(How::Background(&b).output(&mut sh("echo no")).unwrap().is_none(), "it doesn't start another");
        b.hurry();
        assert!(How::Commit(&b).output(&mut sh("echo no")).unwrap().is_none());
        assert!(How::Full.output(&mut sh("echo yes")).unwrap().is_some());
    }
}
