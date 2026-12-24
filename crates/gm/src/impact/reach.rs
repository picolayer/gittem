//! How far a use of changed code reaches inside a file: the symbols that carry it on to their
//! users, and what a conftest.py's use reaches (some fixtures, or the whole folder).

use std::collections::BTreeSet;

use super::ChangedFile;
use super::hunks::stands_for;
use super::names::aliases;
use super::statements::in_import;
use crate::index::{CodeIndex, Placed};

/// What a conftest.py's use of the change reaches.
#[derive(Debug, PartialEq)]
pub(super) enum Reach {
    /// These fixtures (and the conftest's fixtures built on them) use it: the tests using them.
    Fixtures(BTreeSet<String>),
    /// A hook, an autouse fixture or module-level code uses it: every test in the folder.
    Folder(String),
    /// Only imports mention it.
    Nothing,
}

/// What a line of a file belongs to, for deciding what a use there affects.
pub(super) enum Owner {
    /// The symbol (index into the list given) whose lines hold it; a decorator belongs to the
    /// definition under it.
    Sym(usize),
    /// An import, a blank line or a comment: nothing runs.
    Nothing,
    /// Code at module level: it runs on import.
    Module,
}

pub(super) fn owner_of<S: Placed>(path: &str, syms: &[S], text: &[&str], l: usize) -> Owner {
    if let Some(i) = syms
        .iter()
        .enumerate()
        .filter(|(_, s)| s.holds(l))
        .min_by_key(|(_, s)| s.lines().1 - s.lines().0)
        .map(|(i, _)| i)
    {
        return Owner::Sym(i);
    }
    let t = text.get(l.wrapping_sub(1)).map(|t| t.trim()).unwrap_or("");
    // Inside a decorator that takes several lines (`@pytest.mark.parametrize(`).
    if path.ends_with(".py")
        && !t.is_empty()
        && let Some(start) = syms.iter().map(|s| s.lines().0).filter(|&s| s > l).min()
    {
        let goes_on = |t: &&str| t.is_empty() || t.starts_with([' ', '\t', ')', ']', '}', '#']);
        let head = text[..l].iter().rev().find(|t| !goes_on(t));
        let to_it = text[l..(start - 1).max(l).min(text.len())].iter().all(|t| goes_on(t) || t.starts_with('@'));
        if head.is_some_and(|t| t.starts_with('@')) && to_it {
            let at = syms.iter().enumerate().filter(|(_, s)| s.lines().0 == start);
            return at.max_by_key(|(_, s)| s.lines().1).map_or(Owner::Module, |(i, _)| Owner::Sym(i));
        }
    }
    if t.starts_with('@')
        && let Some(i) = syms
            .iter()
            .enumerate()
            .filter(|(_, s)| (l + 1..=l + 12).contains(&s.lines().0))
            .min_by_key(|(_, s)| (s.lines().0, std::cmp::Reverse(s.lines().1)))
            .map(|(i, _)| i)
    {
        return Owner::Sym(i);
    }
    if t.is_empty() || t.starts_with('#') || t.starts_with("//") || in_import(path, text, l) {
        Owner::Nothing
    } else {
        Owner::Module
    }
}

/// The names of `path`'s symbols that use any of `names` (the innermost symbol around each use),
/// closed over the symbols in the file that use those. `=name` is one of the file's own symbols
/// that the change reached (a contract consumer's code): it is carried itself. A use in
/// module-level code, or `*`, carries every name the file defines. A name imported under another
/// is followed by that one, which is carried itself when the file hands it on.
pub(super) fn carried_names(idx: &CodeIndex, path: &str, names: &BTreeSet<String>) -> BTreeSet<String> {
    let syms = idx.symbols_in(path);
    let all = || syms.iter().map(|s| s.name.to_string()).collect::<BTreeSet<String>>();
    if names.contains("*") {
        return all();
    }
    let content = idx.file_content(path).unwrap_or_default();
    let text: Vec<&str> = content.lines().collect();
    let own: BTreeSet<&str> = names.iter().filter_map(|n| n.strip_prefix('=')).collect();
    let mut hit: BTreeSet<usize> =
        syms.iter().enumerate().filter(|(_, s)| own.contains(s.name)).map(|(i, _)| i).collect();
    let aliased: Vec<(String, bool)> = names.iter().flat_map(|n| aliases(idx, path, n)).collect();
    let handed_on = aliased.iter().filter(|a| a.1).map(|a| a.0.clone());
    let mut seed: Vec<&str> = names.iter().map(|n| n.trim_start_matches('=')).collect();
    seed.extend(aliased.iter().map(|a| a.0.as_str()));
    for round in 0..8 {
        let before = hit.len();
        for n in &seed {
            for l in idx.occurrence_lines(path, n) {
                match owner_of(path, &syms, &text, l) {
                    // Its own definition of a name isn't a use of it.
                    Owner::Sym(i) if syms[i].line == l && syms[i].name == *n => {}
                    Owner::Sym(i) => {
                        hit.insert(i);
                        hit.extend(stands_for(path, &text, &syms, i));
                    }
                    Owner::Nothing => {}
                    Owner::Module if round == 0 => return all().into_iter().chain(handed_on).collect(),
                    Owner::Module => {}
                }
            }
        }
        if hit.len() == before {
            break;
        }
        seed = hit.iter().map(|&i| syms[i].name).collect();
    }
    hit.into_iter().map(|i| syms[i].name.to_string()).chain(handed_on).collect()
}

