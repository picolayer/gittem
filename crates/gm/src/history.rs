//! What git history says about a file (X10): the files that usually change with it, and who
//! commits to it most; and which of its functions a recent revert changed (X13).
//!
//! Read from the last `COMMITS` commits without merges, in one `git log`. Commits of more than
//! `MAX_FILES` files (renames, formatting, vendoring) are left out: they say nothing about which
//! files belong together. Thresholds were set by replaying django's, pytest's and sympy's history
//! (the round 2 dev repositories): partners learned from 4,000 commits, scored on the next 400.
//! At 3 commits together and a 40% share, 43–48% of suggested partners changed in the same later
//! commit, and 30–57% of files got a suggestion.
//!
//! A revert is a lesson: a change to this code was undone, often with the reason in its message.
//! It's shown when an edit touches a function the revert changed, on either side of its diff,
//! within `REVERT_WINDOW_S` of the newest commit. Replayed over the second half of 8,000 commits,
//! that's 0.4% of django's commits, 4.3% of sympy's and 6.1% of pytest's; by file instead of
//! function it would be 3–28%.

use std::collections::HashMap;
use std::path::Path;

pub const COMMITS: usize = 4000;
pub const MAX_FILES: usize = 30;
pub const MIN_TOGETHER: u32 = 3;
pub const MIN_SHARE: f32 = 0.4;
/// Owners are counted over this long before the newest commit read.
const OWNER_WINDOW_S: i64 = 365 * 24 * 3600;
/// Reverts count over this long before the newest commit read.
const REVERT_WINDOW_S: i64 = 365 * 24 * 3600;
/// Reverts read in detail (diff, functions, message), newest first.
const MAX_REVERTS: usize = 60;

/// A commit that undid an earlier change, and the functions it changed.
#[derive(Debug, Clone, PartialEq)]
pub struct Revert {
    pub commit: String,
    pub date: String,
    pub author: String,
    pub subject: String,
    /// The undone change's subject, when the revert's subject quotes it.
    pub reverted: Option<String>,
    /// The first paragraph of the revert's message other than "This reverts commit …".
    pub reason: Option<String>,
    /// Per file, the functions it changed (`Class.method`).
    pub funcs: Vec<(String, Vec<String>)>,
    time: i64,
    files: Vec<String>,
}

/// `Revert "x"`, `Reverted "x"`, `Fixed #1 -- Reverted "x".`, `[4.1.x] Reverted …`.
pub fn is_revert(subject: &str) -> bool {
    let mut s = subject.trim();
    while s.starts_with('[') {
        s = s.find(']').map_or("", |i| s[i + 1..].trim_start());
    }
    let starts = |s: &str| s.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("revert"));
    starts(s) || s.split_once(" -- ").is_some_and(|(_, after)| starts(after.trim_start()))
}

fn reverted_subject(subject: &str) -> Option<String> {
    let a = subject.find('"')?;
    let b = subject.rfind('"')?;
    (b > a + 1).then(|| subject[a + 1..b].to_string())
}

/// The reason in a revert's message: its first paragraph without "This reverts commit …" and
/// trailers.
fn revert_reason(body: &str) -> Option<String> {
    let mut paras = Vec::new();
    for p in body.split("\n\n") {
        let mut t = String::new();
        for line in p.lines() {
            let l = line.trim();
            let trailer = l.split_once(": ").is_some_and(|(k, _)| {
                !k.is_empty() && !k.contains(' ') && k.chars().next().is_some_and(char::is_uppercase) && k.contains('-')
            });
            if l.is_empty() || trailer {
                continue;
            }
            t.push_str(l);
            t.push(' ');
        }
        // "This reverts commit 7faf25d6…." can share a paragraph with the reason.
        let mut t = t.trim().to_string();
        while let Some(i) = t.find("This reverts commit ") {
            let rest = &t[i + 20..];
            let end = rest.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(rest.len());
            let after = rest[end..].trim_start_matches(['.', ',']).trim_start().to_string();
            t = format!("{}{after}", &t[..i]).trim().to_string();
        }
        // "Thanks X for the report." credits someone; it isn't the reason.
        let lower = t.to_ascii_lowercase();
        if t.len() > 3 && !lower.starts_with("thanks ") && !lower.starts_with("thank you") {
            paras.push(t);
        }
    }
    let p = paras.into_iter().next()?;
    Some(if p.chars().count() > 300 { format!("{}…", p.chars().take(299).collect::<String>()) } else { p })
}

