//! A report as an issue for a tracker on GitHub. Nothing is sent: a person reads the text and
//! opens GitHub's own page for a new issue with it, where they submit it.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{Kind, Report, items};
use crate::text::urlencode;

/// gittem's own tracker.
const TRACKER: &str = "picolayer/gittem";

#[derive(Serialize, Debug)]
pub struct Draft {
    pub repo: String,
    pub title: String,
    pub body: String,
    /// GitHub's page for a new issue, filled in.
    pub url: String,
}

/// `feedback:` in .gittem/project.yaml.
#[derive(Deserialize, Default)]
struct Settings {
    #[serde(default)]
    tracker: Option<String>,
}

#[derive(Deserialize, Default)]
struct ProjectFile {
    #[serde(default)]
    feedback: Option<Settings>,
}

/// The GitHub repository a project's reports go to: `owner/repo`, gittem's own by default.
pub fn tracker(root: Option<&Path>) -> Result<String, String> {
    let y = root.and_then(|r| std::fs::read_to_string(r.join(".gittem/project.yaml")).ok()).unwrap_or_default();
    let set = serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.feedback).and_then(|f| f.tracker);
    let Some(t) = set else { return Ok(TRACKER.into()) };
    let name = |s: &str| {
        !s.is_empty()
            && !s.starts_with('.')
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    match t.split_once('/') {
        Some((owner, repo)) if name(owner) && name(repo) => Ok(t),
        _ => Err(format!("feedback.tracker in .gittem/project.yaml is `{t}`: write owner/repo, on github.com")),
    }
}

/// What a report must not carry out of the machine.
pub struct Private<'a> {
    /// The project's id, name and folder name; branches.
    pub names: Vec<(&'a str, &'static str)>,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `s` with each whole-word `name` replaced, whatever its case.
fn without(s: &str, name: &str, with: &str) -> String {
    let (low, name) = (s.to_ascii_lowercase(), name.to_ascii_lowercase());
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (at, _) in low.match_indices(&name) {
        let end = at + name.len();
        if at < last || low[..at].ends_with(is_word) || low[end..].starts_with(is_word) {
            continue;
        }
        out.push_str(&s[last..at]);
        out.push_str(with);
        last = end;
    }
    out.push_str(&s[last..]);
    out
}

/// Whether a word is a path or a file's name: `src/loans.py`, `~/notes`, `loans.py`.
fn is_path(w: &str) -> bool {
    let file = |s: &str| {
        s.rsplit_once('.').is_some_and(|(stem, ext)| {
            stem.chars().any(char::is_alphanumeric)
                && (ext.len() > 1 || matches!(ext, "c" | "h"))
                && ext.len() <= 5
                && ext.starts_with(|c: char| c.is_ascii_alphabetic())
                && ext.chars().all(|c| c.is_ascii_alphanumeric())
        })
    };
    let slashes = w.matches(['/', '\\']).count();
    w.starts_with(['/', '~']) && w.len() > 1 || w.starts_with("./") || w.starts_with("../") || slashes >= 2 || file(w)
}

impl Private<'_> {
    fn strip(&self, s: &str) -> String {
        // Links and paths go first: they hold the names.
        let mut out = String::with_capacity(s.len());
        for word in s.split_inclusive(char::is_whitespace) {
            if word.contains("://") {
                let ours = ["https://gittem.com/", "https://github.com/picolayer/gittem"];
                out.push_str(if ours.iter().any(|u| word.starts_with(u)) { word.trim_end() } else { "[link]" });
                out.push_str(&word[word.trim_end().len()..]);
                continue;
            }
            for piece in word.split_inclusive(|c: char| "`'\"()[]{}<>,;:=".contains(c)) {
                let w = piece.trim_end_matches(|c: char| c.is_whitespace() || "`'\"()[]{}<>,;:=.!?".contains(c));
                if is_path(w) {
                    out.push_str("[path]");
                    out.push_str(&piece[w.len()..]);
                } else {
                    out.push_str(piece);
                }
            }
        }
        for (name, with) in self.names.iter().filter(|(n, _)| n.len() > 1) {
            out = without(&out, name, with);
        }
        out
    }
}

pub fn draft(r: &Report, repo: String, private: &Private) -> Draft {
    let last = r.said.last();
    let text = private.strip(last.map_or("", |s| s.text.as_str()));
    let first = match r.kind {
        Kind::Request => "Request",
        Kind::Wrong => "Wrong",
        Kind::Irrelevant => "Not relevant",
        Kind::Helpful => "Helpful",
        Kind::Bug => "Bug",
    };
    let short: String = text.chars().take(90).collect();
    let title = format!("{first}: {short}{}", if short.len() < text.len() { "…" } else { "" });
    // In a code block, so that nothing in an agent's words is a mention, a link or an image. The
    // text is one line, so it can't end the block.
    let mut body = format!("An agent reported, through `gm feedback`:\n\n```text\n{text}\n```\n\n");
    if let Some(a) = last.and_then(|s| s.about.as_ref()) {
        let what = match a.sort.as_str() {
            "" => None,
            _ if a.tool => Some(format!("the `{}` tool", a.sort)),
            s => Some(format!("context item `{s}` ({})", items::about(s).0)),
        };
        if let Some(w) = what {
            body.push_str(&format!("- About: {w}\n"));
        }
    }
    if let Some(s) = last {
        body.push_str(&format!("- gm {}\n", s.version));
        if let Some(a) = &s.agent {
            body.push_str(&format!("- Agent: {}\n", private.strip(a).replace('`', "")));
        }
        let before: Vec<String> = s.before.iter().map(|b| format!("`{}`", b.name())).collect();
        if !before.is_empty() {
            body.push_str(&format!("- Just before: {}\n", before.join(", ")));
        }
    }
    if r.count > 1 {
        body.push_str(&format!("- Reported {} times\n", r.count));
    }
    let q = |s: &str| urlencode(s).replace('/', "%2F");
    let url = format!("https://github.com/{repo}/issues/new?title={}&body={}", q(&title), q(&body));
    Draft { repo, title, body, url }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_paths_and_branches_stay_here() {
        let p = Private { names: vec![("bookshop", "[project]"), ("fix-tax", "[branch]")] };
        assert_eq!(
            p.strip("Bookshop: `src/tax/rates.py` and /home/x/bookshop/a on fix-tax, see rates.py. bookshops stay, 3.5 and e.g. too"),
            "[project]: `[path]` and [path] on [branch], see [path]. bookshops stay, 3.5 and e.g. too"
        );
        assert_eq!(
            p.strip("and/or https://gittem.com/docs v0.3.1 http://wiki.example/a"),
            "and/or https://gittem.com/docs v0.3.1 [link]"
        );
    }

    #[test]
    fn a_tracker_is_a_repository() {
        let d = std::env::temp_dir().join(format!("gm-tracker-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(d.join(".gittem")).unwrap();
        assert_eq!(tracker(Some(&d)).unwrap(), TRACKER);
        for (set, ok) in [("bookshop/tools", true), ("evil.example/x/y?z", false), ("bookshop", false), ("../x", false)]
        {
            std::fs::write(d.join(".gittem/project.yaml"), format!("feedback:\n  tracker: {set}\n")).unwrap();
            assert_eq!(tracker(Some(&d)).is_ok(), ok, "{set}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
