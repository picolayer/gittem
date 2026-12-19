//! Whose a name is: whether another file's use of a changed symbol's name is that symbol (a
//! method's users name its class or module; a file that defines the name uses its own), which
//! methods are a framework's hooks, and which files load a changed document by its file name.

use std::collections::BTreeSet;

use super::reach::{Owner, owner_of};
use crate::index::{CodeIndex, Symbol};

/// Whether `user` defines `name` itself at its top level: its uses of the name are of its own
/// definition, not another file's.
pub(super) fn defines_own(idx: &CodeIndex, user: &str, name: &str) -> bool {
    idx.symbols_in(user).iter().any(|s| s.container.is_none() && s.name == name)
}

/// A method is called on an object: another file that uses it names its class or its module
/// (an import). Without either, the same name is another object's (`row.status` isn't
/// `Query.status`). Names `path` defines at top level aren't methods.
pub(super) fn knows_owner(idx: &CodeIndex, path: &str, user: &str, name: &str) -> bool {
    let syms = idx.symbols_in(path);
    let named: Vec<_> = syms.iter().filter(|s| s.name == name).collect();
    if named.is_empty() || named.iter().any(|s| s.container.is_none()) {
        return true;
    }
    let stem = path.rsplit('/').next().and_then(|f| f.split('.').next()).unwrap_or("");
    let stem = if matches!(stem, "__init__" | "index" | "mod") { path.rsplit('/').nth(1).unwrap_or("") } else { stem };
    named.iter().filter_map(|s| s.container.as_deref()).any(|c| !idx.occurrence_lines(user, c).is_empty())
        || (stem.len() >= 3 && !idx.occurrence_lines(user, stem).is_empty())
}

/// Method `i` of `path` overrides a base class's (`override`, `@Override`, or in Python a
/// well-known hook: `setUp`, `do_GET`, `dispatch`), and nothing calls it by name: no other file
/// names it, and in its own file only its definition does. A new helper nobody calls yet isn't one.
pub(super) fn is_hook(idx: &CodeIndex, path: &str, all: &[&Symbol], i: usize) -> bool {
    let name = all[i].name.as_str();
    let overrides = if path.ends_with(".py") {
        matches!(
            name,
            "setUp"
                | "tearDown"
                | "setUpClass"
                | "tearDownClass"
                | "asyncSetUp"
                | "asyncTearDown"
                | "handle"
                | "dispatch"
        ) || name.starts_with("do_")
    } else {
        let content = idx.file_content(path).unwrap_or_default();
        let text: Vec<&str> = content.lines().collect();
        let at = all[i].line;
        (at.saturating_sub(2)..at.min(text.len()))
            .any(|l| text[l].contains("override") || text[l].contains("@Override"))
    };
    if !overrides {
        return false;
    }
    if idx.files_using(name).into_iter().any(|(f, _)| f != path) {
        return false;
    }
    let defs: BTreeSet<usize> = all.iter().filter(|s| s.name == name).map(|s| s.line).collect();
    idx.occurrence_lines(path, name).iter().all(|l| defs.contains(l))
}

/// A script: run, not imported (a `__main__` block or a shebang).
pub(super) fn is_script(idx: &CodeIndex, path: &str) -> bool {
    idx.file_content(path).is_some_and(|c| {
        c.starts_with("#!") || c.contains("if __name__ == \"__main__\"") || c.contains("if __name__ == '__main__'")
    })
}

/// Files that load one of `files` (file names such as `orderStatus.graphql`) by name in code, not
/// in a comment or string of prose, other than those `skip` says: each with the first name it
/// loads (its position in `files`) and the symbols around the mentions (`=name`; `*` for
/// module-level code).
pub(super) fn loaders<'a>(
    idx: &CodeIndex,
    files: impl IntoIterator<Item = &'a str>,
    skip: impl Fn(&str) -> bool,
) -> Vec<(String, usize, BTreeSet<String>)> {
    let Ok(ac) = aho_corasick::AhoCorasick::new(files) else { return Vec::new() };
    let mut found = Vec::new();
    for f in idx.files.iter().filter(|f| !skip(&f.path)) {
        let bytes = f.content.as_bytes();
        let prose = std::cell::OnceCell::new();
        let mut lines: Vec<(usize, usize)> = Vec::new();
        for m in ac.find_iter(bytes) {
            if m.start() > 0 && (bytes[m.start() - 1].is_ascii_alphanumeric() || bytes[m.start() - 1] == b'_') {
                continue;
            }
            let ranges = prose.get_or_init(|| crate::contracts::prose_ranges(&f.content, f.path.ends_with(".py")));
            if ranges.iter().any(|&(a, z)| m.start() >= a && m.start() < z) {
                continue;
            }
            lines.push((m.pattern().as_usize(), bytes[..m.start()].iter().filter(|&&b| b == b'\n').count() + 1));
        }
        let Some(&(doc, _)) = lines.first() else { continue };
        let syms = idx.symbols_in(&f.path);
        let text: Vec<&str> = f.content.lines().collect();
        let names: BTreeSet<String> = lines
            .iter()
            .map(|&(_, l)| match owner_of(&syms, &text, l) {
                Owner::Sym(i) => format!("={}", syms[i].name),
                _ => "*".to_string(),
            })
            .collect();
        found.push((f.path.clone(), doc, names));
    }
    found
}
