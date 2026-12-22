//! Incident write-ups as `lesson` notes on the code they name: what to do differently, the cause
//! and a link, short enough to be read while someone edits that code. And lessons with the same
//! cause, which say that a note wasn't enough.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;

use super::Note;
use super::import::Found;
use crate::index::{CodeIndex, is_test_path};

/// Where teams keep them, when no folder is given.
const DIRS: &[&str] = &[
    "docs/postmortems",
    "docs/post-mortems",
    "docs/incidents",
    "docs/outages",
    "docs/retros",
    "docs/ops/incidents",
    "docs/ops/postmortems",
    "doc/postmortems",
    "doc/incidents",
    "postmortems",
    "post-mortems",
    "incidents",
];
/// Places a lesson is shown at, besides its anchor.
const ALSO: usize = 4;
/// A fix that changed more code files than this says little about where the lesson belongs.
const FIX_FILES: usize = 12;

fn re(cell: &'static OnceLock<Regex>, s: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(s).unwrap())
}

/// The write-ups in `dir`, or in the usual folders: lessons, and (file, why) for those that can't
/// be one.
pub fn found_incidents(root: &Path, idx: &CodeIndex, dir: Option<&str>) -> (Vec<Found>, Vec<(String, String)>) {
    let dirs: Vec<&str> = dir.map_or(DIRS.to_vec(), |d| vec![d.trim_start_matches("./").trim_end_matches('/')]);
    let (mut out, mut skipped) = (Vec::new(), Vec::new());
    for rel in dirs.iter().flat_map(|d| write_ups(root, d)) {
        let Ok(text) = std::fs::read_to_string(root.join(&rel)) else { continue };
        let w = WriteUp::read(&rel, &text);
        let Some(lesson) = w.lesson() else {
            skipped.push((rel, "no lesson, prevention, action items or root cause in it".into()));
            continue;
        };
        let mut places = named(root, idx, &rel, &text);
        if places.is_empty() {
            places = fixed(root, idx, &text);
        }
        if places.is_empty() {
            skipped.push((rel, "it names no code here, and no fix whose files can be read".into()));
            continue;
        }
        let cause = w.cause().filter(|c| *c != lesson).map(|c| format!("\n\nCause: {c}")).unwrap_or_default();
        out.push(Found {
            from: format!("incident:{rel}"),
            kind: "lesson".into(),
            text: format!("{}\n\n{lesson}{cause}\n\nThe write-up: `{rel}`.", w.title),
            also: places.iter().skip(1).take(ALSO).cloned().collect(),
            anchors: places.into_iter().take(1).collect(),
            accepted: false,
            author: None,
            created: w.date,
        });
    }
    (out, skipped)
}

