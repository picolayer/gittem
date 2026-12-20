//! Running git in the user's repositories. Every command is non-interactive (no prompts, nothing
//! on stdin), starts no fsmonitor daemon, and prints paths unquoted. Reads also take no optional
//! locks, so they never race the user's own git for the index. Inside [`memoized`], a read repeated
//! with the same arguments answers from the first.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};

type Memo = HashMap<(PathBuf, Vec<String>), Result<String, String>>;

thread_local! {
    static MEMO: RefCell<Option<Memo>> = const { RefCell::new(None) };
}

/// Run `f` with this thread's reads remembered until it returns. The context engine asks for the
/// same refs from several places while it answers one hook (the base, the default branch, the
/// remote), and a git process costs milliseconds; a hook's answer is too short for the answers to
/// change under it. A write ([`run`]) forgets them.
pub fn memoized<T>(f: impl FnOnce() -> T) -> T {
    struct Forget(bool);
    impl Drop for Forget {
        fn drop(&mut self) {
            if self.0 {
                MEMO.with(|m| *m.borrow_mut() = None);
            }
        }
    }
    let outermost = MEMO.with(|m| {
        let mut m = m.borrow_mut();
        m.is_none().then(|| *m = Some(HashMap::new())).is_some()
    });
    let _forget = Forget(outermost);
    f()
}

fn read_memoized(dir: &Path, args: &[&str]) -> Result<String> {
    let key = || (dir.to_path_buf(), args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    let known = MEMO.with(|m| m.borrow().as_ref().map(|m| m.get(&key()).cloned()));
    match known {
        None => stdout(read_command(dir), args),
        Some(Some(r)) => r.map_err(|e| anyhow!(e)),
        Some(None) => {
            let r = stdout(read_command(dir), args).map_err(|e| e.to_string());
            MEMO.with(|m| {
                if let Some(m) = m.borrow_mut().as_mut() {
                    m.insert(key(), r.clone());
                }
            });
            r.map_err(|e| anyhow!(e))
        }
    }
}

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
    read_memoized(dir, args).ok()
}

/// What a read printed, without the whitespace around it (one line, usually), when it succeeded.
pub fn read_trimmed(dir: &Path, args: &[&str]) -> Option<String> {
    read(dir, args).map(|s| s.trim().to_string())
}

/// What a read printed, or why it failed in git's words.
pub fn try_read(dir: &Path, args: &[&str]) -> Result<String> {
    read_memoized(dir, args)
}

/// Run a command that may change the repository: what it printed, or why it failed in git's words.
pub fn run(dir: &Path, args: &[&str]) -> Result<String> {
    MEMO.with(|m| {
        if let Some(m) = m.borrow_mut().as_mut() {
            m.clear();
        }
    });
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

    #[test]
    fn memoized_reads_are_read_once_and_forgotten_after() {
        let dir = std::env::temp_dir().join(format!("gm-git-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        run(&dir, &["init", "-q", "-b", "main"]).unwrap();
        let branch = || read_trimmed(&dir, &["symbolic-ref", "--short", "HEAD"]);
        memoized(|| {
            assert_eq!(branch().as_deref(), Some("main"));
            // Changed behind git's back (not through `run`): the remembered answer stands.
            std::fs::write(dir.join(".git/HEAD"), "ref: refs/heads/other\n").unwrap();
            assert_eq!(branch().as_deref(), Some("main"));
            // A nested scope shares the outer one's answers.
            memoized(|| assert_eq!(branch().as_deref(), Some("main")));
            assert_eq!(branch().as_deref(), Some("main"), "the inner scope forgets nothing");
            // A write forgets.
            run(&dir, &["symbolic-ref", "HEAD", "refs/heads/third"]).unwrap();
            assert_eq!(branch().as_deref(), Some("third"));
        });
        run(&dir, &["symbolic-ref", "HEAD", "refs/heads/main"]).unwrap();
        assert_eq!(branch().as_deref(), Some("main"), "outside the scope, git is asked");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
