//! `gm ext guard`: the parent of every extension process, in a process group of its own. When the
//! gm that started it goes away, even killed outright, the guard stops the whole group. So an
//! extension that hangs, or started programs of its own, isn't left behind.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result};

/// How long a group gets between being asked to stop and being killed.
#[cfg(unix)]
const GRACE: Duration = Duration::from_secs(3);

/// Run `command` in `dir` and exit as it does.
pub async fn run(dir: Option<PathBuf>, command: &[String]) -> Result<i32> {
    let (program, args) = command.split_first().context("no command")?;
    let mut c = tokio::process::Command::new(program);
    c.args(args).stdin(Stdio::inherit()).stdout(Stdio::inherit()).stderr(Stdio::inherit());
    if let Some(d) = dir {
        c.current_dir(d);
    }
    #[cfg(unix)]
    // SAFETY: getppid takes nothing and can't fail.
    let parent = unsafe { libc::getppid() };
    // Before the child starts: a stop that comes in between must not end only the guard.
    #[cfg(unix)]
    let mut stop = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut child = c.spawn().with_context(|| format!("starting {program}"))?;
    #[cfg(not(unix))]
    return Ok(child.wait().await?.code().unwrap_or(1));
    #[cfg(unix)]
    {
        let mut look = tokio::time::interval(Duration::from_millis(500));
        loop {
            tokio::select! {
                done = child.wait() => return Ok(done?.code().unwrap_or(1)),
                _ = stop.recv() => break,
                _ = look.tick() => {
                    // SAFETY: as above. A dead parent's children get another one.
                    if unsafe { libc::getppid() } != parent {
                        break;
                    }
                }
            }
        }
        // SAFETY: signals to our own process group, which is made of what this guard started.
        unsafe { libc::kill(0, libc::SIGTERM) };
        let _ = tokio::time::timeout(GRACE, child.wait()).await;
        unsafe { libc::kill(0, libc::SIGKILL) };
        Ok(1)
    }
}