pub struct History {
    /// HEAD when the history was read.
    pub commit: Option<String>,
    /// The name this checkout commits under.
    pub me: Option<String>,
    /// Commits read, and of those, the ones small enough to count.
    pub commits: usize,
    pub counted: usize,
    files: Vec<String>,
    ids: HashMap<String, u32>,
    /// Per file: counted commits touching it.
    touches: Vec<u32>,
    /// Per file: (partner, commits together), most first; only partners at the thresholds.
    partners: HashMap<u32, Vec<(u32, u32)>>,
    /// Per file: (author, commits) in the owner window, most first.
    owners: HashMap<u32, Vec<(u32, u32)>>,
    authors: Vec<String>,
    /// Reverts in the window, newest first.
    pub reverts: Vec<Revert>,
}

impl History {
    /// Read the checkout's history. None outside git or when git fails.
    pub fn read(root: &Path) -> Option<History> {
        let out = std::process::Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(root)
            .args([
                "-c",
                "core.fsmonitor=false",
                "log",
                "--no-merges",
                "--no-renames",
                "-n",
                &COMMITS.to_string(),
                "--name-only",
                "--format=%x1e%H%x1f%aN%x1f%at%x1f%as%x1f%s",
            ])
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let (commit, _) = crate::index::git_head(root);
        let mut h = Self::parse(&text, commit);
        h.me = user_name(root);
        read_reverts(root, &mut h.reverts);
        Some(h)
    }

    fn parse(text: &str, commit: Option<String>) -> History {
        let mut h = History {
            commit,
            me: None,
            commits: 0,
            counted: 0,
            files: Vec::new(),
            ids: HashMap::new(),
            touches: Vec::new(),
            partners: HashMap::new(),
            owners: HashMap::new(),
            authors: Vec::new(),
            reverts: Vec::new(),
        };
        let mut author_ids: HashMap<String, u32> = HashMap::new();
        let mut pairs: HashMap<(u32, u32), u32> = HashMap::new();
        let mut by_author: HashMap<(u32, u32), u32> = HashMap::new();
        let mut parsed: Vec<(i64, u32, Vec<u32>)> = Vec::new();
        for block in text.split('\u{1e}').skip(1) {
            let mut lines = block.lines().filter(|l| !l.trim().is_empty());
            let Some(head) = lines.next() else { continue };
            let mut f = head.split('\u{1f}');
            let (hash, author, time) = (
                f.next().unwrap_or(""),
                f.next().unwrap_or(""),
                f.next().and_then(|t| t.trim().parse::<i64>().ok()).unwrap_or(0),
            );
            let (date, subject) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
            h.commits += 1;
            let files: Vec<&str> = lines.collect();
            if files.is_empty() || files.len() > MAX_FILES {
                continue;
            }
            if is_revert(subject) {
                let code: Vec<String> = files
                    .iter()
                    .filter(|p| crate::index::Lang::from_path(Path::new(p)).is_some())
                    .map(|p| p.to_string())
                    .collect();
                if !code.is_empty() {
                    h.reverts.push(Revert {
                        commit: hash.to_string(),
                        date: date.to_string(),
                        author: author.to_string(),
                        subject: subject.to_string(),
                        reverted: reverted_subject(subject),
                        reason: None,
                        funcs: Vec::new(),
                        time,
                        files: code,
                    });
                }
            }
            let mut ids: Vec<u32> = files.iter().map(|p| h.id(p)).collect();
            ids.sort_unstable();
            ids.dedup();
            let a = if author.contains("[bot]") {
                u32::MAX
            } else {
                let n = author_ids.len() as u32;
                *author_ids.entry(author.to_string()).or_insert_with(|| {
                    h.authors.push(author.to_string());
                    n
                })
            };
            parsed.push((time, a, ids));
        }
        let newest = parsed.iter().map(|x| x.0).max().unwrap_or(0);
        h.reverts.retain(|r| newest - r.time <= REVERT_WINDOW_S);
        h.reverts.truncate(MAX_REVERTS);
        h.touches = vec![0; h.files.len()];
        for (time, a, ids) in &parsed {
            h.counted += 1;
            for &x in ids {
                h.touches[x as usize] += 1;
                if *a != u32::MAX && newest - time <= OWNER_WINDOW_S {
                    *by_author.entry((x, *a)).or_insert(0) += 1;
                }
            }
            for &x in ids {
                for &y in ids {
                    if x != y {
                        *pairs.entry((x, y)).or_insert(0) += 1;
                    }
                }
            }
        }
        for ((x, y), n) in pairs {
            if n >= MIN_TOGETHER && n as f32 / h.touches[x as usize] as f32 >= MIN_SHARE {
                h.partners.entry(x).or_default().push((y, n));
            }
        }
        for v in h.partners.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        for ((x, a), n) in by_author {
            h.owners.entry(x).or_default().push((a, n));
        }
        for v in h.owners.values_mut() {
            v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        }
        h
    }

