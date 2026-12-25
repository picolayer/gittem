//! Issues and pull requests about the same thing as a text, found by the words they share: rare
//! ones count, common ones and the repository's templates don't. No model. The weights and the
//! bar for speaking unasked come from issues public repositories closed as duplicates
//! (`bench/features`, `similar`).

mod command;
pub mod read;
#[cfg(test)]
pub(crate) mod tests;
mod words;

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub use command::{Opening, closes, numbers, opening};
pub use words::on_branch;
use words::{Terms, terms};

/// Closed for longer than this, an issue isn't an answer to a new one.
pub const RECENT_DAYS: u64 = 90;
/// A title's words count this often, against once for the body's.
const TITLE: f32 = 3.0;
/// How fast a repeated word stops counting, and how much a long text is held against it (BM25).
const K1: f32 = 1.2;
const LENGTH: f32 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Issue,
    PullRequest,
}

/// An issue or a pull request, with its words instead of its text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Doc {
    pub kind: Kind,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    /// open, draft, closed or merged.
    pub state: String,
    pub created_at: u64,
    pub updated_at: u64,
    pub closed_at: Option<u64>,
    /// The branch a pull request comes from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// What it stands for: the issue it was closed as a duplicate of, or those a pull request closes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub about: Vec<u64>,
    /// Opened by a bot: a dependency update resembles the one before it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bot: bool,
    title_terms: Terms,
    body_terms: Terms,
}

impl Doc {
    /// Open, or closed not long before `at` (ms).
    fn recent(&self, at: u64) -> bool {
        self.closed_at.is_none_or(|t| t + RECENT_DAYS * 86_400_000 > at)
    }

    /// How often it has the word: (with the title's weight, in the title).
    fn count(&self, w: u32) -> f32 {
        let of = |t: &Terms| t.binary_search_by_key(&w, |x| x.0).map_or(0.0, |i| f32::from(t[i].1));
        TITLE * of(&self.title_terms) + of(&self.body_terms)
    }

    fn length(&self) -> f32 {
        let sum = |t: &Terms| t.iter().map(|x| f32::from(x.1)).sum::<f32>();
        TITLE * sum(&self.title_terms) + sum(&self.body_terms)
    }
}

/// A project's issues and pull requests, as last read.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Corpus {
    /// When they were last brought up to date, and when all were read, ms.
    pub read_at: u64,
    pub full_at: u64,
    pub docs: Vec<Doc>,
    /// Lines many of them have: the repository's templates, by hash.
    templates: HashSet<u32>,
}

