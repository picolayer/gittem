//! Commit messages in the Conventional Commits 1.0.0 form
//! (<https://www.conventionalcommits.org/en/v1.0.0/>): reading one, saying what is wrong with it in
//! words an agent can act on, listing a range of commits, and the version bump they ask for.
//!
//! The `commit_message` check (`.gittem/checks.yaml`) runs this on a change's commits, and on the
//! message being written when `gm check --message-file` is the `commit-msg` git hook.

use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;

use crate::changelog::Bump;

/// The types a project uses when its check doesn't list its own: the specification's two, then
/// the common set from the Angular convention.
pub const TYPES: &[&str] =
    &["feat", "fix", "perf", "refactor", "docs", "test", "build", "ci", "chore", "style", "revert"];
/// The longest first line a check accepts when it doesn't set `max_header`.
pub const MAX_HEADER: usize = 100;
const EXAMPLE: &str = "fix(hub): keep the token out of logs";

/// A message that follows the convention.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Message {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// `!` before the colon, or a `BREAKING CHANGE:` footer.
    pub breaking: bool,
    pub description: String,
    /// What the `BREAKING CHANGE:` footer says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub breaking_note: Option<String>,
}

impl Message {
    /// A breaking change asks for a major version, `feat` for a minor one, `fix`, `perf` and
    /// `revert` for a patch; the other types release nothing by themselves.
    pub fn bump(&self) -> Bump {
        match self.kind.as_str() {
            _ if self.breaking => Bump::Major,
            "feat" => Bump::Minor,
            "fix" | "perf" | "revert" => Bump::Patch,
            _ => Bump::None,
        }
    }
}

/// What a project asks of its messages.
#[derive(Debug, Clone)]
pub struct Rules {
    /// Lowercase; empty means any type.
    pub types: Vec<String>,
    pub max_header: usize,
}

impl Default for Rules {
    fn default() -> Self {
        Rules { types: TYPES.iter().map(|t| t.to_string()).collect(), max_header: MAX_HEADER }
    }
}

/// The message as git stores it: without the comment lines of the editor's template and the
/// diff `git commit --verbose` adds below the scissors line.
pub fn clean(text: &str) -> String {
    let mut out = Vec::new();
    for l in text.lines() {
        if l.starts_with("# ------------------------ >8 ------------------------") {
            break;
        }
        if !l.starts_with('#') {
            out.push(l.trim_end());
        }
    }
    out.join("\n").trim().to_string()
}

/// Messages git writes itself (merges, `git revert`) or that a tool will squash: not checked.
pub fn generated(text: &str) -> bool {
    let h = text.lines().next().unwrap_or("").trim();
    h.starts_with("Merge ")
        || h.starts_with("Revert \"")
        || h.starts_with("Automatic merge")
        || h.starts_with("Auto-merged ")
}