    fn id(&mut self, path: &str) -> u32 {
        if let Some(&i) = self.ids.get(path) {
            return i;
        }
        let i = self.files.len() as u32;
        self.files.push(path.to_string());
        self.ids.insert(path.to_string(), i);
        i
    }

    /// Counted commits that touched a file.
    pub fn touches(&self, rel: &str) -> u32 {
        self.ids.get(rel).map_or(0, |&i| self.touches[i as usize])
    }

    /// Files that usually change with `rel`: (path, commits together), most first.
    pub fn partners(&self, rel: &str) -> Vec<(&str, u32)> {
        let Some(&i) = self.ids.get(rel) else { return Vec::new() };
        self.partners
            .get(&i)
            .map(|v| v.iter().map(|&(y, n)| (self.files[y as usize].as_str(), n)).collect())
            .unwrap_or_default()
    }

    /// Reverts in the window that changed one of `quals` (`Class.method` or a name) in `rel`,
    /// newest first.
    pub fn reverts_of(&self, rel: &str, quals: &[String]) -> Vec<(&Revert, Vec<&str>)> {
        let same = |a: &str, b: &str| {
            a == b || (!a.contains('.') || !b.contains('.')) && a.rsplit('.').next() == b.rsplit('.').next()
        };
        self.reverts
            .iter()
            .filter_map(|r| {
                let (_, fs) = r.funcs.iter().find(|(f, _)| f == rel)?;
                let hit: Vec<&str> =
                    fs.iter().filter(|f| quals.iter().any(|q| same(q, f))).map(String::as_str).collect();
                (!hit.is_empty()).then_some((r, hit))
            })
            .collect()
    }

    /// Who committed to `rel` most in the year before the newest commit: (name, commits).
    pub fn owners(&self, rel: &str) -> Vec<(&str, u32)> {
        let Some(&i) = self.ids.get(rel) else { return Vec::new() };
        self.owners
            .get(&i)
            .map(|v| v.iter().map(|&(a, n)| (self.authors[a as usize].as_str(), n)).collect())
            .unwrap_or_default()
    }
}

