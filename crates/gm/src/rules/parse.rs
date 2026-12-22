//! Parsing instruction files into headings, rules and pointers, and comparing rules by their
//! words: normalized text, similarity, the same rule worded differently, contradicting rules.

use std::collections::HashSet;

use super::{Heading, Rule};

const MAX_RULES_PER_FILE: usize = 500;
/// Word-set similarity from which two rules count as the same rule worded differently.
pub(super) const NEAR: f64 = 0.75;

/// Lowercase, expand contractions, drop markdown and punctuation, collapse whitespace.
pub fn normalize(s: &str) -> String {
    let mut t = s.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'");
    for (a, b) in [
        ("don't", "do not"),
        ("doesn't", "does not"),
        ("can't", "cannot"),
        ("won't", "will not"),
        ("isn't", "is not"),
        ("aren't", "are not"),
        ("shouldn't", "should not"),
        ("mustn't", "must not"),
        ("didn't", "did not"),
        ("it's", "it is"),
    ] {
        t = t.replace(a, b);
    }
    let cleaned: String = t.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    let mut words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.first() == Some(&"please") {
        words.remove(0);
    }
    words.join(" ")
}

const STOP: &[&str] = &[
    "the", "a", "an", "to", "of", "in", "and", "or", "for", "with", "on", "is", "be", "it", "that", "this", "any",
    "all", "your", "you", "we", "our", "every", "each",
];
const NEG: &[&str] = &["not", "never", "no", "dont", "avoid", "without"];

/// Crude stemming so "committing" and "commits" match "commit".
fn stem(w: &str) -> &str {
    for suf in ["ing", "ed", "s"] {
        if let Some(s) = w.strip_suffix(suf)
            && s.len() >= 3
            && !w.ends_with("ss")
        {
            let b = s.as_bytes();
            // committ(ing) -> commit
            if suf != "s" && b.len() > 3 && b[b.len() - 1] == b[b.len() - 2] {
                return &s[..s.len() - 1];
            }
            return s;
        }
    }
    w
}

pub(super) fn words(norm: &str) -> HashSet<&str> {
    norm.split(' ').filter(|w| !w.is_empty() && !STOP.contains(w)).map(stem).collect()
}

/// Jaccard similarity of the content words of two normalized rules.
pub fn similarity(a: &str, b: &str) -> f64 {
    let (wa, wb) = (words(a), words(b));
    if wa.is_empty() || wb.is_empty() {
        return 0.0;
    }
    wa.intersection(&wb).count() as f64 / wa.union(&wb).count() as f64
}

/// Words that say how, not what: two rules sharing them aren't about the same thing.
const GENERIC: &[&str] = &[
    "use", "run", "do", "make", "sure", "always", "must", "should", "need", "code", "file", "when", "before", "after",
    "instead", "only", "prefer", "keep", "it", "are", "as", "by", "from", "if", "can", "will", "e", "g", "eg",
];

pub(super) fn subject(norm: &str) -> HashSet<&str> {
    words(norm).into_iter().filter(|w| !GENERIC.contains(w) && !NEG.contains(w)).collect()
}

/// How many distinct rules use each subject word, over every rule given: a word few rules use
/// names what a rule is about (`imperative`, `uv`, `migrations`).
#[cfg(test)]
pub(super) fn rule_df<'a>(norms: impl Iterator<Item = &'a str>) -> (std::collections::HashMap<String, usize>, usize) {
    let distinct: HashSet<&str> = norms.collect();
    let mut df: std::collections::HashMap<String, usize> = Default::default();
    for n in &distinct {
        for w in subject(n) {
            *df.entry(w.to_string()).or_default() += 1;
        }
    }
    (df, distinct.len())
}

/// Whether `other` says what `rule` says, in other words: it shares a word that few rules use and
/// another subject word, or most of the rule's subject words. Looser than [`same_rule`], for
/// "is this rule missing from that file": a rule written differently there isn't missing.
#[cfg(test)]
pub(super) fn covers(rule: &str, other: &str, df: &(std::collections::HashMap<String, usize>, usize)) -> bool {
    if same_rule(rule, other) {
        return true;
    }
    let (a, b) = (subject(rule), subject(other));
    let shared: Vec<&&str> = a.intersection(&b).collect();
    if shared.is_empty() {
        return false;
    }
    let rare = df.1.div_ceil(50).max(3);
    let has_rare = shared.iter().any(|w| df.0.get(**w).copied().unwrap_or(1) <= rare);
    (has_rare && shared.len() >= 2.min(a.len())) || (shared.len() >= 2 && shared.len() * 5 >= a.len() * 3)
}

