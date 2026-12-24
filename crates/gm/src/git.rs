//! Running git in the user's repositories. Every command is non-interactive (no prompts, nothing
//! on stdin), starts no fsmonitor daemon, and prints what it prints by default, whatever the
//! user's own settings make of it ([`PLAIN`]). Reads also take no optional locks, so they never
//! race the user's own git for the index. Inside [`memoized`], a read repeated with the same
//! arguments answers from the first.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};

/// Settings people keep in their `~/.gitconfig` that change what git prints, back at the values
/// the parsers here are written for. Without them, `diff.noprefix` alone left every diff without a
/// file name, so no conflict was found and no test was affected.
const PLAIN: &[&str] = &[
    // A repository with fsmonitor on would start a monitor daemon in every checkout git runs in;
    // the hub's own watcher already sees the changes.
    "core.fsmonitor=false",
    "core.quotepath=off",
    "diff.noprefix=false",
    "diff.mnemonicPrefix=false",
    "diff.srcPrefix=a/",
    "diff.dstPrefix=b/",
    "diff.interHunkContext=0",
    "diff.relative=false",
    "diff.renames=true",
    "diff.submodule=short",
    "color.ui=false",
    "color.diff=false",
    "color.status=false",
    "color.branch=false",
    "color.grep=false",
    "column.ui=never",
    "grep.column=false",
    "grep.fullName=false",
    "log.showSignature=false",
    "log.follow=false",
    "status.showUntrackedFiles=normal",
];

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
    c.arg("-C").arg(dir);
    for set in PLAIN {
        c.args(["-c", set]);
    }
    c.env("GIT_TERMINAL_PROMPT", "0").env_remove("GIT_DIFF_OPTS").stdin(Stdio::null());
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
    // The user's own diff program (`diff.external`, `GIT_EXTERNAL_DIFF`, a driver named in
    // `.gitattributes`) prints for people, and no setting turns it off.
    match args.iter().position(|a| !a.starts_with('-')).filter(|&i| args[i] == "diff") {
        Some(i) => c.args(&args[..=i]).args(["--no-ext-diff", "--no-textconv"]).args(&args[i + 1..]),
        None => c.args(args),
    };
    let o = c.output().context("running git")?;
    if !o.status.success() {
        bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// The path on a `--- a/…` or `+++ b/…` line of `git diff`, after the marker and with `prefix`
/// (`a/` or `b/`) taken off: `None` for `/dev/null`. Git ends the line with a tab when the name
/// has a space, and C-quotes a name with a quote, a backslash or a control character.
pub fn diff_path(rest: &str, prefix: &str) -> Option<String> {
    let rest = rest.strip_suffix('\t').unwrap_or(rest);
    let name = match rest.strip_prefix('"').and_then(|r| r.strip_suffix('"')) {
        Some(q) => c_unquote(q),
        None => rest.to_string(),
    };
    name.strip_prefix(prefix).map(String::from)
}

/// Undoes git's C quoting of a path: `\"`, `\\`, `\t`, `\n` and octal bytes (`\303\251`).
fn c_unquote(q: &str) -> String {
    let b = q.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'\\' || i + 1 == b.len() {
            out.push(b[i]);
            i += 1;
            continue;
        }
        let c = b[i + 1];
        let octal = b.get(i + 1..i + 4).filter(|d| d.iter().all(|x| (b'0'..=b'7').contains(x)));
        if let Some(d) = octal {
            out.push((d[0] - b'0') * 64 + (d[1] - b'0') * 8 + (d[2] - b'0'));
            i += 4;
            continue;
        }
        out.push(match c {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'a' => 7,
            b'b' => 8,
            b'f' => 12,
            b'v' => 11,
            other => other,
        });
        i += 2;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn diff_paths_with_spaces_and_quotes() {
        use super::diff_path;
        assert_eq!(diff_path("b/app/new file.py\t", "b/").as_deref(), Some("app/new file.py"));
        assert_eq!(diff_path("b/src/main.rs", "b/").as_deref(), Some("src/main.rs"));
        assert_eq!(diff_path("/dev/null", "b/"), None);
        assert_eq!(diff_path(r#""b/say \"hi\".txt""#, "b/").as_deref(), Some(r#"say "hi".txt"#));
        assert_eq!(diff_path(r#""a/caf\303\251\tx""#, "a/").as_deref(), Some("café\tx"));
    }

    use super::*;

    #[test]
    fn the_users_settings_change_nothing_that_is_read() {
        let dir = std::env::temp_dir().join(format!("gm-git-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let commit = |m: &str| {
            run(&dir, &["add", "-A"]).unwrap();
            run(&dir, &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-qm", m]).unwrap();
        };
        let text = |a: &str, b: &str| format!("one\n{a}\nthree\nfour\n{b}\nsix\n");
        run(&dir, &["init", "-q", "-b", "main"]).unwrap();
        std::fs::write(dir.join("loans.py"), text("two", "five")).unwrap();
        std::fs::write(dir.join("old name.py"), text("a", "b")).unwrap();
        std::fs::write(dir.join(".gitattributes"), "*.py diff=shout\n").unwrap();
        commit("first");
        std::fs::write(dir.join("loans.py"), text("2", "5")).unwrap();
        run(&dir, &["mv", "old name.py", "new name.py"]).unwrap();
        commit("second");
        std::fs::write(dir.join("loans.py"), text("two!", "five!")).unwrap();
        std::fs::write(dir.join("untracked.py"), "x = 1\n").unwrap();
        let reads: &[&[&str]] = &[
            &["diff", "HEAD"],
            &["diff", "-U0", "--no-renames", "HEAD~1"],
            &["diff", "-U0", "--relative", "HEAD~1", "HEAD"],
            &["diff", "--name-status", "-z", "HEAD~1"],
            &["show", "-U0", "--no-ext-diff", "--no-textconv", "--format=%x1e%H", "HEAD"],
            &["log", "--format=%H %s", "--", "new name.py"],
            &["status", "--porcelain"],
            &["branch", "--show-current"],
            &["grep", "-n", "five"],
        ];
        let all = || reads.iter().map(|a| try_read(&dir, a).unwrap()).collect::<Vec<_>>();
        let plain = all();
        assert!(plain[0].contains("+++ b/loans.py"), "{}", plain[0]);
        for (k, v) in [
            ("diff.noprefix", "true"),
            ("diff.mnemonicPrefix", "true"),
            ("diff.srcPrefix", "x/"),
            ("diff.dstPrefix", "y/"),
            ("diff.external", "echo"),
            ("diff.shout.command", "echo"),
            ("diff.shout.textconv", "tr a-z A-Z <"),
            ("diff.context", "9"),
            ("diff.interHunkContext", "9"),
            ("diff.renames", "false"),
            ("color.ui", "always"),
            ("color.diff", "always"),
            ("color.grep", "always"),
            ("column.ui", "always"),
            ("grep.column", "true"),
            ("log.showSignature", "true"),
            ("log.follow", "true"),
            ("status.showUntrackedFiles", "no"),
        ] {
            run(&dir, &["config", k, v]).unwrap();
            for ((was, is), args) in plain.iter().zip(all()).zip(reads) {
                assert_eq!(*was, is, "{k}={v}: git {}", args.join(" "));
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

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
