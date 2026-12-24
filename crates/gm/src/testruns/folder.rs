//! The folder a command line's tests ran in, and the checkout that holds it. An agent in one
//! checkout runs the tests of another (`cd ../other && cargo test`), and a run kept for the wrong
//! code is evidence against everybody's. So this follows a shell only as far as it's sure, and
//! says nothing past that.

use std::path::{Component, Path, PathBuf};

use crate::text::{Joined, ShellCommand, peel, shell_commands};

/// The folder the tests of `cmd` ran in, started in `cwd`. None when it isn't sure: a variable, a
/// `cd` that may not have run, tests in several folders, or code that changed after the tests.
pub fn of(cmd: &str, cwd: &Path) -> Option<PathBuf> {
    let commands = shell_commands(cmd);
    // `$(…)` with an operator in it was split into commands that aren't.
    if commands
        .iter()
        .flat_map(|c| &c.words)
        .any(|w| w.contains("$(") && w.matches('(').count() != w.matches(')').count())
    {
        return None;
    }
    let parsed: Vec<Command> = commands.iter().map(Command::read).collect();
    // Code that runs a command only sometimes, or several times.
    let blocks = parsed.iter().any(|c| c.block);
    let moves = parsed.iter().any(|c| matches!(c.prog(), "cd" | "pushd" | "popd"));
    if (blocks && moves) || parsed.iter().any(|c| c.hides_a_move()) {
        return None;
    }
    let any_test = parsed.iter().any(|c| c.test().is_some());
    let mut at = Shell::new(cwd);
    let mut ran: Option<PathBuf> = None;
    for (i, c) in parsed.iter().enumerate() {
        at.enter(&c.of.subshells);
        at.join(c.of.joined);
        // One end of a pipe, and a command in the background, run in a shell of their own.
        let own = c.of.piped || c.of.background || parsed.get(i + 1).is_some_and(|n| n.of.piped);
        match c.prog() {
            "cd" | "pushd" | "popd" => {
                if !own {
                    at.go(c);
                }
                continue;
            }
            "git" if ran.is_some() && changes_code(&c.words) => return None,
            _ => {}
        }
        let tests = match c.test() {
            Some(t) => t,
            // No runner gittem knows: whatever ran last.
            None if !any_test && i + 1 == parsed.len() => c.words.clone(),
            None => {
                at.certain = false;
                continue;
            }
        };
        let here = runs_in(&tests, at.dir()?)?;
        if ran.as_ref().is_some_and(|r| *r != here) {
            return None;
        }
        ran = Some(here);
        at.certain = false;
    }
    ran
}

/// Where a command line works.
#[derive(Debug, Default, PartialEq)]
pub struct Worked {
    /// The folders its commands run in, and the checkouts of files elsewhere that they name.
    pub folders: Vec<PathBuf>,
    /// The folder of every command could be told.
    pub sure: bool,
}

pub fn worked(cmd: &str, cwd: &Path) -> Worked {
    let commands = crate::text::steps(cmd);
    let mut out = Worked { folders: vec![], sure: true };
    let mut add = |d: PathBuf| {
        if !out.folders.contains(&d) {
            out.folders.push(d);
        }
    };
    for (c, dir) in commands.iter().zip(each(&commands, cwd)) {
        let Some(dir) = dir else {
            out.sure = false;
            continue;
        };
        let named = c.words.iter().skip(1).map(|w| w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '>'));
        for w in named.filter(|w| w.starts_with(['/', '.']) && w.contains('/')) {
            let Ok(p) = dir.join(w).canonicalize() else { continue };
            if !p.starts_with(&dir)
                && let Some(top) = checkout(&p).filter(|t| !dir.starts_with(t))
            {
                add(top);
            }
        }
        add(dir);
    }
    out
}

