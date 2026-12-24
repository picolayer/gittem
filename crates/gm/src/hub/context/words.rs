//! What counts as a name of code in a prompt or a search, and which turns a person wrote.
//!
//! A hint costs the agent attention, so a word only becomes one when it plainly names code: it is
//! written like code (`snake_case`, `CamelCase`, `Class.method`, `call()`, in backticks), it isn't
//! a common English or programming word, and the index defines it in few places and uses it in a
//! bounded number of files (the moments check those two).

use serde::{Deserialize, Deserializer};

/// How eagerly prompts and searches get hints about the code they name: `context: hints:` in
/// gittem.toml.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Hints {
    /// None: prompts and searches get nothing about the code they name.
    Off,
    /// Only names written as code on purpose (in backticks, `call()`, `Class.method`, or a
    /// search for exactly that name) that the index defines once.
    Exact,
    /// Names written like code, defined in up to three places and used in up to 50 files.
    #[default]
    Default,
}

impl Hints {
    /// The most definitions a name may have to be worth a hint.
    pub(super) fn max_definitions(self) -> usize {
        match self {
            Hints::Exact => 1,
            _ => 3,
        }
    }

    /// The most files that may use a name for it to be worth a hint: past that, it's a common
    /// utility, and a search shows it as well.
    pub(super) fn max_files(self) -> usize {
        match self {
            Hints::Exact => 20,
            _ => 50,
        }
    }
}

impl<'de> Deserialize<'de> for Hints {
    /// `off`, `exact` or `default`; YAML 1.1's `false`/`no` read as off.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_yaml_ng::Value::deserialize(d)?;
        Ok(match &v {
            serde_yaml_ng::Value::Bool(false) => Hints::Off,
            serde_yaml_ng::Value::String(s) => match s.to_ascii_lowercase().as_str() {
                "off" | "no" | "false" | "none" => Hints::Off,
                "exact" => Hints::Exact,
                _ => Hints::Default,
            },
            _ => Hints::Default,
        })
    }
}

/// Words that look like code but are everyday words, products or the vocabulary of programming
/// itself: as a hint they point at whatever happens to share the name.
const COMMON: &str = "\
about access action actions add agent alarm alert all anchor api app apply args async auth await \
base body bool branch bug build call change changes check class clean client close code commit \
component config count create data date debug default delete deploy design diag dict diff docs done \
error errors event events execute false feature fetch field file files filter fix float format \
function get handle handler hotfix http impact improvement index info init input install int item \
items json key kwargs len length lint list load log main map merge message method mobile model \
module name new none null number object open options output package parse path print process pull \
push query read readme release render request response result run save self send server service set \
setup size spec start state status stop str string test tests text ticket time title todo tools true \
type undefined update url user value version view warn write \
airdrop appstore bitbucket chatgpt circleci cloudformation cloudwatch devops dockerhub dynamodb \
facetime fastapi github gitlab graphql hubspot intellij ios ipad iphone javascript linkedin macos \
mongodb mysql nextjs nodejs numpy oauth openai openapi paypal postgresql powershell pypi pytorch \
scipy sqlite tensorflow testflight tvos typescript vscode watchos whatsapp wordpress youtube";

fn common_words() -> &'static std::collections::HashSet<&'static str> {
    static WORDS: std::sync::OnceLock<std::collections::HashSet<&'static str>> = std::sync::OnceLock::new();
    WORDS.get_or_init(|| COMMON.split_whitespace().collect())
}

/// Whether a word is an everyday one, whatever its case: `GitHub`, `impact`, `Fix`.
pub(super) fn common(w: &str) -> bool {
    let l = w.trim_matches('_').to_ascii_lowercase();
    l.len() < 3 || common_words().contains(l.as_str())
}