/// Read a message; the error says what to change.
pub fn parse(text: &str, rules: &Rules) -> Result<Message, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("the message is empty".into());
    }
    let mut lines = text.lines();
    let header = lines.next().unwrap_or("").trim_end();
    for p in ["fixup!", "squash!", "amend!"] {
        if header.starts_with(p) {
            return Err(format!(
                "`{p}` commits are for `git rebase --autosquash`: squash it into the commit it fixes before merging"
            ));
        }
    }
    let Some((prefix, rest)) = header.split_once(':') else {
        return Err(format!("the first line needs a type, an optional scope and a colon, e.g. `{EXAMPLE}`"));
    };
    if rest.trim().is_empty() {
        return Err("say what the change does after `type: `".into());
    }
    let Some(description) = rest.strip_prefix(' ') else {
        return Err(format!("put one space after the colon: `{}: {}`", prefix, rest.trim_start()));
    };
    if description.starts_with(' ') {
        return Err("put only one space after the colon".into());
    }
    let (head, breaking_bang) = match prefix.strip_suffix('!') {
        Some(h) => (h, true),
        None => (prefix, false),
    };
    let (kind, scope) = match head.split_once('(') {
        Some((k, s)) => {
            let Some(s) = s.strip_suffix(')') else {
                return Err(format!("close the scope with `)` before the colon, e.g. `{EXAMPLE}`"));
            };
            if s.trim().is_empty() {
                return Err("the scope in parentheses is empty: name the area or leave the parentheses out".into());
            }
            if s.contains(['(', ')']) || s.trim() != s {
                return Err(format!("`{s}` isn't a scope: one word or name in parentheses, e.g. `{EXAMPLE}`"));
            }
            (k, Some(s.to_string()))
        }
        None => (head, None),
    };
    if kind.is_empty() || !kind.chars().all(|c| c.is_ascii_alphabetic()) {
        return Err(format!("`{prefix}` isn't a type: start with one word such as feat or fix, e.g. `{EXAMPLE}`"));
    }
    let kind = kind.to_ascii_lowercase();
    if !rules.types.is_empty() && !rules.types.contains(&kind) {
        return Err(format!("`{kind}` isn't one of the types this project uses: {}", rules.types.join(", ")));
    }
    let n = header.chars().count();
    if n > rules.max_header {
        return Err(format!(
            "the first line is {n} characters: keep it to {} and put the rest in the body",
            rules.max_header
        ));
    }
    let body: Vec<&str> = lines.collect();
    if body.first().is_some_and(|l| !l.trim().is_empty()) {
        return Err("leave a blank line between the first line and the body".into());
    }
    let (mut breaking, mut breaking_note) = (breaking_bang, None);
    for l in &body {
        let Some((token, value)) = l.trim_start().split_once(':') else { continue };
        if token == "BREAKING CHANGE" || token == "BREAKING-CHANGE" {
            breaking = true;
            if breaking_note.is_none() {
                breaking_note = Some(value.trim().to_string()).filter(|v| !v.is_empty());
            }
        } else if token.eq_ignore_ascii_case("breaking change") || token.eq_ignore_ascii_case("breaking-change") {
            return Err(format!(
                "write the `{token}:` footer in capitals, `BREAKING CHANGE:`, so tools read it as a breaking change"
            ));
        }
    }
    Ok(Message { kind, scope, breaking, description: description.trim_end().to_string(), breaking_note })
}