/// What is looked for.
#[derive(Debug, Default, Clone)]
pub struct Query {
    pub title: String,
    pub body: String,
    /// The one asked about, which isn't an answer.
    pub number: Option<u64>,
    /// Only this kind counts, each for itself: a pull request isn't its issue.
    pub only: Option<Kind>,
    /// Only those with a lower number: what was there when this one was filed.
    pub before: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Hit {
    pub kind: Kind,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub author: String,
    pub state: String,
    pub updated_at: u64,
    /// The issue it was closed as a duplicate of, when that one closed too long ago to be listed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<u64>,
    /// What led here, when it's another: a duplicate closed for this one, a pull request for it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub via: Vec<Via>,
    /// Words of the question it has, the rarest first.
    pub shares: Vec<String>,
    /// Near enough to name without being asked.
    pub strong: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Via {
    pub kind: Kind,
    pub number: u64,
    pub title: String,
    pub state: String,
}

impl Corpus {
    pub fn get(&self, number: u64) -> Option<&Doc> {
        self.docs.iter().find(|d| d.number == number)
    }

    /// The nearest first, at most `limit`.
    pub fn similar(&self, q: &Query, now: u64, limit: usize) -> Vec<Hit> {
        let (title, body, said) = match q.number.and_then(|n| self.get(n)) {
            Some(d) if q.title.is_empty() => (d.title_terms.clone(), d.body_terms.clone(), terms(&d.title, None).1),
            _ => {
                let (t, mut said) = terms(&q.title, None);
                let (b, more) = terms(&q.body, Some(&self.templates));
                said.extend(more);
                (t, b, said)
            }
        };
        let mut asked: HashMap<u32, f32> = title.iter().map(|(w, _)| (*w, TITLE)).collect();
        for (w, n) in &body {
            *asked.entry(*w).or_default() += 0.5 * f32::from((*n).min(3)).sqrt();
        }
        let total = self.docs.len() as f32;
        if asked.is_empty() || self.docs.is_empty() {
            return vec![];
        }
        // Each document's counts of the words asked for, and in how many each is.
        let words: Vec<(u32, f32)> = asked.into_iter().collect();
        let mut within = vec![0u32; words.len()];
        let mut length = 0.0;
        let counts: Vec<(Vec<(usize, f32)>, f32)> = self
            .docs
            .iter()
            .map(|d| {
                let has: Vec<(usize, f32)> =
                    words.iter().enumerate().map(|(i, (w, _))| (i, d.count(*w))).filter(|x| x.1 > 0.0).collect();
                has.iter().for_each(|(i, _)| within[*i] += 1);
                let l = d.length();
                length += l;
                (has, l)
            })
            .collect();
        let average = (length / total).max(1.0);
        let rare: Vec<f32> = within.iter().map(|n| rarity(*n as f32, total)).collect();
        let score = |(has, l): &(Vec<(usize, f32)>, f32)| -> f32 {
            let slow = K1 * (1.0 - LENGTH + LENGTH * l / average);
            has.iter().map(|(i, n)| words[*i].1 * rare[*i] * n * (K1 + 1.0) / (n + slow)).sum()
        };
        // What stands for another issue counts for that one.
        let at: HashMap<u64, usize> = self.docs.iter().enumerate().map(|(i, d)| (d.number, i)).collect();
        let mut groups: HashMap<usize, Vec<(f32, usize)>> = HashMap::new();
        for (i, d) in self.docs.iter().enumerate() {
            let later = q.before.is_some_and(|n| d.number >= n);
            if later || Some(d.number) == q.number || counts[i].0.is_empty() || q.only.is_some_and(|k| k != d.kind) {
                continue;
            }
            let own = |n: &u64| Some(*n) != q.number;
            let mut to: Vec<usize> = match q.only {
                None => d.about.iter().filter(|n| own(n)).filter_map(|n| at.get(n).copied()).collect(),
                Some(_) => vec![],
            };
            to.retain(|i| self.docs[*i].recent(now) && q.before.is_none_or(|n| self.docs[*i].number < n));
            if to.is_empty() && d.recent(now) && !d.bot {
                to.push(i);
            }
            let s = score(&counts[i]);
            for t in to {
                groups.entry(t).or_default().push((s, i));
            }
        }
        let mut ranked: Vec<_> = groups
            .into_iter()
            .map(|(t, mut from)| {
                from.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
                let more: f32 = from.iter().skip(1).take(3).map(|x: &(f32, usize)| x.0).sum();
                (from[0].0 + 0.15 * more, t, from)
            })
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let second = ranked.get(1).map_or(0.0, |x| x.0);
        let mut out = Vec::new();
        for (n, (s, t, from)) in ranked.into_iter().take(limit).enumerate() {
            let d = &self.docs[t];
            let best = from[0].1;
            // The nearest is far ahead of the rest, or has nearly the same title.
            let alike = if n == 0 { self.alike(&title, &self.docs[best].title_terms) } else { 0.0 };
            let strong = n == 0 && (alike > SAME_TITLE || 2.0 * (1.0 - second / s) + alike > SPEAK);
            let mut shares: Vec<(f32, u32)> = counts[best].0.iter().map(|(i, _)| (rare[*i], words[*i].0)).collect();
            shares.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
            out.push(Hit {
                kind: d.kind,
                number: d.number,
                title: d.title.clone(),
                url: d.url.clone(),
                author: d.author.clone(),
                state: d.state.clone(),
                updated_at: d.updated_at,
                duplicate_of: d.about.first().copied().filter(|_| d.kind == Kind::Issue),
                via: from
                    .iter()
                    .filter(|(x, i)| *i != t && *x >= 0.5 * from[0].0)
                    .take(3)
                    .map(|(_, i)| &self.docs[*i])
                    .map(|v| Via { kind: v.kind, number: v.number, title: v.title.clone(), state: v.state.clone() })
                    .collect(),
                shares: shares.iter().filter_map(|(_, w)| said.get(w).cloned()).take(5).collect(),
                strong,
            });
        }
        out
    }

    /// How alike two titles are, 0 to 1, by their words' rarity.
    fn alike(&self, a: &Terms, b: &Terms) -> f32 {
        let total = self.docs.len() as f32;
        let weigh = |w: u32| rarity(self.docs.iter().filter(|d| d.count(w) > 0.0).count() as f32, total);
        let sum = |t: &Terms| t.iter().map(|x| weigh(x.0)).sum::<f32>();
        let both: f32 = a.iter().filter(|x| b.binary_search_by_key(&x.0, |y| y.0).is_ok()).map(|x| weigh(x.0)).sum();
        both / (sum(a) * sum(b)).sqrt().max(f32::MIN_POSITIVE)
    }
}

/// The bar for naming the nearest unasked: `bench/features --feature similar` counts how often it
/// is right, and how often it speaks on issues nobody marked as duplicates.
const SPEAK: f32 = 1.3;
/// Titles this alike are enough, also when several issues have one.
const SAME_TITLE: f32 = 0.75;

fn rarity(within: f32, total: f32) -> f32 {
    (1.0 + (total - within + 0.5) / (within + 0.5)).ln()
}