/// The folder each of `commands` runs in, started in `cwd` (for a `cd`, the one it goes to). None
/// where it isn't sure.
pub fn each(commands: &[ShellCommand], cwd: &Path) -> Vec<Option<PathBuf>> {
    let parsed: Vec<Command> = commands.iter().map(Command::read).collect();
    let mut at = Shell::new(cwd);
    let mut block = false;
    let mut out = Vec::new();
    for (i, c) in parsed.iter().enumerate() {
        // It has a shell of its own.
        if c.of.inner {
            out.push(at.dir().map(Path::to_path_buf));
            continue;
        }
        at.enter(&c.of.subshells);
        at.join(c.of.joined);
        block |= c.block;
        let own = c.of.piped || c.of.background || parsed.get(i + 1).is_some_and(|n| n.of.piped);
        match c.prog() {
            "cd" | "pushd" | "popd" if own => {}
            // It may not run, or run several times.
            "cd" | "pushd" | "popd" if block => at.set(None),
            "cd" | "pushd" | "popd" => at.go(c),
            "git" if c.words.get(1) == Some(&"-C") => {
                out.push(folder(at.dir(), c.words.get(2).copied().unwrap_or("")));
                at.certain = false;
                continue;
            }
            _ => at.certain = false,
        }
        out.push(at.dir().map(Path::to_path_buf));
    }
    out
}

/// Only the test commands of a command line, to run again from the folder they ran in.
pub fn tests_only(cmd: &str) -> String {
    let commands = shell_commands(cmd);
    let word = |w: &&str| match w.contains('$') {
        true => format!("\"{w}\""),
        false => crate::impact::shell_quote(w),
    };
    let one = |c: &ShellCommand| {
        let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
        let p = peel(&words, false);
        crate::context_cli::test_runner(&p.rest)?;
        let set = p.assigned.iter().filter_map(|a| a.split_once('=')).map(|(k, v)| format!("{k}={}", word(&v)));
        Some(set.chain(p.rest.iter().map(word)).collect::<Vec<_>>().join(" "))
    };
    let tests: Vec<String> = commands.iter().filter_map(one).collect();
    if tests.is_empty() { cmd.to_string() } else { tests.join(" && ") }
}