/// The Markdown files under a folder, by year or not, without its index and templates.
fn write_ups(root: &Path, dir: &str) -> Vec<String> {
    let mut out: Vec<String> = ignore::WalkBuilder::new(root.join(dir))
        .max_depth(Some(4))
        .build()
        .flatten()
        .filter(|e| e.path().is_file() && e.path().extension().is_some_and(|x| x == "md" || x == "mdx"))
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            !(n.starts_with("readme") || n.starts_with("index") || n.contains("template"))
        })
        .filter_map(|e| Some(e.path().strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/")))
        .collect();
    out.sort();
    out
}

struct Section {
    name: String,
    level: usize,
    body: String,
}

struct WriteUp {
    title: String,
    date: Option<String>,
    sections: Vec<Section>,
}

impl WriteUp {
    /// Sections start at a heading or at a label in bold (`**Root cause:** …`), or come from the
    /// front matter (`root_cause: …`).
    fn read(rel: &str, text: &str) -> WriteUp {
        static LABEL: OnceLock<Regex> = OnceLock::new();
        static DATE: OnceLock<Regex> = OnceLock::new();
        let label = re(&LABEL, r"^(?:[-*]\s+)?(?:\*\*|__)([A-Za-z][^*_:]{2,40}?)\s*:?\s*(?:\*\*|__)\s*:?\s*(.*)$");
        let date = re(&DATE, r"\b(20\d\d-[01]\d-[0-3]\d)\b");
        let (mut title, mut sections) = (String::new(), Vec::<Section>::new());
        let mut body = text;
        if let Some((front, rest)) = text.strip_prefix("---\n").and_then(|t| t.split_once("\n---")) {
            body = rest.trim_start_matches('-');
            if let Ok(serde_yaml_ng::Value::Mapping(m)) = serde_yaml_ng::from_str(front) {
                for (k, v) in &m {
                    let (Some(k), Some(v)) = (k.as_str(), v.as_str()) else { continue };
                    if k.eq_ignore_ascii_case("title") {
                        title = v.trim().to_string();
                    } else {
                        let name = k.replace(['_', '-'], " ").to_lowercase();
                        sections.push(Section { name, level: 9, body: v.to_string() });
                    }
                }
            }
        }
        let mut fenced = false;
        for line in body.lines() {
            let t = line.trim();
            if t.starts_with("```") || t.starts_with("~~~") {
                fenced = !fenced;
                continue;
            }
            // Logs and code say what happened, not what to do.
            if fenced {
                continue;
            }
            let hashes = t.bytes().take_while(|b| *b == b'#').count();
            if hashes > 0 && t[hashes..].starts_with(' ') {
                let h = t[hashes..].trim().trim_end_matches('#').trim();
                if title.is_empty() && hashes == 1 {
                    title = h.to_string();
                } else {
                    sections.push(Section { name: h.to_lowercase(), level: hashes, body: String::new() });
                }
            } else if let Some(c) = label.captures(t).filter(|c| topic(&c[1].to_lowercase()).is_some()) {
                sections.push(Section { name: c[1].to_lowercase(), level: 9, body: format!("{}\n", &c[2]) });
            } else if let Some(s) = sections.last_mut() {
                // A label's text is its paragraph or list: what follows is about something else.
                if t.is_empty() && s.level == 9 && !s.body.trim().is_empty() {
                    sections.push(Section { name: String::new(), level: 9, body: String::new() });
                    continue;
                }
                s.body.push_str(line);
                s.body.push('\n');
            }
        }
        let stem = rel.rsplit('/').next().unwrap_or(rel).rsplit_once('.').map_or(rel, |x| x.0);
        if title.is_empty() {
            title = date.replace(stem, "").replace(['-', '_'], " ").trim().to_string();
        }
        let on = date.find(stem).or_else(|| date.find(text)).map(|m| m.as_str().to_string());
        WriteUp { title: plain(&title, 120), date: on, sections }
    }

    /// The first section about a topic that says something, with the parts under it.
    fn about(&self, want: Topic) -> Option<String> {
        (0..self.sections.len()).filter(|&i| topic(&self.sections[i].name) == Some(want)).find_map(|i| {
            let s = &self.sections[i];
            let mut body = s.body.clone();
            for sub in self.sections[i + 1..].iter().take_while(|x| x.level > s.level && x.level < 9) {
                // "What went well" and "where we got lucky" aren't lessons.
                if !["well", "lucky", "luck"].iter().any(|w| sub.name.ends_with(w)) {
                    body.push('\n');
                    body.push_str(&sub.body);
                }
            }
            points(&body)
        })
    }

    fn cause(&self) -> Option<String> {
        self.about(Topic::Cause).map(|c| plain(&c, 220))
    }

    fn lesson(&self) -> Option<String> {
        [Topic::Lesson, Topic::Prevention, Topic::Actions, Topic::Cause]
            .into_iter()
            .find_map(|t| self.about(t))
            .map(|l| plain(&l, 320))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Topic {
    Lesson,
    Prevention,
    Actions,
    Cause,
}

/// What a heading is about, whatever its number, emoji or wording.
fn topic(h: &str) -> Option<Topic> {
    let has = |ws: &[&str]| ws.iter().any(|w| h.contains(w));
    if has(&["lesson", "learning", "takeaway", "learned", "do differently"]) {
        Some(Topic::Lesson)
    } else if has(&["prevent", "avoid this", "not happen again", "never again"]) {
        Some(Topic::Prevention)
    } else if has(&[
        "action item",
        "actions",
        "follow-up",
        "follow up",
        "followup",
        "corrective",
        "next steps",
        "remediation",
    ]) {
        Some(Topic::Actions)
    } else if has(&["root cause", "why it happened", "why did"])
        || h.trim_matches(|c: char| !c.is_alphabetic()) == "cause"
    {
        Some(Topic::Cause)
    } else {
        None
    }
}

/// A section's points as sentences: paragraphs, list items without their boxes, and the first
/// cell of table rows. None when it only holds a placeholder.
fn points(body: &str) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    let mut header = true;
    for line in body.lines() {
        let t = line.trim();
        if t.is_empty() {
            open = false;
            header = true;
            continue;
        }
        if t.starts_with('|') {
            open = false;
            let first = t.trim_matches('|').split('|').next().unwrap_or("").trim();
            // The first row names the columns, the next one draws the line under them.
            if !std::mem::take(&mut header) && first.contains(|c: char| c.is_alphabetic()) {
                out.push(first.to_string());
            }
            continue;
        }
        let item = t.strip_prefix("- ").or(t.strip_prefix("* ")).or(t.strip_prefix("+ ")).or_else(|| {
            let d = t.bytes().take_while(u8::is_ascii_digit).count();
            (d > 0).then(|| t[d..].strip_prefix(". ").or(t[d..].strip_prefix(") "))).flatten()
        });
        match item {
            Some(i) => {
                let i = ["[ ] ", "[x] ", "[X] "].iter().find_map(|b| i.strip_prefix(b)).unwrap_or(i);
                out.push(i.to_string());
                open = true;
            }
            None if open => {
                let last = out.last_mut().unwrap();
                last.push(' ');
                last.push_str(t);
            }
            None => {
                out.push(t.to_string());
                open = true;
            }
        }
    }
    let empty = |s: &str| {
        let l = s.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        l.is_empty() || ["tbd", "todo", "n/a", "none"].contains(&l.as_str())
    };
    out.retain(|s| !empty(s));
    let sentence = |s: &String| if s.ends_with(['.', '!', '?', ':', ';']) { s.clone() } else { format!("{s}.") };
    (!out.is_empty()).then(|| out.iter().map(sentence).collect::<Vec<_>>().join(" "))
}

/// One line without links' targets and emphasis, cut at a word.
fn plain(s: &str, max: usize) -> String {
    static LINK: OnceLock<Regex> = OnceLock::new();
    let s = re(&LINK, r"!?\[([^\]]*)\]\([^)]*\)").replace_all(s, "$1").replace("**", "").replace("<br>", " ");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= max {
        return s;
    }
    let cut: String = s.chars().take(max).collect();
    format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |x| x.0).trim_end_matches([',', ';', ':']))
}

