//! Pull requests and issues that commands open. Their addresses are only in the output, which is
//! all the commands' together: the first one opened has the first address, and so on.

use std::sync::LazyLock;

use regex::Regex;

use super::{Effect, effect, has, option};
use crate::text::ShellCommand;

static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https://[^\s"'<>)]+/(pull|issues)/\d+"#).unwrap());
/// `gh` says why it opened nothing.
static NOT_OPENED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b(?:failed|aborted|already exists|error|cancell?ed|HTTP [45]\d\d|must first push|gh auth login)\b",
    )
    .unwrap()
});

pub(super) struct Opened<'a> {
    pulls: Vec<&'a str>,
    issues: Vec<&'a str>,
    /// Nothing in the output says that opening one failed, and the command line succeeded.
    fine: bool,
    /// Commands in a loop whose words aren't known, which may open several.
    looped: Vec<bool>,
}

impl<'a> Opened<'a> {
    pub(super) fn read(commands: &[ShellCommand], output: &'a str, ok: bool) -> Opened<'a> {
        let mut o = Opened { pulls: vec![], issues: vec![], fine: ok && !NOT_OPENED.is_match(output), looped: vec![] };
        for c in URL.captures_iter(output) {
            let (url, list) = (c.get(0).unwrap(), if &c[1] == "pull" { &mut o.pulls } else { &mut o.issues });
            // `a pull request for branch "x" already exists:` and its address.
            let exists = output[..url.start()].trim_end().ends_with("already exists:");
            if !exists && !list.contains(&url.as_str()) {
                list.push(url.as_str());
            }
        }
        let mut depth = 0usize;
        for c in commands {
            match c.words.iter().map(String::as_str).find(|w| !matches!(*w, "do" | "then" | "else" | "if" | "!" | "{"))
            {
                Some("for" | "while" | "until") => depth += 1,
                Some("done") => depth = depth.saturating_sub(1),
                _ => {}
            }
            o.looped.push(depth > 0);
        }
        o
    }

    /// What `gh pr create` or `gh issue create`, the `n`th command, opened.
    pub(super) fn take(&mut self, n: usize, pr: bool, args: &[&str], out: &mut Vec<Effect>) {
        if has(args, &["--web", "-w", "--dry-run", "--help"]) {
            return;
        }
        let looped = self.looped.get(n) == Some(&true);
        let urls = if pr { &mut self.pulls } else { &mut self.issues };
        let (kind, name, cmd) = if pr { ("pull_request", "pull request", "pr") } else { ("issue", "issue", "issue") };
        let mine = if looped { urls.len() } else { urls.len().min(1) };
        for url in urls.drain(..mine) {
            let number = url.rsplit('/').next().unwrap_or("");
            let mut e = effect(kind, format!("opened {name} #{number}"), Some(format!("gh {cmd} close {url}")));
            e.url = Some(url.into());
            out.push(e);
        }
        if mine == 0 && self.fine {
            let title = option(args, &["-t", "--title"])
                .map(|t| format!(" \"{}\"", t.chars().take(80).collect::<String>()))
                .unwrap_or_default();
            let (some, whose) =
                if looped { ("some", "s, whose addresses aren't") } else { ("a", ", whose address isn't") };
            let a = if looped {
                some
            } else if pr {
                "a"
            } else {
                "an"
            };
            out.push(effect(kind, format!("opened {a} {name}{title}{whose} in the output"), None));
        }
    }
}
