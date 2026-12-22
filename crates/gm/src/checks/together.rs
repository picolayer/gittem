//! What a change must bring along (`kind: change_together`): a new migration its rollback, an
//! edited schema its generated client, a price change a section in the pull request. Judged on
//! the change's files, so it works on a checkout and on a pull request GitHub describes.

use std::path::Path;
use std::sync::OnceLock;

use globset::GlobSet;
use regex::Regex;

use super::suggest::{Draft, q};
use super::{ALLOW_MARKER, Check, Spec, Violation, parse::glob_set};
use crate::git;

/// What has to happen to a file for the rule to ask for something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum When {
    Added,
    Modified,
    Deleted,
    Any,
}

impl When {
    pub(super) fn parse(s: &str) -> Option<When> {
        Some(match s {
            "added" => When::Added,
            "modified" => When::Modified,
            "deleted" => When::Deleted,
            "any" => When::Any,
            _ => return None,
        })
    }
}

pub(super) struct Together {
    pub when: Vec<(When, GlobSet)>,
    /// Paths or globs, one of which must have changed too; `{name}`, `{stem}` and `{dir}` are
    /// the triggering file's.
    pub require: Vec<String>,
    /// A heading the pull request's description must have, with text under it.
    pub section: Option<String>,
}

/// One file of a change. A renamed file is one file, with the path it had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Touched {
    pub path: String,
    pub old: Option<String>,
    /// `A`dded, `M`odified (renamed files too) or `D`eleted.
    pub how: char,
}

#[derive(Default)]
pub(super) struct Judged {
    pub triggered: usize,
    pub missing: Vec<Violation>,
    /// What can only be checked once there is a pull request.
    pub open: Option<String>,
}

/// The files changed since `sha`, renames followed. `untracked` files count as added, or as
/// renamed when git has their content under a path that is gone.
pub(super) fn changes(root: &Path, sha: &str, untracked: &[String]) -> Vec<Touched> {
    let out = git::read(root, &["diff", "--name-status", "-M", "--relative", "-z", sha]).unwrap_or_default();
    let mut it = out.split('\0').filter(|s| !s.is_empty());
    let mut v: Vec<Touched> = Vec::new();
    while let (Some(st), Some(path)) = (it.next(), it.next()) {
        let first = st.chars().next().unwrap_or('M');
        v.push(match first {
            'R' => Touched { path: it.next().unwrap_or(path).into(), old: Some(path.into()), how: 'M' },
            'C' => Touched { path: it.next().unwrap_or(path).into(), old: None, how: 'A' },
            'A' | 'D' => Touched { path: path.into(), old: None, how: first },
            _ => Touched { path: path.into(), old: None, how: 'M' },
        });
    }
    let blob = |args: &[&str]| git::read(root, args).map(|s| s.trim().to_string());
    for path in untracked {
        let gone: Vec<usize> = (0..v.len()).filter(|i| v[*i].how == 'D').collect();
        let same = (!gone.is_empty()).then(|| blob(&["hash-object", "--", path])).flatten().and_then(|h| {
            gone.into_iter().find(|i| blob(&["rev-parse", &format!("{sha}:./{}", v[*i].path)]).as_ref() == Some(&h))
        });
        let old = same.map(|i| v.remove(i).path);
        v.push(Touched { path: path.clone(), how: if old.is_some() { 'M' } else { 'A' }, old });
    }
    v
}

