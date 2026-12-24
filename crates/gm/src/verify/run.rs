//! Running the plan's steps here, as CI runs them, and seeing what they wrote.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use regex::Regex;

use super::expr::runner_os;
use super::{Outcome, Plan, Ran, Step, Vars, narrow};

/// What earlier steps of the job wrote to `$GITHUB_ENV` and `$GITHUB_PATH`, as GitHub passes it
/// to the steps after them: `K=V` lines and `K<<EOF` blocks; directories to put first on PATH.
fn job_env(tmp: &Path, path: &str) -> Vars {
    let mut out = Vars::new();
    let text = std::fs::read_to_string(tmp.join("github_env")).unwrap_or_default();
    let mut it = text.lines();
    while let Some(l) = it.next() {
        if let Some((k, delim)) = l.split_once("<<") {
            let mut v = Vec::new();
            for x in it.by_ref() {
                if x == delim {
                    break;
                }
                v.push(x);
            }
            out.insert(k.to_string(), v.join("\n"));
        } else if let Some((k, v)) = l.split_once('=') {
            out.insert(k.to_string(), v.to_string());
        }
    }
    let dirs: Vec<String> = std::fs::read_to_string(tmp.join("github_path"))
        .unwrap_or_default()
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    if !dirs.is_empty() {
        out.insert("PATH".into(), format!("{}:{path}", dirs.join(":")));
    }
    out
}

/// PATH for the steps: the project's own virtualenv first, as an activated one would be, unless
/// one is active already.
fn step_path(root: &Path) -> String {
    let path = std::env::var("PATH").unwrap_or_default();
    if std::env::var_os("VIRTUAL_ENV").is_some() {
        return path;
    }
    let venvs: Vec<String> = [".venv/bin", "venv/bin"]
        .iter()
        .map(|v| root.join(v))
        .filter(|p| p.is_dir())
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    if venvs.is_empty() { path } else { format!("{}:{path}", venvs.join(":")) }
}

/// The options GitHub starts bash with: `-e` when no shell is named, `-eo pipefail` for
/// `shell: bash`, and a template's own (`bash -el {0}`), a login shell's aside: this machine's
/// profile isn't CI's.
fn bash_options(shell: &str) -> Vec<&'static str> {
    let Some(own) = shell.strip_prefix("bash ") else {
        return if shell.is_empty() { vec!["-e"] } else { vec!["-e", "-o", "pipefail"] };
    };
    let short = |c: char| own.split_whitespace().any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains(c));
    let mut o = Vec::new();
    for (c, flag) in [('e', "-e"), ('u', "-u"), ('x', "-x")] {
        if short(c) {
            o.push(flag);
        }
    }
    if own.contains("pipefail") {
        o.extend(["-o", "pipefail"]);
    }
    o
}

