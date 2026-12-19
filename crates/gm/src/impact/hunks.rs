//! Which symbols a change touches. Each changed line belongs to the innermost function, method or
//! class around it: a change inside a method is that method's, not its class's or the file's.
//! Lines that are only comments, docstrings or blank change no code. A changed line outside every
//! symbol is module-level code, which runs on import: then the whole file counts.

use std::collections::BTreeSet;

use super::reach::{Owner, owner_of};
use crate::index::{CodeIndex, Symbol};

/// What a file's changed lines touch.
#[derive(Debug, Default)]
pub(super) struct Touched {
    /// Positions in `idx.symbols_in(path)` of the symbols the changed lines are in, closed over
    /// the symbols in the file that use them.
    pub hit: BTreeSet<usize>,
    /// Of those, the ones a changed line is in.
    pub direct: BTreeSet<usize>,
    /// A changed line of module-level code (it runs on import): the whole file counts.
    pub module_line: Option<usize>,
    /// Symbols the change removed (in the old version, not the new one): their users break.
    pub removed: Vec<String>,
}

/// Lines (1-based; index 0 unused) that hold no code: blank, comment, or docstring. Code in a
/// `if __name__ == "__main__":` block is marked too: importers don't run it.
pub(super) fn prose_lines(path: &str, text: &[&str]) -> Vec<bool> {
    let py = path.ends_with(".py");
    let mut out = vec![false; text.len() + 1];
    let mut block = false;
    let mut doc: Option<&str> = None;
    let mut main_block = false;
    for (i, line) in text.iter().enumerate() {
        let t = line.trim();
        let l = i + 1;
        if py {
            if main_block {
                if !line.is_empty() && !line.starts_with(char::is_whitespace) && !t.starts_with('#') {
                    main_block = false;
                } else {
                    out[l] = true;
                    continue;
                }
            }
            if let Some(q) = doc {
                out[l] = !t.starts_with(">>>");
                if t.contains(q) {
                    doc = None;
                }
                continue;
            }
            if line.starts_with("if __name__") && t.contains("__main__") {
                main_block = true;
                out[l] = true;
                continue;
            }
            let s = t.trim_start_matches(['r', 'R', 'u', 'U', 'b', 'B']);
            if let Some(q) = ["\"\"\"", "'''"].into_iter().find(|q| s.starts_with(q)) {
                // A string that is a statement of its own: a docstring, or prose.
                out[l] = true;
                if !s[3..].contains(q) {
                    doc = Some(q);
                }
                continue;
            }
            out[l] = t.is_empty() || t.starts_with('#');
        } else {
            if block {
                out[l] = true;
                if t.contains("*/") {
                    block = false;
                }
                continue;
            }
            if t.starts_with("/*") {
                out[l] = true;
                block = !t.contains("*/");
                continue;
            }
            out[l] = t.is_empty() || t.starts_with("//");
        }
    }
    out
}

/// Special methods run without being called by name (`Foo()` runs `__init__`): a change to one is
/// a change to its class.
fn implicit(s: &Symbol) -> bool {
    s.kind == "constructor"
        || s.name == "constructor"
        || (s.name.starts_with("__") && s.name.ends_with("__") && s.name.len() > 4)
}

/// Whether an occurrence of a method's name at `(line, col)` is a use of the method: an attribute
/// or path (`x.name`, `Self::name`), not a variable that happens to share the name. C# calls its
/// own methods bare.
fn method_use(text: &[&str], line: usize, col: usize, csharp: bool) -> bool {
    if csharp {
        return true;
    }
    let Some(t) = text.get(line.wrapping_sub(1)) else { return true };
    let before = t.get(..col.saturating_sub(1)).unwrap_or("").trim_end();
    before.ends_with('.') || before.ends_with("::") || before.ends_with("->") || before.ends_with("?.")
}

