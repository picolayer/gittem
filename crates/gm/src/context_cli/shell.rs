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
    shell_search(cmd, Path::new("/")).map(|s| s.pattern)
}

/// Whether a path a search names is in the repository the session works in. A search of files
/// elsewhere (notes in /tmp, another checkout) is about them, not about this code.
fn in_repo(cwd: &Path, p: &str) -> bool {
    // Where a variable or a command's output points isn't known.
    if p.contains(['$', '`']) || p.starts_with('~') {
        return false;
    }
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

/// A search run through the shell.
#[derive(Debug, PartialEq)]
pub(super) struct Search {
    pub(super) pattern: String,
    /// The paths it searches (none: the current folder).
    pub(super) paths: Vec<String>,
    /// The files it's limited to: a glob (`*.py`), or a type's name (`py`).
    pub(super) kinds: Vec<String>,
    /// The folder it runs in, when that can be told.
    pub(super) dir: Option<PathBuf>,
}

pub(super) fn shell_search(cmd: &str, cwd: &Path) -> Option<Search> {
    let commands = crate::text::steps(cmd);
    for (n, c) in commands.iter().enumerate() {
        if c.piped {
            continue; // it filters the output of the command before it
        }
        let words = &c.words;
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
        const KINDS: &[&str] = &["-g", "--glob", "--iglob", "--include", "-t", "--type"];
        let (mut pattern, mut positional, mut kinds) = (None, Vec::new(), Vec::new());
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
            } else if options && let Some(k) = KINDS.iter().find_map(|k| joined(a, k, rg)) {
                kinds.push(k.to_string());
            } else if options && a.starts_with('-') && a.len() > 1 {
                if KINDS.contains(&a) && (rg || a.starts_with("--")) {
                    kinds.extend(args.get(i + 1).map(|k| k.to_string()));
                }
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
        let dir = crate::testruns::folder::each(&commands[..=n], cwd).pop().flatten();
        kinds.retain(|k| !k.starts_with('!'));
        return Some(Search { pattern, paths: positional, kinds, dir });
    }
    None
}

/// The value written with its option: `--glob=*.py`, `-g*.py`, `-tpy`.
fn joined<'a>(arg: &'a str, option: &str, rg: bool) -> Option<&'a str> {
    let rest = arg.strip_prefix(option)?;
    if option.starts_with("--") { rest.strip_prefix('=') } else { Some(rest).filter(|r| rg && !r.is_empty()) }
}

/// Whether a command line runs tests: a test runner, or a package manager's or build tool's test
/// command, anywhere in it.
pub(crate) fn is_test_command(cmd: &str) -> bool {
    commands(cmd).iter().any(|words| {
        let w: Vec<&str> =
            words.iter().map(String::as_str).skip_while(|x| x.contains('=') && !x.starts_with('-')).collect();
        let w: Vec<&str> = w.into_iter().skip_while(|x| matches!(*x, "if" | "then" | "do" | "!" | "while")).collect();
        test_runner(&w).is_some()
    })
}

