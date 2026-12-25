//! The checks that read one file at a time: forbidden and required patterns, imports, length.
//! The same code runs on a repository's files and on a check's own `valid:` and `invalid:`
//! examples.

use std::collections::HashSet;

use super::comments::strip_comments;
use super::{ALLOW_MARKER, Check, Spec, Violation, imports, join_norm};

/// What a check says about one file.
#[derive(Default)]
pub(super) struct Found {
    pub violations: Vec<Violation>,
    /// Lines whose `gittem-allow:` names this check and allows nothing.
    pub idle: Vec<usize>,
}

pub(super) fn truncate(s: &str, n: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= n { t.to_string() } else { format!("{}…", t.chars().take(n).collect::<String>()) }
}

/// Whether a line's `gittem-allow:` names check `id`, or `all`. The ids come first, and a reason
/// may follow: reading stops at the first word that is no check.
pub(super) fn allows(line: &str, ids: &HashSet<&str>, id: &str) -> Option<bool> {
    let mut all = false;
    for rest in line.split(ALLOW_MARKER).skip(1) {
        let words = rest.split(|c: char| c == ',' || c.is_whitespace()).filter(|s| !s.is_empty());
        for w in words.take_while(|w| *w == "all" || ids.contains(w)) {
            if w == id {
                return Some(true);
            }
            all |= w == "all";
        }
    }
    all.then_some(false)
}

/// The lines of a file that allow a check, and which of them were needed.
pub(super) struct Allow<'a> {
    lines: &'a [&'a str],
    ids: &'a HashSet<&'a str>,
    id: &'a str,
    used: HashSet<usize>,
}

impl<'a> Allow<'a> {
    pub(super) fn new(lines: &'a [&'a str], ids: &'a HashSet<&'a str>, id: &'a str) -> Self {
        Allow { lines, ids, id, used: HashSet::new() }
    }

    /// Whether line `i` (0-based) is allowed, by itself or by the line above.
    pub(super) fn at(&mut self, i: usize) -> bool {
        for at in [Some(i), i.checked_sub(1)].into_iter().flatten() {
            if self.lines.get(at).is_some_and(|l| allows(l, self.ids, self.id).is_some()) {
                self.used.insert(at);
                return true;
            }
        }
        false
    }

    pub(super) fn idle(&self) -> Vec<usize> {
        (0..self.lines.len())
            .filter(|i| !self.used.contains(i) && allows(self.lines[*i], self.ids, self.id) == Some(true))
            .map(|i| i + 1)
            .collect()
    }
}

/// Run a check on one file's text; none for a kind that doesn't read files one by one.
pub(super) fn check(c: &Check, path: &str, text: &str, ids: &HashSet<&str>) -> Option<Found> {
    let msg = |default: String| c.message.clone().unwrap_or(default);
    let quick = match &c.spec {
        Spec::ForbidPattern { re, .. } => !re.is_match(text),
        Spec::Code(_) => return super::code::scan(&[(0, c)], path, text, ids).pop().map(|(_, f)| f),
        Spec::RequirePattern { .. } | Spec::ForbidImport { .. } | Spec::MaxLines { .. } => false,
        _ => return None,
    };
    if quick && !text.contains(ALLOW_MARKER) {
        return Some(Found::default());
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut allow = Allow::new(&lines, ids, &c.id);
    let mut out = Vec::new();
    let mut add = |line: usize, message: String| {
        out.push(Violation {
            path: path.to_string(),
            line: Some(line),
            excerpt: lines.get(line - 1).map(|l| truncate(l, 200)),
            message,
        });
    };
    match &c.spec {
        Spec::ForbidPattern { re, code_only } => {
            let code: Option<Vec<String>> = code_only.then(|| strip_comments(&lines, path));
            for (i, l) in lines.iter().enumerate() {
                let hay: &str = code.as_ref().map_or(l, |c| c[i].as_str());
                if let Some(m) = re.find(hay)
                    && !allow.at(i)
                {
                    add(i + 1, msg(format!("`{}` is not allowed here", truncate(m.as_str(), 60))));
                }
            }
        }
        Spec::RequirePattern { re, within } => {
            let found = match within {
                Some(n) => re.is_match(&lines.iter().take(*n).copied().collect::<Vec<_>>().join("\n")),
                None => re.is_match(text),
            };
            if !found {
                let where_ = within.map(|n| format!(" in the first {n} lines")).unwrap_or_default();
                add(1, msg(format!("missing `{}`{where_}", re.as_str())));
            }
        }
        Spec::MaxLines { max } => {
            if lines.len() > *max {
                add(max + 1, msg(format!("{} lines (max {max})", lines.len())));
                if let Some(v) = out.last_mut() {
                    v.excerpt = None;
                }
            }
        }
        Spec::ForbidImport { modules, aliases } => {
            let places = |imp: &super::imports::Import| {
                let mut cands = vec![imp.spec.clone()];
                cands.extend(imp.resolved.clone());
                for (from, to) in aliases {
                    if let Some(rest) = imp.spec.strip_prefix(from.as_str()) {
                        cands.push(join_norm("", &format!("{}/{rest}", to.trim_end_matches('/'))));
                    }
                }
                cands
            };
            for whole in imports(path, text) {
                // A statement is one violation, at the first name of it that is one.
                let found = std::iter::once(&whole)
                    .chain(&whole.names)
                    .map(|imp| (imp, places(imp)))
                    .find(|(_, cands)| modules.iter().any(|m| cands.iter().any(|c| m.matches(c))));
                let Some((imp, cands)) = found else { continue };
                if allow.at(imp.line - 1) || allow.at(whole.line - 1) {
                    continue;
                }
                let target = cands.last().cloned().unwrap_or_default();
                add(
                    imp.line,
                    msg(if target != imp.spec {
                        format!("imports `{}` ({target})", imp.spec)
                    } else {
                        format!("imports `{}`", imp.spec)
                    }),
                );
            }
        }
        _ => {}
    }
    let idle = if text.contains(ALLOW_MARKER) { allow.idle() } else { vec![] };
    Some(Found { violations: out, idle })
}

/// A path the check covers, for its examples: comments and imports are read by file type.
fn example_path(c: &Check) -> String {
    if let Spec::Code(code) = &c.spec {
        return code.example();
    }
    let ext = c.paths.first().and_then(|p| p.rsplit_once('.')).map(|(_, e)| {
        let e = e.trim_start_matches('{');
        e.chars().take_while(char::is_ascii_alphanumeric).collect::<String>()
    });
    match ext {
        Some(e) if !e.is_empty() => format!("example.{e}"),
        _ => "example".into(),
    }
}

/// The check's own examples that it gets wrong.
pub(super) fn wrong_examples(c: &Check, ids: &HashSet<&str>, config: &str) -> Vec<Violation> {
    let path = example_path(c);
    let breaks = |text: &str| match &c.spec {
        Spec::ForbidFile => c.include.is_match(text.trim()) && !c.exclude.is_match(text.trim()),
        _ => check(c, &path, text, ids).is_some_and(|f| !f.violations.is_empty()),
    };
    let wrong = |text: &String, message: &str| Violation {
        path: config.into(),
        line: c.line,
        excerpt: text.lines().find(|l| !l.trim().is_empty()).map(|l| truncate(l, 200)),
        message: message.into(),
    };
    let missed = c.invalid.iter().filter(|t| !breaks(t)).map(|t| wrong(t, "the rule misses its own `invalid` example"));
    let caught = c.valid.iter().filter(|t| breaks(t)).map(|t| wrong(t, "the rule reports its own `valid` example"));
    missed.chain(caught).collect()
}
