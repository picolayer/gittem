//! Running git in the user's repositories. Every command is non-interactive (no prompts, nothing
//! on stdin), starts no fsmonitor daemon, and prints paths unquoted. Reads also take no optional
//! locks, so they never race the user's own git for the index.

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

/// git in `dir`, set up as above; for commands that change the repository, and for ones that
/// need their own stdin or stdout.
pub fn command(dir: &Path) -> Command {
    let mut c = Command::new(crate::sysdetect::git());
    // core.fsmonitor=false: a repository with fsmonitor on would start a monitor daemon in every
    // checkout git runs in; the hub's own watcher already sees the changes.
    c.arg("-C")
        .arg(dir)
        .args(["-c", "core.fsmonitor=false", "-c", "core.quotepath=off"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    c
}

/// git in `dir` for reading: no index refresh or other optional write on the side.
pub fn read_command(dir: &Path) -> Command {
    let mut c = command(dir);
    c.env("GIT_OPTIONAL_LOCKS", "0");
    c
}

/// What a read printed, when it succeeded.
pub fn read(dir: &Path, args: &[&str]) -> Option<String> {
    stdout(read_command(dir), args).ok()
}

/// What a read printed, without the whitespace around it (one line, usually), when it succeeded.
pub fn read_trimmed(dir: &Path, args: &[&str]) -> Option<String> {
    read(dir, args).map(|s| s.trim().to_string())
}

/// What a read printed, or why it failed in git's words.
pub fn try_read(dir: &Path, args: &[&str]) -> Result<String> {
    stdout(read_command(dir), args)
}

/// Run a command that may change the repository: what it printed, or why it failed in git's words.
pub fn run(dir: &Path, args: &[&str]) -> Result<String> {
    stdout(command(dir), args)
}

fn stdout(mut c: Command, args: &[&str]) -> Result<String> {
    let o = c.args(args).output().context("running git")?;
    if !o.status.success() {
        bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_says_why_it_failed() {
        let dir = std::env::temp_dir().join(format!("gm-git-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q", "-b", "main"]).unwrap();
        assert_eq!(read_trimmed(&dir, &["symbolic-ref", "--short", "HEAD"]).as_deref(), Some("main"));
        assert_eq!(read(&dir, &["rev-parse", "--verify", "-q", "HEAD"]), None, "no commits yet");
        let e = try_read(&dir, &["rev-parse", "--verify", "HEAD"]).unwrap_err().to_string();
        assert!(e.starts_with("git rev-parse --verify HEAD: fatal:"), "{e}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
