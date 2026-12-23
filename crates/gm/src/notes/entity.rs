//! Notes on the things a system is made of, which no one file is: a table, a route, a GraphQL
//! field, a deployable unit, a package, an environment variable. A note on one reaches whoever
//! works on the code that defines it or uses it.
//!
//! Routes and GraphQL fields come from [`crate::contracts`], units from [`crate::topology`].
//! Tables, packages and variables are looked up by name in the indexed code, the SQL files and the
//! manifests. All of it is read from an index at once, away from the hooks, which only look up a
//! file in what was found.

use std::collections::BTreeSet;
use std::path::Path;

use regex::Regex;

use super::pattern::{Place, Places, read};
use crate::index::{CodeIndex, Lang};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Table,
    Route,
    Graphql,
    Unit,
    Dep,
    Env,
}

const KINDS: &[(&str, Kind, &str)] = &[
    ("table", Kind::Table, "table"),
    ("route", Kind::Route, "route"),
    ("graphql", Kind::Graphql, "GraphQL field"),
    ("unit", Kind::Unit, "unit"),
    ("dep", Kind::Dep, "package"),
    ("env", Kind::Env, "variable"),
];

/// `table:orders`, `route:POST /api/loans`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    pub kind: Kind,
    pub name: String,
}

/// One place that defines the entity or uses it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct At {
    pub path: String,
    /// 0 when only the file is known.
    pub line: usize,
    pub defines: bool,
    /// The function or class it's in.
    pub symbol: Option<String>,
    /// The model class it goes through.
    pub through: Option<String>,
}

/// An entity as the code has it.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub at: Vec<At>,
    /// For a unit, the folder it owns.
    pub root: Option<String>,
    /// For a table, the text that defines it.
    pub definition: Option<String>,
}

impl Entity {
    pub fn parse(s: &str) -> Option<Entity> {
        let (k, name) = s.trim().split_once(':')?;
        let name = name.trim();
        let kind = KINDS.iter().find(|(w, ..)| *w == k)?.1;
        (!name.is_empty()).then(|| Entity { kind, name: name.into() })
    }

    pub fn render(&self) -> String {
        format!("{}:{}", self.words().0, self.name)
    }

    fn words(&self) -> (&'static str, &'static str) {
        KINDS.iter().find(|(_, k, _)| *k == self.kind).map(|(w, _, what)| (*w, *what)).unwrap_or_default()
    }

    /// "table `orders`".
    pub fn title(&self) -> String {
        format!("{} `{}`", self.words().1, self.name)
    }

    pub fn find(&self, root: &Path, idx: &CodeIndex) -> Found {
        let mut f = match self.kind {
            Kind::Table => table(&self.name, root, idx),
            Kind::Route => route(&self.name, idx),
            Kind::Graphql => contract(&format!("graphql:{}", self.name), idx),
            Kind::Unit => unit(&self.name, idx),
            Kind::Dep => package(&self.name, root, idx),
            Kind::Env => variable(&self.name, idx),
        };
        f.at.sort();
        f.at.dedup_by(|a, b| a.path == b.path && a.line == b.line);
        f
    }

    /// Names of this kind that look like it, for someone who wrote one that isn't there.
    pub fn like(&self, root: &Path, idx: &CodeIndex) -> Vec<String> {
        let all: BTreeSet<String> = match self.kind {
            Kind::Unit => idx.topology().units.iter().map(|u| u.name.clone()).collect(),
            Kind::Route => keys(idx, "http:"),
            Kind::Graphql => keys(idx, "graphql:"),
            Kind::Table => {
                let r = Regex::new(CREATED).unwrap();
                let mut names = BTreeSet::new();
                each_text(root, idx, &["sql"], |_, text| {
                    names.extend(
                        r.captures_iter(text).filter_map(|c| (1..=2).find_map(|i| c.get(i)).map(|m| m.as_str().into())),
                    );
                });
                names
            }
            Kind::Dep | Kind::Env => return vec![],
        };
        let key = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
        let me = key(&self.name);
        let near = |n: &&String| {
            let n = key(n);
            !n.is_empty() && !me.is_empty() && (n.contains(&me) || me.contains(&n))
        };
        all.iter().filter(near).take(5).cloned().collect()
    }
}

