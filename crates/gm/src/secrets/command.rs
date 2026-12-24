//! Running the command of `gm run`, so that gm is no obstacle between it and whoever started it:
//! signals reach it, once, and its end is gm's end.

use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::signal::unix::{SignalKind, signal};

/// Those that ask a program to end, or to do something, and that would end gm.
const PASSED_ON: [i32; 6] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP, libc::SIGQUIT, libc::SIGUSR1, libc::SIGUSR2];

/// How long the witness has to show that a signal went to the whole group.
const WITNESS: Duration = Duration::from_millis(400);

/// What a shell reports: the exit code, or 128 plus the signal that ended it.
pub fn exit_code(st: ExitStatus) -> i32 {
    st.code().unwrap_or_else(|| st.signal().map_or(1, |s| 128 + s))
}

/// Become the command: the same process, so there is nothing in between. Only for a run that gm
/// has nothing left to do in. Returns why it couldn't.
pub(super) fn replace(mut c: Command) -> std::io::Error {
    c.exec()
}

/// A running command, and what passes signals on to it.
pub(super) struct Running {
    pub child: Child,
    shared: Arc<Mutex<Shared>>,
}

#[derive(Default)]
struct Shared {
    /// The command, until it has ended: after that its number can be another process's.
    pid: Option<i32>,
    /// The last signal that came to gm.
    last: Option<i32>,
}

/// Start the command, ready for signals from before it exists.
pub(super) fn start(c: &mut Command) -> Result<Running> {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let (ready, is_ready) = std::sync::mpsc::channel();
    let s = shared.clone();
    std::thread::spawn(move || {
        let done = pass_on(&s, &ready);
        // Nothing listens any more, so tell `start` (if it still waits) why.
        let _ = ready.send(done);
    });
    is_ready.recv().context("listening for signals")??;
    // Held while it starts: a signal in between waits, then reaches it.
    let mut s = shared.lock().unwrap();
    let child = c.spawn().with_context(|| format!("running {}", c.get_program().to_string_lossy()))?;
    s.pid = i32::try_from(child.id()).ok();
    drop(s);
    Ok(Running { child, shared })
}

impl Running {
    /// Wait for the command to end.
    pub fn wait(&mut self) -> Result<ExitStatus> {
        // Without collecting it: until it is, its number stays its own.
        loop {
            // SAFETY: waitid writes the struct, which is plain data.
            let r = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                libc::waitid(libc::P_PID, self.child.id(), &mut info, libc::WEXITED | libc::WNOWAIT)
            };
            if r == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                break;
            }
        }
        self.shared.lock().unwrap().pid = None;
        Ok(self.child.wait()?)
    }

    /// The signal gm should end with itself: the one it was sent, when that ended the command. A
    /// shell stops its script after Ctrl-C only if it sees that.
    pub fn ended_by(&self, st: ExitStatus) -> Option<i32> {
        let last = self.shared.lock().unwrap().last;
        st.signal().filter(|s| last == Some(*s) && [libc::SIGTERM, libc::SIGINT, libc::SIGHUP].contains(s))
    }
}

/// End gm the way `sig` does by default.
pub(super) fn end_with(sig: i32) {
    // SAFETY: signal and raise take numbers only.
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
        libc::kill(libc::getpid(), sig);
    }
    // To another thread, it can take a moment to arrive.
    std::thread::sleep(Duration::from_secs(1));
}

fn is_ignored(sig: i32) -> bool {
    // SAFETY: without a new action, sigaction only writes the present one.
    unsafe {
        let mut now: libc::sigaction = std::mem::zeroed();
        libc::sigaction(sig, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == libc::SIG_IGN
    }
}

fn pass_on(shared: &Mutex<Shared>, ready: &std::sync::mpsc::Sender<Result<()>>) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    rt.block_on(async {
        let (tx, mut came) = tokio::sync::mpsc::unbounded_channel();
        // One that is ignored (`nohup`, a script's `&`) is ignored by the command too.
        for sig in PASSED_ON.into_iter().filter(|s| !is_ignored(*s)) {
            let (mut s, tx) = (signal(SignalKind::from_raw(sig))?, tx.clone());
            tokio::spawn(async move {
                while s.recv().await.is_some() {
                    let _ = tx.send(sig);
                }
            });
        }
        let mut witness = Witness::new();
        let _ = ready.send(Ok(()));
        while let Some(sig) = came.recv().await {
            let to_all = witness.as_mut().is_some_and(|w| w.saw_it());
            if to_all {
                witness = Witness::new();
            }
            let mut s = shared.lock().unwrap();
            s.last = Some(sig);
            match s.pid {
                Some(_) if to_all => {}
                // SAFETY: the command hasn't been waited for, so the number is still its own.
                Some(pid) => drop(unsafe { libc::kill(pid, sig) }),
                // It has ended, and gm only waits for what it left running to close the output.
                None => {
                    drop(s);
                    end_with(sig);
                }
            }
        }
        Ok(())
    })
}

