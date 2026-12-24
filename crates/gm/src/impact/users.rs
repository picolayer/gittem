//! Who uses a changed name: other files that have the name, and those that got it by an import
//! under another one. A name that is everywhere (`run`, `get`, `new`) isn't followed by itself:
//! a method's users name its class too, and a function's import it from its module.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

use super::AMBIGUOUS_DEFS;
use super::hunks::{Gone, bare_type, has_base};
use super::names::{self, Kin};
use super::statements::{Bind, Statement, default_export, is_js, is_module, statements};
use crate::index::{CodeIndex, STOP_NAMES, Sym};
use crate::paths::dir_of;

/// Whether a name says enough to be followed alone.
pub(super) fn followable(name: &str) -> bool {
    name.len() >= 3 && !STOP_NAMES.contains(&name)
}

/// A file that uses a changed name, and what it calls it.
pub(super) type User = (String, String);

/// A file that imports a name, what it calls it, and whether others can get it from there.
type Import = (String, String, bool);

/// Most barrels between a definition and the file that uses it.
const MAX_BARRELS: usize = 6;

pub(super) struct Follow<'a> {
    idx: &'a CodeIndex,
    root: &'a Path,
    kin: Kin,
    read: RefCell<HashMap<String, Rc<Vec<Statement>>>>,
    /// The npm package of a folder: its name and folder.
    packages: RefCell<HashMap<String, Option<(String, String)>>>,
    /// The files that import each file.
    importers: OnceCell<Vec<Vec<usize>>>,
    /// What `one_import` said.
    imported: RefCell<HashMap<User, Rc<Vec<Import>>>>,
    /// Files that import or hand on every name of a module.
    stars: OnceCell<Vec<&'a str>>,
}

