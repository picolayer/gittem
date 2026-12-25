//! What the repository already told gitleaks: the rules and allowlists of `.gitleaks.toml`, and
//! the findings `.gitleaksignore` lists. Read here so that one decision holds in both tools.

use std::path::Path;

use regex::Regex;
use toml::{Table, Value};

use super::formats::{Hit, entropy};

/// The comment gitleaks skips a line for.
pub(super) const INLINE: &str = "gitleaks:allow";

#[derive(Default)]
struct Allow {
    all: bool,
    paths: Vec<Regex>,
    regexes: Vec<Regex>,
    /// The regexes are for the whole line, not the secret.
    line: bool,
    stopwords: Vec<String>,
}

struct Rule {
    id: String,
    re: Regex,
    path: Option<Regex>,
    group: usize,
    entropy: f64,
    keywords: Vec<String>,
    allow: Vec<Allow>,
}

#[derive(Default)]
pub(super) struct Gitleaks {
    allow: Vec<Allow>,
    rules: Vec<Rule>,
    /// Its own rules stand instead of the built-in formats.
    pub only: bool,
    /// (file, line) of the findings it was told to ignore.
    ignored: Vec<(String, usize)>,
    /// What of the file couldn't be used.
    pub notes: Vec<String>,
}

fn strings(t: &Table, key: &str) -> Vec<String> {
    let all = t.get(key).and_then(Value::as_array).into_iter().flatten();
    all.filter_map(|v| v.as_str().map(String::from)).collect()
}

fn regexes(t: &Table, key: &str, notes: &mut Vec<String>) -> Vec<Regex> {
    let mut one = |s: &String| match Regex::new(s) {
        Ok(r) => Some(r),
        Err(_) => {
            notes.push(format!("a regular expression under `{key}` in .gitleaks.toml isn't one gittem can read"));
            None
        }
    };
    strings(t, key).iter().filter_map(&mut one).collect()
}

/// `[allowlist]` (one) and `[[allowlists]]` (several).
fn allows(t: &Table, notes: &mut Vec<String>) -> Vec<Allow> {
    let one = t.get("allowlist").and_then(Value::as_table);
    let many = t.get("allowlists").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_table);
    one.into_iter()
        .chain(many)
        // One for some rules only names rules gittem doesn't have.
        .filter(|a| !a.contains_key("targetRules"))
        .map(|a| Allow {
            all: a.get("condition").and_then(Value::as_str).is_some_and(|c| c.eq_ignore_ascii_case("and")),
            paths: regexes(a, "paths", notes),
            regexes: regexes(a, "regexes", notes),
            line: a.get("regexTarget").and_then(Value::as_str).is_some_and(|t| t != "secret"),
            stopwords: strings(a, "stopwords").iter().map(|s| s.to_lowercase()).collect(),
        })
        .collect()
}

impl Allow {
    fn covers(&self, path: &str, line: &str, value: &str) -> bool {
        let low = value.to_lowercase();
        let text = if self.line { line } else { value };
        let asked = [
            (!self.paths.is_empty()).then(|| self.paths.iter().any(|r| r.is_match(path))),
            (!self.regexes.is_empty()).then(|| self.regexes.iter().any(|r| r.is_match(text))),
            (!self.stopwords.is_empty()).then(|| self.stopwords.iter().any(|w| low.contains(w))),
        ];
        let mut asked = asked.into_iter().flatten().peekable();
        asked.peek().is_some() && if self.all { asked.all(|x| x) } else { asked.any(|x| x) }
    }
}

impl Gitleaks {
    pub fn load(root: &Path) -> Gitleaks {
        let read = |f: &str| std::fs::read_to_string(root.join(f)).ok();
        let mut g = read(".gitleaks.toml").map(|t| Gitleaks::parse(&t)).unwrap_or_default();
        // `file:rule:line`, or with a commit first.
        g.ignored = read(".gitleaksignore")
            .iter()
            .flat_map(|t| t.lines())
            .filter(|l| !l.trim_start().starts_with('#'))
            .filter_map(|l| {
                let p: Vec<&str> = l.trim().split(':').collect();
                let n = p.len();
                (n >= 3).then(|| Some((p[n - 3].to_string(), p[n - 1].parse().ok()?))).flatten()
            })
            .collect();
        g
    }