/// The files and symbols a write-up names that are here: symbols first in the file they are in,
/// code before tests, in the order it names them.
fn named(root: &Path, idx: &CodeIndex, own: &str, text: &str) -> Vec<String> {
    static PATH: OnceLock<Regex> = OnceLock::new();
    static TICK: OnceLock<Regex> = OnceLock::new();
    let path = re(&PATH, r"[\w@.+-]*(?:/[\w@.+\[\]-]+)*\.[A-Za-z][A-Za-z0-9]{0,5}\b");
    let tick = re(&TICK, r"`([A-Za-z_][\w.:#]{2,80})(?:\(\))?`");
    let is_doc = |p: &str| p.ends_with(".md") || p.ends_with(".mdx") || p == own;
    let mut files: Vec<String> = Vec::new();
    for m in path.find_iter(text) {
        let p = m.as_str().trim_start_matches("./").trim_start_matches('/');
        let whole = p.contains('/') && !p.contains("..") && root.join(p).is_file();
        let hit = if whole {
            Some(p.to_string())
        } else {
            // `payments/charge.py` in a trace, `charge.py` in a sentence: when only one file fits.
            let end = format!("/{p}");
            let mut fit = idx.files.iter().map(|f| f.path.as_str()).filter(|f| *f == p || f.ends_with(&end));
            fit.next().filter(|_| fit.next().is_none()).map(String::from)
        };
        if let Some(f) = hit.filter(|f| !is_doc(f) && !files.contains(f)) {
            files.push(f);
        }
    }
    let mut symbols: Vec<(String, String)> = Vec::new();
    for c in tick.captures_iter(text) {
        let w = c[1].replace("::", ".").replace('#', ".");
        let (holder, name) = w.rsplit_once('.').map_or((None, w.as_str()), |(h, n)| (h.rsplit('.').next(), n));
        let defs: Vec<_> = idx
            .defined_named(name)
            .into_iter()
            .map(|i| idx.sym(i))
            .filter(|s| holder.is_none_or(|h| s.container.as_deref() == Some(h) || s.path.contains(h)))
            .collect();
        // A name defined in several places is the one in a file the write-up names, or none.
        let near: Vec<_> = defs.iter().filter(|s| files.contains(&s.path)).collect();
        let one = match (near.as_slice(), defs.as_slice()) {
            ([s], _) => *s,
            (_, [s]) if code_like(name) || holder.is_some() => s,
            _ => continue,
        };
        let qual = one.container.as_ref().map_or(one.name.clone(), |c| format!("{c}.{}", one.name));
        if !symbols.iter().any(|(_, q)| *q == qual) {
            symbols.push((one.path.clone(), qual));
        }
    }
    // A symbol says more than its file, which it stands for.
    let mut out: Vec<String> = symbols.iter().map(|(f, q)| format!("{f}#{q}")).collect();
    out.extend(files.into_iter().filter(|f| !symbols.iter().any(|(s, _)| s == f)));
    out.sort_by_key(|a| is_test_path(a.split('#').next().unwrap_or(a)));
    out
}

