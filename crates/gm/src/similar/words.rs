//! The words of an issue: names of code in parts and whole, endings cut off, hashed.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

/// Words by hash with how often each is there, sorted.
pub(super) type Terms = Vec<(u32, u8)>;

/// A long log says no more than its beginning.
const MOST: usize = 400;

static WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z_][A-Za-z0-9_]*(?:[.\-/:][A-Za-z0-9_]+)*|\d+(?:\.\d+)+").unwrap());
static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Z]+|[A-Z]?[a-z]+|\d+").unwrap());
static NOISE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->|https?://\S+").unwrap());

const STOP: &str = "the a an and or but if then else when while of to in on at by for with from as is are was were be \
been being it its this that these those we you they he she my our your not no do does did done can could should would \
will may might have has had there here what which who how why all any some more most other into out up down over so \
than too very just also only same such about after before again where both each few own don now use using used get \
got one two new";

static STOPPED: LazyLock<HashSet<&str>> = LazyLock::new(|| STOP.split_whitespace().collect());

/// FNV-1a: kept on disk, so it must not change with the compiler.
pub(super) fn id(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// A line as templates are compared by.
pub(super) fn line(l: &str) -> Option<u32> {
    let l = l.trim();
    (!l.is_empty()).then(|| id(&l.to_lowercase()))
}

pub(super) fn plain(text: &str) -> String {
    NOISE.replace_all(text, " ").into_owned()
}

/// `parsing`, `parsed` and `parses` are one word.
fn stem(w: &str) -> &str {
    for end in ["ings", "ing", "ed", "es", "s"] {
        if let Some(s) = w.strip_suffix(end)
            && s.len() >= 4
        {
            return s;
        }
    }
    w
}

/// `HTTPServer` is `http` and `server`: of a run of capitals, the last starts the next word.
fn parts(w: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let found: Vec<_> = PART.find_iter(w).map(|m| (m.start(), m.end())).collect();
    let mut from = None;
    for (i, (a, b)) in found.iter().enumerate() {
        let start = from.take().unwrap_or(*a);
        let capitals = w[*a..*b].bytes().all(|c| c.is_ascii_uppercase());
        let next = found.get(i + 1).filter(|n| n.0 == *b && w.as_bytes()[n.0].is_ascii_lowercase());
        if let (true, Some(_)) = (capitals, next) {
            if b - start > 1 {
                out.push(&w[start..b - 1]);
            }
            from = Some(b - 1);
            continue;
        }
        out.push(&w[start..*b]);
    }
    out
}

/// A text's words, and how each was written. Lines in `templates` don't count.
pub(super) fn terms(text: &str, templates: Option<&HashSet<u32>>) -> (Terms, HashMap<u32, String>) {
    let mut n: HashMap<u32, u8> = HashMap::new();
    let mut said = HashMap::new();
    let mut left = if templates.is_some() { MOST } else { usize::MAX };
    let text = plain(text);
    let known = |l: &&str| !line(l).is_some_and(|h| templates.is_some_and(|t| t.contains(&h)));
    'all: for l in text.lines().filter(known) {
        for m in WORD.find_iter(l) {
            let whole = m.as_str();
            let ps = parts(whole);
            let own = (ps.len() > 1).then(|| (whole.to_lowercase(), whole));
            let small = ps.iter().filter_map(|p| {
                let low = p.to_lowercase();
                let counts =
                    low.len() > 1 && !STOPPED.contains(low.as_str()) && !low.bytes().all(|c| c.is_ascii_digit());
                counts.then(|| (stem(&low).to_string(), *p))
            });
            for (w, written) in own.into_iter().chain(small) {
                if left == 0 {
                    break 'all;
                }
                left -= 1;
                let h = id(&w);
                let c = n.entry(h).or_default();
                *c = c.saturating_add(1);
                said.entry(h).or_insert_with(|| written.to_string());
            }
        }
    }
    let mut out: Terms = n.into_iter().collect();
    out.sort_unstable();
    (out, said)
}

/// The issue a branch is named after: `412-fix-login`, `fix/issue-412`, `gh412`. A number inside
/// the name only counts when the word before it says so: `node-22` is about a version.
pub fn on_branch(branch: &str) -> Option<u64> {
    let words: Vec<&str> = branch.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let named = |w: &str| matches!(w.to_ascii_lowercase().as_str(), "issue" | "issues" | "gh" | "bug" | "ticket");
    let number = |w: &str| w.parse::<u64>().ok().filter(|n| *n > 0 && w.len() <= 6);
    for (i, w) in words.iter().enumerate() {
        let digits = w.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        let prefix = &w[..w.len() - digits.len()];
        if (named(prefix) || prefix.is_empty() && i > 0 && named(words[i - 1]))
            && let Some(n) = number(digits)
        {
            return Some(n);
        }
    }
    // First in the name's last part: `ann/412-fix-login`.
    let last = branch.rsplit('/').next().unwrap_or(branch);
    let (first, rest) = last.split_once(['-', '_']).unwrap_or((last, ""));
    // `2026-12-25` and `3-0-release` are a date and a version.
    let again = rest.split(['-', '_', '.']).next().is_some_and(|w| number(w).is_some());
    number(first).filter(|n| !again && *n >= 10 && !rest.is_empty())
}