/// Fill in each revert's functions (from its diff, on both sides) and reason (from its message),
/// in three git calls. A revert whose functions can't be read is dropped.
fn read_reverts(root: &Path, reverts: &mut Vec<Revert>) {
    if reverts.is_empty() {
        return;
    }
    let git = |args: &[&str], input: Option<String>| -> Option<Vec<u8>> {
        use std::io::Write;
        let mut c = std::process::Command::new(crate::sysdetect::git());
        c.arg("-C")
            .arg(root)
            .args(["-c", "core.fsmonitor=false"])
            .args(args)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        if input.is_some() {
            c.stdin(std::process::Stdio::piped());
        }
        let mut ch = c.spawn().ok()?;
        if let Some(i) = input {
            let mut si = ch.stdin.take()?;
            std::thread::spawn(move || {
                let _ = si.write_all(i.as_bytes());
            });
        }
        let o = ch.wait_with_output().ok()?;
        o.status.success().then_some(o.stdout)
    };
    let shas: Vec<String> = reverts.iter().map(|r| r.commit.clone()).collect();
    // Messages.
    let mut args = vec!["log", "--no-walk=unsorted", "--format=%x1e%H%x1f%B"];
    args.extend(shas.iter().map(String::as_str));
    if let Some(out) = git(&args, None) {
        for block in String::from_utf8_lossy(&out).split('\u{1e}').skip(1) {
            if let Some((sha, body)) = block.split_once('\u{1f}') {
                let body = body.split_once('\n').map(|(_, b)| b).unwrap_or("");
                if let Some(r) = reverts.iter_mut().find(|r| r.commit == sha.trim()) {
                    r.reason = revert_reason(body);
                }
            }
        }
    }
    // Changed lines, both sides.
    let mut args = vec!["show", "-U0", "--no-renames", "--no-color", "--format=%x1e%H"];
    args.extend(shas.iter().map(String::as_str));
    let Some(out) = git(&args, None) else {
        reverts.clear();
        return;
    };
    // (sha, file) → (old ranges, new ranges)
    let mut ranges: HashMap<(String, String), (Vec<(usize, usize)>, Vec<(usize, usize)>)> = HashMap::new();
    for block in String::from_utf8_lossy(&out).split('\u{1e}').skip(1) {
        let mut lines = block.lines();
        let sha = lines.next().unwrap_or("").trim().to_string();
        let (mut old_path, mut cur): (Option<String>, Option<String>) = (None, None);
        for l in lines {
            if let Some(p) = l.strip_prefix("--- a/") {
                old_path = Some(p.to_string());
            } else if l.starts_with("--- ") {
                old_path = None;
            } else if let Some(p) = l.strip_prefix("+++ b/") {
                cur = Some(p.to_string());
            } else if l.starts_with("+++ ") {
                cur = old_path.clone();
            } else if let (Some(f), Some(h)) = (&cur, l.strip_prefix("@@ -")) {
                let nums = |s: &str| -> Option<(usize, usize)> {
                    let (a, b) = s.split_once(',').unwrap_or((s, "1"));
                    let (a, b) = (a.parse::<usize>().ok()?, b.parse::<usize>().ok()?);
                    Some((a.max(1), a.max(1) + b.max(1) - 1))
                };
                let mut parts = h.split_whitespace();
                let old = parts.next().and_then(nums);
                let new = parts.next().and_then(|s| s.strip_prefix('+')).and_then(nums);
                let e = ranges.entry((sha.clone(), f.clone())).or_default();
                if let Some(o) = old {
                    e.0.push(o);
                }
                if let Some(n) = new {
                    e.1.push(n);
                }
            }
        }
    }
    // The files on both sides, in one `cat-file --batch`.
    let mut wanted: Vec<String> = Vec::new();
    for (sha, f) in ranges.keys() {
        if reverts.iter().any(|r| &r.commit == sha && r.files.contains(f)) {
            wanted.push(format!("{sha}^:{f}"));
            wanted.push(format!("{sha}:{f}"));
        }
    }
    wanted.sort();
    let mut blobs: HashMap<String, String> = HashMap::new();
    if let Some(out) = git(&["cat-file", "--batch"], Some(wanted.iter().map(|w| format!("{w}\n")).collect())) {
        let mut at = 0;
        for w in &wanted {
            let Some(nl) = out[at..].iter().position(|&b| b == b'\n') else { break };
            let header = String::from_utf8_lossy(&out[at..at + nl]).to_string();
            at += nl + 1;
            if header.ends_with(" missing") || header.ends_with(" ambiguous") {
                continue;
            }
            let size: usize = header.rsplit(' ').next().and_then(|s| s.parse().ok()).unwrap_or(0);
            if at + size > out.len() {
                break;
            }
            blobs.insert(w.clone(), String::from_utf8_lossy(&out[at..at + size]).into_owned());
            at += size + 1;
        }
    }
    for r in reverts.iter_mut() {
        for f in &r.files {
            let Some((old, new)) = ranges.get(&(r.commit.clone(), f.clone())) else { continue };
            let Some(lang) = crate::index::Lang::from_path(Path::new(f)) else { continue };
            let mut quals: Vec<String> = Vec::new();
            for (rev, rs) in [(format!("{}^:{f}", r.commit), old), (format!("{}:{f}", r.commit), new)] {
                let Some(src) = blobs.get(&rev) else { continue };
                let Some(p) = crate::index::parse_source(lang, f, src) else { continue };
                for &(a, b) in rs {
                    // The innermost function or method around the change.
                    let inner = p
                        .syms
                        .iter()
                        .filter(|s| matches!(s.kind.as_str(), "function" | "method") && s.line <= b && s.end_line >= a)
                        .max_by_key(|s| s.line);
                    if let Some(s) = inner {
                        let q = s.qualified();
                        if !quals.contains(&q) {
                            quals.push(q);
                        }
                    }
                }
            }
            if !quals.is_empty() {
                r.funcs.push((f.clone(), quals));
            }
        }
    }
    reverts.retain(|r| !r.funcs.is_empty());
}

