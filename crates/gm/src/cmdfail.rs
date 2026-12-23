//! A shell command that failed: the one thing that helps, when gittem knows it (spec §20.2). The
//! script that's in another folder, the package manager this repository uses, the tool that's in
//! the project's own environment, what holds the port, the service to start, or what fixed the
//! same failure before.
//!
//! Each hint rests on something checked here: a file that exists, a process that listens. When
//! nothing checked helps, there is no hint, and what the command printed already said it all.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;

mod places;
mod ports;
pub mod seen;
#[cfg(test)]
mod tests;
mod tools;

/// What helps, and why it's said.
#[derive(Debug, Clone, PartialEq)]
pub struct Hint {
    /// The same for the same advice: a session is given it once.
    pub key: String,
    pub text: String,
    pub reason: String,
}

impl Hint {
    fn new(kind: &str, about: &str, text: String, reason: &str) -> Hint {
        Hint { key: format!("failed:{kind}:{about}"), text, reason: reason.into() }
    }
}

/// A failed command, read once for every rule.
struct Failure {
    /// The checkout's top.
    root: PathBuf,
    /// Where the command ran: the session's folder, after the `cd`s in the command line.
    dir: PathBuf,
    /// Its simple commands, without wrappers and redirections.
    commands: Vec<Vec<String>>,
    /// What it printed: the first and last lines of a long output.
    lines: Vec<String>,
}

const HEAD_LINES: usize = 100;
const TAIL_LINES: usize = 300;

impl Failure {
    fn read(root: &Path, cwd: &Path, command: &str, output: &str) -> Failure {
        let mut dir = cwd.to_path_buf();
        let mut commands = Vec::new();
        for c in crate::text::shell_commands(command) {
            let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
            let p = crate::text::peel(&words, c.background);
            match p.rest.as_slice() {
                [] => {}
                ["cd", d, ..] if dir.join(d).is_dir() => dir = dir.join(d),
                rest => commands.push(rest.iter().map(|w| w.to_string()).collect()),
            }
        }
        let mut lines = crate::cifail::clean(output);
        if lines.len() > HEAD_LINES + TAIL_LINES {
            lines.drain(HEAD_LINES..lines.len() - TAIL_LINES);
        }
        let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        Failure { root: canon(root), dir: canon(&dir), commands, lines }
    }

    /// The first line `re` matches, with its captures.
    fn find<'a>(&'a self, re: &Regex) -> Option<regex::Captures<'a>> {
        self.lines.iter().find_map(|l| re.captures(l))
    }

    /// The command that runs `program`, by its name alone.
    fn running(&self, program: &str) -> Option<&[String]> {
        self.commands
            .iter()
            .find(|c| c.first().is_some_and(|p| p.rsplit('/').next() == Some(program)))
            .map(Vec::as_slice)
    }

    /// `dir` as the repository names it: `web`, or "" for the top.
    fn rel(&self, dir: &Path) -> String {
        dir.strip_prefix(&self.root).map(|r| r.to_string_lossy().replace('\\', "/")).unwrap_or_default()
    }

    /// The folders from where it ran up to the checkout's top.
    fn up(&self) -> impl Iterator<Item = &Path> {
        self.dir.ancestors().take_while(|d| d.starts_with(&self.root))
    }

    /// How to run something in the repository's folder `rel` from where the command ran.
    fn cd(&self, rel: &str) -> String {
        if self.rel(&self.dir) == rel {
            return String::new();
        }
        let to = if self.dir == self.root { rel.to_string() } else { self.root.join(rel).display().to_string() };
        format!("cd {} && ", crate::impact::shell_quote(to.trim_end_matches('/')))
    }

    /// The repository's folders holding a tracked file of this name. Not new files: finding those
    /// walks the whole checkout, a fifth of a second on a large one, for every failure.
    fn folders_with(&self, name: &str) -> Vec<String> {
        let any = format!("*/{name}");
        let list = crate::git::read(&self.root, &["ls-files", "--deduplicate", "--", name, &any]).unwrap_or_default();
        list.lines()
            .filter(|p| self.root.join(p).is_file())
            .map(|p| p.rsplit_once('/').map_or("", |x| x.0).to_string())
            .collect()
    }
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("a failure's pattern"))
}

/// What helps with `command`, which failed in `cwd` (inside the checkout `root`) and printed
/// `output`. The most specific rule that has something checked to say.
pub fn hint(root: &Path, cwd: &Path, command: &str, output: &str) -> Option<Hint> {
    let f = Failure::read(root, cwd, command, output);
    if f.commands.is_empty() || f.lines.iter().all(|l| l.trim().is_empty()) {
        return None;
    }
    ports::taken(&f)
        .or_else(|| places::script(&f))
        .or_else(|| places::manifest(&f))
        .or_else(|| places::path(&f))
        .or_else(|| tools::program(&f))
        .or_else(|| tools::package(&f))
        .or_else(|| ports::unreachable(&f))
        .or_else(|| tools::manager(&f))
}
