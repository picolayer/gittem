//! Shell command lines, read as a POSIX shell would: the searches, test runs and file reads
//! in them.

use std::path::{Path, PathBuf};

use super::absolute;

/// The one file a shell command reads (`cat`, `sed -n`, `head`, `tail`, `nl`, `bat`), after any
/// `cd` before it. None when it reads several, or none that exists.
pub(super) fn read_target(cmd: &str, cwd: &Path) -> Option<String> {
    let mut dir = cwd.to_path_buf();
    for words in commands(cmd) {
        let w: Vec<&str> =
            words.iter().map(String::as_str).skip_while(|x| x.contains('=') && !x.starts_with('-')).collect();
        let Some(prog) = w.first().map(|p| p.rsplit('/').next().unwrap_or(p)) else { continue };
        if prog == "cd" {
            if let Some(d) = w.get(1) {
                dir = dir.join(d);
            }
            continue;
        }
        if !matches!(prog, "cat" | "head" | "tail" | "nl" | "sed" | "bat" | "less") {
            continue;
        }
        let files: Vec<PathBuf> =
            w[1..].iter().filter(|a| !a.starts_with('-')).map(|a| dir.join(a)).filter(|p| p.is_file()).collect();
        if let [one] = files.as_slice() {
            return Some(one.canonicalize().unwrap_or_else(|_| one.clone()).to_string_lossy().into_owned());
        }
        return None;
    }
    None
}

/// The pattern of a search run through the shell: the first `rg`, `grep`, `egrep`, `fgrep`,
/// `ag`, `ack` or `git grep` in the command line. None for any other command.
#[cfg(test)]
fn search_pattern(cmd: &str) -> Option<String> {
    shell_search(cmd).map(|(p, _)| p)
}

/// Whether a path a search names is in the repository the session works in. A search of files
/// elsewhere (notes in /tmp, another checkout) is about them, not about this code.
fn in_repo(cwd: &Path, p: &str) -> bool {
    let abs = absolute(cwd, p);
    if abs.starts_with(&*cwd.to_string_lossy()) && !p.split('/').any(|s| s == "..") {
        return true;
    }
    let top = crate::git::read_command(cwd)
        .args(["rev-parse", "--show-toplevel"])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
    // `..` resolved first: a path that doesn't exist can't be canonicalized.
    let canon = |s: &str| {
        let mut out = PathBuf::new();
        for c in Path::new(s).components() {
            match c {
                std::path::Component::ParentDir => {
                    out.pop();
                }
                std::path::Component::CurDir => {}
                c => out.push(c),
            }
        }
        std::fs::canonicalize(&out).unwrap_or(out)
    };
    top.is_some_and(|t| canon(&abs).starts_with(canon(&t)))
}

/// A search that names only paths outside the repository: nothing to say about it.
pub(super) fn elsewhere(cwd: &Path, paths: &[String]) -> bool {
    !paths.is_empty() && !paths.iter().any(|p| in_repo(cwd, p))
}

/// A shell search's pattern and the paths it searches (none: the current folder).
pub(super) fn shell_search(cmd: &str) -> Option<(String, Vec<String>)> {
    for (piped, words) in piped_commands(cmd) {
        if piped {
            continue; // it filters the output of the command before it
        }
        let mut w = words.iter().map(String::as_str).skip_while(|x| x.contains('=') && !x.starts_with('-')).peekable();
        let Some(prog) = w.next() else { continue };
        let prog = prog.rsplit('/').next().unwrap_or(prog);
        let args: Vec<&str> = match prog {
            "rg" | "grep" | "egrep" | "fgrep" | "ag" | "ack" => w.collect(),
            "git" => {
                let rest: Vec<&str> = w.collect();
                match rest.iter().position(|x| *x == "grep") {
                    Some(i) => rest[i + 1..].to_vec(),
                    None => continue,
                }
            }
            _ => continue,
        };
        // Options that take a value as the next word.
        let value: &[&str] = &[
            "-g",
            "--glob",
            "--iglob",
            "-t",
            "--type",
            "-T",
            "--type-not",
            "-A",
            "-B",
            "-C",
            "--context",
            "--after-context",
            "--before-context",
            "-m",
            "--max-count",
            "-f",
            "--file",
            "--max-depth",
            "-M",
            "--max-columns",
            "-j",
            "--threads",
            "--include",
            "--exclude",
            "--exclude-dir",
            "--ignore-file",
            "--color",
            "--colors",
            "--encoding",
            "--sort",
            "--sortr",
        ];
        let rg = prog == "rg"; // rg -r is --replace and -E --encoding; grep's are flags
        let (mut pattern, mut positional) = (None, Vec::new());
        let mut i = 0;
        let mut options = true;
        while i < args.len() {
            let a = args[i];
            if options && a == "--" {
                options = false;
            } else if options && (a == "-e" || a == "--regexp") {
                pattern = pattern.or(args.get(i + 1).map(|s| s.to_string()));
                i += 1;
            } else if let Some(p) = a.strip_prefix("--regexp=").filter(|_| options) {
                pattern = pattern.or(Some(p.to_string()));
            } else if options && a.starts_with('-') && a.len() > 1 {
                let takes = value.contains(&a) || (rg && matches!(a, "-r" | "--replace" | "-E"));
                i += usize::from(takes);
            } else {
                positional.push(a.to_string());
            }
            i += 1;
        }
        // Without -e the first word is the pattern; the rest are paths.
        let pattern = match pattern {
            Some(p) => p,
            None if !positional.is_empty() => positional.remove(0),
            None => return None,
        };
        return Some((pattern, positional));
    }
    None
}