    fn parse(text: &str) -> Gitleaks {
        let mut g = Gitleaks::default();
        let Ok(t) = text.parse::<Table>() else {
            g.notes.push(".gitleaks.toml isn't valid TOML, so its rules and allowlists weren't used".into());
            return g;
        };
        g.allow = allows(&t, &mut g.notes);
        let extend = t.get("extend").and_then(Value::as_table);
        if extend.is_some_and(|e| e.contains_key("path") || e.contains_key("url")) {
            g.notes.push("the file .gitleaks.toml extends wasn't read".into());
        }
        for r in t.get("rules").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_table) {
            let id = r.get("id").and_then(Value::as_str).unwrap_or("rule").to_string();
            let Some(re) = r.get("regex").and_then(Value::as_str) else { continue };
            let Ok(re) = Regex::new(re) else {
                g.notes.push(format!("the rule `{id}` in .gitleaks.toml isn't one gittem can read"));
                continue;
            };
            let number = |k: &str| r.get(k).and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64)));
            g.rules.push(Rule {
                id,
                re,
                path: r.get("path").and_then(Value::as_str).and_then(|p| Regex::new(p).ok()),
                group: number("secretGroup").unwrap_or(0.0) as usize,
                entropy: number("entropy").unwrap_or(0.0),
                keywords: strings(r, "keywords").iter().map(|k| k.to_lowercase()).collect(),
                allow: allows(r, &mut g.notes),
            });
        }
        let default = extend.and_then(|e| e.get("useDefault")).and_then(Value::as_bool).unwrap_or(false);
        g.only = !g.rules.is_empty() && !default;
        g
    }

    /// What the repository's own rules find.
    pub fn scan(&self, path: &str, text: &str) -> Vec<Hit> {
        let mut out = Vec::new();
        if self.rules.is_empty() {
            return out;
        }
        for (i, line) in text.lines().enumerate() {
            let low = line.to_lowercase();
            for r in &self.rules {
                if !r.keywords.is_empty() && !r.keywords.iter().any(|k| low.contains(k))
                    || r.path.as_ref().is_some_and(|p| !p.is_match(path))
                {
                    continue;
                }
                for c in r.re.captures_iter(line) {
                    // Without a group named, gitleaks takes the first one that matched.
                    let first = || c.iter().skip(1).flatten().find(|m| !m.is_empty());
                    let m = if r.group > 0 { c.get(r.group) } else { first().or(c.get(0)) };
                    let Some(v) = m.map(|m| m.as_str()).filter(|v| !v.is_empty()) else { continue };
                    if (r.entropy > 0.0 && entropy(v) <= r.entropy) || r.allow.iter().any(|a| a.covers(path, line, v)) {
                        continue;
                    }
                    let what = format!("what `{}` in .gitleaks.toml looks for", r.id);
                    out.push(Hit { line: i + 1, what, value: v.into(), sure: true });
                }
            }
        }
        out
    }

    pub fn allows(&self, path: &str, at: usize, line: &str, value: &str) -> bool {
        line.contains(INLINE)
            || self.ignored.iter().any(|(p, l)| p == path && *l == at)
            || self.allow.iter().any(|a| a.covers(path, line, value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_rules_and_allowlists_are_used() {
        let g = Gitleaks::parse(
            "[allowlist]\npaths = ['''^vendor/''']\nstopwords = ['Sample']\n\
             [[rules]]\nid = 'shop'\nregex = '''shop_([a-z0-9]{8})'''\nkeywords = ['shop_']\n",
        );
        assert!(g.only && g.notes.is_empty());
        let h = g.scan("a.py", "x = 1\nk = 'shop_ab12cd34'\n");
        assert_eq!((h.len(), h[0].line, h[0].value.as_str()), (1, 2, "ab12cd34"));
        assert!(g.allows("vendor/a.py", 1, "", "ab12cd34") && !g.allows("a.py", 1, "", "ab12cd34"));
        assert!(g.allows("a.py", 1, "", "a-sample-one") && g.allows("a.py", 1, "k = 1 # gitleaks:allow", "v"));
    }

    #[test]
    fn extending_the_default_rules_keeps_the_formats() {
        let g = Gitleaks::parse("[extend]\nuseDefault = true\n[[rules]]\nid = 'x'\nregex = 'x(y'\n");
        assert!(!g.only && g.notes.len() == 1, "{:?}", g.notes);
        let both = "[[allowlists]]\ncondition = 'AND'\npaths = ['^a']\nregexes = ['^z']\n";
        let g = Gitleaks::parse(both);
        assert!(g.allows("a", 1, "", "zz") && !g.allows("a", 1, "", "yy") && !g.allows("b", 1, "", "zz"));
    }
}