fn run_one(root: &Path, s: &Step, tmp: &Path, timeout: Duration) -> (Option<i32>, bool, String, f64) {
    let t = Instant::now();
    let script = clean_tree_checks(root, &super::repo_checks::script(s));
    let mut c = match s.shell.as_str() {
        "sh" => {
            let mut c = Command::new("sh");
            c.args(["-e", "-c", &format!("exec 2>&1\n{script}")]);
            c
        }
        "python" => {
            let mut c = Command::new("python3");
            c.args(["-c", &script]);
            c
        }
        _ => {
            let mut c = Command::new("bash");
            c.args(["--noprofile", "--norc"]).args(bash_options(&s.shell));
            c.args(["-c", &format!("exec 2>&1\n{script}")]);
            c
        }
    };
    for f in ["GITHUB_OUTPUT", "GITHUB_ENV", "GITHUB_PATH", "GITHUB_STEP_SUMMARY", "GITHUB_STATE"] {
        c.env(f, tmp.join(f.to_lowercase()));
    }
    c.current_dir(root.join(&s.dir))
        .envs(&s.env)
        .env("PATH", step_path(root))
        .envs(job_env(tmp, &step_path(root)))
        .env("CI", "true")
        .env("RUNNER_OS", runner_os())
        .env("RUNNER_TEMP", tmp)
        .env("GITHUB_WORKSPACE", root)
        .env("GITHUB_EVENT_NAME", "pull_request")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            return (
                None,
                false,
                format!("couldn't start {}: {e}", if s.shell.is_empty() { "bash" } else { &s.shell }),
                0.0,
            );
        }
    };
    let out = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut readers = Vec::new();
    for pipe in [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let out = out.clone();
        readers.push(std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut buf = [0u8; 8192];
            while let Ok(n) = pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Ok(mut o) = out.lock() {
                    // Keep the first and the last 4 MiB.
                    let len = o.len();
                    if len > 8 << 20 {
                        o.drain(4 << 20..(4 << 20) + n.min(len - (4 << 20)));
                    }
                    o.extend_from_slice(&buf[..n]);
                }
            }
        }));
    }
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {}
            Err(_) => break None,
        }
        if t.elapsed() > timeout {
            timed_out = true;
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            break child.wait().ok();
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    for r in readers {
        let _ = r.join();
    }
    let text = String::from_utf8_lossy(&out.lock().map(|o| o.clone()).unwrap_or_default()).into_owned();
    (status.and_then(|s| s.code()), timed_out, text, t.elapsed().as_secs_f64())
}

pub(super) static DIFF_CHECK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bgit\s+diff((\s+--[a-z-]+)*\s+--(exit-code|quiet)\b)").unwrap());