impl Found {
    pub fn is_empty(&self) -> bool {
        self.at.is_empty() && self.root.is_none()
    }

    /// Every place, for a person choosing an anchor.
    pub fn places(&self, idx: &CodeIndex) -> Places {
        let mut at: Vec<Place> = self.at.iter().map(|a| Place { path: a.path.clone(), line: a.line }).collect();
        if let Some(r) = self.root.as_ref().filter(|r| !r.is_empty()) {
            let own = idx.files.iter().filter(|f| in_folder(&f.path, r) && !at.iter().any(|p| p.path == f.path));
            let own: Vec<Place> = own.map(|f| Place { path: f.path.clone(), line: 0 }).collect();
            at.extend(own);
        }
        Places::new(at)
    }

    /// Why the file has to do with the entity, when it does. `touched` are the functions being
    /// edited; none for a read.
    pub fn why(&self, e: &Entity, rel: &str, touched: &[String]) -> Option<String> {
        let touches = |a: &&At| {
            // The import of a model class says nothing about the function being edited.
            let Some(s) = &a.symbol else { return touched.is_empty() || a.through.is_none() };
            touched.is_empty()
                || touched.iter().any(|t| s == t || within(s, t) || within(t, s) || s.ends_with(&format!(".{t}")))
        };
        let here: Vec<&At> = self.at.iter().filter(|a| a.path == rel).filter(touches).collect();
        let line = |a: &At| if a.line > 0 { format!(" (line {})", a.line) } else { String::new() };
        if let Some(a) = here.iter().find(|a| a.defines) {
            return Some(format!("this file defines the {}{}", e.title(), line(a)));
        }
        // The use in a function says more than the import that brings it.
        if let Some(a) = here.iter().find(|a| a.symbol.is_some()).or(here.first()) {
            let through = a.through.as_ref().map(|t| format!(", through `{t}`")).unwrap_or_default();
            return Some(format!("this code uses the {}{through}{}", e.title(), line(a)));
        }
        let root = self.root.as_ref().filter(|r| !r.is_empty() && in_folder(rel, r))?;
        Some(format!("this file is in the {}, in `{root}/`", e.title()))
    }
}

/// `Loans.due` is in `Loans`.
fn within(inner: &str, outer: &str) -> bool {
    inner.strip_prefix(outer).is_some_and(|r| r.starts_with('.'))
}