/// The symbols of `path` its changed lines touch. `ranges` are the new version's changed lines;
/// `deleted_at` the lines after which lines were only removed; `old` the old version's text and
/// removed line ranges, read when a removal falls outside every symbol.
pub(super) fn touched(
    idx: &CodeIndex,
    path: &str,
    ranges: &[(usize, usize)],
    deleted_at: &[usize],
    old: Option<(&str, &[(usize, usize)])>,
) -> Touched {
    let syms = idx.symbols_in(path);
    let content = idx.file_content(path).unwrap_or_default();
    let text: Vec<&str> = content.lines().collect();
    let prose = prose_lines(path, &text);
    let mut t = Touched::default();
    for &(a, b) in ranges {
        for l in a..=b.min(text.len()) {
            if prose.get(l).copied().unwrap_or(false) {
                continue;
            }
            match owner_of(&syms, &text, l) {
                Owner::Sym(i) => {
                    t.direct.insert(i);
                }
                Owner::Nothing => {}
                Owner::Module => {
                    t.module_line.get_or_insert(l);
                }
            }
        }
    }
    // Lines removed between two lines of one symbol changed it; between symbols, they were whole
    // symbols or module-level code: the old version says which.
    let mut between = false;
    for &l in deleted_at {
        let inner = syms
            .iter()
            .enumerate()
            .filter(|(_, s)| s.line <= l && l < s.end_line)
            .min_by_key(|(_, s)| s.end_line - s.line)
            .map(|(i, _)| i);
        match inner {
            Some(i) => {
                t.direct.insert(i);
            }
            None => between = true,
        }
    }
    if between {
        match old.and_then(|(src, rs)| old_symbols(path, src, rs)) {
            Some(olds) => {
                for (name, container) in olds {
                    match syms.iter().position(|s| s.name == name && s.container == container) {
                        // Its last lines went: it changed.
                        Some(i) => {
                            t.direct.insert(i);
                        }
                        None => t.removed.push(name),
                    }
                }
            }
            None => {
                t.module_line.get_or_insert(deleted_at.first().copied().unwrap_or(1));
            }
        }
    }
    // A special method stands for its class.
    let classes: Vec<usize> = t
        .direct
        .iter()
        .filter(|&&i| implicit(syms[i]))
        .filter_map(|&i| {
            let c = syms[i].container.as_deref()?;
            syms.iter().position(|s| s.name == c && s.line <= syms[i].line && syms[i].end_line <= s.end_line)
        })
        .collect();
    t.direct.extend(classes);

    // Closed over the file's own symbols that use them: a function calling a changed helper
    // behaves differently too. Each use belongs to the innermost symbol around it.
    t.hit = t.direct.clone();
    let csharp = path.ends_with(".cs");
    let mut seed: Vec<usize> = t.hit.iter().copied().collect();
    for _ in 0..8 {
        let mut grew = Vec::new();
        for &i in &seed {
            let s = syms[i];
            for (l, col) in idx.occurrences(path, &s.name) {
                if s.container.is_some() && !implicit(s) && !method_use(&text, l, col, csharp) {
                    continue;
                }
                match owner_of(&syms, &text, l) {
                    // Its own definition of a name isn't a use of it.
                    Owner::Sym(j) if syms[j].line == l && syms[j].name == s.name => {}
                    Owner::Sym(j) => {
                        if t.hit.insert(j) {
                            grew.push(j);
                        }
                    }
                    Owner::Nothing | Owner::Module => {}
                }
            }
        }
        if grew.is_empty() {
            break;
        }
        seed = grew;
    }
    t
}

/// The old version's symbols (name, container) the removed lines were in (None: the removed
/// lines were module-level code, or the old version doesn't parse).
fn old_symbols(path: &str, old: &str, ranges: &[(usize, usize)]) -> Option<Vec<(String, Option<String>)>> {
    let lang = crate::index::Lang::from_path(std::path::Path::new(path))?;
    let parsed = crate::index::parse_source(lang, path, old)?;
    let text: Vec<&str> = old.lines().collect();
    let prose = prose_lines(path, &text);
    let syms: Vec<&Symbol> = parsed.syms.iter().collect();
    let mut names: BTreeSet<(String, Option<String>)> = BTreeSet::new();
    let mut module = false;
    for &(a, b) in ranges {
        for l in a..=b.min(text.len()) {
            if prose.get(l).copied().unwrap_or(false) {
                continue;
            }
            match owner_of(&syms, &text, l) {
                Owner::Sym(i) => {
                    names.insert((syms[i].name.clone(), syms[i].container.clone()));
                }
                Owner::Nothing => {}
                Owner::Module => module = true,
            }
        }
    }
    (!module).then(|| names.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_is_comments_docstrings_and_the_main_block() {
        let py = "import os\n\ndef f():\n    \"\"\"Doc.\n\n    More.\n    \"\"\"\n    # note\n    x = \"\"\"not a docstring\"\"\"\n    return 1\n\nif __name__ == \"__main__\":\n    f()\n\nY = 2\n";
        let text: Vec<&str> = py.lines().collect();
        let p = prose_lines("a.py", &text);
        let prose: Vec<usize> = (1..=text.len()).filter(|&l| p[l]).collect();
        assert_eq!(prose, vec![2, 4, 5, 6, 7, 8, 11, 12, 13, 14]);
        let ts = "/**\n * Doc.\n */\nexport function f() {\n  // note\n  return 1; // trailing\n}\n";
        let text: Vec<&str> = ts.lines().collect();
        let p = prose_lines("a.ts", &text);
        let prose: Vec<usize> = (1..=text.len()).filter(|&l| p[l]).collect();
        assert_eq!(prose, vec![1, 2, 3, 5]);
    }
}