impl<'a> Follow<'a> {
    pub(super) fn new(idx: &'a CodeIndex, root: &'a Path) -> Follow<'a> {
        Follow {
            idx,
            root,
            kin: Kin::default(),
            read: RefCell::default(),
            packages: RefCell::default(),
            importers: OnceCell::new(),
            imported: RefCell::default(),
            stars: OnceCell::new(),
        }
    }

    fn statements(&self, path: &str) -> Rc<Vec<Statement>> {
        if let Some(s) = self.read.borrow().get(path) {
            return s.clone();
        }
        let text = self.idx.file_content(path).unwrap_or_default();
        let found = Rc::new(statements(path, &text.lines().collect::<Vec<_>>()));
        self.read.borrow_mut().insert(path.to_string(), found.clone());
        found
    }

    fn package(&self, path: &str) -> Option<(String, String)> {
        let dir = dir_of(path).to_string();
        if let Some(p) = self.packages.borrow().get(&dir) {
            return p.clone();
        }
        let mut d = dir.as_str();
        let found = loop {
            if let Ok(t) = std::fs::read_to_string(self.root.join(d).join("package.json")) {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
                break v["name"].as_str().map(|n| (n.to_string(), d.to_string()));
            }
            if d.is_empty() {
                break None;
            }
            d = dir_of(d);
        };
        self.packages.borrow_mut().insert(dir, found.clone());
        found
    }

    /// Whether `module`, as `from` writes it, is the file `path`.
    pub(super) fn is(&self, from: &str, module: &str, path: &str) -> bool {
        let package = if is_js(path) { self.package(path) } else { None };
        is_module(from, module, path, package.as_ref().map(|(n, d)| (n.as_str(), d.as_str())))
    }

    fn importers(&self) -> &[Vec<usize>] {
        self.importers.get_or_init(|| {
            let mut out = vec![Vec::new(); self.idx.files.len()];
            for (by, of) in self.idx.imports().iter().enumerate() {
                for &i in of.iter().flatten() {
                    out[i].push(by);
                }
            }
            out
        })
    }

    /// The files that load any of `paths` when they are imported: directly or through others.
    /// Only for Python and JavaScript, where importing a file runs it.
    pub(super) fn loading<'p>(&self, paths: impl Iterator<Item = &'p str>) -> BTreeSet<&'a str> {
        let at: HashMap<&str, usize> = self.idx.files.iter().enumerate().map(|(i, f)| (f.path.as_str(), i)).collect();
        let mut queue: Vec<usize> =
            paths.filter(|p| p.ends_with(".py") || is_js(p)).filter_map(|p| at.get(p).copied()).collect();
        let mut seen = BTreeSet::new();
        while let Some(i) = queue.pop() {
            for &by in &self.importers()[i] {
                if seen.insert(by) {
                    queue.push(by);
                }
            }
        }
        seen.into_iter().map(|i| self.idx.files[i].path.as_str()).collect()
    }

    fn stars(&self) -> &[&'a str] {
        self.stars.get_or_init(|| {
            let any = |f: &&crate::index::FileEntry| {
                let mark = match f.path.rsplit('.').next().unwrap_or("") {
                    "py" => "import *",
                    _ if is_js(&f.path) => "export *",
                    _ => return false,
                };
                f.text().contains(mark)
            };
            self.idx.files.iter().filter(any).map(|f| f.path.as_str()).collect()
        })
    }

    /// The files that use `name`, which `path` defines (or handed on, or had until this change:
    /// `gone`).
    pub(super) fn of(&self, path: &str, name: &str, deps: &BTreeSet<&str>, gone: &[Gone]) -> BTreeSet<User> {
        let syms = self.idx.symbols_in(path);
        let (mut out, classes) = self.by_name(path, name, deps, gone, &syms);
        // A method nobody calls by its name, here or elsewhere: a base class or a framework does, or
        // code that doesn't say whose it is. Who has its class has it.
        // (A method of a class without a base that no file names is dead code.) What it calls by its
        // own name is another's: `super().close()`, `inner.close()`.
        let called = |&(l, _): &(usize, usize)| !syms.iter().any(|s| s.name == name && s.line <= l && l <= s.end_line);
        if out.is_empty() && !classes.is_empty() && !self.idx.occurrences(path, name).iter().any(called) {
            let family = self.idx.family_of(path);
            let named = self.idx.files_using(name).iter().any(|(f, _)| *f != path && self.idx.family_of(f) == family);
            let based = |c: &str| syms.iter().any(|s| s.name == c && has_base(s));
            for c in classes.iter().filter(|c| **c != name && (named || based(c))) {
                out.extend(self.by_name(path, c, deps, &[], &syms).0);
            }
        }
        out
    }

    /// The files that use `name` by its name, and the classes it is a method of.
    fn by_name<'s>(
        &self,
        path: &str,
        name: &str,
        deps: &BTreeSet<&str>,
        gone: &'s [Gone],
        syms: &[Sym<'s>],
    ) -> (BTreeSet<User>, BTreeSet<&'s str>) {
        let idx = self.idx;
        let mut out: BTreeSet<User> = BTreeSet::new();
        // The classes it is a method of; none for a function.
        let mut classes: BTreeSet<&'s str> = BTreeSet::new();
        let mut top = false;
        let gone = gone.iter().filter(|g| g.0 == name).map(|g| g.1.as_deref());
        for c in syms.iter().filter(|s| s.name == name).map(|s| s.container).chain(gone) {
            match c {
                Some(c) => {
                    classes.insert(bare_type(c));
                }
                None => top = true,
            }
        }
        if !followable(name) {
            if top || classes.is_empty() {
                out.extend(self.importing(path, name));
            }
            let family = idx.family_of(path);
            for (user, _) in idx.files_using(name) {
                if user != path
                    && idx.family_of(user) == family
                    && classes.iter().any(|c| self.calls_on(path, user, name, c, syms, deps))
                {
                    out.insert((user.to_string(), name.to_string()));
                }
            }
            return (out, classes);
        }
        let common = idx.definitions_named(name) > AMBIGUOUS_DEFS;
        // Same name in another language is a coincidence; contracts link languages.
        let family = idx.family_of(path).or_else(|| crate::index::Lang::from_path(Path::new(path)).map(|l| l.family()));
        for (user, _) in idx.files_using(name) {
            if user != path
                && (!common || deps.contains(user) || self.kin.gets_one(idx, path, user, &classes))
                && (family.is_none() || idx.family_of(user) == family)
                && !names::defines_own(idx, user, name)
                && self.kin.knows_owner(idx, path, user, &classes, top)
            {
                out.insert((user.to_string(), name.to_string()));
            }
        }
        // Defined all over: an import still says whose it is.
        if common && (top || classes.is_empty()) {
            out.extend(self.importing(path, name));
        }
        if top && self.default_export(path).contains(name) {
            out.extend(self.importing(path, "default"));
        }
        (out, classes)
    }

    pub(super) fn default_export(&self, path: &str) -> BTreeSet<String> {
        if !is_js(path) {
            return BTreeSet::new();
        }
        let text = self.idx.file_content(path).unwrap_or_default();
        default_export(path, &text.lines().collect::<Vec<_>>())
    }

    /// Whether `user` calls the method `name` on `class`, or on a class that inherits it: it names
    /// the class, and has the name after a dot (in Rust, a function without `self` after the class).
    fn calls_on(&self, path: &str, user: &str, name: &str, class: &str, syms: &[Sym], deps: &BTreeSet<&str>) -> bool {
        let idx = self.idx;
        let named = |c: &str| {
            !idx.occurrence_lines(user, c).is_empty()
                && (idx.definitions_named(c) <= AMBIGUOUS_DEFS || deps.contains(user))
        };
        let family = idx.family_of(path);
        if !named(class) && !self.kin.heirs(idx, class, family).iter().any(|h| named(h)) {
            return false;
        }
        let of_type = path.ends_with(".rs")
            && syms
                .iter()
                .filter(|s| s.name == name && s.container.map(bare_type) == Some(class))
                .all(|s| s.sig.is_some_and(|g| !g.contains("self")));
        let text = idx.file_content(user).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        idx.occurrences(user, name).into_iter().any(|(l, col)| {
            let before = lines.get(l - 1).and_then(|t| t.get(..col - 1)).unwrap_or("").trim_end();
            if of_type {
                before.ends_with("::") && before.contains(class)
            } else {
                // Alone on its line it follows the receiver above; C# calls its own methods bare.
                before.is_empty() || before.ends_with(['.', ':', '>']) || path.ends_with(".cs")
            }
        })
    }

    /// The files that import `name` from `path`, through barrels too, each with what it calls it.
    /// `default` is its default export and `*` everything it has.
    pub(super) fn importing(&self, path: &str, name: &str) -> BTreeSet<User> {
        let mut out = BTreeSet::new();
        let mut seen: BTreeSet<User> = BTreeSet::new();
        let mut next = vec![(path.to_string(), name.to_string(), 0)];
        while let Some((from, name, barrels)) = next.pop() {
            if barrels > MAX_BARRELS || !seen.insert((from.clone(), name.clone())) {
                continue;
            }
            let known = self.imported.borrow().get(&(from.clone(), name.clone())).cloned();
            let found = known.unwrap_or_else(|| {
                let found = Rc::new(self.one_import(&from, &name, barrels > 0));
                self.imported.borrow_mut().insert((from.clone(), name.clone()), found.clone());
                found
            });
            for (user, local, hands_on) in found.iter() {
                if *hands_on {
                    next.push((user.clone(), local.clone(), barrels + 1));
                }
                // A barrel that hands on everything doesn't use the name itself.
                if user != path && !self.idx.occurrences(user, local).is_empty() {
                    out.insert((user.clone(), local.clone()));
                }
            }
        }
        out
    }

    /// The files that get anything from a Python module, by its names, also from the package that
    /// imports them: its variables aren't symbols.
    pub(super) fn importing_any(&self, path: &str) -> BTreeSet<User> {
        if !path.ends_with(".py") {
            return BTreeSet::new();
        }
        self.importing(path, "*").into_iter().filter(|(_, local)| local != "*").collect()
    }

    /// The files whose own import statements take `name` from `path`: what each calls it, and
    /// whether others can get it from there. `again`: `path` itself only imports it.
    fn one_import(&self, path: &str, name: &str, again: bool) -> Vec<Import> {
        let idx = self.idx;
        let whole = matches!(name, "default" | "*");
        let importers = || idx.file_index(path).map_or(&[][..], |i| &self.importers()[i]);
        let mut files: BTreeSet<&str> = if whole {
            importers().iter().map(|&i| idx.files[i].path.as_str()).collect()
        } else if again && path.ends_with(".py") {
            // Every import can be imported on, and few are: from the files known to import this one.
            let has = |f: &&str| !idx.occurrences(f, name).is_empty();
            importers().iter().map(|&i| idx.files[i].path.as_str()).filter(has).collect()
        } else {
            let family = idx.family_of(path);
            idx.files_using(name).into_iter().map(|x| x.0).filter(|f| idx.family_of(f) == family).collect()
        };
        files.extend(self.stars().iter().filter(|f| idx.family_of(f) == idx.family_of(path)));
        files.remove(path);
        let mut out = Vec::new();
        for user in files {
            if path.ends_with(".rs") {
                out.extend(self.rust_import(path, user, name));
                continue;
            }
            let python = user.ends_with(".py");
            let all = self.statements(user);
            let stem = crate::imports::module_of(path);
            let stem = stem.rsplit('/').next().unwrap_or("");
            let imports = all.iter().filter(|s| !s.types && !s.module.is_empty());
            for s in imports {
                // Which module it is takes longest to say: only for a name that may be this one.
                let last = s.module.rsplit('.').next().unwrap_or("");
                if python && last != stem && !last.is_empty() && !s.binds.iter().any(|b| b.name == stem) {
                    continue;
                }
                let may = |b: &Bind| name == "*" || b.name == name || b.name == "*" || (python && b.name == stem);
                if !s.binds.iter().any(may) {
                    continue;
                }
                let this = self.is(user, &s.module, path);
                for b in s.binds.iter().filter(|b| may(b)) {
                    // `from shop import settings`: the module itself is what's imported.
                    let dot = if s.module.ends_with('.') { "" } else { "." };
                    let module =
                        python && b.name != "*" && self.is(user, &format!("{}{dot}{}", s.module, b.name), path);
                    if !this && !module {
                        continue;
                    }
                    if name == "*" || (this && b.name == name) {
                        out.push((user.to_string(), b.local.clone(), s.export || python));
                    } else if name == "default" {
                        // `export *` leaves the default out.
                    } else if b.local == "*" {
                        out.push((user.to_string(), name.to_string(), s.export || python));
                    } else if (module || b.name == "*") && self.attribute(user, &b.local, path, name) {
                        out.push((user.to_string(), name.to_string(), false));
                    }
                }
            }
            // `export { a as b }` of what this file imported or defines, under another name.
            let own = all.iter().filter(|s| s.export && s.module.is_empty());
            let again: Vec<String> = own
                .flat_map(|s| &s.binds)
                .filter(|b| out.iter().any(|(u, l, _)| u == user && *l == b.name))
                .map(|b| b.local.clone())
                .collect();
            out.extend(again.into_iter().map(|l| (user.to_string(), l, true)));
        }
        out
    }

    /// Whether `user` has `local.name` (or `module.name`, after `import shop.settings`).
    fn attribute(&self, user: &str, local: &str, path: &str, name: &str) -> bool {
        let text = self.idx.file_content(user).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        let stem = crate::imports::module_of(path);
        let stem = stem.rsplit('/').next().unwrap_or("");
        self.idx.occurrences(user, name).into_iter().any(|(l, col)| {
            let before = lines.get(l - 1).and_then(|t| t.get(..col - 1)).unwrap_or("");
            let Some(owner) = before.strip_suffix("?.").or_else(|| before.strip_suffix('.')) else { return false };
            let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
            let owner = &owner[owner.trim_end_matches(word).len()..];
            owner == local || owner == stem
        })
    }

    /// Rust reaches a module's function by a path, in a `use` or where it calls it.
    fn rust_import(&self, path: &str, user: &str, name: &str) -> Option<(String, String, bool)> {
        let idx = self.idx;
        let (at, by) = (idx.file_index(path)?, idx.file_index(user)?);
        if !idx.imports().get(by)?.as_ref()?.contains(&at) {
            return None;
        }
        let stem = path.trim_end_matches("/mod.rs").trim_end_matches(".rs").rsplit('/').next()?;
        let root = matches!(stem, "lib" | "main");
        let segment = |s: &str| root || s == stem || matches!(s, "crate" | "super" | "self");
        for s in self.statements(user).iter() {
            let last = s.module.rsplit("::").next().unwrap_or("");
            if let Some(b) = s.binds.iter().find(|b| (b.name == name || b.name == "*") && segment(last)) {
                let local = if b.name == "*" { name.to_string() } else { b.local.clone() };
                return Some((user.to_string(), local, s.export));
            }
        }
        let text = idx.file_content(user)?;
        let lines: Vec<&str> = text.lines().collect();
        let called = idx.occurrences(user, name).into_iter().any(|(l, col)| {
            let before = lines.get(l - 1).and_then(|t| t.get(..col - 1)).unwrap_or("");
            let owner = before.strip_suffix("::").unwrap_or("");
            let last = owner.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("");
            !last.is_empty() && segment(last)
        });
        called.then(|| (user.to_string(), name.to_string(), false))
    }

    /// Whether another file has this name at all, so that not finding its users means that they
    /// couldn't be told from other uses of the name.
    pub(super) fn others_have(&self, path: &str, name: &str) -> bool {
        let family = self.idx.family_of(path);
        self.idx.files_using(name).into_iter().any(|(f, _)| f != path && self.idx.family_of(f) == family)
    }
}
