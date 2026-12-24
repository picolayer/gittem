//! What git does with a file two pieces of work change, beyond comparing line numbers: images
//! and other files it can't merge, the `merge` settings of `.gitattributes`, and files one side
//! renamed.

use std::collections::HashMap;
use std::path::Path;

use super::{Diff, overlap_ranges, parse_hunks};
use crate::git;

/// How git merges a file, by its `merge` attribute.
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    /// Line by line; a binary as a whole.
    Lines,
    /// `-merge` or `merge=binary`: whoever merges second picks one version.
    Whole,
    /// `merge=union`: the lines of both are kept.
    Union,
}

/// The files of `.gitattributes` with a merge setting of their own.
#[derive(Default)]
pub(super) struct Attributes(HashMap<String, How>);

impl Attributes {
    /// For files changed by more than one side: nothing is read when there are none.
    pub(super) fn of(root: &Path, shared: &[&str]) -> Attributes {
        Attributes(
            read(root, &["merge"], shared)
                .into_iter()
                .filter_map(|(path, _, value)| {
                    let how = match value.as_str() {
                        "unset" | "binary" => How::Whole,
                        "union" => How::Union,
                        _ => return None,
                    };
                    Some((path, how))
                })
                .collect(),
        )
    }
}

/// (path, attribute, value) of each path and attribute.
fn read(dir: &Path, attributes: &[&str], paths: &[&str]) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for some in paths.chunks(500) {
        let args = [&["check-attr", "-z"], attributes, &["--"], some].concat();
        let text = git::read(dir, &args).unwrap_or_default();
        let mut fields = text.split('\0').map(String::from);
        while let (Some(p), Some(a), Some(v)) = (fields.next(), fields.next(), fields.next()) {
            out.push((p, a, v));
        }
    }
    out
}

/// Two changes to one file.
#[derive(Debug, PartialEq)]
pub(super) struct Meeting {
    /// As `FileOverlap::kind`.
    pub kind: &'static str,
    pub ranges: Vec<[u32; 4]>,
}

impl Meeting {
    pub(super) fn conflicts(&self) -> bool {
        self.kind != "file"
    }
}

/// What happens when both `a` and `b`, which change `path`, are merged. None when they make the
/// same change to it, or when it is said under another path.
pub(super) fn meet(a: &Diff, b: &Diff, path: &str, attributes: &Attributes) -> Option<Meeting> {
    let is = |kind, ranges| Some(Meeting { kind, ranges });
    let clean = || is("file", vec![]);
    match (a.renamed.get(path), b.renamed.get(path)) {
        // Two names for one file, or a new name on one side and no file on the other.
        (Some(x), Some(y)) if x != y => return is("lines", vec![]),
        (Some(_), None) if b.deleted.contains(path) => return is("lines", vec![]),
        (None, Some(_)) if a.deleted.contains(path) => return is("lines", vec![]),
        _ => {}
    }
    // Both renamed one file to this: git merges their edits, which are compared under its old name.
    if a.renamed.iter().any(|(old, new)| new == path && b.renamed.get(old) == Some(new)) {
        return None;
    }
    let ids = (a.ids.get(path), b.ids.get(path));
    if ids.0.is_some() && ids.0 == ids.1 {
        return None;
    }
    let how = attributes.0.get(path).copied().unwrap_or(How::Lines);
    let deleted = a.deleted.contains(path) || b.deleted.contains(path);
    if how == How::Union && !deleted {
        return clean();
    }
    match (a.added.get(path), b.added.get(path)) {
        (Some(x), Some(y)) if x == y => return None,
        (Some(_), Some(_)) => return is("added", vec![]),
        (None, None) => {}
        _ => return clean(),
    }
    if how == How::Whole || a.binary.contains(path) || b.binary.contains(path) {
        // Without both versions, one side only moved it or changed its mode.
        return if ids.0.is_some() && ids.1.is_some() { is("whole", vec![]) } else { clean() };
    }
    let none = Vec::new();
    let (ra, rb) = (a.files.get(path).unwrap_or(&none), b.files.get(path).unwrap_or(&none));
    if !ra.is_empty() && ra == rb {
        return None;
    }
    let ranges = overlap_ranges(ra, rb);
    is(if ranges.is_empty() { "file" } else { "lines" }, ranges)
}

fn diff(dir: &Path, options: &[&str], from: &str, to: Option<&str>, paths: &[&str]) -> String {
    let mut args = ["diff", "-U0", "--full-index"].to_vec();
    args.extend(options);
    args.push(from);
    args.extend(to);
    if !paths.is_empty() {
        args.push("--");
        args.extend(paths);
    }
    git::read(dir, &args).unwrap_or_default()
}

/// Lock files and the like are often `-diff`: git shows them as it shows an image, and still
/// merges them line by line. Read their lines.
pub(super) fn read_hidden(dir: &Path, from: &str, to: Option<&str>, d: &mut Diff) {
    if d.binary.is_empty() {
        return;
    }
    let paths: Vec<&str> = d.binary.iter().map(String::as_str).collect();
    let mut of: HashMap<String, HashMap<String, String>> = HashMap::new();
    for (path, attribute, value) in read(dir, &["diff", "merge"], &paths) {
        of.entry(path).or_default().insert(attribute, value);
    }
    let is = |v: &HashMap<String, String>, a: &str, any: &[&str]| v.get(a).is_some_and(|v| any.contains(&v.as_str()));
    let hidden: Vec<&str> = of
        .iter()
        .filter(|(_, v)| is(v, "diff", &["unset"]) && !is(v, "merge", &["unset", "binary"]))
        .map(|(p, _)| p.as_str())
        .collect();
    if hidden.is_empty() {
        return;
    }
    let text = diff(dir, &["--text", "--no-renames"], from, to, &hidden);
    if text.contains('\0') {
        return;
    }
    let mut lines = Diff::default();
    parse_hunks(&text, &mut lines);
    for path in hidden.iter().filter(|p| lines.files.contains_key(**p)) {
        d.binary.remove(*path);
    }
    d.files.extend(lines.files);
    d.moves.extend(lines.moves);
}

/// A diff is read without renames, so a renamed file is one deleted and one added. Git merges the
/// other side's edits into the new one: under the old name, keep only the lines that changed.
/// `paths` empty: the whole tree is searched for the new names.
pub(super) fn follow_renames(dir: &Path, from: &str, to: Option<&str>, paths: &[String], d: &mut Diff) {
    if d.deleted.is_empty() || d.mass {
        return;
    }
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let mut found = Diff::default();
    parse_hunks(&diff(dir, &["-M", "--diff-filter=R"], from, to, &paths), &mut found);
    for (old, new) in found.renamed {
        if !d.deleted.remove(&old) {
            continue;
        }
        d.files.insert(old.clone(), found.files.remove(&old).unwrap_or_default());
        d.moves.insert(old.clone(), found.moves.remove(&old).unwrap_or_default());
        match found.ids.remove(&old) {
            Some(id) => d.ids.insert(old.clone(), id),
            None => d.ids.remove(&old),
        };
        d.renamed.insert(old, new);
    }
}
