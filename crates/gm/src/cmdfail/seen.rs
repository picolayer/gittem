//! The same failure, seen before: what an agent ran between a command's failure and the same
//! command passing. Kept on this machine, for every checkout of the repository.
//!
//! Only fixes made by commands (and changes to files that aren't code) are kept. When code was
//! edited in between, the edit was the fix, and it says nothing about the next failure that reads
//! the same.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

use super::{Hint, re};

const KEEP: usize = 300;
/// Longer commands are scripts: not advice.
const MAX_COMMAND: usize = 120;

/// A failure this machine saw end.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Fixed {
    pub at: u64,
    /// A hash of the failure's [`sign`]: what a program printed isn't kept.
    pub sign: String,
    /// The commands that ran in between, in order. None: it passed when run again.
    pub commands: Vec<String>,
    /// Files that aren't code, changed in between.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

/// A command that failed in a session and hasn't passed since.
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub sign: String,
    command: String,
    commands: Vec<String>,
    files: Vec<String>,
    /// Something in between says nothing to the next one who fails: code was edited, or a
    /// command can't be repeated here.
    spoiled: bool,
}

fn secretish(command: &str) -> bool {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(
        &R,
        r"(?i)(?:key|token|secret|passw\w*|credentials?|auth\w*)\s*[=:]|--?\S*(?:key|token|secret|passw\w*|credentials?) |bearer |://[^/\s]*@|\b(?:sk|pk|rk|ghp|gho|xox\w|glpat|github_pat)[-_]|\bA(?:KIA|Iza)\w",
    );
    r.is_match(command)
        || command.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).any(|w| {
            w.len() >= 24 && w.chars().any(|c| c.is_ascii_digit()) && w.chars().any(|c| c.is_ascii_alphabetic())
        })
}

/// The commands still failing, without those that shouldn't be repeated.
pub fn still(open: &[Open]) -> Vec<String> {
    let shown = |o: &&Open| o.command.len() <= MAX_COMMAND && !o.command.contains('\n') && !secretish(&o.command);
    open.iter().filter(shown).map(|o| o.command.trim().to_string()).collect()
}

/// What a failure is known by: the program with its subcommand, and its first error line without
/// numbers and paths, hashed. None when no line says what went wrong.
pub fn sign(command: &str, output: &str) -> Option<String> {
    static ERROR: OnceLock<Regex> = OnceLock::new();
    static VARIES: OnceLock<Regex> = OnceLock::new();
    let error = re(
        &ERROR,
        r"(?i)\b(?:error|fatal|failed|cannot|can't|could not|couldn't|unable to|not found|denied|refused|missing|timed? ?out|no such|expired|mismatch|unauthorized|locked)\b",
    );
    let lines = crate::cifail::clean(output);
    let line = lines.iter().map(|l| l.trim()).find(|l| error.is_match(l) && l.len() > 12)?;
    let varies = re(&VARIES, r"0x[0-9a-fA-F]+|\b[0-9a-f]{7,40}\b|(?:[\w.~@-]*/)+[\w.@-]*|\d+");
    let line: String = varies.replace_all(line, "#").chars().take(200).collect();
    let first = crate::text::shell_commands(command);
    let words: Vec<&str> = first.last()?.words.iter().map(String::as_str).collect();
    let run = crate::text::peel(&words, false).rest;
    let program = run.iter().take(2).filter(|w| !w.starts_with('-')).copied().collect::<Vec<_>>().join(" ");
    let sign = format!("{program}: {}", line.split_whitespace().collect::<Vec<_>>().join(" "));
    (!program.is_empty()).then(|| blake3::hash(sign.as_bytes()).to_hex()[..20].to_string())
}

fn same(a: &str, b: &str) -> bool {
    a.split_whitespace().eq(b.split_whitespace())
}

/// A command of the session failed.
pub fn failed(open: &mut Vec<Open>, command: &str, output: &str) {
    let Some(sign) = sign(command, output) else { return };
    match open.iter_mut().find(|o| same(&o.command, command)) {
        // The same command failing another way: what ran before was for the failure before.
        Some(o) if o.sign != sign => {
            *o = Open { sign, command: command.into(), commands: vec![], files: vec![], spoiled: false }
        }
        Some(_) => {}
        None => {
            if open.len() == 3 {
                open.remove(0);
            }
            open.push(Open { sign, command: command.into(), commands: vec![], files: vec![], spoiled: false });
        }
    }
}