/// The test command in a simple command's words, without what runs it (`uv run`, `npx`), when it
/// is one.
pub(crate) fn test_runner<'a, 'b>(w: &'b [&'a str]) -> Option<&'b [&'a str]> {
    let base = |i: usize| w.get(i).map(|p| p.rsplit('/').next().unwrap_or(p)).unwrap_or("");
    // Wrappers: `uv run pytest`, `python -m pytest`, `npx vitest`, `bundle exec rspec`, `gm run -- …`.
    let mut i = 0;
    while i < w.len() {
        match (base(i), base(i + 1)) {
            ("uv" | "poetry" | "pdm" | "hatch" | "rye" | "pipenv", "run") | ("bundle", "exec") => i += 2,
            // Their options and numbers: `nice -n 15`, `timeout -k 5 600`.
            (n @ ("timeout" | "nice"), _) => i += 1 + crate::text::wrapper_options(n, &w[i + 1..]),
            ("npx" | "bunx" | "pnpx" | "time" | "env" | "sudo" | "exec" | "command" | "caffeinate", _) => i += 1,
            ("gm", "run") => i += if base(i + 2) == "--" { 3 } else { 2 },
            (p, "-m") if p.starts_with("python") => i += 2,
            // The project's own script around it: `./ci/slot cargo test`, `sh ci/slot.sh pytest`.
            ("sh" | "bash" | "zsh", _) if w.get(i + 1).is_some_and(|s| wrapper(s)) => i += 1,
            _ if wrapper(w[i]) && test_runner(&w[i + 1..]).is_some() => i += 1,
            _ => break,
        }
    }
    if i >= w.len() {
        return None;
    }
    // Where it runs, before what it does: `pnpm -C web test`, `make -C app test`.
    let mut j = i + 1;
    while matches!(base(i), "cargo" | "go" | "make" | "npm" | "pnpm" | "yarn")
        && w.get(j).is_some_and(|x| matches!(*x, "-C" | "--dir" | "--directory" | "--prefix" | "--cwd"))
    {
        j += 2;
    }
    let (a, b, c) = (base(i), base(j), base(j + 1));
    let is = matches!(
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
        || (a == "gm" && matches!(b, "test" | "coverage"));
    is.then(|| &w[i..])
}

/// Whether a program named by its path is a script that may run the command after it, not one that
/// takes it as a name (`/usr/bin/which pytest`, `./install.sh pytest`).
fn wrapper(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    path.contains('/')
        && !path.starts_with('-')
        && !["/usr/", "/bin/", "/sbin/", "/opt/"].iter().any(|p| path.starts_with(p))
        && !["install", "setup", "add", "find", "grep", "which"].iter().any(|v| name.contains(v))
}

/// Whether a command line only reads: each of its commands is a reader (`grep`, `cat`, `sed -n`,
/// `git diff`, `ls`) and none redirects into a file. Anything else may change the checkout
/// (`sed -i`, `perl -pi`, a script, a formatter), so the hub looks at what it changed.
pub(crate) fn only_reads(cmd: &str) -> bool {
    // A command run inside another one could do anything.
    if ["$(", "`", "<(", ">("].iter().any(|s| cmd.contains(s)) {
        return false;
    }
    let cmds = crate::text::shell_commands(cmd);
    !cmds.is_empty()
        && cmds.iter().all(|c| {
            let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
            if words.iter().any(|w| writes_to(w)) {
                return false;
            }
            let p = crate::text::peel(&words, c.background);
            let Some((prog, args)) = p.rest.split_first() else { return true };
            let flag = |f: &str| args.iter().any(|a| *a == f || a.starts_with(&format!("{f}=")));
            // `-o out`, `-oout`, `-ro out`; `--output=out` and the shortenings GNU tools take.
            let out = || args.iter().any(|a| a.starts_with("--o") || (is_short(a) && a.contains('o')));
            let files = || args.iter().filter(|a| !a.starts_with('-')).count();
            match prog.rsplit('/').next().unwrap_or(prog) {
                "cd" | "pwd" | "ls" | "cat" | "head" | "tail" | "less" | "more" | "wc" | "grep" | "egrep" | "fgrep"
                | "rg" | "ag" | "ack" | "bat" | "echo" | "printf" | "which" | "type" | "file" | "stat" | "du"
                | "df" | "diff" | "cmp" | "comm" | "cut" | "tr" | "nl" | "column" | "paste" | "jq" | "basename"
                | "dirname" | "realpath" | "readlink" | "date" | "printenv" | "true" | "false" | "test" | "["
                | "[[" | "whoami" | "uname" | "id" | "ps" | "pgrep" | "lsof" | "sleep" | "od" | "hexdump"
                | "md5sum" | "sha1sum" | "sha256sum" | "shasum" | "seq" | "expr" => true,
                // `sed -i`, `sed -Ei.bak`, `--in-place` edit; `sed -n 1,9p` reads.
                "sed" => !args.iter().any(|a| {
                    a.starts_with("--i")
                        || a.starts_with("--f")
                        || (is_short(a) && a.contains(['i', 'f']))
                        || sed_writes(a)
                }),
                // A program can write files and run commands.
                "awk" | "gawk" | "mawk" => {
                    !flag("-i")
                        && !args.iter().any(|a| a.starts_with("-f") || a.contains(['>', '|']) || a.contains("system"))
                }
                "sort" | "tree" => !out(),
                "fd" => !args.iter().any(|a| a.starts_with("--exec") || (is_short(a) && a.contains(['x', 'X']))),
                // A second file is written to.
                "uniq" => files() < 2,
                "xxd" => files() < 2 && !args.iter().any(|a| a.starts_with("-r")),
                "find" => !args.iter().any(|a| {
                    matches!(
                        *a,
                        "-delete"
                            | "-exec"
                            | "-execdir"
                            | "-ok"
                            | "-okdir"
                            | "-fprint"
                            | "-fprint0"
                            | "-fprintf"
                            | "-fls"
                    )
                }),
                "git" => !args.iter().any(|a| a.starts_with("--output")) && git_reads(args),
                _ => false,
            }
        })
}

/// A redirection into a file: `> out`, `>>log`, `2>err`, `&>all`; not `2>&1`, `>&2` or `/dev/null`.
fn writes_to(w: &str) -> bool {
    let d = w.trim_start_matches(|c: char| c.is_ascii_digit());
    let Some(target) = d.strip_prefix("&>").or_else(|| d.strip_prefix(">>")).or_else(|| d.strip_prefix('>')) else {
        return false;
    };
    let target = target.trim_start_matches('>');
    !(target.starts_with('&') || target.starts_with("/dev/null"))
}

/// A git command that leaves the checkout's files as they are: it reads, or moves only refs.
fn is_short(arg: &str) -> bool {
    arg.starts_with('-') && !arg.starts_with("--")
}

/// Whether a sed script may write a file (`w out`, `s/a/b/w out`) or run a command (`e`).
fn sed_writes(script: &str) -> bool {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"(?:^|[^A-Za-z])[gpIiMm0-9]*(?:[wW]\s*\S|e(?:\s|$))").unwrap()).is_match(script)
}