/// Judge a rule on a change. `text` reads a file as the change leaves it, for its exceptions;
/// `body` is the pull request's description, when there is one.
pub(super) fn judge(
    c: &Check,
    changes: &[Touched],
    text: impl Fn(&str) -> Option<String>,
    body: Option<&str>,
) -> Judged {
    let Spec::ChangeTogether(t) = &c.spec else { return Judged::default() };
    let mut out = Judged::default();
    let mut left: Vec<(&Touched, bool)> = Vec::new();
    for f in changes.iter().filter(|f| t.when.iter().any(|(w, g)| fires(*w, g, f)) && !c.exclude.is_match(&f.path)) {
        out.triggered += 1;
        match exception(&text(&f.path).unwrap_or_default(), &c.id) {
            Some(true) => {}
            e => left.push((f, e.is_some())),
        }
    }
    let violation = |(f, no_reason): &(&Touched, bool), what: String| {
        let why = if *no_reason { "; its `gittem-allow` gives no reason, so it doesn't count" } else { "" };
        let message = match &c.message {
            Some(m) => format!("{m} ({what}{why})"),
            None => format!("{what}{why}"),
        };
        Violation { path: f.path.clone(), line: None, excerpt: None, message }
    };
    let Some(first) = left.first() else { return out };
    if !t.require.is_empty() {
        let per_file = t.require.iter().any(|r| ["{name}", "{stem}", "{dir}"].iter().any(|p| r.contains(p)));
        // A pattern that names no file of the trigger is asked for once, for the whole change.
        for f in left.iter().take(if per_file { left.len() } else { 1 }) {
            let want: Vec<String> = t.require.iter().map(|r| fill(r, &f.0.path)).collect();
            let met = glob_set(&want).is_ok_and(|g| {
                changes.iter().any(|x| {
                    // Something deleted isn't brought along, unless the trigger went too.
                    x.path != f.0.path && (x.how != 'D' || f.0.how == 'D') && g.is_match(&x.path)
                })
            });
            if !met {
                let want: Vec<String> = want.iter().map(|w| format!("`{}`", w.replace('\\', ""))).collect();
                let did = match f.0.how {
                    'A' => "added",
                    'D' => "deleted",
                    _ => "changed",
                };
                out.missing.push(violation(f, format!("{did} without a change to {}", want.join(" or "))));
            }
        }
    }
    if let Some(h) = &t.section {
        match body {
            Some(b) if has_section(b, h) => {}
            Some(_) => out.missing.push(violation(
                first,
                format!("the pull request's description has no \"{h}\" section with text in it"),
            )),
            None => {
                out.open = Some(format!(
                    "`{}` changed: the pull request's description needs a \"{h}\" section with text in it",
                    first.0.path
                ))
            }
        }
    }
    out
}

fn fires(w: When, g: &GlobSet, f: &Touched) -> bool {
    let (now, before) = (g.is_match(&f.path), f.old.as_ref().is_some_and(|o| g.is_match(o)));
    match (w, f.how) {
        (When::Any, _) => now || before,
        // Moved in from elsewhere, it is new here; moved out, it is gone.
        (When::Added, 'A') => now,
        (When::Added, _) => f.old.is_some() && now && !before,
        (When::Deleted, 'D') => now,
        (When::Deleted, _) => before && !now,
        (When::Modified, 'M') => now && (f.old.is_none() || before),
        _ => false,
    }
}

fn fill(pattern: &str, path: &str) -> String {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| if s.is_empty() { name } else { s });
    let g = globset::escape;
    let dir = if dir.is_empty() { ".".to_string() } else { g(dir) };
    let p = pattern.replace("{name}", &g(name)).replace("{stem}", &g(stem)).replace("{dir}", &dir);
    let p = p.trim_start_matches("./");
    // At the root, `{dir}/x` is that very file, not `x` in any folder.
    if p.len() < pattern.len() && !p.contains('/') && pattern.contains('/') { format!("/{p}") } else { p.into() }
}

/// Whether the file excuses itself from rule `id`, and whether it says why.
fn exception(text: &str, id: &str) -> Option<bool> {
    let mut found = None;
    for l in text.lines().filter(|l| l.contains(ALLOW_MARKER)) {
        for rest in l.split(ALLOW_MARKER).skip(1) {
            let rest = rest.trim_start();
            let Some(after) = rest.strip_prefix(id) else { continue };
            if after.starts_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
                continue;
            }
            let why = after.trim_end().trim_end_matches("-->").trim_end_matches("*/");
            found = Some(found == Some(true) || why.chars().any(char::is_alphanumeric));
        }
    }
    found
}

/// Whether a Markdown text has the heading, with something under it that isn't a comment.
fn has_section(body: &str, heading: &str) -> bool {
    static COMMENT: OnceLock<Regex> = OnceLock::new();
    let body = COMMENT.get_or_init(|| Regex::new(r"(?s)<!--.*?-->").unwrap()).replace_all(body, "");
    let name = |l: &str| l.trim_matches(['#', ' ', '*', ':', '\t', '\r']).to_lowercase();
    let want = name(heading);
    let mut inside: Option<usize> = None;
    let mut fenced = false;
    for l in body.lines() {
        let level = l.bytes().take_while(|b| *b == b'#').count();
        if l.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced && (1..=6).contains(&level) && l[level..].starts_with([' ', '\t']) {
            if name(l) == want {
                inside = Some(level);
            } else if inside.is_some_and(|i| level <= i) {
                inside = None;
            }
            continue;
        }
        if inside.is_some() && l.chars().any(char::is_alphanumeric) {
            return true;
        }
    }
    false
}