/// The conftest's top-level functions and classes whose lines contain `lines`, closed over the
/// ones that use them (a fixture taking another as a parameter); or why the whole folder counts.
fn conftest_reach(idx: &CodeIndex, path: &str, lines: &[usize], what: &str) -> Reach {
    let syms = idx.symbols_in(path);
    let top: Vec<crate::index::Sym> = syms.iter().copied().filter(|s| s.container.is_none()).collect();
    let content = idx.file_content(path).unwrap_or_default();
    let text: Vec<&str> = content.lines().collect();
    let mut hit: BTreeSet<usize> = BTreeSet::new();
    for &l in lines {
        match owner_of(path, &top, &text, l) {
            Owner::Sym(i) => {
                hit.insert(i);
            }
            Owner::Nothing => {}
            Owner::Module => return Reach::Folder(format!("runs {what} at module level (line {l})")),
        }
    }
    for _ in 0..8 {
        let names: Vec<&str> = hit.iter().map(|&i| top[i].name).collect();
        let uses: Vec<usize> = names.iter().flat_map(|n| idx.occurrence_lines(path, n)).collect();
        let before = hit.len();
        for (i, s) in top.iter().enumerate() {
            if uses.iter().any(|&l| {
                s.line <= l && l <= s.end_line && !(l == s.line && names.contains(&s.name) && hit.contains(&i))
            }) {
                hit.insert(i);
            }
        }
        if hit.len() == before {
            break;
        }
    }
    if hit.is_empty() {
        return Reach::Nothing;
    }
    for &i in &hit {
        let s = top[i];
        if s.name.starts_with("pytest_") {
            return Reach::Folder(format!("uses {what} in the hook `{}`", s.name));
        }
        // Decorators sit right above the definition.
        let above = text[..s.line.saturating_sub(1).min(text.len())]
            .iter()
            .rev()
            .take_while(|t| {
                t.trim_start().starts_with('@') || t.trim_start().starts_with(')') || t.trim().ends_with(',')
            })
            .any(|t| t.contains("autouse=True"));
        if above || text.get(s.line.wrapping_sub(1)).is_some_and(|t| t.contains("autouse=True")) {
            return Reach::Folder(format!("uses {what} in the autouse fixture `{}`", s.name));
        }
    }
    Reach::Fixtures(hit.into_iter().map(|i| top[i].name.to_string()).collect())
}

/// A conftest.py that uses changed code (`names`), without changing itself.
pub(super) fn conftest_uses(idx: &CodeIndex, path: &str, names: &BTreeSet<&str>) -> Reach {
    let names: BTreeSet<&str> = names.iter().map(|n| n.trim_start_matches('=')).collect();
    let mut lines: Vec<usize> = names.iter().flat_map(|n| idx.occurrence_lines(path, n)).collect();
    lines.extend(names.iter().flat_map(|n| aliases(idx, path, n)).flat_map(|(a, _)| idx.occurrence_lines(path, &a)));
    let what = match names.len() {
        1 => format!("`{}`", names.iter().next().unwrap()),
        _ => "the changed code".to_string(),
    };
    conftest_reach(idx, path, &lines, &what)
}

/// A changed conftest.py: its changed lines, and those that use a name whose import changed.
pub(super) fn conftest_changed<'a>(
    idx: &CodeIndex,
    c: &ChangedFile,
    rebound: impl Iterator<Item = &'a String>,
) -> Reach {
    if c.status == "added" || c.ranges.is_empty() {
        return Reach::Folder("is new".into());
    }
    let mut lines: Vec<usize> = c.ranges.iter().flat_map(|&(a, b)| a..=b).collect();
    lines.extend(rebound.flat_map(|n| idx.occurrence_lines(&c.path, n)));
    conftest_reach(idx, &c.path, &lines, "changed code")
}
