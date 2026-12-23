//! Notes on patterns: a note on every place some code or text appears, however many there are
//! and wherever the next one is written.
//!
//! An agent's hook looks only in the file being read or edited, and parses it only when it has
//! the pattern's words, so a note costs the same in a repository of ten files or a million. The
//! whole repository is read when a person or an agent asks where a note applies: before saving
//! it, and in `gm notes list` and `check`.

use std::path::Path;

use anyhow::{Result, bail};
use globset::{GlobBuilder, GlobMatcher};
use serde::Serialize;

use crate::ast::{self, Compiled};
use crate::index::Lang;

/// A larger file isn't searched: it's data or generated.
const MAX_FILE: u64 = 512 << 10;
/// Past this many files, a note says little about any of them: saving it needs a yes.
pub const BROAD: usize = 200;
/// Places listed, of those found.
const LISTED: usize = 20;

/// How a pattern is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// By the shape of the code, as in ast-grep: `$A.unwrap()`.
    Code,
    /// These characters, in a line.
    Text,
    /// A regular expression, matched line by line.
    Regex,
}

/// `code: datetime.now() in src/app/**`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    pub how: How,
    pub pattern: String,
    /// A glob of the files it's about; all of them without one.
    pub within: Option<String>,
}

impl Pattern {
    pub fn parse(s: &str) -> Option<Pattern> {
        let (how, rest) = [("code:", How::Code), ("text:", How::Text), ("regex:", How::Regex)]
            .into_iter()
            .find_map(|(p, h)| Some((h, s.trim().strip_prefix(p)?)))?;
        Some(Pattern::of(how, rest))
    }

    /// The pattern, and after the last ` in ` its glob, when that can only be one.
    pub fn of(how: How, rest: &str) -> Pattern {
        let rest = rest.trim();
        match rest.rsplit_once(" in ") {
            Some((p, g)) if g.contains(['/', '*']) && !g.trim().contains(char::is_whitespace) => {
                let g = g.trim().trim_start_matches("./");
                let g = if g.ends_with('/') { format!("{g}**") } else { g.to_string() };
                Pattern { how, pattern: p.trim().into(), within: Some(g).filter(|g| g != "**") }
            }
            _ => Pattern { how, pattern: rest.into(), within: None },
        }
    }

    pub fn render(&self) -> String {
        let how = match self.how {
            How::Code => "code",
            How::Text => "text",
            How::Regex => "regex",
        };
        let within = self.within.as_ref().map(|g| format!(" in {g}")).unwrap_or_default();
        format!("{how}: {}{within}", self.pattern)
    }

    pub fn matcher(&self) -> Result<Matcher> {
        if self.pattern.trim().is_empty() {
            bail!("the pattern is empty");
        }
        let glob = |g: &String| GlobBuilder::new(g).literal_separator(true).build().map(|g| g.compile_matcher());
        let glob = self.within.as_ref().map(glob).transpose()?;
        let what = match self.how {
            How::Text => What::Text(self.pattern.clone()),
            How::Regex => What::Regex(regex::Regex::new(&self.pattern)?),
            How::Code => {
                // `**/*.py`: Python only, where a pattern may be valid in other languages too.
                let lang = self.within.as_deref().and_then(|g| Lang::from_path(Path::new(g)));
                let c = ast::compile(&self.pattern, &lang.into_iter().collect::<Vec<_>>());
                if c.is_empty() {
                    bail!(
                        "`{}` isn't code{}: write it as `text:` or `regex:`",
                        self.pattern,
                        lang.map(|l| format!(" in {}", l.name())).unwrap_or_default()
                    );
                }
                What::Code(Box::new(c))
            }
        };
        Ok(Matcher { glob, what })
    }
}

enum What {
    Code(Box<Compiled>),
    Text(String),
    Regex(regex::Regex),
}

/// A pattern ready to look with.
pub struct Matcher {
    glob: Option<GlobMatcher>,
    what: What,
}