/// Draft a rule from prose: "when you change `A`, update `B`", or, in a rule file limited to some
/// `paths`, "update `B`": those paths are what triggers it, so rule and check can't drift apart.
pub(super) fn draft(text: &str, scope: &str, paths: Option<&str>, source: Option<&str>) -> Option<Draft> {
    static R: OnceLock<[Regex; 2]> = OnceLock::new();
    let [both, update] = R.get_or_init(|| {
        [
            r"(?i)\b(?:when(?:ever)?|if|after|every time)\s+(?:you\s+)?(chang|edit|modify|updat|touch|add|creat|delet|remov)\w*\s+(?:(?:to|an?|the|any|new|files?|something|anything|in|under)\s+)*`([^`]+)`.*?\b(?:updat|regenerat|add|edit|chang|writ|includ|document)\w*\s[^`]*`([^`]+)`",
            r"(?i)^(?:also\s+|always\s+)*(?:update|regenerate|add\s+[^`]*\b(?:to|in|under))\s+[^`]*`([^`]+)`",
        ]
        .map(|r| Regex::new(r).unwrap())
    });
    let is_path = |s: &str| {
        !s.contains([' ', '(', '=', '<', '$', ':', '@'])
            && !s.starts_with('-')
            && (s.contains('/')
                || s.rsplit_once('.').is_some_and(|(a, e)| {
                    !a.is_empty()
                        && (1..9).contains(&e.len())
                        && e.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                }))
    };
    let place = |s: &str| {
        let s = s.trim_start_matches("./").trim_start_matches('/');
        let s = if s.ends_with('/') { format!("{s}**") } else { s.to_string() };
        if scope.is_empty() { s } else { format!("{scope}/{s}") }
    };
    let (how, when, need) = if let Some(c) = both.captures(text) {
        let how = match &c[1].to_lowercase()[..2] {
            "ad" | "cr" => "added",
            "de" | "re" => "deleted",
            _ => "any",
        };
        if !is_path(&c[2]) || !is_path(&c[3]) || c[2] == c[3] {
            return None;
        }
        (how, vec![place(&c[2])], place(&c[3]))
    } else {
        let c = update.captures(text)?;
        let when: Vec<String> = split_globs(paths?).iter().map(|p| place(p)).collect();
        if !is_path(&c[1]) || when.is_empty() {
            return None;
        }
        ("any", when, place(&c[1]))
    };
    let stem: String = need.rsplit('/').find(|s| !s.contains('*')).unwrap_or("files").to_lowercase();
    let stem: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let id = format!("update-{}", stem.trim_matches('-'));
    let list = when.iter().map(|w| q(w)).collect::<Vec<_>>().join(", ");
    let list = if when.len() == 1 { list } else { format!("[{list}]") };
    let src = source.map(|s| format!("  source: {}\n", q(s))).unwrap_or_default();
    Some(Draft {
        yaml: format!(
            "- id: {id}\n  description: {}\n  kind: change_together\n  when: {{ {how}: {list} }}\n  require: {}\n  severity: warn\n{src}",
            q(text.trim()),
            q(&need)
        ),
        id,
        kind: "change_together",
        confidence: "medium",
        explain: format!("A change that touches {} must also change `{need}`.", when.join(", ")),
    })
}

/// The globs of a rule file's front matter, as one line: commas inside `{a,b}` don't split.
fn split_globs(s: &str) -> Vec<String> {
    let (mut out, mut depth) = (vec![String::new()], 0i32);
    for c in s.chars().filter(|c| !matches!(c, '[' | ']' | '"' | '\'' | '`')) {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        if (c == ',' && depth == 0) || c == '\n' {
            out.push(String::new());
        } else if let Some(l) = out.last_mut() {
            l.push(c);
        }
    }
    out.iter().map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect()
}

/// What a pull request still owes the rules of its base branch: the rule's severity and what is
/// missing. `text` reads a file at the pull request's last commit; None when that isn't here.
pub fn owed(
    yaml: &str,
    changes: &[Touched],
    body: &str,
    text: impl Fn(&str) -> Option<String>,
) -> Vec<(String, String)> {
    super::parse(yaml)
        .checks
        .iter()
        .filter(|c| c.enabled)
        .flat_map(|c| {
            judge(c, changes, &text, Some(body))
                .missing
                .into_iter()
                .map(|v| (c.severity.clone(), format!("`{}`: `{}`: {}", c.id, v.path, v.message)))
                .collect::<Vec<_>>()
        })
        .collect()
}
