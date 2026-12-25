//! What a command line is about to file: `gh issue create`, `gh pr create`, with its title and body
//! however they are given. And the issues a text names.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::Kind;

/// An issue or a pull request about to be opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Opening {
    pub kind: Kind,
    pub title: String,
    pub body: String,
    /// The repository it goes to, when the command names one.
    pub repo: Option<String>,
    /// The branch a pull request is for, when the command names one.
    pub head: Option<String>,
}

static HEREDOC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<<-?[ \t]*(?:'(\w+)'|"(\w+)"|\\?(\w+))[^\n]*\n"#).unwrap());
static CLOSES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?)\b:?[ \t]+(?:https://[^\s/]+/[^\s/]+/[^\s/]+/issues/|#)(\d{1,7})\b")
        .unwrap()
});
static NAMED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:^|[\s(\[,;:])(?:#|(?i:gh-|issue[ \t]+#?)|https://[^\s/]+/[^\s/]+/[^\s/]+/issues/)(\d{1,7})\b")
        .unwrap()
});

/// The issues a text says it closes: `Fixes #412`.
pub fn closes(text: &str) -> Vec<u64> {
    found(&CLOSES, text)
}

/// The issues a text names: `#412`, `GH-412`, `issue 412`, an issue's address.
pub fn numbers(text: &str) -> Vec<u64> {
    found(&NAMED, text)
}

fn found(re: &Regex, text: &str) -> Vec<u64> {
    let mut out = Vec::new();
    for c in re.captures_iter(text) {
        if let Ok(n) = c[1].parse()
            && !out.contains(&n)
        {
            out.push(n);
        }
    }
    out
}

/// The first here-document's text.
fn heredoc(cmd: &str) -> Option<String> {
    let c = HEREDOC.captures(cmd)?;
    let end = c.get(1).or(c.get(2)).or(c.get(3))?.as_str();
    let lines = cmd[c.get(0)?.end()..].lines().take_while(|l| l.trim() != end);
    Some(lines.collect::<Vec<_>>().join("\n"))
}

/// What the command line opens, if it does. Files are read from `cwd`.
pub fn opening(cmd: &str, cwd: &Path) -> Option<Opening> {
    if !cmd.contains("gh") {
        return None;
    }
    crate::text::shell_commands(cmd).iter().find_map(|c| {
        let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
        let rest = crate::text::peel(&words, false).rest;
        let (&"gh", args) = rest.split_first()? else { return None };
        let kind = match args.get(..2)? {
            ["issue", "create" | "new"] => Kind::Issue,
            ["pr", "create" | "new"] => Kind::PullRequest,
            _ => return None,
        };
        if args.iter().any(|a| matches!(*a, "--web" | "-w" | "--help" | "--dry-run")) {
            return None;
        }
        let option = |names: [&str; 2]| {
            args.iter().enumerate().find_map(|(i, a)| {
                let long = a.strip_prefix(names[1]).and_then(|r| r.strip_prefix('='));
                if names.contains(a) { args.get(i + 1).copied() } else { long }
            })
        };
        let body = match (option(["-b", "--body"]), option(["-F", "--body-file"])) {
            (Some(b), _) if b.contains("<<") => heredoc(cmd).unwrap_or_default(),
            (Some(b), _) => b.to_string(),
            (None, Some("-")) => heredoc(cmd).unwrap_or_default(),
            (None, Some(f)) => read(&cwd.join(f)),
            (None, None) => String::new(),
        };
        Some(Opening {
            kind,
            title: option(["-t", "--title"]).unwrap_or("").to_string(),
            body,
            repo: option(["-R", "--repo"]).map(String::from),
            head: option(["-H", "--head"]).map(|h| h.rsplit(':').next().unwrap_or(h).to_string()),
        })
    })
}

fn read(path: &Path) -> String {
    let small = std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() < 1_000_000);
    small.then(|| std::fs::read_to_string(path).ok()).flatten().unwrap_or_default()
}
