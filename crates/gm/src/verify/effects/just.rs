//! A `justfile` as far as reading what a recipe runs needs it: recipes with their parameters,
//! dependencies and working directories, simple variables, aliases, imports and modules.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::runners::{Call, Opened, Tasks, Unit, file_in, parent, python_shebang, read, upwards, within};

const NAMES: [&str; 2] = ["justfile", ".justfile"];

#[derive(Debug, Default)]
struct Justfile {
    /// Values of variables, by module (`` for the file itself) and name.
    vars: HashMap<(String, String), String>,
    aliases: HashMap<String, String>,
    recipes: Vec<Recipe>,
    modules: Vec<String>,
    /// Where `just` was started, for recipes that stay there (`[no-cd]`).
    started: String,
}

#[derive(Debug, Default)]
struct Recipe {
    /// With its module: `docs::build`.
    name: String,
    module: String,
    file: String,
    params: Vec<Param>,
    calls: Vec<(String, Vec<String>)>,
    body: String,
    dir: String,
    default: bool,
}

#[derive(Debug)]
struct Param {
    name: String,
    default: Option<String>,
    /// `+files` or `*args`: takes what's left.
    rest: bool,
}

/// What `just …` runs.
pub(super) fn open(root: &Path, dir: &str, args: &[&str]) -> Opened {
    let mut file = None;
    let mut dir = dir.to_string();
    let mut given = None;
    let mut set: Vec<(String, String)> = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    let mut it = args.iter().copied();
    while let Some(a) = it.next() {
        if !words.is_empty() || !a.starts_with('-') {
            match a.split_once('=') {
                Some((k, v)) if words.is_empty() => set.push((k.into(), v.into())),
                _ => words.push(a),
            }
            continue;
        }
        let (flag, value) = match a.split_once('=') {
            Some((f, v)) => (f, Some(v)),
            None => (a, None),
        };
        match flag {
            "-f" | "--justfile" => file = value.or_else(|| it.next()),
            "-d" | "--working-directory" => given = value.or_else(|| it.next()),
            "--set" => {
                if let (Some(k), Some(v)) = (it.next(), it.next()) {
                    set.push((k.into(), v.into()));
                }
            }
            "-c" | "--command" | "--choose" => return Opened::Unread("what it runs isn't in the command".into()),
            "-l" | "--list" | "--summary" | "--fmt" | "--dump" | "--evaluate" | "-s" | "--show" | "--variables"
            | "--groups" | "--usage" | "--init" | "-e" | "--edit" | "--completions" | "--changelog" | "--man"
            | "-n" | "--dry-run" | "-h" | "--help" | "-V" | "--version" => return Opened::Nothing,
            "-E" | "--dotenv-path" | "--dotenv-filename" | "--shell" | "--shell-arg" | "--color"
            | "--command-color" | "--chooser" | "--cygpath" | "--tempdir" | "--timestamp-format" | "--alias-style"
            | "--dump-format" | "--list-heading" | "--list-prefix"
                if value.is_none() =>
            {
                it.next();
            }
            _ => {}
        }
    }
    // `just web/build` runs `build` of the justfile in `web/`.
    if let Some((d, r)) = words.first().and_then(|w| w.rsplit_once('/')) {
        dir = within(&dir, d);
        words[0] = r;
        if r.is_empty() {
            words.remove(0);
        }
    }
    let path = match file {
        Some(f) => within(&dir, f),
        None => match upwards(&dir).iter().find_map(|d| file_in(root, d, &NAMES, true)) {
            Some(f) => f,
            None => return Opened::Unread("no justfile here".into()),
        },
    };
    let mut j = Justfile { started: within("", &dir), ..Default::default() };
    let home = given.map_or_else(|| parent(&path).to_string(), |d| within(&dir, d));
    if !j.load(root, &path, "", &home, 0) {
        return Opened::Unread(format!("can't read {path}"));
    }
    for (k, v) in set {
        j.vars.insert((String::new(), k), v);
    }
    let calls = j.calls(&words);
    Opened::Run(Box::new(j), calls)
}