fn git_reads(args: &[&str]) -> bool {
    let mut i = 0;
    while let Some(a) = args.get(i) {
        match *a {
            "-C" | "-c" | "--git-dir" | "--work-tree" => i += 2,
            a if a.starts_with('-') => i += 1,
            _ => break,
        }
    }
    let rest = &args[i.min(args.len())..];
    match rest.first().copied() {
        None => true,
        Some(
            "status" | "diff" | "log" | "show" | "grep" | "blame" | "rev-parse" | "ls-files" | "ls-tree" | "cat-file"
            | "merge-base" | "rev-list" | "describe" | "shortlog" | "show-ref" | "for-each-ref" | "whatchanged"
            | "branch" | "fetch" | "remote" | "tag" | "reflog" | "help" | "version" | "check-ignore" | "name-rev"
            | "range-diff" | "count-objects" | "fsck" | "var",
        ) => true,
        Some("config") => rest.iter().any(|a| matches!(*a, "--get" | "--get-all" | "--list" | "-l" | "--get-regexp")),
        Some("stash") => matches!(rest.get(1).copied(), Some("list" | "show")),
        Some("worktree") => rest.get(1) == Some(&"list"),
        _ => false,
    }
}

/// A command line's simple commands, as words: split at unquoted `|`, `;` and `&`; quotes and
/// backslashes as a POSIX shell reads them. `$(…)` and redirections aren't interpreted.
fn commands(line: &str) -> Vec<Vec<String>> {
    crate::text::shell_commands(line).into_iter().map(|c| c.words).collect()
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
            "nice -n 15 cargo test",
            "pnpm -C web test",
            "make -C app test",
            "/work/bin/slot cargo test -p shop",
            "nice -15 ./ci/slot.sh uv run pytest -q",
            "timeout -k 5 600 cargo test",
            "bash ci/slot.sh go test ./...",
            "if ! cargo test; then echo no; fi",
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
            "/usr/bin/which pytest",
            "./scripts/install.sh pytest",
            "./ci/slot cargo build",
            ".venv/bin/pip install pytest",
            "nice -n 15",
        ] {
            assert!(!is_test_command(no), "{no}");
        }
    }

    #[test]
    fn knows_a_command_that_only_reads() {
        for yes in [
            "git status --short && git log --oneline -1",
            "sed -n 420,506p context.go",
            "grep -rn \"a > b\" src | head -20",
            "cat src/a.py 2>&1 | wc -l",
            "wc -l a.go 2>/dev/null; git diff origin/main --stat",
            "git branch --show-current && git fetch -q origin",
            "find . -name '*.go' -newer go.mod",
            "cd src && ls -la",
            "timeout 30 rg -n Handler",
            "sort -u names.txt | uniq -c",
            "sed -n '/fn new/,/^}/p' src/lib.rs",
            "awk '{print $2}' in.txt",
            "xxd main.o | head",
        ] {
            assert!(only_reads(yes), "{yes}");
        }
        for no in [
            "perl -pi -e 's/a/b/' context.go && git diff context.go",
            "sed -i '184s/x/y/' logger_test.go && gofmt -l .",
            "sed -Ei.bak 's/x/y/' a.txt",
            "cat > /tmp/x.ts <<'EOF'\nconst a = 1\nEOF",
            "git diff > patch.txt",
            "echo done >> notes.md",
            "python3 - <<'EOF'\nopen('a','w').write('x')\nEOF",
            "git checkout -- src/a.py",
            "git stash pop",
            "gofmt -w .",
            "find . -name '*.orig' -delete",
            "sort -o out.txt in.txt",
            "sort -oout.txt in.txt",
            "sort --output=out.txt in.txt",
            "uniq in.txt out.txt",
            "xxd -r dump.hex main.rs",
            "tree -o listing.txt",
            "fd '\\.orig$' -x rm",
            "awk '{print > \"out.txt\"}' in.txt",
            "awk 'BEGIN{system(\"rm -rf src\")}'",
            "sed -n 'w out.txt' in.txt",
            "sed 's/a/b/w out.txt' in.txt",
            "git diff --output=patch.diff",
            "echo \"$(rm -rf src)\"",
            "echo `rm main.rs`",
            "cat <(rm main.rs)",
            "go test ./...",
            "npm install",
        ] {
            assert!(!only_reads(no), "{no}");
        }
    }

    /// A search of files outside the repository gets nothing; one inside, or of the current
    /// folder, gets its hints.
    #[test]
    fn searches_elsewhere_are_left_alone() {
        // A repository of its own, so the answer doesn't depend on where the tests run: a copy of
        // the code without `.git`, as on a node that runs jobs in a snapshot, has no repository root.
        let repo = std::env::temp_dir().join(format!("gm-shell-{}", uuid::Uuid::new_v4().simple()));
        let here = repo.join("crates/gm");
        std::fs::create_dir_all(here.join("src")).unwrap();
        std::fs::create_dir_all(repo.join("docs")).unwrap();
        crate::git::run(&repo, &["init", "-q", "-b", "main"]).unwrap();
        let s = |c: &str| shell_search(c, &here).map(|s| elsewhere(&here, &s.paths));
        assert_eq!(s("rg -n QuerySet /private/tmp/notes"), Some(true));
        // The agent works in crates/gm: three folders up is outside the repository, two is its root.
        assert_eq!(s("grep -rn retry_policy ../../../elsewhere/x.md"), Some(true));
        assert_eq!(s("grep -rn retry_policy ../../docs"), Some(false));
        assert_eq!(s("git merge-tree main beds > \"$T/out\"; grep OVERLAP \"$T/out\""), Some(true));
        assert_eq!(s("T=/srv/notes; grep OVERLAP $T/out"), Some(true));
        assert_eq!(s("D=src; grep OVERLAP $D/a.py"), Some(false));
        assert_eq!(s("grep OVERLAP $(mktemp) ~/notes.txt"), Some(true));
        assert_eq!(s("rg -n QuerySet src/"), Some(false));
        assert_eq!(s("rg QuerySet"), Some(false));
        assert_eq!(s(&format!("rg -e QuerySet {}", here.join("src").display())), Some(false));
        assert_eq!(s("rg -n QuerySet /private/tmp/notes src"), Some(false), "one path in the repository is enough");
        assert_eq!(
            shell_search("rg -t py -C 3 -e parse_file src lib", Path::new("/")),
            Some(Search {
                pattern: "parse_file".into(),
                paths: vec!["src".into(), "lib".into()],
                kinds: vec!["py".into()],
                dir: Some("/".into())
            })
        );
        let kinds = |c: &str| shell_search(c, Path::new("/")).unwrap().kinds;
        assert_eq!(kinds("rg -tpy -g '*.pyi' --glob='!tests' X"), ["py", "*.pyi"]);
        assert_eq!(kinds("grep -rn --include=*.ts --include '*.tsx' X ."), ["*.ts", "*.tsx"]);
        assert!(kinds("grep -rn -A 3 X .").is_empty());
        std::fs::remove_dir_all(&repo).unwrap();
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