/// `charge_card`, `retryPayment`: a word nobody writes by chance.
fn code_like(w: &str) -> bool {
    w.trim_matches('_').contains('_') || w.chars().skip(1).any(char::is_uppercase) && w.contains(char::is_lowercase)
}

/// The code files its fix changed, most changed lines first: the commits and pull requests linked
/// on lines about the fix, or the only one linked.
fn fixed(root: &Path, idx: &CodeIndex, text: &str) -> Vec<String> {
    static REF: OnceLock<Regex> = OnceLock::new();
    static FIX: OnceLock<Regex> = OnceLock::new();
    let refs =
        re(&REF, r"(?:/commit/|\bcommit\s+`?|`)([0-9a-f]{7,40})\b|(?:/pull/|/merge_requests/|\bPR\s*#?|#)(\d{1,6})\b");
    let about = re(&FIX, r"(?i)\b(fix|fixed|fixes|resolved|resolution|remediat\w*|patch\w*|mitigat\w*)\b");
    let (mut sure, mut any) = (Vec::new(), BTreeSet::new());
    let mut under = false;
    for l in text.lines() {
        if l.starts_with('#') {
            under = about.is_match(l);
        }
        for c in refs.captures_iter(l) {
            let r = c.get(1).map_or_else(|| format!("#{}", &c[2]), |m| m.as_str().to_string());
            if (under || about.is_match(l)) && !sure.contains(&r) {
                sure.push(r.clone());
            }
            any.insert(r);
        }
    }
    if sure.is_empty() && any.len() == 1 {
        sure.extend(any);
    }
    let mut lines: HashMap<String, usize> = HashMap::new();
    for r in sure.iter().take(3) {
        let Some(sha) = commit_of(root, r) else { continue };
        // Against the first parent, so a merge shows what it brought in.
        let stat = crate::git::read(root, &["diff", "--numstat", "--no-renames", &format!("{sha}^1"), &sha]);
        for l in stat.unwrap_or_default().lines() {
            let mut p = l.split('\t');
            let n: usize = p.by_ref().take(2).filter_map(|n| n.parse::<usize>().ok()).sum();
            let Some(f) = p.next() else { continue };
            if idx.file_index(f).is_some() && !is_test_path(f) {
                *lines.entry(f.to_string()).or_default() += n;
            }
        }
    }
    if lines.len() > FIX_FILES {
        return vec![];
    }
    let mut out: Vec<(String, usize)> = lines.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    out.into_iter().map(|x| x.0).collect()
}