impl Justfile {
    /// Read `file` and what it imports into the module named `module`.
    fn load(&mut self, root: &Path, file: &str, module: &str, home: &str, depth: usize) -> bool {
        let Some(text) = read(root, file) else { return false };
        let mut home = home.to_string();
        let mut attrs: Vec<String> = Vec::new();
        let mut cur: Option<usize> = None;
        let mut imports: Vec<String> = Vec::new();
        for raw in join_continued(&text) {
            let line = raw.trim_end();
            if line.starts_with([' ', '\t']) || line.is_empty() {
                if let Some(i) = cur {
                    let body = &mut self.recipes[i].body;
                    body.push_str(line.trim_start());
                    body.push('\n');
                }
                continue;
            }
            cur = None;
            if line.starts_with('#') {
                continue;
            }
            if line.starts_with('[') {
                attrs.push(line.to_string());
                continue;
            }
            let attrs = std::mem::take(&mut attrs);
            if let Some(c) = IMPORT.captures(line) {
                imports.push(within(parent(file), &c[1]));
                continue;
            }
            if let Some(c) = MODULE.captures(line) {
                self.module(root, file, module, &c[1], c.get(2).map(|m| m.as_str()), depth);
                continue;
            }
            if let Some(c) = SETTING.captures(line) {
                home = within(&home, &c[1]);
                continue;
            }
            if line.starts_with("set ") || line.starts_with("unexport ") {
                continue;
            }
            if let Some(c) = ALIAS.captures(line) {
                self.aliases.insert(named(module, &c[1]), named(module, &c[2]));
                continue;
            }
            if let Some(c) = VARIABLE.captures(line) {
                if let Some(v) = quoted(c[2].trim()) {
                    self.vars.entry((module.to_string(), c[1].to_string())).or_insert(v);
                }
                continue;
            }
            let Some((head, deps)) = split_header(line) else { continue };
            let mut head = tokens(head.trim_start_matches('@')).into_iter();
            let Some(name) = head.next() else { continue };
            let dir = if attrs.iter().any(|a| a.contains("no-cd")) {
                self.started.clone()
            } else {
                match attrs.iter().find_map(|a| WORKDIR.captures(a)) {
                    Some(c) => within(&home, &c[1]),
                    None => home.clone(),
                }
            };
            self.recipes.push(Recipe {
                name: named(module, &name),
                module: module.to_string(),
                file: file.to_string(),
                params: head.map(|p| param(&p)).collect(),
                calls: tokens(deps).into_iter().filter(|t| t != "&&").filter_map(|t| dependency(&t)).collect(),
                body: String::new(),
                dir,
                default: attrs.iter().any(|a| DEFAULT.is_match(a)),
            });
            cur = Some(self.recipes.len() - 1);
        }
        if depth < 5 {
            for f in imports {
                self.load(root, &f, module, &home, depth + 1);
            }
        }
        true
    }

    fn module(&mut self, root: &Path, file: &str, module: &str, name: &str, path: Option<&str>, depth: usize) {
        let here = parent(file);
        let found = match path {
            Some(p) => {
                let p = within(here, p);
                if root.join(&p).is_dir() {
                    file_in(root, &p, &["mod.just", NAMES[0], NAMES[1]], true)
                } else {
                    Some(p)
                }
            }
            None => file_in(root, here, &[&format!("{name}.just")], false)
                .or_else(|| file_in(root, &within(here, name), &["mod.just", NAMES[0], NAMES[1]], true)),
        };
        let full = named(module, name);
        self.modules.push(full.clone());
        if let Some(f) = found.filter(|_| depth < 5) {
            let home = parent(&f).to_string();
            self.load(root, &f, &full, &home, depth + 1);
        }
    }

    /// The recipe `just NAME` runs; the first (or `[default]`) one of a module for its own name.
    fn recipe(&self, name: &str) -> Option<&Recipe> {
        let name = self.aliases.get(name).map_or(name, String::as_str);
        self.recipes.iter().find(|r| r.name == name).or_else(|| {
            if !name.is_empty() && !self.modules.iter().any(|m| m == name) {
                return None;
            }
            let mut own = self.recipes.iter().filter(|r| r.module == name);
            own.clone().find(|r| r.default).or_else(|| own.next())
        })
    }

    /// The recipes named by the words after `just`, each with the arguments it takes.
    fn calls(&self, words: &[&str]) -> Vec<Call> {
        if words.is_empty() {
            return vec![Call::new("")];
        }
        let mut out = Vec::new();
        let mut i = 0;
        while i < words.len() {
            let mut name = words[i].to_string();
            i += 1;
            // `just docs build`: a module, then its recipe.
            while self.modules.contains(&name) && i < words.len() {
                name = format!("{name}::{}", words[i]);
                i += 1;
            }
            let mut call = Call::new(name);
            let Some(r) = self.recipe(&call.name) else {
                // What follows could be its arguments or more recipes: one unknown name says it.
                out.push(call);
                break;
            };
            let take = if r.params.iter().any(|p| p.rest) { usize::MAX } else { r.params.len() };
            let args: Vec<String> = words[i..].iter().take(take).map(|a| a.to_string()).collect();
            i += args.len();
            call.args = args;
            out.push(call);
        }
        out
    }
}

