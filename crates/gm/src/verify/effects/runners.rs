//! Task runners whose files are read to see what a step does: `just`, `mise run` and `task`.
//! Their files are read and nothing is run. What can't be read is kept as "not checked", so that
//! the plan doesn't show it like a step that was.

use std::path::Path;

use super::{Effect, Look, Patterns, python_effect};

/// A task and what it's given, as a command line, a recipe or a dependency names it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Call {
    pub(super) name: String,
    pub(super) args: Vec<String>,
}

impl Call {
    pub(super) fn new(name: impl Into<String>) -> Self {
        Call { name: name.into(), args: Vec::new() }
    }
}

/// What a task runs.
#[derive(Debug, Default)]
pub(super) struct Unit {
    /// Where it was read, e.g. `just ship (justfile)`.
    pub(super) at: String,
    /// Its commands, with the values that are known filled in.
    pub(super) body: String,
    pub(super) python: bool,
    /// Where they run, relative to the repository.
    pub(super) dir: String,
    /// The tasks it runs before, after or in between.
    pub(super) calls: Vec<Call>,
    /// It runs something that isn't in the repository.
    pub(super) unread: Option<String>,
}

/// A task file that was read.
pub(super) trait Tasks {
    /// The tasks a call names (a wildcard can name several); none when there's no such task.
    fn units(&self, call: &Call) -> Vec<Unit>;
}

/// What a runner's command line comes to.
pub(super) enum Opened {
    Run(Box<dyn Tasks>, Vec<Call>),
    /// It lists, formats or prints: no task runs.
    Nothing,
    /// The file it reads isn't there or can't be read.
    Unread(String),
}

/// Runners gittem doesn't read the files of.
fn unread_runner(first: &str, rest: &[&str]) -> bool {
    match first {
        "rake" | "invoke" | "inv" | "fab" | "poe" | "mage" | "grunt" | "gulp" | "nx" | "turbo" | "moon" | "earthly"
        | "doit" => true,
        "pixi" => rest.first() == Some(&"run"),
        "cargo" => matches!(rest.first(), Some(&("make" | "xtask"))),
        "deno" => rest.first() == Some(&"task"),
        _ => false,
    }
}

impl Patterns {
    /// What a task runner's command does; `None` when `first` isn't one.
    pub(super) fn runner(
        &self,
        first: &str,
        rest: &[&str],
        look: &Look,
        dir: &str,
        depth: usize,
    ) -> Option<Option<Effect>> {
        let opened = match first {
            "just" => super::just::open(look.root, dir, rest),
            "task" | "go-task" => super::taskfile::open(look.root, dir, rest),
            "mise" => super::mise::open(look.root, dir, rest),
            _ if unread_runner(first, rest) => {
                look.other(format!("gittem doesn't read what `{}` runs", shown(first, rest)));
                return Some(None);
            }
            _ => return None,
        };
        Some(match opened {
            Opened::Nothing => None,
            Opened::Unread(why) => {
                look.unread(format!("`{}`: {why}", shown(first, rest)));
                None
            }
            Opened::Run(tasks, calls) => self.tasks(first, &*tasks, calls, look, depth),
        })
    }

    /// The first side effect of the tasks called and of those they call.
    fn tasks(&self, runner: &str, tasks: &dyn Tasks, calls: Vec<Call>, look: &Look, depth: usize) -> Option<Effect> {
        let mut seen: Vec<Call> = Vec::new();
        let mut todo = calls;
        todo.reverse();
        while let Some(c) = todo.pop() {
            if seen.contains(&c) {
                continue;
            }
            if seen.len() > 60 {
                look.unread(format!("`{runner} {}` and more: too many tasks to read", c.name));
                break;
            }
            let units = tasks.units(&c);
            if units.is_empty() {
                look.unread(format!("no `{}` in the files `{runner}` reads", c.name));
            }
            seen.push(c);
            for mut u in units {
                let found = if u.python {
                    python_effect(&u.body, &u.at)
                } else {
                    self.scan(&u.body, look, &u.dir, Some(&u.at), depth + 1)
                };
                if found.is_some() {
                    return found;
                }
                if let Some(why) = u.unread {
                    look.unread(format!("{}: {why}", u.at));
                }
                u.calls.reverse();
                todo.append(&mut u.calls);
            }
        }
        None
    }
}

/// A command as the plan names it.
pub(super) fn shown(first: &str, rest: &[&str]) -> String {
    std::iter::once(first).chain(rest.iter().copied()).collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

/// `path` as seen from `dir`, with `.` and `..` worked out; empty for the repository's root.
pub(super) fn within(dir: &str, path: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for p in dir.split('/').chain(path.split('/')) {
        match p {
            "" | "." => {}
            ".." => {
                if out.pop().is_none() {
                    // Outside the repository: nothing there is read.
                    return "../".into();
                }
            }
            p => out.push(p),
        }
    }
    out.join("/")
}

/// A file of the repository, by its path from the root.
pub(super) fn read(root: &Path, rel: &str) -> Option<String> {
    if rel.starts_with("../") {
        return None;
    }
    std::fs::read_to_string(root.join(rel)).ok().filter(|t| t.len() < 400_000)
}

/// `dir` and the directories above it, up to the repository's root.
pub(super) fn upwards(dir: &str) -> Vec<String> {
    let dir = within("", dir);
    let mut out = vec![dir.clone()];
    let mut d = dir.as_str();
    while !d.is_empty() {
        d = d.rsplit_once('/').map_or("", |(a, _)| a);
        out.push(d.to_string());
    }
    out
}

/// The first of `names` in `dir`, spelled as it's on disk (some file systems ignore case).
pub(super) fn file_in(root: &Path, dir: &str, names: &[&str], any_case: bool) -> Option<String> {
    let have: Vec<String> = std::fs::read_dir(root.join(dir))
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names
        .iter()
        .find_map(|n| have.iter().find(|h| *h == n || any_case && h.eq_ignore_ascii_case(n)))
        .map(|f| within(dir, f))
}

/// The directory a file is in.
pub(super) fn parent(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(d, _)| d)
}

/// Whether `name` fits `pattern`, where `*` stands for anything.
pub(super) fn fits(pattern: &str, name: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let Some(mut rest) = name.strip_prefix(first) else { return false };
    let parts: Vec<&str> = parts.collect();
    let Some((last, middle)) = parts.split_last() else { return rest.is_empty() };
    for m in middle {
        match rest.find(m) {
            Some(i) => rest = &rest[i + m.len()..],
            None => return false,
        }
    }
    rest.ends_with(last)
}

/// Whether a script's first line hands it to Python.
pub(super) fn python_shebang(text: &str) -> bool {
    text.trim_start().lines().next().is_some_and(|l| l.starts_with("#!") && l.contains("python"))
}
