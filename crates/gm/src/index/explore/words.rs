//! Words to search terms: identifiers split into their parts, lowercased and stemmed, with
//! common English words left out, and each term hashed.

use std::collections::HashSet;
use std::sync::OnceLock;

const STOP: &[&str] = &[
    "a",
    "an",
    "and",
    "are",
    "as",
    "at",
    "be",
    "been",
    "but",
    "by",
    "can",
    "could",
    "did",
    "do",
    "does",
    "for",
    "from",
    "had",
    "has",
    "have",
    "he",
    "her",
    "his",
    "how",
    "i",
    "if",
    "in",
    "into",
    "is",
    "it",
    "its",
    "just",
    "me",
    "my",
    "no",
    "not",
    "of",
    "on",
    "or",
    "our",
    "she",
    "so",
    "than",
    "that",
    "the",
    "their",
    "them",
    "then",
    "there",
    "these",
    "they",
    "this",
    "those",
    "to",
    "too",
    "us",
    "was",
    "we",
    "were",
    "what",
    "when",
    "where",
    "which",
    "while",
    "who",
    "why",
    "will",
    "with",
    "would",
    "you",
    "your",
    "also",
    "should",
    "may",
    "might",
    "some",
    "any",
    "all",
    "more",
    "most",
    "other",
    "such",
    "only",
    "same",
    "very",
    "here",
    "about",
    "after",
    "before",
    "because",
    "each",
    "both",
    "like",
    "get",
    "got",
    "seem",
    "seems",
    "think",
    "want",
    "way",
    "well",
    "one",
    "two",
    "e",
    "g",
    "eg",
    "ie",
    "etc",
    "http",
    "https",
    "www",
    "com",
    "org",
    "github",
    "issue",
    "ticket",
    "thank",
    "thanks",
    "please",
    "hi",
    "hello",
    "let",
    "lets",
    "know",
    "make",
    "made",
    "see",
    "said",
    "say",
    "use",
    "used",
    "using",
    "currently",
    "now",
    "still",
];

pub(super) fn is_stop(w: &str) -> bool {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| STOP.iter().copied().collect()).contains(w)
}

/// A light stemmer so plurals and -ing/-ed forms meet: `queries` → `query`, `parsing`,
/// `parsed` and `parse` → `pars`. The same on both sides, so its mistakes cancel out.
pub(super) fn stem(w: &str) -> String {
    let mut s = w.to_string();
    let n = s.len();
    if s.ends_with("sses") {
        s.truncate(n - 2);
    } else if s.ends_with("ies") && n > 4 {
        s.truncate(n - 3);
        s.push('y');
    } else if s.ends_with('s') && !s.ends_with("ss") && !s.ends_with("us") && !s.ends_with("is") && n > 3 {
        s.truncate(n - 1);
    }
    let n = s.len();
    let cut = if s.ends_with("ing") && n > 5 {
        3
    } else if s.ends_with("ed") && n > 4 && !s.ends_with("eed") {
        2
    } else {
        0
    };
    if cut > 0 && s[..n - cut].bytes().any(|b| b"aeiouy".contains(&b)) {
        s.truncate(n - cut);
        let b = s.as_bytes();
        let m = b.len();
        if m > 2 && b[m - 1] == b[m - 2] && !b"aeiouylsz".contains(&b[m - 1]) {
            s.truncate(m - 1);
        }
    }
    if s.ends_with('e') && s.len() > 3 {
        s.pop();
    }
    s
}

/// A stemmed question word the code never uses, as two words the code does: `timezon` →
/// (`tim`, `zon`) where the code writes `localTime(at, zone)`, `dataset` where it writes `dataSet`. The split
/// whose shorter half is longest; none when either half is a stop word or shorter than 3.
pub(super) fn split_compound(w: &str, known: impl Fn(u32) -> bool) -> Option<(String, String)> {
    if w.len() < 6 || !w.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    (3..=w.len() - 3)
        .filter(|&i| !is_stop(&w[..i]) && !is_stop(&w[i..]))
        .map(|i| (stem(&w[..i]), stem(&w[i..])))
        .filter(|(a, b)| a.len() >= 3 && b.len() >= 3 && known(fnv(a)) && known(fnv(b)))
        .max_by_key(|(a, b)| a.len().min(b.len()))
}

pub(super) fn fnv(s: &str) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    h
}

/// The parts of an identifier: `parseHTTPDate2` → parse, HTTP, Date2; `bulk_create` → bulk, create.
pub(super) fn parts(word: &str) -> Vec<&str> {
    let b = word.as_bytes();
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..b.len() {
        if b[i] == b'_' {
            if i > start {
                out.push(&word[start..i]);
            }
            start = i + 1;
            continue;
        }
        if i > start {
            let (p, c) = (b[i - 1], b[i]);
            let lower_to_upper = (p.is_ascii_lowercase() || p.is_ascii_digit()) && c.is_ascii_uppercase();
            let acronym_end = p.is_ascii_uppercase()
                && c.is_ascii_uppercase()
                && b.get(i + 1).is_some_and(|n| n.is_ascii_lowercase());
            if lower_to_upper || acronym_end {
                out.push(&word[start..i]);
                start = i;
            }
        }
    }
    if start < b.len() {
        out.push(&word[start..]);
    }
    out
}

/// Every search term in `text`: each word's parts, lowercased and stemmed, and the whole
/// identifier when it has more than one part (`ModelChoiceField` also gives `modelchoicefield`).
/// `f(term, whole)`.
pub(super) fn each_term(text: &str, mut f: impl FnMut(&str, bool)) {
    each_word(text, |w| {
        let ps = parts(w);
        if ps.len() > 1 {
            let whole: String = w.chars().filter(|c| *c != '_').collect::<String>().to_ascii_lowercase();
            if whole.len() >= 3 {
                f(&stem(&whole), true);
            }
        }
        for p in ps {
            if p.len() < 2 || p.bytes().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let l = p.to_ascii_lowercase();
            if is_stop(&l) {
                continue;
            }
            f(&stem(&l), false);
        }
    });
}

/// Runs of `[A-Za-z0-9_]` with at least one letter.
pub(super) fn each_word(text: &str, mut f: impl FnMut(&str)) {
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_alphanumeric() || b[i] == b'_' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let w = &text[s..i];
            if w.len() >= 2 && w.bytes().any(|c| c.is_ascii_alphabetic()) {
                f(w);
            }
        } else {
            i += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_identifiers() {
        assert_eq!(parts("parseHTTPDate2"), vec!["parse", "HTTP", "Date2"]);
        assert_eq!(parts("bulk_create"), vec!["bulk", "create"]);
        assert_eq!(parts("__init__"), vec!["init"]);
        assert_eq!(parts("QuerySet"), vec!["Query", "Set"]);
    }

    #[test]
    fn stems_forms_together() {
        assert_eq!(stem("queries"), "query");
        assert_eq!(stem("parsing"), stem("parse"));
        assert_eq!(stem("parsed"), stem("parse"));
        assert_eq!(stem("migrations"), stem("migration"));
        assert_eq!(stem("running"), "run");
        assert_eq!(stem("class"), "class");
        assert_eq!(stem("status"), "status");
    }
}