fn in_folder(path: &str, dir: &str) -> bool {
    path.strip_prefix(dir).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// The innermost function or class at a line, as edits name it.
fn symbol_at(idx: &CodeIndex, path: &str, line: usize) -> Option<String> {
    let syms = idx.symbols_in(path).into_iter().filter(|s| s.line <= line && line <= s.end_line);
    syms.min_by_key(|s| s.end_line - s.line).map(|s| s.qualified())
}

fn at(idx: &CodeIndex, path: &str, line: usize, defines: bool) -> At {
    At { path: path.into(), line, defines, symbol: symbol_at(idx, path, line), through: None }
}

/// The indexed code, then the checkout's other files with one of these endings.
fn each_text(root: &Path, idx: &CodeIndex, endings: &[&str], mut f: impl FnMut(&str, &str)) {
    for x in &idx.files {
        f(&x.path, &x.text());
    }
    let globs: Vec<String> = endings.iter().map(|e| format!("*{e}")).collect();
    let mut args = vec!["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--"];
    args.extend(globs.iter().map(String::as_str));
    let listed = crate::git::read(root, &args).unwrap_or_default();
    for p in listed.split('\0').filter(|p| !p.is_empty() && Lang::from_path(Path::new(p)).is_none()) {
        if let Some(t) = read(root, p) {
            f(p, &t);
        }
    }
}

// ---- routes and GraphQL fields ----

fn keys(idx: &CodeIndex, prefix: &str) -> BTreeSet<String> {
    let of = |k: &String| k.strip_prefix(prefix).map(String::from);
    idx.contracts().providers.values().flatten().filter_map(|p| of(&p.key)).collect()
}

fn contract(key: &str, idx: &CodeIndex) -> Found {
    let c = idx.contracts();
    let mut out = Found::default();
    for p in c.providers.values().flatten().filter(|p| p.key == key) {
        let symbol = symbol_at(idx, &p.path, p.line).or_else(|| Some(p.symbol.clone()).filter(|s| !s.is_empty()));
        out.at.push(At { path: p.path.clone(), line: p.line, defines: true, symbol, through: None });
    }
    for user in c.consumers.get(key).into_iter().flat_map(|u| u.keys()) {
        out.at.push(At { path: user.clone(), line: 0, defines: false, symbol: None, through: None });
    }
    out
}

/// `POST /api/loans`, or a path alone for all its methods.
fn route(name: &str, idx: &CodeIndex) -> Found {
    let (method, path) = match name.split_once(char::is_whitespace) {
        Some((m, p)) => (Some(m.to_ascii_uppercase()), p.trim()),
        None => (None, name),
    };
    let path = crate::contracts::norm_path(path);
    let mut out = Found::default();
    for k in keys(idx, "http:") {
        let Some((m, p)) = k.split_once(' ') else { continue };
        if p == path && method.as_ref().is_none_or(|x| x == m) {
            out.at.extend(contract(&format!("http:{k}"), idx).at);
        }
    }
    out
}

// ---- units ----

fn unit(name: &str, idx: &CodeIndex) -> Found {
    let is = |u: &&crate::topology::Unit| u.id == name || u.name == name || u.aliases.iter().any(|a| a == name);
    let Some(u) = idx.topology().units.iter().find(is) else { return Found::default() };
    let entry = At { path: u.entry.clone(), line: 1, defines: true, symbol: None, through: None };
    Found { at: vec![entry], root: Some(u.root.clone()), definition: None }
}

// ---- tables ----

/// What names a table where it's made: SQL, and the calls of migration and schema libraries.
const CREATED: &str = r#"(?i)create\s+table\s+(?:if\s+not\s+exists\s+)?(?:["`\[]?\w+["`\]]?\.)?["`\[]?(\w+)["`\]]?\s*\(|(?:create_table\(?\s*[:"']|createTable\(\s*["']|(?:pg|mysql|sqlite)Table\(\s*["']|__tablename__\s*=\s*["']|\bdb_table\s*=\s*["']|table_name\s*=\s*["']|@Table\([^)]*name\s*=\s*"|\[Table\("|ToTable\("|@@map\(")(\w+)\b"#;

/// The statement or block a definition starts, with its columns.
fn statement(text: &str, from: usize) -> &str {
    const MAX: usize = 6000;
    let rest = &text[from..];
    // Rails: `create_table "orders" do |t|` to its `end`.
    if let Some(r) = rest.strip_prefix("create_table").filter(|r| !r.starts_with('(')) {
        let end =
            r.match_indices("end").find(|(i, _)| r[..*i].rsplit('\n').next().is_some_and(|l| l.trim().is_empty()));
        return end.map_or(rest.lines().next().unwrap_or(""), |(i, _)| &rest[.."create_table".len() + i + 3]);
    }
    let mut depth = 0usize;
    for (i, c) in rest.char_indices() {
        if i > MAX {
            return &rest[..i];
        }
        match c {
            '(' | '{' => depth += 1,
            ')' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return &rest[..i + 1];
                }
            }
            _ => {}
        }
    }
    rest
}