/// Tells a signal sent to gm alone from one that went to its whole process group, as Ctrl-C and a
/// stopped job do: the command has that one already, and some take a second one as "right now". The
/// system doesn't say which it was. So a process in the group that does nothing: if the signal
/// ended it too, it went to all.
struct Witness(Child);

impl Witness {
    fn new() -> Option<Witness> {
        // Ends by itself when gm does, however that happens: its input closes.
        let mut c = Command::new("/bin/cat");
        c.current_dir("/").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        c.spawn().ok().map(Witness)
    }

    fn saw_it(&mut self) -> bool {
        let until = std::time::Instant::now() + WITNESS;
        while std::time::Instant::now() < until {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }
}

impl Drop for Witness {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// Not a test by itself: what `gm run` does, in a process of its own that can be signalled.
    #[test]
    #[ignore = "run by the test below"]
    fn as_gm() {
        let mut c = Command::new("sh");
        c.args(["-c", &std::env::var("GM_TEST_SCRIPT").unwrap()]);
        if std::env::var_os("GM_TEST_REPLACE").is_some() {
            panic!("{}", replace(c));
        }
        let mut r = start(&mut c).unwrap();
        let st = r.wait().unwrap();
        if let Some(sig) = r.ended_by(st) {
            end_with(sig);
        }
        std::process::exit(exit_code(st));
    }

    fn gm(script: &str) -> Child {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--ignored", "--exact", "secrets::command::tests::as_gm", "--nocapture"]);
        c.env("GM_TEST_SCRIPT", script).stdout(Stdio::null()).stderr(Stdio::null());
        c.process_group(0).spawn().unwrap()
    }

    fn eventually(what: &str, ok: impl Fn() -> bool) {
        for _ in 0..1000 {
            if ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("never: {what}");
    }

    fn send(to: i32, sig: i32) {
        // SAFETY: to a process, or its group, that this test started.
        assert_eq!(unsafe { libc::kill(to, sig) }, 0);
    }

    #[test]
    fn a_signal_reaches_the_command_once_and_gm_waits_for_it() {
        let d = std::env::temp_dir().join(format!("gm-signals-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        for (name, sig) in [("TERM", libc::SIGTERM), ("INT", libc::SIGINT), ("HUP", libc::SIGHUP)] {
            for group in [false, true] {
                let (got, up, end) = (d.join("got"), d.join("up"), d.join("end"));
                for f in [&got, &up, &end] {
                    let _ = std::fs::remove_file(f);
                }
                // Shuts down when told to, and with an exit code of its own.
                let mut p = gm(&format!(
                    "trap 'echo {name} >> {}' {name}; : > {}; while [ ! -e {} ]; do sleep 0.05; done; exit 7",
                    got.display(),
                    up.display(),
                    end.display()
                ));
                eventually("the command starts", || up.exists());
                let pid = p.id() as i32;
                send(if group { -pid } else { pid }, sig);
                eventually("the command gets the signal", || !read(&got).is_empty());
                // Longer than gm takes to decide who else got it.
                std::thread::sleep(WITNESS * 2);
                assert_eq!(read(&got), format!("{name}\n"), "once, group: {group}");
                assert!(p.try_wait().unwrap().is_none(), "gm waits for the command");
                std::fs::write(&end, "").unwrap();
                assert_eq!(p.wait().unwrap().code(), Some(7), "{name}, group: {group}");
            }
            // One that doesn't handle it: both end by it.
            let up = d.join("up");
            std::fs::remove_file(&up).unwrap();
            let mut p = gm(&format!(": > {}; exec sleep 60", up.display()));
            eventually("the command starts", || up.exists());
            send(p.id() as i32, sig);
            assert_eq!(p.wait().unwrap().signal(), Some(sig));
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn a_plain_run_becomes_the_command() {
        let f = std::env::temp_dir().join(format!("gm-becomes-{}", std::process::id()));
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--ignored", "--exact", "secrets::command::tests::as_gm"]).env("GM_TEST_REPLACE", "1");
        c.env("GM_TEST_SCRIPT", format!("echo $$ > {}; exit 7", f.display())).stdout(Stdio::null());
        let mut p = c.spawn().unwrap();
        assert_eq!(p.wait().unwrap().code(), Some(7));
        assert_eq!(std::fs::read_to_string(&f).unwrap().trim(), p.id().to_string());
        std::fs::remove_file(&f).unwrap();
    }

    #[test]
    fn the_exit_code_is_a_shells() {
        let code = |s: &str| exit_code(Command::new("sh").args(["-c", s]).status().unwrap());
        assert_eq!([code("exit 3"), code("kill -KILL $$"), code("kill -TERM $$")], [3, 137, 143]);
        // gm wasn't sent that signal itself, so it ends with the code.
        assert_eq!(gm("kill -TERM $$").wait().unwrap().code(), Some(143));
    }
}