/// One commit of a range, and what its message says or what is wrong with it.
#[derive(Debug, Clone, Serialize)]
pub struct Logged {
    pub sha: String,
    pub header: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<Message>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The commits in `range` (`a..b`), oldest first, without the ones git wrote itself.
pub fn log(root: &Path, range: &str, rules: &Rules) -> anyhow::Result<Vec<Logged>> {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["log", "--reverse", "--format=%H%x1f%B%x1e", range, "--"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .output()?;
    if !o.status.success() {
        anyhow::bail!("git log {range}: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    let out = String::from_utf8_lossy(&o.stdout);
    let mut v = Vec::new();
    for rec in out.split('\x1e') {
        let rec = rec.trim_start_matches('\n');
        let Some((sha, body)) = rec.split_once('\x1f') else { continue };
        if generated(body) {
            continue;
        }
        let header = body.lines().next().unwrap_or("").to_string();
        let (message, problem) = match parse(body, rules) {
            Ok(m) => (Some(m), None),
            Err(e) => (None, Some(e)),
        };
        v.push(Logged { sha: sha.to_string(), header, message, problem });
    }
    Ok(v)
}

/// The largest bump any message asks for.
pub fn bump<'a>(ms: impl IntoIterator<Item = &'a Message>) -> Bump {
    ms.into_iter().map(Message::bump).max().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> Message {
        parse(s, &Rules::default()).unwrap_or_else(|e| panic!("{s:?}: {e}"))
    }
    fn err(s: &str) -> String {
        parse(s, &Rules::default()).expect_err(s)
    }

    #[test]
    fn reads_the_specification_examples() {
        let m = ok(
            "feat: allow provided config object to extend other configs\n\nBREAKING CHANGE: `extends` key in config file is now used for extending other config files",
        );
        assert!(m.breaking && m.kind == "feat" && m.breaking_note.as_deref().unwrap().starts_with("`extends`"));
        let m = ok("feat!: send an email to the customer when a product is shipped");
        assert!(m.breaking && m.scope.is_none());
        let m = ok("feat(api)!: send an email to the customer when a product is shipped");
        assert_eq!((m.scope.as_deref(), m.breaking), (Some("api"), true));
        let m = ok("docs: correct spelling of CHANGELOG");
        assert_eq!(m.bump(), Bump::None);
        let m = ok("feat(lang): add Polish language");
        assert_eq!(m.bump(), Bump::Minor);
        let m = ok(
            "fix: prevent racing of requests\n\nIntroduce a request id and a reference to latest request. Dismiss\nincoming responses other than from latest request.\n\nReviewed-by: Z\nRefs: #123",
        );
        assert!(!m.breaking && m.bump() == Bump::Patch);
        // Units are not case sensitive, except BREAKING CHANGE.
        assert_eq!(ok("Fix(Hub): x").kind, "fix");
        assert!(
            ok("chore!: drop support for Node 6\n\nBREAKING-CHANGE: use JavaScript features not available in Node 6.")
                .breaking
        );
    }

    #[test]
    fn says_what_to_change() {
        assert!(err("Add the thing").contains("needs a type"));
        assert!(err("feat:add").contains("one space after the colon"));
        assert!(err("feat:  add").contains("only one space"));
        assert!(err("feat: ").contains("say what the change does"));
        assert!(err("feat(): add").contains("scope in parentheses is empty"));
        assert!(err("feat(hub: add").contains("close the scope"));
        assert!(err("feature: add").contains("isn't one of the types"));
        assert!(err("fix bug: in hub").contains("isn't a type"));
        assert!(err(&format!("fix: {}", "x".repeat(120))).contains("keep it to 100"));
        assert!(err("fix: a\nmore text").contains("blank line"));
        assert!(err("fix: a\n\nBreaking change: gone").contains("in capitals"));
        assert!(err("fixup! fix: a").contains("autosquash"));
        // A project that lists no types accepts any word.
        assert!(parse("wip: a", &Rules { types: vec![], max_header: 100 }).is_ok());
    }

    #[test]
    fn leaves_out_comments_and_what_git_writes() {
        assert_eq!(
            clean(
                "fix: a\n\nbody\n# Please enter the commit message\n# ------------------------ >8 ------------------------\ndiff --git a b\n"
            ),
            "fix: a\n\nbody"
        );
        assert!(generated("Merge pull request #7 from x/y\n\nfix: a"));
        assert!(generated("Revert \"feat: a\"\n\nThis reverts commit abc."));
        assert!(!generated("revert: feat: a"));
    }

    #[test]
    fn lists_a_range_and_its_bump() {
        let t = std::env::temp_dir().join(format!("gm-commits-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        let g = |a: &[&str]| {
            assert!(
                Command::new("git")
                    .arg("-C")
                    .arg(&t)
                    .args(["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false"])
                    .args(a)
                    .output()
                    .unwrap()
                    .status
                    .success()
            )
        };
        g(&["init", "-q", "-b", "main"]);
        for m in ["chore: start", "feat(cli): add x", "Update stuff", "fix: y\n\nBREAKING CHANGE: z"] {
            g(&["commit", "-q", "--allow-empty", "-m", m]);
        }
        let all = log(&t, "HEAD~3..HEAD", &Rules::default()).unwrap();
        assert_eq!(
            all.iter().map(|l| l.header.as_str()).collect::<Vec<_>>(),
            ["feat(cli): add x", "Update stuff", "fix: y"]
        );
        assert!(all[1].problem.is_some());
        assert_eq!(bump(all.iter().filter_map(|l| l.message.as_ref())), Bump::Major);
        let _ = std::fs::remove_dir_all(&t);
    }
}
