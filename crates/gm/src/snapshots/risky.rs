//! Which commands of a command line throw away work that isn't committed.

use std::path::{Path, PathBuf};

use crate::testruns::folder;
use crate::text::{expanded, peel};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Files in the checkout: `git checkout -- .`, `git clean -fd`, `rm -r src`.
    Files,
    /// The files and where the branch is: `git reset --hard`.
    Reset,
    /// The branch's commits are made again; files change with them.
    Rebase,
    /// `git merge --abort`: the files go back, as asked.
    Abort,
    Stash,
}

#[derive(Debug, PartialEq)]
pub struct Risky {
    /// The checkout.
    pub root: PathBuf,
    pub kind: Kind,
    /// The one command, without what is around it.
    pub what: String,
    /// The files and folders it deletes, where it says.
    pub under: Option<Vec<PathBuf>>,
}

/// A path up to its first wildcard's folder. None for one that only a shell can work out.
fn target(dir: &Path, word: &str) -> Option<PathBuf> {
    if word.contains(['$', '`']) {
        return None;
    }
    let plain = match word.find(['*', '?', '[', '{']) {
        Some(i) => &word[..word[..i].rfind('/').map_or(0, |s| s + 1)],
        None => word,
    };
    let p = match plain.strip_prefix("~/") {
        Some(r) => std::env::home_dir()?.join(r),
        None => dir.join(plain),
    };
    // The folder it is in is the real one; the file itself may be a link, and `rm` deletes the link.
    match (p.parent(), p.file_name()) {
        (Some(up), Some(name)) => Some(up.canonicalize().ok()?.join(name)),
        _ => p.canonicalize().ok(),
    }
}

fn short(args: &[&str], letter: char) -> bool {
    args.iter().any(|a| a.starts_with('-') && !a.starts_with("--") && a[1..].contains(letter))
}

/// What `git <sub> <args>` run in `dir` throws away.
fn git(sub: &str, args: &[&str], dir: &Path, fed: bool) -> Option<Kind> {
    let has = |all: &[&str]| args.iter().any(|a| all.contains(a));
    let before = args.iter().take_while(|a| **a != "--").copied().collect::<Vec<_>>();
    let named: Vec<&str> = before.iter().filter(|a| !a.starts_with('-') || **a == "-").copied().collect();
    let paths = args.len() > before.len() + 1 || args.iter().any(|a| a.starts_with("--pathspec-from-file"));
    match sub {
        "reset" => has(&["--hard", "--merge", "--keep"]).then_some(Kind::Reset),
        "restore" => Some(Kind::Files),
        "checkout" => {
            let force = has(&["--force"]) || short(&before, 'f');
            let makes = has(&["--orphan"]) || short(&before, 'b') || short(&before, 'B');
            let path = |w: &&str| w.contains(['*', ':']) || dir.join(w).exists();
            let one = !makes && (named.len() > 1 || named.first().is_some_and(path));
            (force || paths || fed || one).then_some(Kind::Files)
        }
        "switch" => (has(&["--force", "--discard-changes"]) || short(&before, 'f')).then_some(Kind::Files),
        "clean" => (!has(&["--dry-run"]) && !short(&before, 'n')).then_some(Kind::Files),
        "rm" => ((has(&["--force"]) || short(&before, 'f')) && !has(&["--cached"])).then_some(Kind::Files),
        "checkout-index" => (has(&["--force"]) || short(&before, 'f')).then_some(Kind::Files),
        "read-tree" => has(&["--reset"]).then_some(Kind::Reset),
        "stash" => matches!(named.first(), Some(&"drop" | &"clear")).then_some(Kind::Stash),
        "rebase" | "merge" | "cherry-pick" | "revert" | "am" if has(&["--abort", "--skip"]) => Some(Kind::Abort),
        "rebase" => {
            (!has(&["--continue", "--quit", "--edit-todo", "--show-current-patch", "-h"])).then_some(Kind::Rebase)
        }
        "pull" => {
            let on = |a: &&str| *a == "-r" || (a.starts_with("--rebase") && *a != "--rebase=false");
            args.iter().any(on).then_some(Kind::Rebase)
        }
        _ => None,
    }
}

/// Whether a command line is worth reading at all: most aren't.
fn may(cmd: &str) -> bool {
    const WORDS: &[&str] = &[
        "reset",
        "restore",
        "checkout",
        "switch",
        "clean",
        "rm",
        "read-tree",
        "stash",
        "--abort",
        "--skip",
        "rebase",
        "unlink",
        "-delete",
    ];
    WORDS.iter().any(|w| cmd.contains(w))
}