/// The commit a reference stands for: a hash, or the commit that merged pull request `#12`.
fn commit_of(root: &Path, r: &str) -> Option<String> {
    let Some(n) = r.strip_prefix('#') else {
        return crate::git::read_trimmed(root, &["rev-parse", "--verify", "--quiet", &format!("{r}^{{commit}}")]);
    };
    let grep = format!(r"(\(#{n}\)|^Merge pull request #{n} )");
    crate::git::read_trimmed(root, &["log", "-1", "--extended-regexp", &format!("--grep={grep}"), "--format=%H"])
        .filter(|s| !s.is_empty())
}

// ------------------------------------------------------------------ the same cause again

/// Lessons with the same cause: remembering wasn't enough.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Repeated {
    /// The notes' ids.
    pub lessons: Vec<String>,
    /// The words their causes share.
    pub shared: Vec<String>,
    /// The newest one's lesson, as a rule to write down.
    pub rule: String,
    /// A check for `.gittem/checks.yaml`, when a machine can verify the rule.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<String>,
}

/// What a lesson says went wrong: its `Cause:`, else all of it but the title and the link.
/// Each word by its stem.
fn cause_terms(n: &Note) -> BTreeMap<String, String> {
    const SAID: &[&str] = &[
        "all", "and", "any", "are", "but", "can", "did", "for", "had", "has", "how", "its", "not", "one", "out", "the",
        "two", "was", "who", "why", "about", "after", "again", "also", "because", "been", "before", "being", "cause",
        "caused", "code", "could", "does", "each", "every", "from", "have", "into", "more", "only", "other", "over",
        "same", "should", "since", "some", "than", "that", "their", "them", "then", "there", "these", "they", "this",
        "until", "very", "were", "what", "when", "where", "which", "while", "with", "without", "would", "write",
    ];
    let cause = n.text.lines().find_map(|l| l.trim().strip_prefix("Cause:"));
    let body: String = cause.map(String::from).unwrap_or_else(|| {
        n.text.lines().skip(1).filter(|l| !l.starts_with("The write-up:")).collect::<Vec<_>>().join(" ")
    });
    body.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| w.len() >= 3 && !SAID.contains(w))
        .map(|w| {
            let stem = ["ing", "ed", "es", "s"].iter().find_map(|e| w.strip_suffix(e).filter(|s| s.len() >= 4));
            let stem = stem.unwrap_or(w).trim_end_matches('e');
            (stem.strip_suffix('y').map_or(stem.to_string(), |s| format!("{s}i")), w.to_string())
        })
        .collect()
}

/// Groups of lessons whose causes share most of their words.
pub fn repeated(notes: &[Note]) -> Vec<Repeated> {
    let mut lessons: Vec<(&Note, BTreeMap<String, String>)> =
        notes.iter().filter(|n| n.front.kind == "lesson").map(|n| (n, cause_terms(n))).collect();
    lessons.sort_by(|a, b| b.0.front.created.cmp(&a.0.front.created).then(a.0.id.cmp(&b.0.id)));
    let mut out = Vec::new();
    let mut used = BTreeSet::new();
    for (i, (n, terms)) in lessons.iter().enumerate() {
        if used.contains(&i) {
            continue;
        }
        let mut shared = terms.clone();
        let mut ids = vec![n.id.clone()];
        for (j, (m, other)) in lessons.iter().enumerate().skip(i + 1) {
            let mut both = shared.clone();
            both.retain(|stem, _| other.contains_key(stem));
            let least = terms.len().min(other.len());
            // One incident imported twice, or reverts of one change, isn't a repeat.
            let same = n.title() == m.title() || n.front.from.is_some() && n.front.from == m.front.from;
            if !used.contains(&j) && !same && both.len() >= 4 && both.len() * 10 >= least * 6 {
                shared = both;
                ids.push(m.id.clone());
                used.insert(j);
            }
        }
        if ids.len() > 1 {
            let rule = n.text.lines().skip(1).find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
            let check = crate::checks::suggest::draft(&rule, "", None).map(|d| d.yaml);
            out.push(Repeated { lessons: ids, shared: shared.into_values().collect(), rule, check });
        }
    }
    out
}

