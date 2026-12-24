//! Whose a name is: whether another file's use of a changed symbol's name is that symbol (a
//! method's users name its class or module; a file that defines the name uses its own), which
//! methods are a framework's hooks, and which files load a changed document by its file name.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use crate::index::{CodeIndex, Placed, Sym};

/// Whether `user` defines `name` itself at its top level: its uses of the name are of its own
/// definition, not another file's.
pub(super) fn defines_own(idx: &CodeIndex, user: &str, name: &str) -> bool {
    idx.symbols_in(user).iter().any(|s| s.container.is_none() && s.name == name)
}

/// Most classes followed down from one: past it, a base everything extends says nothing about who
/// uses the method.
const MAX_HEIRS: usize = 500;

/// Names related to a class, looked up once per analysis: the classes that extend it, through
/// others too, and the functions that return one.
#[derive(Default)]
pub(super) struct Kin {
    heirs: RefCell<HashMap<String, Rc<BTreeSet<String>>>>,
    makers: RefCell<HashMap<String, Rc<BTreeSet<String>>>>,
}

impl Kin {
    /// A method is called on an object: another file that uses it names its class or its module
    /// (an import), a class that inherits the method, or a function that returns the object
    /// (`Test.createTestingModule(…).compile()`). Without any, the same name is another
    /// object's (`row.status` isn't `Query.status`). `top`: `path` defines the name at its top
    /// level, so it isn't a method.
    pub(super) fn knows_owner(
        &self,
        idx: &CodeIndex,
        path: &str,
        user: &str,
        classes: &BTreeSet<&str>,
        top: bool,
    ) -> bool {
        if top || classes.is_empty() {
            return true;
        }
        let stem = path.rsplit('/').next().and_then(|f| f.split('.').next()).unwrap_or("");
        let stem =
            if matches!(stem, "__init__" | "index" | "mod") { path.rsplit('/').nth(1).unwrap_or("") } else { stem };
        let names = |c: &str| !idx.occurrence_lines(user, c).is_empty();
        classes.iter().any(|c| names(c))
            || (stem.len() >= 3 && names(stem))
            || classes.iter().any(|c| self.heirs(idx, c, idx.family_of(path)).iter().any(|h| names(h)))
            || self.gets_one(idx, path, user, classes)
    }

    /// Whether `user` names a function that returns one of `classes`, which `path` defines.
    pub(super) fn gets_one(&self, idx: &CodeIndex, path: &str, user: &str, classes: &BTreeSet<&str>) -> bool {
        let names = |m: &String| !idx.occurrence_lines(user, m).is_empty();
        classes.iter().any(|c| self.makers(idx, c, idx.family_of(path)).iter().any(names))
    }

    /// The functions that return a `class`: their signature or a `return` says so. Not those with
    /// a name so common that it says nothing (`create`).
    fn makers(&self, idx: &CodeIndex, class: &str, family: Option<u8>) -> Rc<BTreeSet<String>> {
        if let Some(m) = self.makers.borrow().get(class) {
            return m.clone();
        }
        let mut found = BTreeSet::new();
        for (file, _) in idx.files_using(class) {
            if idx.family_of(file) != family {
                continue;
            }
            let syms = idx.symbols_in(file);
            let text = idx.file_content(file).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            for (l, col) in idx.occurrences(file, class) {
                let line = lines.get(l - 1).copied().unwrap_or("");
                let (Some(before), Some(after)) = (line.get(..col - 1), line.get(col - 1 + class.len()..)) else {
                    continue;
                };
                if !returns(before, after) {
                    continue;
                }
                let holds = syms.iter().filter(|s| matches!(s.kind, "function" | "method") && s.holds(l));
                if let Some(s) = holds.min_by_key(|s| s.lines().1 - s.lines().0)
                    && super::users::followable(s.name)
                    && s.name != "constructor"
                    && idx.definitions_named(s.name) <= super::AMBIGUOUS_DEFS
                {
                    found.insert(s.name.to_string());
                }
            }
        }
        let found = Rc::new(found);
        self.makers.borrow_mut().insert(class.to_string(), found.clone());
        found
    }

    pub(super) fn heirs(&self, idx: &CodeIndex, class: &str, family: Option<u8>) -> Rc<BTreeSet<String>> {
        if let Some(h) = self.heirs.borrow().get(class) {
            return h.clone();
        }
        let mut found = BTreeSet::new();
        let mut next = vec![class.to_string()];
        while let Some(base) = next.pop() {
            for (file, _) in idx.files_using(&base) {
                if idx.family_of(file) != family {
                    continue;
                }
                for s in idx.symbols_in(file) {
                    if found.len() < MAX_HEIRS
                        && s.name != class
                        && extends(&s, &base)
                        && found.insert(s.name.to_string())
                    {
                        next.push(s.name.to_string());
                    }
                }
            }
        }
        let found = Rc::new(found);
        self.heirs.borrow_mut().insert(class.to_string(), found.clone());
        found
    }
}

/// Whether a class with `before` and `after` it on its line is what a function returns:
/// `): Order {`, `-> Order:`, `return new Order(`, `return Order(`.
fn returns(before: &str, after: &str) -> bool {
    let says = |at: &str| before.rsplit_once(at).is_some_and(|(_, t)| !t.contains(['(', '{', '=', ';']));
    let made = match before.trim() {
        "return new" => true,
        "return" => after.starts_with(['(', '{']) || after.starts_with("::new("),
        _ => false,
    };
    made || says("):") || says("->")
}