pub(super) fn negated(norm: &str) -> bool {
    norm.split(' ').any(|w| NEG.contains(&w))
}

/// Same rule, possibly worded differently (and not one forbidding the other).
pub fn same_rule(a: &str, b: &str) -> bool {
    a == b || (negated(a) == negated(b) && similarity(a, b) >= NEAR)
}

/// The rule without the words that forbid or ask.
pub(super) fn stripped(norm: &str) -> String {
    norm.split(' ')
        .filter(|w| !NEG.contains(w) && !matches!(*w, "do" | "always" | "must" | "should"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Two rules that say the same thing, except one forbids what the other asks for.
#[cfg(test)]
pub(super) fn conflicts(a: &str, b: &str) -> bool {
    if negated(a) == negated(b) {
        return false;
    }
    let (sa, sb) = (stripped(a), stripped(b));
    words(&sa).len() >= 2 && similarity(&sa, &sb) >= 0.8
}

const IMPERATIVE: &[&str] = &[
    "always", "never", "do", "don't", "dont", "avoid", "prefer", "use", "run", "keep", "make", "ensure", "write",
    "add", "follow", "put", "place", "call", "return", "check", "test", "lint", "format", "commit", "push", "create",
    "update", "remove", "delete", "must", "only", "treat", "name", "import", "export", "store", "read", "wrap",
    "handle", "log", "validate", "document", "comment", "respect", "stay", "ask", "include", "exclude", "skip",
    "build", "install", "start", "stop", "describe", "explain", "verify", "fix", "limit", "split", "reuse", "match",
    "no", "please", "you", "split", "rebase", "squash", "pin", "mock", "prefer", "favor", "favour", "minimize",
    "default", "type", "use",
];

fn is_imperative(line: &str) -> bool {
    let first = line
        .split_whitespace()
        .next()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'')
        .to_lowercase();
    if IMPERATIVE.contains(&first.as_str()) {
        return true;
    }
    let n = normalize(line);
    line.len() <= 160 && n.split(' ').any(|w| matches!(w, "must" | "never" | "always" | "should"))
}

pub(super) struct Parsed {
    pub(super) headings: Vec<Heading>,
    pub(super) rules: Vec<Rule>,
    pub(super) applies_to: Option<String>,
    pub(super) always_apply: Option<bool>,
    pub(super) description: Option<String>,
    pub(super) nonblank: usize,
}

pub(super) fn parse(content: &str) -> Parsed {
    let lines: Vec<&str> = content.lines().collect();
    let mut start = 0;
    let (mut applies_to, mut always_apply, mut description) = (None, None, None);
    if lines.first().map(|l| l.trim() == "---").unwrap_or(false)
        && let Some(end) = lines.iter().skip(1).position(|l| l.trim() == "---")
    {
        for l in &lines[1..=end] {
            let Some((k, v)) = l.split_once(':') else { continue };
            let v = v.trim().trim_matches('"').trim_matches('\'').to_string();
            match k.trim() {
                "globs" | "applyTo" | "paths" if !v.is_empty() => applies_to = Some(v),
                "alwaysApply" => always_apply = Some(v == "true"),
                "description" if !v.is_empty() => description = Some(v),
                _ => {}
            }
        }
        start = end + 2;
    }
    let mut headings = Vec::new();
    let mut rules = Vec::new();
    let mut section: Option<String> = None;
    let mut in_fence = false;
    let mut nonblank = 0;
    for (i, raw) in lines.iter().enumerate().skip(start) {
        let t = raw.trim();
        if t.starts_with("```") || t.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || t.is_empty() {
            continue;
        }
        nonblank += 1;
        if t.starts_with('#') {
            let level = t.chars().take_while(|&c| c == '#').count();
            let rest = &t[level..];
            if level <= 6 && rest.starts_with(' ') {
                let text = rest.trim().trim_end_matches('#').trim().to_string();
                headings.push(Heading { level, text: text.clone(), line: i + 1 });
                section = Some(text);
                continue;
            }
        }
        if t.starts_with('|') || t.starts_with("<!--") || t.starts_with('<') {
            continue;
        }
        let t = t.trim_start_matches('>').trim();
        let bullet = strip_bullet(t);
        let candidate = match bullet {
            Some(b) => b,
            None if is_imperative(t) && t.len() <= 200 => t,
            None => continue,
        };
        let candidate = candidate.trim();
        if candidate.ends_with(':') || candidate.is_empty() {
            continue;
        }
        let norm = normalize(candidate);
        if norm.split(' ').count() < 2 {
            continue;
        }
        if rules.len() < MAX_RULES_PER_FILE {
            let text: String = candidate.chars().take(400).collect();
            rules.push(Rule { text, norm, line: i + 1, section: section.clone(), enforced_by: vec![] });
        }
    }
    Parsed { headings, rules, applies_to, always_apply, description, nonblank }
}

fn strip_bullet(t: &str) -> Option<&str> {
    let rest = if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).or_else(|| t.strip_prefix("+ ")) {
        r
    } else {
        let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
        if digits == 0 || digits > 3 {
            return None;
        }
        let r = &t[digits..];
        r.strip_prefix(". ").or_else(|| r.strip_prefix(") "))?
    };
    let rest = rest.trim_start();
    Some(
        rest.strip_prefix("[ ] ")
            .or_else(|| rest.strip_prefix("[x] "))
            .or_else(|| rest.strip_prefix("[X] "))
            .unwrap_or(rest),
    )
}

pub(super) const INSTRUCTION_NAMES: &[&str] = &[
    "CLAUDE.md",
    "AGENTS.md",
    "GEMINI.md",
    ".cursorrules",
    "copilot-instructions.md",
    "CONVENTIONS.md",
    ".windsurfrules",
    ".clinerules",
    "guidelines.md",
];

/// `@path` imports in a CLAUDE.md / GEMINI.md, resolved relative to the file's directory.
pub(super) fn imports(content: &str, dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for line in content.lines() {
        let t = line.trim();
        if t.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        for tok in t.split_whitespace() {
            let Some(p) = tok.strip_prefix('@') else { continue };
            let p = p.trim_end_matches([',', ')', ';', '`']);
            if p.starts_with('~') || p.starts_with('/') || !(p.contains('/') || p.contains('.')) || p.contains('@') {
                continue;
            }
            out.push(join_rel(dir, p.trim_start_matches("./")));
        }
    }
    out
}

pub(super) fn join_rel(dir: &str, p: &str) -> String {
    let mut parts: Vec<&str> = if dir.is_empty() { Vec::new() } else { dir.split('/').collect() };
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ignores_case_punctuation_markdown_and_contractions() {
        assert_eq!(normalize("**Don't** use `unwrap()` in library code."), "do not use unwrap in library code");
        assert_eq!(normalize("Please run   cargo fmt!"), "run cargo fmt");
        assert_eq!(normalize("Do NOT use unwrap() in library code"), normalize("don’t use unwrap in library code"));
    }

    #[test]
    fn parse_extracts_bullets_numbered_and_imperatives_but_not_code_or_prose() {
        let md = "---\nglobs: src/**/*.ts\nalwaysApply: false\n---\n# Style\n\nThis project is a demo.\n- Use pnpm, not npm.\n1. Run tests before pushing\n* [ ] Keep PRs small\nNever commit secrets.\n```\n- not a rule\n```\n## Notes\nSome long prose paragraph that explains nothing in particular.\n";
        let p = parse(md);
        let texts: Vec<&str> = p.rules.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(
            texts,
            vec!["Use pnpm, not npm.", "Run tests before pushing", "Keep PRs small", "Never commit secrets."]
        );
        assert_eq!(p.headings.len(), 2);
        assert_eq!(p.rules[0].section.as_deref(), Some("Style"));
        assert_eq!(p.applies_to.as_deref(), Some("src/**/*.ts"));
        assert_eq!(p.always_apply, Some(false));
    }

    #[test]
    fn similarity_and_conflicts() {
        let a = normalize("Use pnpm for installing packages");
        let b = normalize("Use pnpm for installing all packages.");
        assert!(similarity(&a, &b) >= NEAR);
        assert!(similarity(&a, &normalize("Write tests first")) < 0.3);
        assert!(conflicts(
            &normalize("Always use semicolons in TypeScript"),
            &normalize("Never use semicolons in TypeScript")
        ));
        assert!(!conflicts(&normalize("Never use semicolons"), &normalize("Never use semicolons")));
    }
}