impl Repeated {
    pub fn line(&self) -> String {
        format!(
            "{} lessons have the same cause ({}): {}. Make it a rule: \"{}\"{}",
            self.lessons.len(),
            self.shared.iter().take(5).cloned().collect::<Vec<_>>().join(", "),
            self.lessons.iter().map(|l| format!("`{l}`")).collect::<Vec<_>>().join(", "),
            self.rule,
            self.check.as_ref().map_or(String::new(), |c| format!("\nand a check, in .gittem/checks.yaml:\n{c}"))
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::import::import;
    use super::super::{Resolver, load};
    use super::*;

    struct Repo(PathBuf);
    impl Repo {
        fn new(files: &[(&str, &str)]) -> Repo {
            let t = std::env::temp_dir().join(format!("gm-incidents-{}", uuid::Uuid::new_v4()));
            let r = Repo(t);
            files.iter().for_each(|(p, s)| r.write(p, s));
            r.git(&["init", "-q", "-b", "main"]);
            r.commit("start");
            r
        }
        fn write(&self, p: &str, s: &str) {
            std::fs::create_dir_all(self.0.join(p).parent().unwrap()).unwrap();
            std::fs::write(self.0.join(p), s).unwrap();
        }
        fn git(&self, args: &[&str]) {
            let who = ["-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false"];
            assert!(crate::git::command(&self.0).args(who).args(args).output().unwrap().status.success(), "{args:?}");
        }
        fn commit(&self, m: &str) {
            self.git(&["add", "-A"]);
            self.git(&["commit", "-qm", m]);
        }
        fn found(&self) -> (Vec<Found>, Vec<(String, String)>) {
            found_incidents(&self.0, &CodeIndex::build(&self.0).unwrap(), None)
        }
    }
    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const MAILER: &str =
        "class Mailer:\n    def send_digest(self, to):\n        return to\n\n\ndef build(x):\n    return x\n";
    const QUEUE: &str = "def drain(q):\n    return q\n";

    /// Headings with sub-parts and a table of actions, as in the SRE book.
    const LONG: &str = "# Digest sent twice

Date: 2026-03-04

## Impact

Readers got two digests.

## Root Causes

The worker was restarted while `Mailer.send_digest` ran, and [the queue](https://example.com) gave the job out again.

## Lessons Learned

### What went well

- Alerts fired in a minute.

### What went wrong

- A job that sends mail must record that it ran before it sends.

## Action Items

| Action | Owner |
|---|---|
| Add a key | sam |

## Timeline

```
  File \"app/queue.py\", line 2, in drain
```
";
    /// Front matter and labels in bold.
    const LABELS: &str = "---\ntitle: Queue drained by a test\ndate: 2026-04-01\n---\n\n**What happened:** a test ran against the live queue.\n\n**Root cause:** the test read the address from the shell.\n\n**Prevention:** Tests take the queue's address as an argument.\nThey never read the shell.\n\nSee app/queue.py.\n";
    /// Short, names no code, links its fix.
    const LINKED: &str = "# 2026-05-06: Builds stuck\n\n## What happened\n\nNothing was built.\n\n## Follow-ups\n\n- [x] Give every build a time limit\n- [ ] TBD\n\n## Resolution\n\nFixed in #7, reported in #3.\n";

    #[test]
    fn three_layouts_with_their_anchors() {
        let r = Repo::new(&[
            ("app/mailer.py", MAILER),
            ("app/queue.py", QUEUE),
            ("tests/test_queue.py", "from app.queue import drain\n"),
            ("docs/postmortems/2026/digest.md", LONG),
            ("docs/postmortems/README.md", "# Index\n"),
            ("docs/incidents/2026-04-01-queue.md", LABELS),
            ("docs/incidents/builds.md", LINKED),
            ("docs/incidents/network.md", "# Network down\n\n## Root cause\n\nA cable was unplugged.\n"),
            ("docs/incidents/notes.md", "# Meeting\n\nWe met about `app/queue.py`.\n"),
        ]);
        r.write("ci/build.py", "LIMIT = 5\n");
        r.write("tests/test_build.py", "def test_limit():\n    pass\n");
        r.commit("fix: limit builds (#7)");
        let (found, skipped) = r.found();
        let of =
            |f: &str| found.iter().find(|x| x.from.ends_with(f)).unwrap_or_else(|| panic!("{found:?} {skipped:?}"));

        let long = of("digest.md");
        assert_eq!(long.anchors, ["app/mailer.py#Mailer.send_digest"]);
        assert_eq!(long.also, ["app/queue.py"]);
        assert_eq!(long.created.as_deref(), Some("2026-03-04"));
        assert_eq!(
            long.text,
            "Digest sent twice\n\nA job that sends mail must record that it ran before it sends.\n\nCause: The worker \
             was restarted while `Mailer.send_digest` ran, and the queue gave the job out again.\n\nThe write-up: \
             `docs/postmortems/2026/digest.md`."
        );
        let labels = of("queue.md");
        assert_eq!((labels.anchors[0].as_str(), labels.also.len()), ("app/queue.py", 0));
        assert!(labels.text.starts_with("Queue drained by a test\n\nTests take the queue's address as an argument. They never read the shell.\n\nCause: the test"), "{}", labels.text);
        let linked = of("builds.md");
        assert_eq!(linked.anchors, ["ci/build.py"], "what its fix changed, tests left out");
        assert!(linked.text.contains("\n\nGive every build a time limit.\n\n"), "{}", linked.text);

        let why = |f: &str| skipped.iter().find(|x| x.0.ends_with(f)).map(|x| x.1.as_str()).unwrap_or("");
        assert_eq!(skipped.len(), 2, "{skipped:?}");
        assert!(why("network.md").contains("names no code"));
        assert!(why("notes.md").contains("no lesson"));

        // Written once, as proposed, and shown on each place.
        let idx = CodeIndex::build(&r.0).unwrap();
        let mut rs = Resolver::new(&r.0, &idx);
        assert_eq!(import(&mut rs, &[], found.clone(), None, false).unwrap().wrote.len(), 3);
        let (notes, errors) = load(&r.0);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(notes.iter().all(|n| n.proposed() && n.front.kind == "lesson"));
        assert_eq!(notes.iter().filter(|n| n.concerns("app/queue.py")).count(), 2);
        let again = import(&mut rs, &notes, found, None, false).unwrap();
        assert_eq!((again.wrote.len(), again.skipped), (0, 3));
    }

    #[test]
    fn a_name_that_fits_several_places_is_no_anchor() {
        let r = Repo::new(&[
            ("a/util.py", "def load_it():\n    pass\n"),
            ("b/util.py", "def load_it():\n    pass\n"),
            ("docs/incidents/x.md", "# X\n\n## Prevention\n\nCall `load_it` once, see util.py and `run`.\n"),
        ]);
        assert_eq!(r.found().1.len(), 1);
        r.write("docs/incidents/x.md", "# X\n\n## Prevention\n\nCall `load_it` once, see b/util.py.\n");
        assert_eq!(r.found().0[0].anchors, ["b/util.py#load_it"]);
    }

    #[test]
    fn the_same_cause_twice_asks_for_a_rule() {
        let note = |id: &str, created: &str, text: &str| {
            let mut n = Note { id: id.into(), front: Default::default(), text: text.into() };
            (n.front.kind, n.front.created) = ("lesson".into(), Some(created.into()));
            n
        };
        let a = note(
            "a",
            "2026-01-01",
            "Orders lost\n\nCheck the retry.\n\nCause: a retry of the payment job ran without an idempotency key.",
        );
        let b = note(
            "b",
            "2026-02-01",
            "Paid twice\n\nNever use `requests.post` in `jobs/`.\n\nCause: the payment job was retried without its idempotency key.",
        );
        let c = note("c", "2026-03-01", "Slow page\n\nAdd an index.\n\nCause: a query over all orders had no index.");
        assert!(repeated(&[a.clone(), c.clone()]).is_empty());
        let r = repeated(&[a, b, c]);
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!(r[0].lessons, ["b", "a"]);
        assert_eq!(r[0].shared, ["idempotency", "job", "key", "payment", "retried"]);
        assert_eq!(r[0].rule, "Never use `requests.post` in `jobs/`.");
        assert!(r[0].check.as_deref().is_some_and(|c| c.contains("requests")), "{:?}", r[0].check);
    }
}