/// A command of the session passed: what passes now was fixed by what ran since it failed.
pub fn passed(open: &mut Vec<Open>, command: &str) -> Option<Fixed> {
    if let Some(i) = open.iter().position(|o| same(&o.command, command)) {
        let o = open.remove(i);
        if o.spoiled || o.commands.len() > 2 || o.files.len() > 2 {
            return None;
        }
        return Some(Fixed { at: crate::sysdetect::now_ms(), sign: o.sign, commands: o.commands, files: o.files });
    }
    for o in open.iter_mut().filter(|o| !same(&o.command, command)) {
        if command.len() > MAX_COMMAND || command.contains('\n') || secretish(command) {
            o.spoiled = true;
        } else if !o.commands.iter().any(|c| same(c, command)) {
            o.commands.push(command.trim().to_string());
        }
    }
    None
}

/// A file of the checkout was edited in the session.
pub fn edited(open: &mut [Open], rel: &str) {
    let code = crate::index::Lang::from_path(Path::new(rel)).is_some();
    for o in open {
        if code {
            o.spoiled = true;
        } else if !o.files.iter().any(|f| f == rel) {
            o.files.push(rel.to_string());
        }
    }
}

fn file(root: &Path) -> PathBuf {
    let repo = crate::parse_cache::repo_id(root);
    crate::sysdetect::gittem_dir()
        .join("cmdfail")
        .join(format!("{}.jsonl", &blake3::hash(repo.as_bytes()).to_hex()[..20]))
}

fn read(file: &Path) -> Vec<Fixed> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

pub fn keep(root: &Path, f: Fixed) -> std::io::Result<()> {
    keep_in(&file(root), f)
}

fn keep_in(file: &Path, f: Fixed) -> std::io::Result<()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut all = read(file);
    // The newest fix of a failure is the one to try.
    all.retain(|x| x.sign != f.sign);
    all.push(f);
    let from = all.len().saturating_sub(KEEP);
    let text: String = all[from..].iter().filter_map(|x| serde_json::to_string(x).ok()).map(|l| l + "\n").collect();
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, file)
}

/// What ended the same failure last time.
pub fn before(root: &Path, command: &str, output: &str) -> Option<Hint> {
    let sign = sign(command, output)?;
    read(&file(root)).into_iter().rev().find(|x| x.sign == sign).map(|x| x.hint())
}

impl Fixed {
    fn hint(&self) -> Hint {
        let when = crate::testruns::ago(self.at);
        let mut what: Vec<String> = self.commands.iter().map(|c| format!("`{c}`")).collect();
        what.extend(self.files.iter().map(|f| format!("a change to `{f}`")));
        let text = if what.is_empty() {
            format!("The same failure went away {when} when the command was simply run again.")
        } else {
            format!("The same failure went away {when} after {}.", what.join(" and "))
        };
        Hint::new("seen", &self.sign, text, "gittem saw it on this machine, in this repository")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUT: &str = "Exit code 1\nerror: relation \"books\" does not exist (/srv/a/1.sql:12)";

    #[test]
    fn remembers_the_command_that_ended_a_failure() {
        let mut open = Vec::new();
        failed(&mut open, "make seed", OUT);
        assert_eq!(passed(&mut open, "make migrate"), None);
        let fixed = passed(&mut open, "make  seed").unwrap();
        assert_eq!(fixed.commands, ["make migrate"]);
        assert!(open.is_empty());
        // The same error elsewhere reads the same.
        let other = "error: relation \"books\" does not exist (/home/b/2.sql:40)";
        assert_eq!(sign("make seed", other).as_ref(), Some(&fixed.sign));
        assert!(fixed.hint().text.contains("`make migrate`"));

        let dir = std::env::temp_dir().join(format!("gm-seen-{}", uuid::Uuid::new_v4()));
        let f = dir.join("x.jsonl");
        keep_in(&f, fixed.clone()).unwrap();
        keep_in(&f, Fixed { commands: vec!["make db".into()], ..fixed.clone() }).unwrap();
        assert_eq!(read(&f).iter().map(|x| x.commands.clone()).collect::<Vec<_>>(), [["make db"]], "the newest");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keeps_nothing_that_wouldnt_help_or_shouldnt_be_kept() {
        let fix = |between: &dyn Fn(&mut Vec<Open>)| {
            let mut open = Vec::new();
            failed(&mut open, "make seed", OUT);
            between(&mut open);
            passed(&mut open, "make seed")
        };
        assert!(fix(&|o| edited(o, "src/books.py")).is_none(), "code was the fix");
        assert_eq!(fix(&|o| edited(o, "config/db.toml")).unwrap().files, ["config/db.toml"]);
        for secret in ["API_TOKEN=abc make login", "psql postgres://me:pw@db/x", "login ghp_abcdefghijk"] {
            assert!(fix(&|o| assert!(passed(o, secret).is_none())).is_none(), "{secret}");
        }
        // A command that failed in between fixed nothing.
        assert!(fix(&|o| failed(o, "make x", "error: no rule for this")).unwrap().commands.is_empty());
        assert_eq!(sign("grep x y", ""), None);
    }
}