fn table(name: &str, root: &Path, idx: &CodeIndex) -> Found {
    let created = Regex::new(CREATED).unwrap();
    let n = regex::escape(name);
    let q = r#"(?:["`\[]?\w+["`\]]?\.)?["`\[]?"#;
    let altered = Regex::new(&format!(r"(?i)alter\s+table\s+(?:only\s+)?(?:if\s+exists\s+)?{q}{n}\b[^;]*")).unwrap();
    let used = Regex::new(&format!(r"(?i)\b(?:from|join|into|update|truncate|references)\s+{q}{n}\b")).unwrap();
    // `update orders` is also English: a query has more to it.
    let query =
        Regex::new(r"(?i)\bselect\b|\binsert\s+into\b|\bdelete\s+from\b|\bupdate\b[^;]{0,120}\bset\b|\breferences\b")
            .unwrap();
    let mut out = Found::default();
    let mut definition = String::new();
    let mut models: BTreeSet<(String, String)> = BTreeSet::new();
    each_text(root, idx, &["sql", "prisma"], |path, text| {
        if !text.contains(name) {
            return;
        }
        for c in created.captures_iter(text) {
            let Some(m) = (1..=2).find_map(|i| c.get(i)).filter(|m| m.as_str() == name) else { continue };
            let whole = c.get(0).unwrap();
            let line = line_of(text, m.start());
            let here = at(idx, path, line, true);
            // A model class, whose code is the definition and whose name the rest of the code uses.
            let class =
                idx.symbols_in(path).into_iter().filter(|s| s.kind == "class" && s.line <= line && line <= s.end_line);
            match class.min_by_key(|s| s.end_line - s.line).filter(|_| c.get(2).is_some()) {
                Some(s) => {
                    // Django names its table in a class inside the model.
                    let outer = s.container.filter(|_| s.name == "Meta").unwrap_or(s.name);
                    models.insert((path.into(), outer.into()));
                    let lines = text.lines().skip(s.line - 1).take(s.end_line + 1 - s.line);
                    definition.extend(lines.flat_map(|l| [l, "\n"]));
                }
                None => definition.push_str(statement(text, whole.start())),
            }
            out.at.push(here);
        }
        for m in altered.find_iter(text) {
            definition.push_str(m.as_str());
            out.at.push(at(idx, path, line_of(text, m.start()), true));
        }
        let sql = path.ends_with(".sql");
        for m in used.find_iter(text) {
            let around = |from: usize, to: usize| {
                let from = (from..=m.start()).find(|i| text.is_char_boundary(*i)).unwrap_or(m.start());
                let to = (m.end()..=to.min(text.len())).rev().find(|i| text.is_char_boundary(*i)).unwrap_or(m.end());
                &text[from..to]
            };
            // Python's `from orders import …`.
            let import = text[m.end()..].trim_start().starts_with("import");
            let line = text[..m.start()].rsplit('\n').next().unwrap_or("").trim_start();
            let comment = ["#", "//", "*", "/*", "--"].iter().any(|c| line.starts_with(c));
            if !import && !comment && (sql || query.is_match(around(m.start().saturating_sub(300), m.end() + 120))) {
                out.at.push(at(idx, path, line_of(text, m.start()), false));
            }
        }
    });
    models.extend(by_convention(name, idx));
    for (path, class) in models {
        let Some(i) = idx.symbol_at(&path, &class, None) else { continue };
        let s = idx.sym(i);
        out.at.push(At { path: path.clone(), line: s.line, defines: true, symbol: Some(s.qualified()), through: None });
        for r in idx.references(i, 300, false).0.into_iter().filter(|r| r.linked != Some(false)) {
            out.at.push(At {
                path: r.path,
                line: r.line,
                defines: false,
                symbol: r.in_symbol,
                through: Some(class.clone()),
            });
        }
    }
    out.definition = Some(definition).filter(|d| !d.is_empty());
    out
}

/// Models that don't name their table: Rails' `orders` is `Order` in `app/models/`, and Django's
/// `shop_order` is `Order` in the models of the app `shop`.
fn by_convention(name: &str, idx: &CodeIndex) -> Vec<(String, String)> {
    let one = match name {
        n if n.ends_with("ies") => format!("{}y", &n[..n.len() - 3]),
        n if ["ses", "xes", "ches", "shes"].iter().any(|e| n.ends_with(e)) => n[..n.len() - 2].into(),
        n => n.strip_suffix('s').unwrap_or(n).into(),
    };
    let rails: String = one.split('_').filter_map(|w| Some(w.get(..1)?.to_uppercase() + w.get(1..)?)).collect();
    let mut out = Vec::new();
    for f in &idx.files {
        let named = |class: &str| {
            idx.symbols_in(&f.path)
                .iter()
                .find(|s| s.kind == "class" && s.name.to_lowercase() == class)
                .map(|s| s.name.to_string())
        };
        let found = match f.lang {
            Lang::Ruby if f.path.contains("app/models/") && f.text().contains(&rails) => {
                named(&rails.to_lowercase()).filter(|n| *n == rails)
            }
            Lang::Python if f.path.contains("models") => {
                let app = f.path.split("/models").next().and_then(|p| p.rsplit('/').next()).unwrap_or("");
                name.strip_prefix(app).and_then(|r| r.strip_prefix('_')).filter(|_| !app.is_empty()).and_then(named)
            }
            _ => None,
        };
        out.extend(found.map(|n| (f.path.clone(), n)));
    }
    out
}