/// The name git commits under in this checkout, as `%aN` would show it (mailmap aside).
fn user_name(root: &Path) -> Option<String> {
    let o = std::process::Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(root)
        .args(["config", "user.name"])
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    let n = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (!n.is_empty()).then_some(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(commits: &[(&str, i64, &[&str])]) -> String {
        // `git log` lists newest first.
        commits
            .iter()
            .rev()
            .map(|(a, t, fs)| format!("\u{1e}h\u{1f}{a}\u{1f}{t}\u{1f}2026-01-01\u{1f}Change\n\n{}\n", fs.join("\n")))
            .collect()
    }

    #[test]
    fn partners_and_owners() {
        let day = 24 * 3600;
        let mut cs: Vec<(&str, i64, &[&str])> = Vec::new();
        for i in 0..4 {
            cs.push(("Ana", 1000 * day + i, &["src/api.py", "tests/test_api.py"]));
        }
        cs.push(("Ana", 1000 * day + 10, &["src/api.py", "docs/api.md"]));
        cs.push(("Ben", 1000 * day + 11, &["src/api.py"]));
        cs.push(("dependabot[bot]", 1000 * day + 12, &["src/api.py"]));
        cs.push(("Old", 100 * day, &["src/api.py"]));
        let big: Vec<String> = (0..40).map(|i| format!("f{i}.py")).collect();
        let big: Vec<&str> = big.iter().map(String::as_str).chain(["src/api.py", "docs/api.md"]).collect();
        cs.push(("Ana", 1000 * day + 20, &big));
        let h = History::parse(&log(&cs), None);
        assert_eq!(h.commits, 9);
        assert_eq!(h.counted, 8, "the 42-file commit isn't counted");
        assert_eq!(h.touches("src/api.py"), 8);
        // 4 of 8 commits: half; docs/api.md only once (the big commit doesn't count).
        assert_eq!(h.partners("src/api.py"), vec![("tests/test_api.py", 4)]);
        assert_eq!(h.partners("tests/test_api.py"), vec![("src/api.py", 4)]);
        // Bots and commits older than a year before the newest don't make owners.
        assert_eq!(h.owners("src/api.py"), vec![("Ana", 5), ("Ben", 1)]);
        assert!(h.partners("nope.py").is_empty());
    }

    #[test]
    fn reads_reverts() {
        assert!(is_revert("Revert \"tmpdir: clean up (#6767)\""));
        assert!(is_revert("Fixed #34148 -- Reverted \"Fixed #32901 -- Optimized BaseForm.__getitem__().\""));
        assert!(is_revert("[4.1.x] Reverted \"Fixed #30711 -- Doc'd KeyTransform().\""));
        assert!(is_revert("revert changes to .printing.theanocode"));
        assert!(!is_revert("Fix revert of migrations") && !is_revert("Reverse the order"));
        assert_eq!(
            reverted_subject("Fixed #34148 -- Reverted \"Fixed #32901 -- Optimized BaseForm.__getitem__().\"")
                .as_deref(),
            Some("Fixed #32901 -- Optimized BaseForm.__getitem__().")
        );
        assert_eq!(revert_reason("This reverts commit 7faf25d682b8e8f4fd2006eb7dfc71ed2a2193b7. The same\ncan be achieved with F() so there is no need to expose an extra API.\n").as_deref(), Some("The same can be achieved with F() so there is no need to expose an extra API."));
        assert_eq!(revert_reason("This reverts commit abc123.\n\nSigned-off-by: A <a@b.c>\n"), None);
        assert_eq!(revert_reason("This reverts commit abc123.\n\nThanks Jan for the report.\n"), None);
    }
}