impl Tasks for Justfile {
    fn units(&self, call: &Call) -> Vec<Unit> {
        let Some(r) = self.recipe(&call.name) else { return Vec::new() };
        let mut known: HashMap<&str, String> = HashMap::new();
        for ((m, k), v) in &self.vars {
            if *m == r.module {
                known.insert(k, v.clone());
            }
        }
        let mut args = call.args.iter();
        for p in &r.params {
            let v = if p.rest {
                let left: Vec<String> = args.by_ref().cloned().collect();
                if left.is_empty() { p.default.clone() } else { Some(left.join(" ")) }
            } else {
                args.next().cloned().or_else(|| p.default.clone())
            };
            match v {
                Some(v) => known.insert(&p.name, v),
                None => known.remove(p.name.as_str()),
            };
        }
        let body = FILL
            .replace_all(&r.body, |c: &regex::Captures| match &c[1] {
                "just_executable()" => "just".into(),
                n => known.get(n).cloned().unwrap_or_else(|| c[0].to_string()),
            })
            .into_owned();
        vec![Unit {
            at: format!("just {} ({})", r.name, r.file),
            python: python_shebang(&body),
            body,
            dir: r.dir.clone(),
            calls: r
                .calls
                .iter()
                .map(|(n, a)| Call {
                    name: named(&r.module, n),
                    args: a
                        .iter()
                        .map(|a| quoted(a).or_else(|| known.get(a.as_str()).cloned()).unwrap_or_else(|| a.clone()))
                        .collect(),
                })
                .collect(),
            unread: None,
        }]
    }
}

fn re(p: &str) -> Regex {
    Regex::new(p).unwrap()
}

static IMPORT: LazyLock<Regex> = LazyLock::new(|| re(r#"^import\??\s+['"]([^'"]+)['"]"#));
static MODULE: LazyLock<Regex> = LazyLock::new(|| re(r#"^mod\??\s+([\w-]+)\s*(?:['"]([^'"]+)['"])?\s*(?:#.*)?$"#));
static SETTING: LazyLock<Regex> = LazyLock::new(|| re(r#"^set\s+working-directory\s*:=\s*['"]([^'"]+)['"]"#));
static ALIAS: LazyLock<Regex> = LazyLock::new(|| re(r"^alias\s+([\w-]+)\s*:=\s*([\w:-]+)"));
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| re(r"^(?:export\s+)?([A-Za-z_][\w-]*)\s*:=\s*(.*)$"));
static WORKDIR: LazyLock<Regex> = LazyLock::new(|| re(r#"working-directory\s*(?::|\()\s*['"]([^'"]+)['"]"#));
static DEFAULT: LazyLock<Regex> = LazyLock::new(|| re(r"[\[,]\s*default\s*[\],]"));
static FILL: LazyLock<Regex> = LazyLock::new(|| re(r"\{\{\s*([\w-]+(?:\(\))?)\s*\}\}"));

fn named(module: &str, name: &str) -> String {
    if module.is_empty() { name.to_string() } else { format!("{module}::{name}") }
}

/// The value of a string literal that stands alone.
fn quoted(s: &str) -> Option<String> {
    let s = s.split(" #").next().unwrap_or(s).trim();
    ["\"\"\"", "'''", "\"", "'"].iter().find_map(|q| {
        let v = s.strip_prefix(q)?.strip_suffix(q)?;
        (!v.contains(q)).then(|| v.to_string())
    })
}

/// Lines outside recipes joined over a trailing `\`; a recipe's own are joined when it's scanned.
fn join_continued(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut open = false;
    for l in text.lines() {
        let inside = l.starts_with([' ', '\t']) && !open;
        let (l, more) = match l.strip_suffix('\\') {
            Some(c) if !inside => (c, true),
            _ => (l, false),
        };
        if open {
            let last = out.last_mut().unwrap();
            last.push(' ');
            last.push_str(l.trim_start());
        } else {
            out.push(l.to_string());
        }
        open = more;
    }
    out
}

/// A recipe's header at its colon: name and parameters, dependencies.
fn split_header(line: &str) -> Option<(&str, &str)> {
    let mut quote = None;
    let mut depth = 0;
    for (i, c) in line.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, '#') => return None,
            (None, ':') if depth == 0 => {
                return (!line[i..].starts_with(":=")).then(|| (&line[..i], &line[i + 1..]));
            }
            _ => {}
        }
    }
    None
}

/// Words split at spaces, with what's in quotes or parentheses kept whole; a comment ends them.
fn tokens(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut quote = None;
    let mut depth = 0;
    for c in s.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '\'' | '"' | '`') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, '#') if depth == 0 && cur.is_empty() => break,
            (None, c) if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn param(s: &str) -> Param {
    let rest = s.starts_with(['+', '*']);
    let s = s.trim_start_matches(['+', '*', '$']);
    match s.split_once('=') {
        Some((n, d)) => Param { name: n.trim().into(), default: quoted(d), rest },
        None => Param { name: s.into(), default: rest.then(String::new), rest },
    }
}

/// `name`, or `(name 'argument' variable)`.
fn dependency(t: &str) -> Option<(String, Vec<String>)> {
    let inner = t.strip_prefix('(').and_then(|t| t.strip_suffix(')')).unwrap_or(t);
    let mut w = tokens(inner).into_iter();
    Some((w.next()?, w.collect()))
}
