//! Running failing tests again on the base (`gm failures --baseline`): on a snapshot of the commit
//! the change started from, kept outside the repository under `~/.gittem/base`, with the
//! checkout's installed dependencies linked in. The run joins the repository's test runs as a run
//! on that unchanged commit, which is what labels a test `base` or `introduced`.
//!
//! Only the failing tests run when the command's runner is known (pytest, `go test`, `cargo test`,
//! vitest, jest); otherwise the command runs whole. A run that would see this change's code
//! anyway (a `node_modules` link into a workspace package the change edits) is refused.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::Base;
use crate::testruns::Run;

/// A run on the base.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Ran {
    pub commit: String,
    pub command: String,
    /// Where it ran: inside the snapshot.
    pub dir: PathBuf,
    /// None when it was stopped at the time limit.
    pub exit: Option<i32>,
    pub secs: f64,
    /// Whether it ran only the failing tests, or the command whole.
    pub narrowed: bool,
    /// The run said which tests failed and passed, and was kept.
    pub recorded: bool,
}

/// Run `tests` (failing in `from`) on the base commit, and keep the run with the repository's.
pub fn run_on_base(root: &Path, base: &Base, from: &Run, tests: &[String], limit: Duration) -> anyhow::Result<Ran> {
    let canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    anyhow::ensure!(
        !from.cmd.contains(&*canon.to_string_lossy()) && !from.cmd.contains(&*root.to_string_lossy()),
        "`{}` names this checkout's own folder, so it would run here instead of on the base",
        from.cmd
    );
    if let Some(why) = sees_the_change(root, &base.commit) {
        anyhow::bail!("can't run them on the base: {why}");
    }
    let (command, cwd, narrowed) = narrow(from, tests);
    let snap = crate::diagnostics::snapshot_in(root, &base.commit, "tests", false)?;
    let dir = if cwd.is_empty() { snap.clone() } else { snap.join(&cwd) };
    anyhow::ensure!(dir.is_dir(), "`{cwd}` isn't a folder on the base commit");
    // A `cd` in it may lead out of the snapshot, to code that isn't the base's.
    let inside = |d: PathBuf| snap.canonicalize().is_ok_and(|s| d.starts_with(s));
    anyhow::ensure!(
        crate::testruns::folder::of(&command, &dir).is_some_and(inside),
        "it isn't sure that `{command}` would run in the snapshot of the base"
    );
    let mut c = Command::new("sh");
    c.arg("-c")
        .arg(format!("exec 2>&1\n{command}"))
        .current_dir(&dir)
        .env("GITTEM_BASELINE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped());
    let paths = python_paths(&canon, &snap);
    if !paths.is_empty() {
        let mut all: Vec<PathBuf> = paths;
        if let Some(old) = std::env::var_os("PYTHONPATH") {
            all.extend(std::env::split_paths(&old));
        }
        c.env("PYTHONPATH", std::env::join_paths(all)?);
    }
    if from.runner == "cargo" {
        c.env("CARGO_TARGET_DIR", crate::diagnostics::base_dir(root).join("target"));
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut c, 0);
    let t0 = Instant::now();
    let mut child = c.spawn()?;
    let mut out = child.stdout.take().ok_or_else(|| anyhow::anyhow!("no output"))?;
    let reader = std::thread::spawn(move || {
        let mut kept = Vec::new();
        let mut buf = [0u8; 16384];
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > 8 << 20 {
                kept.drain(..kept.len() - (4 << 20));
            }
        }
        kept
    });
    let exit = loop {
        if let Some(s) = child.try_wait()? {
            break s.code();
        }
        if t0.elapsed() > limit {
            #[cfg(unix)]
            let _ = Command::new("kill").args(["-TERM", &format!("-{}", child.id())]).status();
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let output = String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned();
    let rec = crate::testruns::record_clean(root, &snap, &base.commit, &dir, &command, &output, super::BASELINE);
    Ok(Ran {
        commit: base.commit.clone(),
        command,
        dir,
        exit,
        secs: t0.elapsed().as_secs_f64(),
        narrowed,
        recorded: rec.run.is_some(),
    })
}

/// A word for `sh`.
fn quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-:=@+,".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// `path` (repository-relative) as seen from `cwd` (repository-relative).
fn from_cwd(cwd: &str, path: &str) -> String {
    if cwd.is_empty() {
        return path.to_string();
    }
    if let Some(rest) = path.strip_prefix(&format!("{cwd}/")) {
        return rest.to_string();
    }
    format!("{}{path}", "../".repeat(cwd.split('/').count()))
}

/// The command to run the failing `tests` of `run` again, the folder to run it in, and whether it
/// runs only them.
pub(super) fn narrow(run: &Run, tests: &[String]) -> (String, String, bool) {
    let mut cwd: Vec<String> = run.cwd.split('/').filter(|s| !s.is_empty()).map(String::from).collect();
    let whole = (run.cmd.clone(), run.cwd.clone(), false);
    let segments: Vec<&str> = run.cmd.split("&&").flat_map(|s| s.split(';')).map(str::trim).collect();
    for seg in segments {
        let words: Vec<&str> = seg.split_whitespace().collect();
        if words.first() == Some(&"cd") {
            for part in words.get(1).copied().unwrap_or("").trim_matches(|c| c == '"' || c == '\'').split('/') {
                match part {
                    "" | "." => {}
                    ".." => {
                        cwd.pop();
                    }
                    p => cwd.push(p.to_string()),
                }
            }
            continue;
        }
        let here = cwd.join("/");
        let is = |w: &str, name: &str| w.rsplit('/').next() == Some(name);
        // pytest: the command up to `pytest`, with the failing tests (every parameter of each).
        if let Some(i) = words.iter().position(|w| is(w, "pytest") || is(w, "py.test")) {
            let mut ids: Vec<String> = Vec::new();
            for t in tests {
                let id = quote(&from_cwd(&here, t.split('[').next().unwrap_or(t)));
                if !ids.contains(&id) {
                    ids.push(id);
                }
            }
            return (format!("{} -p no:cacheprovider -rA {}", words[..=i].join(" "), ids.join(" ")), here, true);
        }
        // go test: each package once, the tests by name.
        if let Some(i) = words.windows(2).position(|w| w[0] == "go" && w[1] == "test") {
            let (mut pkgs, mut names): (Vec<&str>, Vec<&str>) = (Vec::new(), Vec::new());
            for t in tests {
                if let Some((p, n)) = t.rsplit_once('.') {
                    if !pkgs.contains(&p) {
                        pkgs.push(p);
                    }
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
            }
            let env: Vec<&str> = words[..i].iter().copied().filter(|w| w.contains('=')).collect();
            let cmd = format!(
                "{} go test -count=1 -run {} {}",
                env.join(" "),
                quote(&format!("^({})$", names.join("|"))),
                pkgs.join(" ")
            );
            return (cmd.trim().to_string(), here, true);
        }
        // cargo test: the same packages, the tests by exact name (without the crate's).
        if let Some(i) = words.iter().position(|w| *w == "cargo") {
            if !matches!(words.get(i + 1), Some(&"test" | &"nextest")) {
                continue;
            }
            let mut keep: Vec<&str> = vec!["cargo", "test"];
            let mut it = words[i + 2..].iter().take_while(|w| **w != "--");
            while let Some(w) = it.next() {
                match *w {
                    "-p" | "--package" | "--features" | "-F" | "--manifest-path" => {
                        keep.push(w);
                        if let Some(v) = it.next() {
                            keep.push(v);
                        }
                    }
                    "--workspace" | "--all-features" | "--no-default-features" | "--release" => keep.push(w),
                    _ if w.starts_with("--package=") || w.starts_with("--features=") => keep.push(w),
                    _ => {}
                }
            }
            let names: Vec<String> =
                tests.iter().map(|t| quote(t.split_once("::").map(|(_, n)| n).unwrap_or(t))).collect();
            return (format!("{} -- --exact {}", keep.join(" "), names.join(" ")), here, true);
        }
        // vitest, jest: the files the failing tests are in, once, never in watch mode.
        if let Some(i) = words.iter().position(|w| is(w, "vitest") || is(w, "jest")) {
            let mut files: Vec<String> = Vec::new();
            for t in tests {
                let f = from_cwd(&here, t.split_once(" > ").map(|(f, _)| f).unwrap_or(t));
                if !files.contains(&f) {
                    files.push(f);
                }
            }
            let mut head: Vec<&str> = words[..=i].to_vec();
            if is(words[i], "vitest") {
                head.push("run");
            }
            let files: Vec<String> = files.iter().map(|f| quote(f)).collect();
            return (format!("{} {}", head.join(" "), files.join(" ")), here, true);
        }
    }
    whole
}

/// Why a run on the snapshot would see this change's code anyway, when it would: dependency
/// folders are links to the checkout's, and a workspace package linked from them is the
/// checkout's own folder.
fn sees_the_change(root: &Path, commit: &str) -> Option<String> {
    let changed: Vec<String> = crate::git::read(root, &["diff", "--name-only", "--no-renames", commit])
        .unwrap_or_default()
        .lines()
        .chain(crate::git::read(root, &["ls-files", "--others", "--exclude-standard"]).unwrap_or_default().lines())
        .map(String::from)
        .collect();
    if changed.is_empty() {
        return None;
    }
    let canon = root.canonicalize().ok()?;
    // The same folders the snapshot links dependencies from.
    let folders = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(false)
        .max_depth(Some(4))
        .filter_entry(|e| {
            !matches!(e.file_name().to_str(), Some("node_modules" | ".venv" | ".git" | "target" | "bin" | "obj"))
        })
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_dir()));
    for nm in folders.map(|e| e.path().join("node_modules")) {
        let Ok(rd) = std::fs::read_dir(&nm) else { continue };
        let mut entries: Vec<PathBuf> = Vec::new();
        for e in rd.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with('@') {
                entries.extend(std::fs::read_dir(&p).into_iter().flatten().flatten().map(|x| x.path()));
            } else {
                entries.push(p);
            }
        }
        for p in entries {
            if !p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
                continue;
            }
            let Ok(target) = p.canonicalize() else { continue };
            let Ok(rel) = target.strip_prefix(&canon) else { continue };
            let rel = rel.to_string_lossy().replace('\\', "/");
            if rel.contains("node_modules") || rel.is_empty() {
                continue;
            }
            if let Some(f) = changed.iter().find(|f| f.starts_with(&format!("{rel}/"))) {
                return Some(format!(
                    "`{}` links to `{rel}`, which this change edits (`{f}`), so the base run would use the changed code",
                    p.strip_prefix(root).unwrap_or(&p).display()
                ));
            }
        }
    }
    None
}