// ---- packages and variables ----

/// Packages imported under another name than they are installed by.
const MODULES: &[(&str, &str)] = &[
    ("beautifulsoup4", "bs4"),
    ("opencv-python", "cv2"),
    ("pillow", "PIL"),
    ("psycopg2-binary", "psycopg2"),
    ("python-dateutil", "dateutil"),
    ("python-dotenv", "dotenv"),
    ("python-jose", "jose"),
    ("pyjwt", "jwt"),
    ("pyyaml", "yaml"),
    ("scikit-learn", "sklearn"),
];

const MANIFESTS: &[&str] = &[
    "package.json",
    "pyproject.toml",
    "Cargo.toml",
    "go.mod",
    "Gemfile",
    "composer.json",
    ".csproj",
    "requirements.txt",
];

fn package(name: &str, root: &Path, idx: &CodeIndex) -> Found {
    let lower = name.to_lowercase();
    let known = MODULES.iter().find(|(d, _)| *d == lower).map(|(_, m)| m.to_string());
    let module = regex::escape(&known.unwrap_or_else(|| lower.replace('-', "_")));
    let n = regex::escape(name);
    let re = |p: String| Regex::new(&p).unwrap();
    let python = re(format!(r"(?m)^[ \t]*(?:from|import)[ \t]+{module}(?:[.,\s]|$)"));
    let script = re(format!(r#"(?:\bfrom|\brequire\(|\bimport\(?)\s*["']{n}(?:/[^"']*)?["']"#));
    let rust = re(format!(r"(?m)(?:^\s*(?:pub\s+)?use\s+(?:::)?{module}\b|\b{module}::)"));
    let go = re(format!(r#""{n}(?:/[^"]*)?""#));
    let ruby = re(format!(r#"\brequire\s+["']{n}(?:/[^"']*)?["']"#));
    let dotnet = re(format!(r"(?m)^\s*(?:global\s+)?using\s+{n}\b"));
    let listed = re(format!(r#"(?im)(?:^|[\s"'(>]){n}(?:$|[\s"'\[=<>~!;:,])"#));
    let mut out = Found::default();
    each_text(root, idx, MANIFESTS, |path, text| {
        let r = match Lang::from_path(Path::new(path)) {
            None => &listed,
            Some(Lang::Python) => &python,
            Some(Lang::TypeScript | Lang::Tsx | Lang::JavaScript) => &script,
            Some(Lang::Rust) => &rust,
            Some(Lang::Go) => &go,
            Some(Lang::Ruby) => &ruby,
            Some(Lang::CSharp) => &dotnet,
            Some(_) => return,
        };
        if let Some(m) = r.find(text) {
            let line = line_of(text, m.start() + m.as_str().len() - m.as_str().trim_start().len());
            // An import is for the whole file, not for the function that happens to hold it.
            let defines = Lang::from_path(Path::new(path)).is_none();
            out.at.push(At { path: path.into(), line, defines, symbol: None, through: None });
        }
    });
    // Imported and listed nowhere: a module of the repository's own, not a package.
    if !out.at.iter().any(|a| a.defines) {
        out.at.clear();
    }
    out
}

fn variable(name: &str, idx: &CodeIndex) -> Found {
    let mut out = Found::default();
    let r = Regex::new(&format!(r"\b{}\b", regex::escape(name))).unwrap();
    let env = Regex::new(r"(?i)env|settings|config").unwrap();
    for f in &idx.files {
        let text = f.text();
        if !text.contains(name) {
            continue;
        }
        for (i, _) in text.lines().enumerate().filter(|(_, l)| r.is_match(l) && env.is_match(l)) {
            out.at.push(at(idx, &f.path, i + 1, false));
        }
    }
    out
}

#[cfg(test)]
mod tests;