/// Whether a command line runs tests: a test runner, or a package manager's or build tool's test
/// command, anywhere in it.
pub(crate) fn is_test_command(cmd: &str) -> bool {
    commands(cmd).iter().any(|words| {
        let w: Vec<&str> =
            words.iter().map(String::as_str).skip_while(|x| x.contains('=') && !x.starts_with('-')).collect();
        let base = |i: usize| w.get(i).map(|p| p.rsplit('/').next().unwrap_or(p)).unwrap_or("");
        // Wrappers: `uv run pytest`, `python -m pytest`, `npx vitest`, `bundle exec rspec`, `gm run -- …`.
        let mut i = 0;
        loop {
            match (base(i), base(i + 1)) {
                ("uv" | "poetry" | "pdm" | "hatch" | "rye" | "pipenv", "run") | ("bundle", "exec") => i += 2,
                ("timeout", d) if d.starts_with(|c: char| c.is_ascii_digit()) => i += 2,
                ("npx" | "bunx" | "pnpx" | "time" | "nice" | "env", _) => i += 1,
                ("gm", "run") => i += if base(i + 2) == "--" { 3 } else { 2 },
                (p, "-m") if p.starts_with("python") => i += 2,
                _ => break,
            }
            if i >= w.len() {
                return false;
            }
        }
        let (a, b, c) = (base(i), base(i + 1), base(i + 2));
        matches!(
            a,
            "pytest"
                | "py.test"
                | "jest"
                | "vitest"
                | "mocha"
                | "ava"
                | "rspec"
                | "phpunit"
                | "tox"
                | "nox"
                | "unittest"
                | "ctest"
                | "nextest"
        ) || (matches!(a, "cargo") && matches!(b, "test" | "nextest"))
            || (matches!(
                a,
                "go" | "dotnet" | "deno" | "bun" | "mix" | "swift" | "gradle" | "./gradlew" | "mvn" | "sbt" | "zig"
            ) && b == "test")
            || (matches!(a, "npm" | "pnpm" | "yarn")
                && (b == "test" || b == "t" || (b == "run" && c.starts_with("test")) || b.starts_with("test")))
            || (a == "make" && b.starts_with("test"))
            || (a == "gm" && matches!(b, "test" | "coverage"))
    })
}

/// A command line's simple commands, as words: split at unquoted `|`, `;` and `&`; quotes and
/// backslashes as a POSIX shell reads them. `$(…)` and redirections aren't interpreted.
fn commands(line: &str) -> Vec<Vec<String>> {
    piped_commands(line).into_iter().map(|(_, c)| c).collect()
}