impl Matcher {
    pub fn covers(&self, path: &str) -> bool {
        // A note names its own pattern, which isn't a place that has it.
        !path.starts_with(super::DIR)
            && self.glob.as_ref().is_none_or(|g| g.is_match(path))
            && (!matches!(self.what, What::Code(_)) || Lang::from_path(Path::new(path)).is_some())
    }

    /// The first and last line of each place in a file's text.
    pub fn lines(&self, path: &str, text: &str) -> Vec<(usize, usize)> {
        let by_line = |f: &dyn Fn(&str) -> bool| {
            text.lines().enumerate().filter(|(_, l)| f(l)).map(|(i, _)| (i + 1, i + 1)).collect()
        };
        match &self.what {
            What::Code(c) => match Lang::from_path(Path::new(path)) {
                Some(l) => ast::lines(c, l, text),
                None => vec![],
            },
            What::Text(t) if !text.contains(t.as_str()) => vec![],
            What::Text(t) => by_line(&|l| l.contains(t.as_str())),
            What::Regex(r) => by_line(&|l| r.is_match(l)),
        }
    }

    /// The places in a file of the checkout as it is on disk.
    pub fn in_file(&self, root: &Path, path: &str) -> Vec<(usize, usize)> {
        if !self.covers(path) {
            return vec![];
        }
        read(root, path).map_or(vec![], |t| self.lines(path, &t))
    }

    /// Every place in the checkout.
    pub fn everywhere(&self, root: &Path) -> Places {
        let listed = crate::git::read(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"]);
        let listed = listed.unwrap_or_default();
        let mut files: Vec<&str> = listed.split('\0').filter(|f| !f.is_empty() && self.covers(f)).collect();
        files.sort_unstable();
        files.dedup();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(files.len().max(1));
        let per: Vec<Vec<Place>> = std::thread::scope(|s| {
            let look = |part: &[&str]| {
                part.iter()
                    .flat_map(|f| {
                        self.in_file(root, f).into_iter().map(|(l, _)| Place { path: f.to_string(), line: l })
                    })
                    .collect()
            };
            let hs: Vec<_> =
                files.chunks(files.len().div_ceil(threads).max(1)).map(|p| s.spawn(move || look(p))).collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        Places::new(per.into_iter().flatten().collect())
    }
}

/// A file's text, when it isn't too large to look in.
pub fn read(root: &Path, path: &str) -> Option<String> {
    let f = root.join(path);
    let m = std::fs::symlink_metadata(&f).ok()?;
    if !m.is_file() || m.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(f).ok()
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Place {
    pub path: String,
    /// 0 when it's the whole file.
    pub line: usize,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.line == 0 { write!(f, "{}", self.path) } else { write!(f, "{}:{}", self.path, self.line) }
    }
}

/// Where a note applies.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Places {
    pub total: usize,
    pub files: usize,
    /// The first ones, by path.
    pub at: Vec<Place>,
    /// Every file with one.
    #[serde(skip)]
    pub paths: std::collections::BTreeSet<String>,
}

impl Places {
    pub fn new(mut at: Vec<Place>) -> Places {
        at.sort();
        at.dedup();
        let total = at.len();
        let paths: std::collections::BTreeSet<String> = at.iter().map(|p| p.path.clone()).collect();
        at.truncate(LISTED);
        Places { total, files: paths.len(), at, paths }
    }

    /// "12 places in 3 files".
    pub fn count(&self) -> String {
        let s = |n: usize| if n == 1 { "" } else { "s" };
        format!("{} place{} in {} file{}", self.total, s(self.total), self.files, s(self.files))
    }

    /// Whether one is in this file or folder.
    pub fn within(&self, path: &str) -> bool {
        path.is_empty() || path == "." || self.paths.contains(path) || {
            let dir = format!("{path}/");
            self.paths.range(dir.clone()..).next().is_some_and(|p| p.starts_with(&dir))
        }
    }
}