/// The commands in `cmd`, given in `cwd`, that throw away uncommitted work.
pub fn of(cmd: &str, cwd: &Path) -> Vec<Risky> {
    if !may(cmd) {
        return vec![];
    }
    let mut out = Vec::new();
    read(cmd, cwd, 2, &mut out);
    out
}

/// A command as it was typed, near enough to read: quotes only where words would fall apart.
fn typed(words: &[&str]) -> String {
    let one =
        |w: &&str| match w.is_empty() || w.contains([' ', '\t', '\n', '\'', '"', '$', '`', ';', '&', '|', '<', '>']) {
            true => crate::impact::shell_quote(w),
            false => w.to_string(),
        };
    words.iter().map(one).collect::<Vec<_>>().join(" ")
}

/// `depth`: how many shells inside shells are still read (`bash -c '…'`).
fn read(cmd: &str, cwd: &Path, depth: usize, out: &mut Vec<Risky>) {
    let commands = expanded(cmd);
    let dirs = folder::each(&commands, cwd);
    for (c, dir) in commands.iter().zip(dirs) {
        let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
        let p = peel(&words, c.background);
        let Some((prog, mut args)) = p.rest.split_first() else { continue };
        // Where it runs isn't sure: the folder the shell started in is the likely one.
        let dir = dir.unwrap_or_else(|| cwd.to_path_buf());
        let dir = dir.canonicalize().unwrap_or(dir);
        let what = typed(&p.rest);
        // It is kept with the snapshot and shown: no secret, no page of paths.
        let what = match crate::credentials::formats::scan("command", &what).is_empty() {
            true if what.chars().count() > 160 => what.chars().take(160).chain(['…']).collect(),
            true => what,
            false => p.rest.iter().take(2).copied().collect::<Vec<_>>().join(" "),
        };
        let add = |out: &mut Vec<Risky>, root: Option<PathBuf>, kind: Kind, under: Option<PathBuf>| {
            let Some(root) = root else { return };
            // `rm a b`: one command.
            let same = |r: &&mut Risky| r.root == root && r.what == what && r.under.is_some();
            match (out.last_mut().filter(same), under) {
                (Some(r), Some(u)) => r.under.get_or_insert_default().push(u),
                (_, under) => out.push(Risky { root, kind, what: what.clone(), under: under.map(|u| vec![u]) }),
            }
        };
        match prog.rsplit('/').next().unwrap_or(prog) {
            "git" => {
                // Options before the subcommand. `each` has followed a `-C` that comes first.
                let mut dir = dir;
                let mut first = true;
                while let Some((a, rest)) = args.split_first().filter(|(a, _)| a.starts_with('-')) {
                    if let ("-C", false, Some(d)) = (*a, first, rest.first()) {
                        dir = dir.join(d).canonicalize().unwrap_or(dir);
                    }
                    first = false;
                    let valued = matches!(*a, "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace");
                    args = if valued { rest.get(1..).unwrap_or_default() } else { rest };
                }
                let Some((sub, args)) = args.split_first() else { continue };
                if let Some(kind) = git(sub, args, &dir, p.fed.is_some()) {
                    add(out, folder::checkout(&dir), kind, None);
                }
            }
            "sh" | "bash" | "zsh" | "dash" if depth > 0 => {
                // `-c`, also as the end of `-lc`: the word after it is a command line.
                let at = args.iter().position(|a| a.starts_with('-') && !a.starts_with("--") && a.ends_with('c'));
                if let Some(line) = at.and_then(|i| args.get(i + 1)) {
                    read(line, &dir, depth - 1, out);
                }
            }
            tool @ ("rm" | "unlink" | "find") => {
                if tool == "find" && !args.contains(&"-delete") && !args.contains(&"rm") {
                    continue;
                }
                let names: Vec<&str> = match tool {
                    "find" => args.iter().take_while(|a| !a.starts_with(['-', '(', '!'])).copied().collect(),
                    _ => args.iter().filter(|a| !a.starts_with('-')).copied().collect(),
                };
                let mut all: Vec<PathBuf> = names.iter().filter_map(|n| target(&dir, n)).collect();
                if (names.is_empty() && tool == "find") || p.fed.is_some() {
                    all.push(dir.clone());
                }
                for t in all {
                    // The checkout it is in; a checkout deleted whole has its snapshots gone or not
                    // with the repository, and is `gm worktree rm`'s to keep.
                    let from = if t == dir { Some(t.as_path()) } else { t.parent() };
                    add(out, from.and_then(folder::checkout), Kind::Files, Some(t.clone()));
                }
            }
            _ => {}
        }
    }
}