/// The commands of a command line, each with whether it reads the one before it through a pipe:
/// `make | grep error` filters make's output and searches nothing.
fn piped_commands(line: &str) -> Vec<(bool, Vec<String>)> {
    let (mut out, mut cmd, mut word) = (Vec::new(), Vec::new(), None::<String>);
    let (mut piped, mut prev) = (false, '\0');
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                for d in it.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    w.push(d);
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                while let Some(d) = it.next() {
                    match d {
                        '"' => break,
                        '\\' => {
                            if let Some(e) = it.next() {
                                if !matches!(e, '"' | '\\' | '$' | '`') {
                                    w.push('\\');
                                }
                                w.push(e);
                            }
                        }
                        _ => w.push(d),
                    }
                }
            }
            '\\' => {
                if let Some(e) = it.next() {
                    word.get_or_insert_with(String::new).push(e);
                }
            }
            '|' | ';' | '&' | '\n' => {
                cmd.extend(word.take());
                if !cmd.is_empty() {
                    out.push((piped, std::mem::take(&mut cmd)));
                }
                // A lone `|` (or `|&`) pipes; `||` runs the next command on its own.
                if !(c == '&' && prev == '|') {
                    piped = c == '|' && prev != '|' && it.peek() != Some(&'|');
                }
            }
            c if c.is_whitespace() => cmd.extend(word.take()),
            c => word.get_or_insert_with(String::new).push(c),
        }
        prev = c;
    }
    cmd.extend(word.take());
    if !cmd.is_empty() {
        out.push((piped, cmd));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_test_command() {
        for yes in [
            "pytest -x tests/test_a.py",
            "uv run pytest -q",
            "python3 -m pytest",
            "cargo test -p gm",
            "cd web && pnpm test",
            "npm run test:unit",
            "go test ./...",
            "npx vitest run",
            "gm test --affected",
            "CI=1 bundle exec rspec spec/a_spec.rb",
            "make test-fast",
            "timeout 600 cargo nextest run",
        ] {
            assert!(is_test_command(yes), "{yes}");
        }
        for no in [
            "cargo build",
            "ls tests",
            "rg pytest",
            "git commit -m 'add tests'",
            "echo pytest",
            "npm install",
            "python -m venv .venv",
        ] {
            assert!(!is_test_command(no), "{no}");
        }
    }

    /// A search of files outside the repository gets nothing; one inside, or of the current
    /// folder, gets its hints.
    #[test]
    fn searches_elsewhere_are_left_alone() {
        let here = std::env::current_dir().unwrap();
        let s = |c: &str| shell_search(c).map(|(_, paths)| elsewhere(&here, &paths));
        assert_eq!(s("rg -n QuerySet /private/tmp/notes"), Some(true));
        // Tests run in crates/gm: three folders up is outside the repository, two is its root.
        assert_eq!(s("grep -rn retry_policy ../../../elsewhere/x.md"), Some(true));
        assert_eq!(s("grep -rn retry_policy ../../docs"), Some(false));
        assert_eq!(s("rg -n QuerySet src/"), Some(false));
        assert_eq!(s("rg QuerySet"), Some(false));
        assert_eq!(s(&format!("rg -e QuerySet {}", here.join("src").display())), Some(false));
        assert_eq!(s("rg -n QuerySet /private/tmp/notes src"), Some(false), "one path in the repository is enough");
        assert_eq!(
            shell_search("rg -t py -C 3 -e parse_file src lib"),
            Some(("parse_file".into(), vec!["src".into(), "lib".into()]))
        );
    }

    #[test]
    fn finds_the_pattern_of_a_shell_search() {
        let p = |c: &str| search_pattern(c);
        assert_eq!(p(r#"rg -n "def flush\(" src/"#).as_deref(), Some(r"def flush\("));
        assert_eq!(p("grep -rn retry_policy . | head -20").as_deref(), Some("retry_policy"));
        assert_eq!(p("cd app && git grep -n 'QuerySet.bulk_create'").as_deref(), Some("QuerySet.bulk_create"));
        assert_eq!(p("rg -t py -C 3 -e parse_file --glob '!tests'").as_deref(), Some("parse_file"));
        assert_eq!(p("rg -r X foo").as_deref(), Some("foo"));
        assert_eq!(p("LC_ALL=C grep -E 'a|b' x").as_deref(), Some("a|b"));
        assert_eq!(p("git -C repo grep -w Batcher").as_deref(), Some("Batcher"));
        assert_eq!(p("rg -- -weird").as_deref(), Some("-weird"));
        // A grep reading a pipe filters the output before it; it searches nothing.
        assert_eq!(p("claude plugin validate . 2>&1 | grep -E 'ICON|warn'"), None);
        assert_eq!(p("cargo test |& grep FAILED"), None);
        assert_eq!(p("make || grep -rn retry_policy src").as_deref(), Some("retry_policy"));
        assert_eq!(p("echo 'a | b' && rg QuerySet").as_deref(), Some("QuerySet"));
        for none in ["ls -la", "cargo test", "echo grep foo", "git log --grep fix", "pytest -k grep"] {
            assert_eq!(p(none), None, "{none}");
        }
    }
}