/// The checkout that holds a path: the nearest folder up with a `.git`.
pub fn checkout(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

/// The top of the code the tests in `folder` are about, for a command given in the checkout
/// `root`: `root` itself, or another checkout of the same repository. None for anything else.
pub fn code(root: &Path, folder: &Path) -> Option<PathBuf> {
    let canon = root.canonicalize().ok()?;
    let theirs = checkout(folder);
    if folder.starts_with(&canon) && theirs == checkout(&canon) {
        return Some(root.to_path_buf());
    }
    let theirs = theirs?;
    let common = |d: &Path| crate::git::read_trimmed(d, &["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let same = common(&canon).is_some_and(|c| common(&theirs) == Some(c))
        || crate::parse_cache::repo_id(&canon) == crate::parse_cache::repo_id(&theirs);
    same.then_some(theirs)
}

struct Command<'a> {
    of: &'a ShellCommand,
    /// Without assignments, redirections and wrappers.
    words: Vec<&'a str>,
    block: bool,
}

impl<'a> Command<'a> {
    fn read(of: &'a ShellCommand) -> Command<'a> {
        let words: Vec<&str> = of.words.iter().map(String::as_str).collect();
        let first = words.first().copied().unwrap_or("");
        let block = matches!(
            first,
            "if" | "then"
                | "elif"
                | "else"
                | "fi"
                | "for"
                | "while"
                | "until"
                | "do"
                | "done"
                | "case"
                | "esac"
                | "select"
                | "function"
                | "{"
                | "}"
        ) || first.contains("()")
            || (first.ends_with(')') && !first.contains('('));
        Command { of, words: peel(&words, of.background).rest, block }
    }

    fn prog(&self) -> &'a str {
        self.words.first().map_or("", |p| p.rsplit('/').next().unwrap_or(p))
    }

    /// The test command in it, from its runner on.
    fn test(&self) -> Option<Vec<&'a str>> {
        crate::context_cli::test_runner(&self.words).map(<[&str]>::to_vec)
    }

    /// A command that may move this shell, or run tests, where it can't be read.
    fn hides_a_move(&self) -> bool {
        match self.prog() {
            "eval" | "source" | "." => true,
            "sh" | "bash" | "zsh" | "dash" => self.words.iter().any(|w| w.contains("test") && w.contains(' ')),
            _ => false,
        }
    }
}

/// A shell's folder as it goes, None once it isn't known.
struct Shell {
    /// This shell's folder, inside those of the shells it's in.
    dirs: Vec<Option<PathBuf>>,
    subshells: Vec<usize>,
    pushed: Vec<Option<PathBuf>>,
    /// Every command so far on this list of `&&` ran and succeeded.
    certain: bool,
    /// The folder is only right while the `&&` go on: the `cd` came after one that may fail.
    while_and: bool,
}

impl Shell {
    fn new(cwd: &Path) -> Shell {
        let dir = Some(cwd.canonicalize().unwrap_or_else(|_| cwd.to_path_buf()));
        Shell { dirs: vec![dir], subshells: vec![], pushed: vec![], certain: true, while_and: false }
    }

    fn dir(&self) -> Option<&Path> {
        self.dirs.last()?.as_deref()
    }

    fn set(&mut self, d: Option<PathBuf>) {
        if let Some(l) = self.dirs.last_mut() {
            *l = d;
        }
    }

    /// Leave and enter subshells: what one does to its folder ends with it.
    fn enter(&mut self, to: &[usize]) {
        let same = self.subshells.iter().zip(to).take_while(|(a, b)| a == b).count();
        self.dirs.truncate(same + 1);
        while self.dirs.len() <= to.len() {
            self.dirs.push(self.dirs.last().cloned().flatten());
        }
        if self.subshells != to {
            self.pushed.clear();
        }
        self.subshells = to.to_vec();
    }

    fn join(&mut self, how: Joined) {
        match how {
            Joined::And => {}
            _ if self.while_and => {
                self.set(None);
                self.while_and = false;
                self.certain = how == Joined::Then;
            }
            Joined::Then => self.certain = true,
            Joined::Or => self.certain = false,
        }
    }

    fn go(&mut self, c: &Command) {
        let args: Vec<&str> = c.words[1..].iter().copied().filter(|a| !matches!(*a, "-P" | "-L" | "--")).collect();
        let before = self.dir().map(Path::to_path_buf);
        let to = match (c.prog(), args.as_slice()) {
            ("popd", []) => self.pushed.pop().flatten(),
            ("cd" | "pushd", [d]) => folder(before.as_deref(), d),
            _ => None,
        };
        if c.prog() == "pushd" {
            self.pushed.push(before);
        }
        // One that ran for sure, or that all the commands up to the next `;` depend on.
        match (self.certain, c.of.joined) {
            (true, _) => {}
            (false, Joined::And) => self.while_and = true,
            _ => return self.set(None),
        }
        self.set(to);
    }
}

/// An existing folder named in a command. None for one that only a shell can work out.
fn folder(from: Option<&Path>, word: &str) -> Option<PathBuf> {
    if word.is_empty() || word == "-" || word.contains(['$', '`', '*', '?', '[', '{']) {
        return None;
    }
    let p = match word.strip_prefix('~') {
        Some("") => std::env::home_dir()?,
        Some(r) => std::env::home_dir()?.join(r.strip_prefix('/')?),
        None => PathBuf::from(word),
    };
    let to = if p.is_absolute() { p.clone() } else { from?.join(&p) };
    if let Some(d) = to.canonicalize().ok().filter(|d| d.is_dir()) {
        return Some(d);
    }
    // An agent's shell keeps its folder, and some name the one they ended in: `cd web` from `web`.
    let plain = p.components().all(|c| matches!(c, Component::Normal(_)));
    from.filter(|f| plain && f.ends_with(&p)).map(Path::to_path_buf)
}

/// Where a test command started in `dir` runs its tests: there, or the folder its own options name.
fn runs_in(words: &[&str], dir: &Path) -> Option<PathBuf> {
    let tool = words.first()?.rsplit('/').next()?;
    let named: &[&str] = match tool {
        "cargo" => &["--manifest-path", "-C"],
        "make" => &["-C", "--directory"],
        "pnpm" => &["-C", "--dir"],
        "npm" => &["--prefix"],
        "yarn" => &["--cwd"],
        "go" => &["-C"],
        "vitest" => &["--root"],
        "jest" => &["--rootDir"],
        "mvn" => &["-f", "--file"],
        "gradle" | "gradlew" => &["-p", "--project-dir"],
        "gm" => &["--repo"],
        _ => &[],
    };
    let args = words[1..].iter().take_while(|a| **a != "--").copied().collect::<Vec<_>>();
    let mut to: Option<PathBuf> = None;
    let mut rest = Vec::new();
    let mut i = 0;
    while let Some(a) = args.get(i) {
        i += 1;
        let (name, value) = a.split_once('=').filter(|_| a.starts_with('-')).map_or((*a, None), |(n, v)| (n, Some(v)));
        let value = if named.contains(&name) {
            i += usize::from(value.is_none());
            value.or(args.get(i - 1).copied())
        } else {
            // `make -Capp`.
            a.strip_prefix("-C").filter(|v| !v.is_empty() && matches!(tool, "make" | "pnpm" | "go"))
        };
        let Some(v) = value else {
            // An option's own value may be a path too: `--rootdir=../other`.
            rest.push(a.split_once('=').filter(|_| a.starts_with('-')).map_or(*a, |(_, v)| v));
            continue;
        };
        // Given twice, they add up in some tools and replace each other in others.
        if to.is_some() {
            return None;
        }
        // `--manifest-path` and `-f` name a file in the folder.
        let d = folder(Some(dir), v).or_else(|| match Path::new(v).parent() {
            _ if !matches!(tool, "cargo" | "mvn") => None,
            Some(p) if p.as_os_str().is_empty() => Some(dir.to_path_buf()),
            p => folder(Some(dir), p?.to_str()?),
        });
        to = Some(d?);
    }
    let to = to.unwrap_or_else(|| dir.to_path_buf());
    // Tests named by a path in another checkout, or by one that can't be read.
    let ours = checkout(&to);
    for a in rest.iter().filter(|a| !a.starts_with('-')) {
        let path = a.split("::").next().unwrap_or(a);
        if path.starts_with('$') {
            return None;
        }
        if (path.starts_with(['/', '.', '~']) || path.contains('/'))
            && let Ok(p) = to.join(path).canonicalize()
            && checkout(&p).is_some_and(|c| Some(c) != ours)
        {
            return None;
        }
    }
    Some(to)
}

/// A git command after which the files aren't those the tests ran on.
fn changes_code(words: &[&str]) -> bool {
    words.iter().any(|w| {
        matches!(
            *w,
            "stash"
                | "checkout"
                | "switch"
                | "reset"
                | "restore"
                | "pull"
                | "merge"
                | "rebase"
                | "cherry-pick"
                | "revert"
                | "apply"
                | "am"
                | "clean"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_a_command_line_to_where_it_works() {
        let t = std::env::temp_dir().join(format!("gm-worked-{}", uuid::Uuid::new_v4()));
        for d in ["shop/.git", "shop/web", "other/.git", "other/web", "notes"] {
            std::fs::create_dir_all(t.join(d)).unwrap();
        }
        std::fs::write(t.join("other/web/a.ts"), "").unwrap();
        let t = t.canonicalize().unwrap();
        let at = |cmd: &str| {
            let w = worked(&cmd.replace('@', &t.display().to_string()), &t.join("shop"));
            let names = w.folders.iter().map(|d| d.strip_prefix(&t).unwrap().to_string_lossy().into_owned());
            (names.collect::<Vec<_>>().join(" "), w.sure)
        };
        for (cmd, want) in [
            ("make", "shop"),
            ("cd ../other && sed -i s/a/b/ web/a.ts", "other"),
            ("W=@/other; cd \"$W/web\" && make", "shop other/web"),
            ("cd ../other && for f in a b; do touch $f; done", "other"),
            ("(cd ../other && make); make", "other shop"),
            ("git -C ../other commit -m x", "other"),
            ("sed -i s/a/b/ ../other/web/a.ts", "other shop"),
            ("ls ../notes", "shop"),
            ("cd ../other && git commit -m \"$(cat <<'EOF'\nfix; don't (a)\nEOF\n)\"", "other"),
            ("make; cd ../other; make", "shop other"),
        ] {
            assert_eq!(at(cmd), (want.to_string(), true), "{cmd}");
        }
        for cmd in ["cd $ELSEWHERE && make", "if make; then cd ../other; fi; make", "make && cd ../other; make"] {
            assert!(!at(cmd).1, "{cmd}: {:?}", at(cmd));
        }
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn follows_a_command_line_to_its_tests() {
        let t = std::env::temp_dir().join(format!("gm-folder-{}", uuid::Uuid::new_v4()));
        for d in ["shop/.git", "shop/web", "shop/api/web", "other/.git", "other/web"] {
            std::fs::create_dir_all(t.join(d)).unwrap();
        }
        std::fs::write(t.join("other/Cargo.toml"), "").unwrap();
        let t = t.canonicalize().unwrap();
        let abs = t.display();
        let at = |cmd: &str| {
            let d = of(&cmd.replace("@", &abs.to_string()), &t.join("shop"))?;
            Some(d.strip_prefix(&t).unwrap().to_string_lossy().into_owned())
        };
        for (cmd, want) in [
            ("cargo test", "shop"),
            ("cd web && pnpm test 2>&1 | tail -5", "shop/web"),
            ("cd @/other && nice -n 15 cargo test", "other"),
            ("cd @/other; CI=1 cargo test > log", "other"),
            ("cd ../other &&\n cargo test", "other"),
            ("cd @/other || exit 1\ncargo test", "other"),
            ("cargo build && cd ../other && cargo test && cargo clippy", "other"),
            ("(cd ../other && make) && cargo test", "shop"),
            ("(cd ../other && cargo test); ls", "other"),
            ("cd ../other | cat; cargo test", "shop"),
            ("pushd ../other && make && popd && cargo test", "shop"),
            ("pushd ../other; cargo test; popd", "other"),
            ("cd web; cd ..; cargo test", "shop"),
            ("cargo test --manifest-path ../other/Cargo.toml", "other"),
            ("cargo test --manifest-path=Cargo.toml -- --exact a", "shop"),
            ("pnpm -C web test", "shop/web"),
            ("make -C ../other test", "other"),
            ("pytest --rootdir=. tests/test_a.py::test_x", "shop"),
            ("cd api && python manage.py check_all", "shop/api"),
            ("cargo test && git commit -m \"$(cat <<'EOF'\nfix; (a)\nEOF\n)\"", "shop"),
            ("git stash && cargo test", "shop"),
        ] {
            assert_eq!(at(cmd).as_deref(), Some(want), "{cmd}");
        }
        for cmd in [
            "cd $OTHER && cargo test",
            "cd $(git rev-parse --show-toplevel) && cargo test",
            "cd \"`pwd`/../other\" && cargo test",
            "cd nowhere; cargo test",
            "cd - && cargo test",
            "make && cd ../other; cargo test",
            "make || cd ../other; cargo test",
            "cargo test; cd ../other && cargo test",
            "if make; then cd ../other; fi; cargo test",
            "for d in . ../other; do cd $d; cargo test; done",
            "source env.sh && cargo test",
            "bash -c 'cd ../other && cargo test'; cargo test",
            "pytest ../other/web",
            "pytest --rootdir=../other",
            "pnpm -C $DIR test",
            "git stash; cargo test; git stash pop",
        ] {
            assert_eq!(at(cmd), None, "{cmd}");
        }
        // The folder an agent names may be the one it ended in.
        assert_eq!(of("cd web && pnpm test", &t.join("shop/web")), Some(t.join("shop/web")));
        std::fs::remove_dir_all(&t).unwrap();
    }
}