/// Folders of the checkout that its Python environment imports from (editable installs), as
/// they are in the snapshot: put first on the path so the base's code is what's imported.
fn python_paths(canon: &Path, snap: &Path) -> Vec<PathBuf> {
    static FINDER: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"'[^']+'\s*:\s*'([^']+)'").unwrap());
    let mut out: Vec<PathBuf> = Vec::new();
    let mut add = |p: &Path| {
        if let Ok(rel) = p.strip_prefix(canon) {
            let s = snap.join(rel);
            if !out.contains(&s) {
                out.push(s);
            }
        }
    };
    let lib = canon.join(".venv/lib");
    let sites: Vec<PathBuf> = std::fs::read_dir(&lib)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("site-packages"))
        .chain(std::iter::once(canon.join(".venv/Lib/site-packages")))
        .filter(|p| p.is_dir())
        .collect();
    for site in sites {
        for e in std::fs::read_dir(&site).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(text) = std::fs::read_to_string(e.path()) else { continue };
            if name.ends_with(".pth") {
                for l in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("import ")) {
                    add(Path::new(l));
                }
            } else if name.starts_with("__editable__") && name.ends_with(".py") {
                for c in FINDER.captures_iter(&text) {
                    if let Some(parent) = Path::new(&c[1]).parent() {
                        add(parent);
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cmd: &str, cwd: &str, runner: &str) -> Run {
        Run { cmd: cmd.into(), cwd: cwd.into(), runner: runner.into(), ..Default::default() }
    }

    #[test]
    fn narrows_a_test_command_to_the_failing_tests() {
        let (c, cwd, n) = narrow(
            &run("cd app && uv run pytest -n 4 tests", "", "pytest"),
            &[
                "app/tests/test_a.py::test_x[1]".into(),
                "app/tests/test_a.py::test_x[2]".into(),
                "lib/t.py::test_y".into(),
            ],
        );
        assert_eq!(
            (c.as_str(), cwd.as_str(), n),
            ("uv run pytest -p no:cacheprovider -rA tests/test_a.py::test_x ../lib/t.py::test_y", "app", true)
        );
        let (c, _, _) = narrow(&run("go test ./...", "", "go"), &["m/calc.TestAdd".into(), "m/str.TestCut".into()]);
        assert_eq!(c, "go test -count=1 -run '^(TestAdd|TestCut)$' m/calc m/str");
        let (c, _, _) =
            narrow(&run("cargo test -p gm --all-features history", "", "cargo"), &["gm::history::tests::reads".into()]);
        assert_eq!(c, "cargo test -p gm --all-features -- --exact history::tests::reads");
        let (c, cwd, _) = narrow(
            &run("pnpm exec vitest src/b -t adds", "web", "vitest"),
            &["web/src/b.test.ts > math > adds".into()],
        );
        assert_eq!((c.as_str(), cwd.as_str()), ("pnpm exec vitest run src/b.test.ts", "web"));
        // An unknown runner: the command whole, where it ran.
        assert_eq!(
            narrow(&run("make check", "sub", "pytest"), &["x".into()]),
            ("make check".into(), "sub".into(), false)
        );
    }
}
