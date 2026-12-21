//! How far a use of changed code reaches inside a file: the symbols that carry it on to their
//! users, and what a conftest.py's use reaches (some fixtures, or the whole folder).

use std::collections::BTreeSet;

use super::ChangedFile;
use super::names::aliases;
use crate::index::CodeIndex;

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

fn is_import(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("import ") || t.starts_with("from ") || t.starts_with(')') || (t.ends_with(',') && !t.contains('('))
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

pub(super) fn owner_of(syms: &[&crate::index::Symbol], text: &[&str], l: usize) -> Owner {
    if let Some(i) = syms
        .iter()
        .enumerate()
        .filter(|(_, s)| s.line <= l && l <= s.end_line)
        .min_by_key(|(_, s)| s.end_line - s.line)
        .map(|(i, _)| i)
    {
        return Owner::Sym(i);
    }
    let t = text.get(l.wrapping_sub(1)).map(|t| t.trim()).unwrap_or("");
    if t.starts_with('@')
        && let Some(i) = syms
            .iter()
            .enumerate()
            .filter(|(_, s)| s.line > l && s.line <= l + 12)
            .min_by_key(|(_, s)| (s.line, std::cmp::Reverse(s.end_line)))
            .map(|(i, _)| i)
    {
        return Owner::Sym(i);
    }
    if t.is_empty() || t.starts_with('#') || t.starts_with("//") || is_import(t) {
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
    let all = || syms.iter().map(|s| s.name.clone()).collect::<BTreeSet<String>>();
    if names.contains("*") {
        return all();
    }
    let content = idx.file_content(path).unwrap_or_default();
    let text: Vec<&str> = content.lines().collect();
    let own: BTreeSet<&str> = names.iter().filter_map(|n| n.strip_prefix('=')).collect();
    let mut hit: BTreeSet<usize> =
        syms.iter().enumerate().filter(|(_, s)| own.contains(s.name.as_str())).map(|(i, _)| i).collect();
    let aliased: Vec<(String, bool)> = names.iter().flat_map(|n| aliases(idx, path, n)).collect();
    let handed_on = aliased.iter().filter(|a| a.1).map(|a| a.0.clone());
    let mut seed: Vec<&str> = names.iter().map(|n| n.trim_start_matches('=')).collect();
    seed.extend(aliased.iter().map(|a| a.0.as_str()));
    for round in 0..8 {
        let before = hit.len();
        for n in &seed {
            for l in idx.occurrence_lines(path, n) {
                match owner_of(&syms, &text, l) {
                    // Its own definition of a name isn't a use of it.
                    Owner::Sym(i) if syms[i].line == l && syms[i].name == *n => {}
                    Owner::Sym(i) => {
                        hit.insert(i);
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
        seed = hit.iter().map(|&i| syms[i].name.as_str()).collect();
    }
    hit.into_iter().map(|i| syms[i].name.clone()).chain(handed_on).collect()
}

/// The conftest's top-level functions and classes whose lines contain `lines`, closed over the
/// ones that use them (a fixture taking another as a parameter); or why the whole folder counts.
fn conftest_reach(idx: &CodeIndex, path: &str, lines: &[usize], what: &str) -> Reach {
    let syms = idx.symbols_in(path);
    let top: Vec<&crate::index::Symbol> = syms.iter().copied().filter(|s| s.container.is_none()).collect();
    let content = idx.file_content(path).unwrap_or_default();
    let text: Vec<&str> = content.lines().collect();
    let mut hit: BTreeSet<usize> = BTreeSet::new();
    for &l in lines {
        match owner_of(&top, &text, l) {
            Owner::Sym(i) => {
                hit.insert(i);
            }
            Owner::Nothing => {}
            Owner::Module => return Reach::Folder(format!("runs {what} at module level (line {l})")),
        }
    }
    for _ in 0..8 {
        let names: Vec<&str> = hit.iter().map(|&i| top[i].name.as_str()).collect();
        let uses: Vec<usize> = names.iter().flat_map(|n| idx.occurrence_lines(path, n)).collect();
        let before = hit.len();
        for (i, s) in top.iter().enumerate() {
            if uses.iter().any(|&l| {
                s.line <= l && l <= s.end_line && !(l == s.line && names.contains(&s.name.as_str()) && hit.contains(&i))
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
    Reach::Fixtures(hit.into_iter().map(|i| top[i].name.clone()).collect())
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

/// A changed conftest.py: its changed lines.
pub(super) fn conftest_changed(idx: &CodeIndex, c: &ChangedFile) -> Reach {
    if c.status == "added" || c.ranges.is_empty() {
        return Reach::Folder("is new".into());
    }
    let lines: Vec<usize> = c.ranges.iter().flat_map(|&(a, b)| a..=b).collect();
    conftest_reach(idx, &c.path, &lines, "changed code")
}