/// `git diff --exit-code` after a formatter asks "did the step change anything?" In CI the tree
/// was clean before; here it may hold the change being verified. So it compares against a
/// snapshot of the worktree taken just before the step (`git stash create` writes the snapshot
/// as an object and changes no ref, index or file).
fn clean_tree_checks(root: &Path, script: &str) -> String {
    if !DIFF_CHECK.is_match(script) {
        return script.to_string();
    }
    let snap = crate::git::read_command(root)
        .args(["stash", "create"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "HEAD".into());
    DIFF_CHECK.replace_all(script, |c: &regex::Captures| format!("git diff{} {snap}", &c[1])).into_owned()
}

/// Changed and untracked files with their content hashes, to see what the steps wrote.
fn dirty(root: &Path) -> BTreeMap<String, String> {
    let git = crate::sysdetect::git();
    let out = Command::new(git)
        .arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false", "status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output();
    let Ok(out) = out else { return BTreeMap::new() };
    let mut files: Vec<String> = Vec::new();
    let text = String::from_utf8_lossy(&out.stdout);
    let mut it = text.split('\0');
    while let Some(e) = it.next() {
        if e.len() < 4 {
            continue;
        }
        files.push(e[3..].to_string());
        if e.starts_with('R') || e.starts_with('C') {
            it.next();
        }
    }
    files
        .into_iter()
        .map(|f| {
            let h = std::fs::read(root.join(&f))
                .map(|b| {
                    use std::hash::{Hash, Hasher};
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    b.hash(&mut h);
                    format!("{:x}", h.finish())
                })
                .unwrap_or_else(|_| "deleted".into());
            (f, h)
        })
        .collect()
}

/// Runs the plan's steps. `progress` gets each result as it comes.
/// With `logs`, each step's output is kept there as `<step>.log`.
pub fn run(
    root: &Path,
    plan: Plan,
    timeout: Duration,
    fail_fast: bool,
    logs: Option<&Path>,
    mut progress: impl FnMut(&Step, &Ran),
) -> Outcome {
    let t = Instant::now();
    let tmp = std::env::temp_dir().join(format!("gm-verify-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&tmp);
    let before = dirty(root);
    let mut ran = Vec::new();
    let mut ok = true;
    let mut job = String::new();
    // Flaky tests that don't block, as listed on the default branch (never the change's own list).
    let quarantine = crate::quarantine::trusted(root).0;
    for (i, s) in plan.steps.iter().enumerate().filter(|(_, s)| s.skip.is_none()) {
        // Each job starts with nothing in $GITHUB_ENV and $GITHUB_PATH.
        let this = format!("{}/{}", s.workflow, s.job);
        if this != job {
            for f in ["github_env", "github_path", "github_output", "github_state"] {
                let _ = std::fs::write(tmp.join(f), "");
            }
            job = this;
        }
        let (code, timed_out, text, secs) = run_one(root, s, &tmp, timeout);
        if let Some(d) = logs {
            let _ = std::fs::create_dir_all(d);
            let _ =
                std::fs::write(d.join(format!("{i}.log")), format!("$ {}\n{text}", s.command.as_deref().unwrap_or("")));
        }
        let passed = code == Some(0) && !timed_out;
        let mut r = Ran {
            step: i,
            ok: passed,
            code,
            secs,
            timed_out,
            failing_tests: Vec::new(),
            summary: None,
            quarantined: Vec::new(),
            mismatch: None,
            ran_none: false,
        };
        let cmd = s.command.clone().unwrap_or_default();
        if s.kind == "test" {
            let cwd = root.join(&s.dir);
            let rec = crate::testruns::record(root, &cwd, &cmd, &text, "gm verify");
            if let Some(run) = &rec.run {
                r.failing_tests = run.failed.clone();
            }
        }
        if passed && s.kind == "test" && !narrow::given(s).is_empty() && crate::impact::found_none(&text) {
            let given = narrow::given(s);
            // A runner whose config leaves the files out, next to the step of the config that has them.
            let has = |o: &Step| {
                let its = narrow::given(o);
                o.skip.is_none() && o.kind == "test" && given.iter().all(|f| its.contains(f))
            };
            let other = plan.steps.iter().enumerate().find(|(j, o)| *j != i && has(o));
            r.summary = Some(match other {
                Some((_, o)) => {
                    format!("The runner found no test in the files it was given; `{}` has them too.", o.name)
                }
                None => {
                    r.ran_none = true;
                    r.ok = false;
                    ok &= s.may_fail;
                    format!(
                        "The runner found no test in the files it was given, so these did not run: {}. See that its config includes them.",
                        given.join(", ")
                    )
                }
            });
        }
        if !passed {
            let log = format!(
                "##[group]Run {}\n##[endgroup]\n{text}\n##[error]Process completed with exit code {}.\n",
                cmd.lines().next().unwrap_or(""),
                code.unwrap_or(-1)
            );
            let sum = crate::cifail::summarize(&log, 40);
            if r.failing_tests.is_empty() {
                r.failing_tests = sum.tests.clone();
            }
            r.summary = Some(if timed_out {
                format!("Stopped after {} s.\n{}", timeout.as_secs(), sum.text)
            } else {
                sum.text
            });
            if let Some(why) = (!timed_out).then(|| super::host::failed_for(&text)).flatten() {
                // This machine lacks what CI's runner has: not the change's fault.
                r.summary = Some(format!("{why}\n{}", r.summary.take().unwrap_or_default()));
                r.mismatch = Some(why);
            } else if s.kind == "test" && !timed_out && quarantine.covers(&r.failing_tests, &sum.broken) {
                r.ok = true;
                r.quarantined = r.failing_tests.clone();
                r.summary = Some(format!(
                    "Only quarantined tests failed, so the step counts as passed:{}",
                    quarantine.note(&r.failing_tests)
                ));
            } else if !s.may_fail {
                ok = false;
            }
        }
        progress(s, &r);
        ran.push(r);
        if !ok && fail_fast {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&tmp);
    let after = dirty(root);
    let wrote: Vec<String> = after
        .iter()
        .filter(|(f, h)| before.get(*f) != Some(*h))
        .map(|(f, _)| f.clone())
        .chain(before.keys().filter(|f| !after.contains_key(*f)).cloned())
        .collect();
    Outcome { plan, ran, ok, secs: t.elapsed().as_secs_f64(), wrote }
}
