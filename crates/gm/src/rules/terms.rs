//! Comparing every rule with every other: each rule's words are read once, as sorted numbers, so
//! a repository with thousands of rules compares them in a moment. The answers are the ones of
//! `same_rule` and `similarity`, and of the plain `covers` and `conflicts` the tests compare with.

use std::collections::{HashMap, HashSet};

use super::parse::{negated, stripped, subject, words};

/// One rule's words, as numbers in ascending order.
pub(super) struct Terms {
    norm: String,
    words: Vec<u32>,
    subject: Vec<u32>,
    /// Without the words that forbid or ask.
    stripped: Vec<u32>,
    negated: bool,
}

/// The rules of a repository, by their normalized text.
pub(super) struct Lexicon {
    terms: HashMap<String, Terms>,
    /// For each word, how many distinct rules have it as a subject word.
    used: Vec<usize>,
}

impl Lexicon {
    pub(super) fn new<'a>(norms: impl Iterator<Item = &'a str>) -> Self {
        let mut ids: HashMap<String, u32> = HashMap::new();
        let mut terms: HashMap<String, Terms> = HashMap::new();
        let mut used: Vec<usize> = Vec::new();
        for norm in norms {
            if terms.contains_key(norm) {
                continue;
            }
            let mut number = |set: HashSet<&str>| {
                let mut v: Vec<u32> = set
                    .into_iter()
                    .map(|w| {
                        let next = ids.len() as u32;
                        *ids.entry(w.to_string()).or_insert(next)
                    })
                    .collect();
                v.sort_unstable();
                v
            };
            let t = Terms {
                norm: norm.to_string(),
                words: number(words(norm)),
                subject: number(subject(norm)),
                stripped: number(words(&stripped(norm))),
                negated: negated(norm),
            };
            used.resize(ids.len(), 0);
            for w in &t.subject {
                used[*w as usize] += 1;
            }
            terms.insert(norm.to_string(), t);
        }
        Lexicon { terms, used }
    }

    /// A rule given to `new`.
    pub(super) fn of(&self, norm: &str) -> &Terms {
        &self.terms[norm]
    }

    /// Whether `other` says what `rule` says, in other words (see `parse::covers`).
    pub(super) fn covers(&self, rule: &Terms, other: &Terms) -> bool {
        if rule.same(other) {
            return true;
        }
        let rare = self.terms.len().div_ceil(50).max(3);
        let (mut shared, mut has_rare) = (0, false);
        common(&rule.subject, &other.subject, |w| {
            shared += 1;
            has_rare |= self.used[w as usize] <= rare;
        });
        let n = rule.subject.len();
        shared > 0 && ((has_rare && shared >= 2.min(n)) || (shared >= 2 && shared * 5 >= n * 3))
    }
}

impl Terms {
    pub(super) fn same(&self, other: &Terms) -> bool {
        self.norm == other.norm
            || (self.negated == other.negated && jaccard(&self.words, &other.words) >= super::parse::NEAR)
    }

    pub(super) fn conflicts(&self, other: &Terms) -> bool {
        self.negated != other.negated && self.stripped.len() >= 2 && jaccard(&self.stripped, &other.stripped) >= 0.8
    }

    pub(super) fn repeats(&self, other: &Terms) -> bool {
        self.norm == other.norm || jaccard(&self.words, &other.words) >= 0.9
    }
}

/// Calls `f` with each number in both.
fn common(a: &[u32], b: &[u32], mut f: impl FnMut(u32)) {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                f(a[i]);
                i += 1;
                j += 1;
            }
        }
    }
}

fn jaccard(a: &[u32], b: &[u32]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut shared = 0;
    common(a, b, |_| shared += 1);
    shared as f64 / (a.len() + b.len() - shared) as f64
}

#[cfg(test)]
mod tests {
    use super::super::parse::{conflicts, covers, normalize, rule_df, same_rule, similarity};
    use super::*;

    #[test]
    fn answers_as_the_text_comparisons_do() {
        let norms: Vec<String> = [
            "Use pnpm for installing packages",
            "Use pnpm for installing all packages.",
            "Always use semicolons in TypeScript",
            "Never use semicolons in TypeScript",
            "Write commit subjects in the imperative mood",
            "Commit messages: imperative, under 72 characters",
            "Use uv for Python, never pip",
            "Run Python tools through `uv run`",
            "Never edit applied migrations",
            "Don't edit applied migrations",
            "Keep functions short",
            "Do it",
        ]
        .iter()
        .map(|r| normalize(r))
        .collect();
        let lex = Lexicon::new(norms.iter().map(String::as_str));
        let df = rule_df(norms.iter().map(String::as_str));
        for a in &norms {
            for b in &norms {
                let (x, y) = (lex.of(a), lex.of(b));
                assert_eq!(x.same(y), same_rule(a, b), "same: {a} / {b}");
                assert_eq!(x.conflicts(y), conflicts(a, b), "conflicts: {a} / {b}");
                assert_eq!(lex.covers(x, y), covers(a, b, &df), "covers: {a} / {b}");
                assert_eq!(x.repeats(y), a == b || similarity(a, b) >= 0.9, "repeats: {a} / {b}");
            }
        }
    }
}
