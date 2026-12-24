//! What changed: `git diff -U0`, file by file.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

/// One file of a `git diff -U0`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct DiffFile {
    /// added, modified, deleted
    pub status: String,
    /// Changed line ranges in the new version (1-based, inclusive).
    pub ranges: Vec<(usize, usize)>,
    /// Lines of the new version after which lines were only removed.
    pub deleted_at: Vec<usize>,
    /// Removed or replaced line ranges in the old version.
    pub old: Vec<(usize, usize)>,
}

/// Parses `git diff -U0` into path → its changes.
pub(super) fn parse_diff(out: &str) -> BTreeMap<String, DiffFile> {
    let mut files: BTreeMap<String, DiffFile> = BTreeMap::new();
    let mut old_path: Option<String> = None;
    let mut cur: Option<String> = None;
    let side = |s: &str| -> (usize, usize) {
        let mut it = s.split(',');
        let start: usize = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
        let count: usize = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
        (start, count)
    };
    for line in out.lines() {
        if line.starts_with("diff --git ") {
            old_path = None;
            cur = None;
        } else if let Some(p) = line.strip_prefix("--- ") {
            old_path = crate::git::diff_path(p, "a/");
        } else if let Some(p) = line.strip_prefix("+++ ") {
            match crate::git::diff_path(p, "b/") {
                Some(new) => {
                    let status = if old_path.is_none() { "added" } else { "modified" };
                    files.insert(new.clone(), DiffFile { status: status.into(), ..Default::default() });
                    cur = Some(new);
                }
                None => {
                    if let Some(old) = old_path.take() {
                        files.insert(old, DiffFile { status: "deleted".into(), ..Default::default() });
                    }
                    cur = None;
                }
            }
        } else if line.starts_with("@@") {
            let Some(path) = &cur else { continue };
            // @@ -a,b +c,d @@
            let mut w = line.split_whitespace();
            let (Some(minus), Some(plus)) = (w.nth(1), w.next()) else { continue };
            let (a, b) = side(minus.trim_start_matches('-'));
            let (c, d) = side(plus.trim_start_matches('+'));
            let Some(f) = files.get_mut(path) else { continue };
            if d == 0 {
                f.ranges.push((c.max(1), c.max(1)));
                f.deleted_at.push(c);
            } else {
                f.ranges.push((c, c + d - 1));
            }
            if b > 0 {
                f.old.push((a, a + b - 1));
            }
        }
    }
    files
}

/// The changed files' text before the change, from one `git cat-file` however many there are.
/// Without the files that were added, and those that aren't text.
pub(super) fn old_texts(
    root: &Path,
    from: Option<&str>,
    diffs: &BTreeMap<String, DiffFile>,
) -> BTreeMap<String, Arc<str>> {
    let code = |p: &str| crate::index::Lang::from_path(Path::new(p)).is_some();
    let paths: Vec<&String> =
        diffs.iter().filter(|(p, d)| d.status != "added" && code(p) && !p.contains('\n')).map(|(p, _)| p).collect();
    let Some(from) = from.filter(|_| !paths.is_empty()) else { return BTreeMap::new() };
    let specs: Vec<String> = paths.iter().map(|p| format!("{from}:./{p}")).collect();
    let texts = crate::index::read_blobs(root, specs.iter().map(String::as_str)).unwrap_or_default();
    paths.into_iter().zip(texts).filter_map(|(p, t)| Some((p.clone(), t?))).collect()
}