/// `ensure_can_read`, `_outer_class_name`, `MAX_ROWS`: an underscore between two letters or
/// digits (a leading `_` or a dunder alone isn't one).
pub(super) fn snake(w: &str) -> bool {
    let t = w.trim_matches('_');
    t.contains('_') && t.chars().any(|c| c.is_ascii_alphabetic()) && t.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// `QuerySet`, `toUnixMillis`, `buildPalette`: a capital after the first letter, and lowercase.
pub(super) fn camel(w: &str) -> bool {
    w.chars().all(|c| c.is_alphanumeric() || c == '_')
        && w.chars().any(|c| c.is_lowercase())
        && w.chars().skip(1).any(|c| c.is_uppercase())
}

/// Written like code: snake_case or CamelCase (`Class.method` is checked by its parts).
pub(super) fn code_shaped(w: &str) -> bool {
    snake(w) || camel(w)
}

/// The part of a prompt a person wrote. None for a turn nobody typed: a background task's
/// notification (Claude Code delivers it as a user turn, `<task-notification>…`), or one made only
/// of the harness's own blocks (`<system-reminder>…`). Otherwise the text without those blocks.
pub fn human_text(prompt: &str) -> Option<String> {
    if prompt.contains("<task-notification>") || prompt.trim_start().starts_with("[SYSTEM NOTIFICATION") {
        return None;
    }
    const BLOCKS: &[&str] = &[
        "system-reminder",
        "local-command-stdout",
        "local-command-stderr",
        "local-command-caveat",
        "command-name",
        "command-message",
        "command-args",
        "bash-stdout",
        "bash-stderr",
        // What another agent reports, delivered as a turn.
        "agent-message",
        "teammate-message",
    ];
    let mut s = prompt.to_string();
    for b in BLOCKS {
        let (open, close) = (format!("<{b}"), format!("</{b}>"));
        // `<b>`, or `<b from="…">`.
        let starts = |s: &str| {
            let tag = |i: &usize| s[i + open.len()..].starts_with(|c: char| c == '>' || c.is_whitespace());
            s.match_indices(&open).map(|(i, _)| i).find(tag)
        };
        while let Some(a) = starts(&s) {
            let end = s[a..].find(&close).map_or(s.len(), |e| a + e + close.len());
            s.replace_range(a..end, " ");
        }
    }
    let s = s.trim();
    s.chars().any(char::is_alphanumeric).then(|| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_common_words_are_lowercase() {
        assert!(COMMON.split_whitespace().all(|w| w == w.to_ascii_lowercase()));
    }

    #[test]
    fn tells_code_from_words() {
        for yes in ["ensure_can_read", "_outer_class_name", "MAX_ROWS", "QuerySet", "toUnixMillis", "buildPalette"] {
            assert!(code_shaped(yes), "{yes}");
        }
        for no in ["impact", "Fix", "Hotfix", "README", "__init__", "_total", "base", "a-b"] {
            assert!(!code_shaped(no), "{no}");
        }
        for w in ["GitHub", "impact", "Fix", "tools", "App", "OAuth", "__init__"] {
            assert!(common(w), "{w}");
        }
        for w in ["QuerySet", "ensure_can_read", "flush", "Batcher"] {
            assert!(!common(w), "{w}");
        }
    }

    #[test]
    fn knows_a_turn_nobody_typed() {
        let note = "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Agent \"helper\" finished: `ensure_can_read` in plot.py</summary>\n</task-notification>";
        assert_eq!(human_text(note), None);
        assert_eq!(human_text(&format!("[SYSTEM NOTIFICATION - NOT USER INPUT]\n{note}")), None);
        assert_eq!(human_text("<system-reminder>The date is today.</system-reminder>\n  "), None);
        assert_eq!(
            human_text("<system-reminder>x</system-reminder>Fix `Batcher.flush` please").as_deref(),
            Some("Fix `Batcher.flush` please")
        );
        // A subagent's report: alone, and with something a person wrote.
        let report = "<agent-message from=\"helper\">\nThe tests use `local_only`.\n</agent-message>";
        assert_eq!(human_text(report), None);
        assert_eq!(human_text(&format!("{report}\nMerge it")).as_deref(), Some("Merge it"));
        assert_eq!(human_text("Why does the build fail?").as_deref(), Some("Why does the build fail?"));
    }
}