/// Whether the declaration of `s` names `base` after its own name: `class Square(Shape)`,
/// `class Square extends Shape`, `class Square : Shape`.
fn extends(s: &Sym, base: &str) -> bool {
    matches!(s.kind, "class" | "struct" | "interface" | "trait" | "record")
        && s.sig.and_then(|sig| sig.split_once(s.name)).is_some_and(|(_, rest)| {
            rest.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$').any(|w| w == base)
        })
}

/// The first line of the import or re-export statement line `l` is in.
fn import_head<'a>(text: &[&'a str], l: usize) -> Option<&'a str> {
    for i in (l.saturating_sub(80)..l).rev() {
        let t = text.get(i)?.trim();
        let used = t.strip_prefix("pub").map_or(t, |r| r.strip_prefix("(crate)").unwrap_or(r).trim_start());
        if ["import ", "import{", "from ", "use ", "export {", "export{", "export type {"]
            .iter()
            .any(|k| used.starts_with(k))
        {
            return Some(t);
        }
        if i + 1 < l && t.ends_with([';', ')', '}', ':']) {
            return None;
        }
    }
    None
}

/// What `path` calls `name` where it imports it under another name: `import name as other`,
/// `{ name as other }`, `use a::name as other`; and whether others get it from here by that name
/// (a barrel, `__init__.py`, `pub use`).
pub(super) fn aliases(idx: &CodeIndex, path: &str, name: &str) -> Vec<(String, bool)> {
    let lines = idx.occurrence_lines(path, name);
    if lines.is_empty() {
        return Vec::new();
    }
    let content = idx.file_content(path).unwrap_or_default();
    let text: Vec<&str> = content.lines().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut out: Vec<(String, bool)> = Vec::new();
    for l in lines {
        let Some(line) = text.get(l.wrapping_sub(1)) else { continue };
        let Some(head) = import_head(&text, l) else { continue };
        for (at, _) in line.match_indices(name) {
            if line[..at].ends_with(word) {
                continue;
            }
            let Some(rest) = line[at + name.len()..].trim_start().strip_prefix("as ") else { continue };
            let other: String = rest.trim_start().chars().take_while(|&c| word(c)).collect();
            if other.is_empty() || other == name || out.iter().any(|(o, _)| *o == other) {
                continue;
            }
            let shared = path.ends_with("__init__.py") || head.starts_with("export") || head.starts_with("pub");
            out.push((other, shared));
        }
    }
    out
}

/// Method `i` of `path` overrides a base class's (`override`, `@Override`, or in Python a
/// well-known hook: `setUp`, `do_GET`, `dispatch`), and nothing calls it by name: no other file
/// names it, and in its own file only its definition does. A new helper nobody calls yet isn't one.
pub(super) fn is_hook(idx: &CodeIndex, path: &str, all: &[Sym], i: usize) -> bool {
    let name = all[i].name;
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
/// in a comment or string of prose, other than those `skip` says: each file once per name it
/// loads (its position in `files`), with the names around the mentions (`=name` for a symbol,
/// the name it's imported under, `*` for module-level code). `means` tells from a file, its text
/// and a position whether the name there is the file meant.
pub(super) fn loaders(
    idx: &CodeIndex,
    files: &[&str],
    skip: impl Fn(&str) -> bool,
    means: impl Fn(&str, &str, usize, usize) -> bool,
) -> Vec<(String, usize, BTreeSet<String>)> {
    let Ok(ac) = aho_corasick::AhoCorasick::new(files) else { return Vec::new() };
    let mut found = Vec::new();
    for f in idx.files.iter().filter(|f| !skip(&f.path)) {
        let content = f.text();
        let bytes = content.as_bytes();
        let prose = std::cell::OnceCell::new();
        let mut lines: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for m in ac.find_overlapping_iter(bytes) {
            if m.start() > 0 && (bytes[m.start() - 1].is_ascii_alphanumeric() || bytes[m.start() - 1] == b'_') {
                continue;
            }
            let ranges = prose.get_or_init(|| crate::contracts::prose_ranges(&content, f.path.ends_with(".py")));
            if ranges.iter().any(|&(a, z)| m.start() >= a && m.start() < z) {
                continue;
            }
            let i = m.pattern().as_usize();
            if means(&f.path, &content, m.start(), i) {
                let line = bytes[..m.start()].iter().filter(|&&b| b == b'\n').count() + 1;
                lines.entry(i).or_default().push(line);
            }
        }
        if lines.is_empty() {
            continue;
        }
        let syms = idx.symbols_in(&f.path);
        let text: Vec<&str> = content.lines().collect();
        for (i, at) in lines {
            let names = at.iter().flat_map(|&l| super::files::owner_names(&f.path, &syms, &text, l)).collect();
            found.push((f.path.clone(), i, names));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_says_what_is_returned() {
        for (before, after) in [
            ("  ): ", " {"),
            ("  build(): Promise<", "> {"),
            ("def build() -> ", ":"),
            ("fn build() -> Result<", "> {"),
            ("    return new ", "(this.x);"),
            ("    return ", "(x)"),
        ] {
            assert!(returns(before, after), "{before}|{after}");
        }
        for (before, after) in [
            ("  build(x: ", ") {"),
            ("  run(): void { const x = new ", "()"),
            ("    return ", ".all()"),
            ("import { ", " } from './x'"),
        ] {
            assert!(!returns(before, after), "{before}|{after}");
        }
    }
}
