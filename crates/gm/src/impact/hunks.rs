//! Which symbols a change touches. Each changed line belongs to the innermost function, method or
//! class around it: a change inside a method is that method's, not its class's or the file's.
//! Lines that are only comments, docstrings or blank change no code. A changed line outside every
//! symbol is module-level code, which runs on import: then the whole file counts.

use std::collections::BTreeSet;

use super::reach::{Owner, owner_of};
use super::rebound::Rebound;
use super::users::followable;
use crate::index::{CodeIndex, Sym};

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
    pub removed: Vec<Gone>,
    /// Names whose import changed: they mean something else now, or nothing.
    pub rebound: BTreeSet<String>,
    /// Of the names the file hands on (a barrel, `__init__.py`), those that changed; `*` for all.
    pub handed: BTreeSet<String>,
}

/// A symbol that isn't there any more: its name and container.
pub(super) type Gone = (String, Option<String>);

/// Lines (1-based; index 0 unused) that hold no code: blank, comment, or docstring. Code in a
/// `if __name__ == "__main__":` block is marked too: importers don't run it.
pub(super) fn prose_lines(path: &str, text: &[&str]) -> Vec<bool> {
    let py = path.ends_with(".py");
    let mut out = vec![false; text.len() + 1];
    let mut block = false;
    let mut doc: Option<&str> = None;
    // A longer string that is a value (`NOTE = """`): its lines are code.
    let mut value: Option<&str> = None;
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
            if let Some(q) = value {
                if let Some((_, rest)) = line.split_once(q) {
                    value = left_open(rest);
                }
                continue;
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
            value = left_open(line);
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

/// The quotes of the triple-quoted Python string that a line opens and doesn't close.
fn left_open(line: &str) -> Option<&'static str> {
    let mut rest = line;
    while let Some(i) = rest.find(['"', '\'', '#']) {
        let s = &rest[i..];
        if s.starts_with('#') {
            return None;
        }
        let q = ["\"\"\"", "'''", "\"", "'"].into_iter().find(|q| s.starts_with(q))?;
        // To its end, past escaped quotes.
        let mut end = q.len();
        loop {
            match s[end..].find([q.chars().next()?, '\\']) {
                None => return (q.len() == 3).then_some(q),
                Some(j) if s[end + j..].starts_with('\\') => {
                    end += j + 1;
                    end += s[end..].chars().next().map_or(0, char::len_utf8);
                }
                Some(j) if s[end + j..].starts_with(q) => {
                    end += j + q.len();
                    break;
                }
                Some(j) => end += j + 1,
            }
        }
        rest = &s[end..];
    }
    None
}

/// A type without its parameters: `Timeout<S>` → `Timeout`.
pub(super) fn bare_type(t: &str) -> &str {
    t.split('<').next().unwrap_or(t).trim_end()
}

/// Methods that run without being called by name: a change to one is a change to its class.
/// `Foo()` runs `__init__`, `format!` runs `fmt`; and of the names too common to follow (`run`,
/// `get`), those a base class or a trait asks for: it's the framework that calls them.
fn implicit(text: &[&str], all: &[Sym], s: &Sym) -> bool {
    /// What Rust's operators, loops and `?` call.
    const OPERATORS: &[&str] = &[
        "cmp",
        "partial_cmp",
        "next",
        "drop",
        "deref",
        "deref_mut",
        "index_mut",
        "add",
        "sub",
        "mul",
        "div",
        "neg",
        "not",
        "hash",
        "into_iter",
        "from_iter",
        "from_str",
        "try_from",
        "borrow",
    ];
    if s.kind == "constructor"
        || s.name == "constructor"
        || (s.name.starts_with("__") && s.name.ends_with("__") && s.name.len() > 4)
    {
        return true;
    }
    let Some(class) = s.container else { return false };
    if s.path.ends_with(".rs") {
        let of_a_trait = || {
            let above = text[..s.line.saturating_sub(1).min(text.len())].iter().rev();
            let head = above.map(|l| l.trim_start()).find(|l| l.starts_with("impl") || l.starts_with("unsafe impl"));
            head.is_some_and(|l| l.contains(" for "))
        };
        return (!followable(s.name) || OPERATORS.contains(&s.name)) && of_a_trait();
    }
    if s.path.ends_with(".cs") && matches!(s.name, "ToString" | "Equals" | "GetHashCode" | "Dispose") {
        return true;
    }
    // What React calls on a component. Its class is what others use.
    const REACT: &[&str] = &[
        "render",
        "componentDidMount",
        "componentDidUpdate",
        "componentWillUnmount",
        "componentDidCatch",
        "shouldComponentUpdate",
        "getSnapshotBeforeUpdate",
        "getDerivedStateFromProps",
        "getDerivedStateFromError",
    ];
    // `class NightlyExport(Job)`, `class NightlyExport extends Job`.
    (!followable(s.name) || super::statements::is_js(s.path) && REACT.contains(&s.name))
        && all.iter().filter(|c| c.name == class && c.line <= s.line && s.line <= c.end_line).any(|c| has_base(c))
}

/// Whether a Python or JS class extends another: `class Nightly(Job)`, `class Nightly extends Job`.
pub(super) fn has_base(class: &Sym) -> bool {
    let rest = class.sig.and_then(|sig| sig.split_once(class.name)).map_or("", |(_, r)| r);
    let bases = rest.trim().trim_start_matches('(').trim_end_matches([')', ':', '{']).trim();
    !matches!(bases, "" | "object") && (class.path.ends_with(".py") || rest.contains("extends"))
}

/// What else a change to symbol `i` changes: the class of a method that runs unnamed, and the
/// functions it is nested in.
pub(super) fn stands_for(path: &str, text: &[&str], syms: &[Sym], i: usize) -> Vec<usize> {
    let s = &syms[i];
    let around = |o: &Sym| o.line <= s.line && s.end_line <= o.end_line;
    let nested =
        |o: &Sym| matches!(o.kind, "function" | "method") && around(o) && (o.line, o.end_line) != (s.line, s.end_line);
    let mut out: Vec<usize> = (0..syms.len()).filter(|&j| nested(&syms[j])).collect();
    if implicit(text, syms, s)
        && let Some(c) = s.container.map(bare_type)
    {
        // Rust's `impl` blocks are beside the type.
        let named = |o: &Sym| o.name == c && (path.ends_with(".rs") || around(o));
        let top = syms.iter().position(|o| named(o) && o.container.is_none());
        out.extend(top.or_else(|| syms.iter().position(named)));
    }
    out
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
/// its removed or replaced line ranges.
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
    // Whether symbols may have gone where these lines are now: a definition, or no code at all.
    let mut replaced = false;
    for &(a, b) in ranges {
        for l in a..=b.min(text.len()) {
            if prose.get(l).copied().unwrap_or(false) {
                replaced = true;
                continue;
            }
            match owner_of(path, &syms, &text, l) {
                Owner::Sym(i) => {
                    replaced |= syms[i].line == l;
                    t.direct.insert(i);
                    // What a Python module answers for the names it doesn't define.
                    if syms[i].container.is_none() && matches!(syms[i].name, "__getattr__" | "__dir__") {
                        t.module_line.get_or_insert(l);
                    }
                }
                Owner::Nothing => replaced = true,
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
    if between || (replaced && old.is_some_and(|(_, rs)| !rs.is_empty())) {
        let olds = old.and_then(|(src, rs)| old_symbols(path, src, rs));
        if between && olds.as_ref().is_none_or(|o| o.1) {
            t.module_line.get_or_insert(deleted_at.first().copied().unwrap_or(1));
        }
        for (name, container) in olds.into_iter().flat_map(|o| o.0) {
            match syms.iter().position(|s| s.name == name && s.container == container.as_deref()) {
                // Its last lines went: it changed.
                Some(i) => {
                    t.direct.insert(i);
                }
                None => t.removed.push((name, container)),
            }
        }
    }
    // An import that changed changes the code that uses its names.
    if let Some((old, _)) = old {
        let r = Rebound::between(idx, path, old, &text);
        if let Some(l) = r.module_line {
            t.module_line.get_or_insert(l);
        }
        for (l, _) in r.names.iter().flat_map(|n| idx.occurrences(path, n)) {
            match owner_of(path, &syms, &text, l) {
                Owner::Sym(i) => {
                    t.direct.insert(i);
                }
                Owner::Module if !prose.get(l).copied().unwrap_or(false) => {
                    t.module_line.get_or_insert(l);
                }
                _ => {}
            }
        }
        (t.rebound, t.handed) = (r.names, r.handed);
    }
    // A special method stands for its class, and a nested function changes the one around it.
    let more: Vec<usize> = t.direct.iter().flat_map(|&i| stands_for(path, &text, &syms, i)).collect();
    t.direct.extend(more);

    // Closed over the file's own symbols that use them: a function calling a changed helper
    // behaves differently too. Each use belongs to the innermost symbol around it.
    t.hit = t.direct.clone();
    let csharp = path.ends_with(".cs");
    let mut seed: Vec<usize> = t.hit.iter().copied().collect();
    for _ in 0..8 {
        let mut grew = Vec::new();
        for &i in &seed {
            let s = syms[i];
            for (l, col) in idx.occurrences(path, s.name) {
                if s.container.is_some() && !implicit(&text, &syms, &s) && !method_use(&text, l, col, csharp) {
                    continue;
                }
                match owner_of(path, &syms, &text, l) {
                    // Its own definition of a name isn't a use of it.
                    Owner::Sym(j) if syms[j].line == l && syms[j].name == s.name => {}
                    Owner::Sym(j) => {
                        for j in std::iter::once(j).chain(stands_for(path, &text, &syms, j)) {
                            if t.hit.insert(j) {
                                grew.push(j);
                            }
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

/// The old version's symbols the removed lines were in, and whether some were module-level code
/// (None: the old version doesn't parse).
fn old_symbols(path: &str, old: &str, ranges: &[(usize, usize)]) -> Option<(BTreeSet<Gone>, bool)> {
    let lang = crate::index::Lang::from_path(std::path::Path::new(path))?;
    let syms = crate::index::parse_source(lang, path, old)?.syms;
    let text: Vec<&str> = old.lines().collect();
    let prose = prose_lines(path, &text);
    let mut names = BTreeSet::new();
    let mut module = false;
    for &(a, b) in ranges {
        for l in a..=b.min(text.len()) {
            if prose.get(l).copied().unwrap_or(false) {
                continue;
            }
            match owner_of(path, &syms, &text, l) {
                Owner::Sym(i) => {
                    names.insert((syms[i].name.clone(), syms[i].container.clone()));
                }
                Owner::Nothing => {}
                Owner::Module => module = true,
            }
        }
    }
    Some((names, module))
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
        // The end of a string that is a value doesn't start a docstring.
        let py = "NOTE = \"\"\"\\\nHello.\n\"\"\"\nMARKS = ['\"\"\"', \"'''\"]  # \"\"\"\n\ndef f():\n    \"\"\"Doc.\"\"\"\n    return 1\n";
        let text: Vec<&str> = py.lines().collect();
        let p = prose_lines("a.py", &text);
        assert_eq!((1..=text.len()).filter(|&l| p[l]).collect::<Vec<_>>(), vec![5, 7]);
        let ts = "/**\n * Doc.\n */\nexport function f() {\n  // note\n  return 1; // trailing\n}\n";
        let text: Vec<&str> = ts.lines().collect();
        let p = prose_lines("a.ts", &text);
        let prose: Vec<usize> = (1..=text.len()).filter(|&l| p[l]).collect();
        assert_eq!(prose, vec![1, 2, 3, 5]);
    }
}
