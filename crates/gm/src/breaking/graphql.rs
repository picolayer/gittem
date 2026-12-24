//! GraphQL schemas (SDL): read, and compared type by type over every schema file of the change, so
//! a type or field that moved to another file is still there. Queries are read too, to say which
//! select a field that is gone.

use std::collections::{BTreeMap, BTreeSet};

use super::tokens::{Cursor, Lang, Tok};
use super::{Change, Find, Format, Level, Side};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arg {
    ty: String,
    default: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Field {
    pub ty: String,
    args: BTreeMap<String, Arg>,
    default: bool,
    deprecated: bool,
    line: usize,
}

#[derive(Debug, Clone, Default)]
pub struct Type {
    /// `type`, `interface`, `input`, `enum`, `union` or `scalar`.
    kind: String,
    pub fields: BTreeMap<String, Field>,
    /// An enum's values, a union's members.
    members: BTreeSet<String>,
    interfaces: BTreeSet<String>,
    line: usize,
}

pub type Schema = BTreeMap<String, Type>;

/// `[Item!]!` as text; the cursor is at it.
fn ty(c: &mut Cursor) -> Option<String> {
    let mut out = String::new();
    if c.eat('[') {
        out.push('[');
        out.push_str(&ty(c)?);
        if !c.eat(']') {
            return None;
        }
        out.push(']');
    } else {
        out.push_str(c.word()?);
    }
    if c.eat('!') {
        out.push('!');
    }
    Some(out)
}

/// The type's name without lists and `!`.
pub fn bare(ty: &str) -> &str {
    ty.trim_matches(|c| matches!(c, '[' | ']' | '!'))
}

fn text(c: &mut Cursor) {
    while matches!(c.peek(), Some(Tok::Text(_))) {
        c.i += 1;
    }
}

/// Directives after a definition; whether one is `@deprecated`.
fn directives(c: &mut Cursor) -> bool {
    let mut deprecated = false;
    while c.eat('@') {
        deprecated |= c.word() == Some("deprecated");
        if c.is('(') {
            c.skip_group();
        }
    }
    deprecated
}

/// Whether a default value follows; steps over it.
fn default(c: &mut Cursor) -> bool {
    if !c.eat('=') {
        return false;
    }
    if c.is('[') || c.is('{') {
        c.skip_group();
        return true;
    }
    c.eat('-');
    c.eat('$');
    c.i += 1;
    // `1.5`: a point isn't part of a word here.
    if c.eat('.') {
        c.word();
    }
    true
}

fn field(c: &mut Cursor) -> Option<(String, Field)> {
    let mut f = Field { line: c.line(), ..Default::default() };
    let name = c.word()?.to_string();
    if c.eat('(') {
        while !c.eat(')') {
            text(c);
            let arg = c.word()?.to_string();
            if !c.eat(':') {
                return None;
            }
            let ty = ty(c)?;
            let default = default(c);
            directives(c);
            f.args.insert(arg, Arg { ty, default });
        }
    }
    if !c.eat(':') {
        return None;
    }
    f.ty = ty(c)?;
    f.default = default(c);
    f.deprecated = directives(c);
    Some((name, f))
}

/// The types a file defines or extends; `None` when it isn't a schema, or can't be read.
pub fn schema(source: &str) -> Option<Schema> {
    let mut c = Cursor::new(source, Lang::Graphql);
    let mut out = Schema::new();
    while c.peek().is_some() {
        text(&mut c);
        c.eat_word("extend");
        let line = c.line();
        let Some(kind) = c.word() else {
            // `{ field }`: a query without a name.
            return None;
        };
        match kind {
            "type" | "interface" | "input" => {
                let name = c.word()?;
                let t = out.entry(name.to_string()).or_default();
                (t.kind, t.line) = (kind.to_string(), line);
                if c.eat_word("implements") {
                    c.eat('&');
                    while let Some(i) = c.word() {
                        t.interfaces.insert(i.to_string());
                        c.eat('&');
                    }
                }
                directives(&mut c);
                if c.eat('{') {
                    while !c.eat('}') {
                        text(&mut c);
                        let (n, f) = field(&mut c)?;
                        t.fields.insert(n, f);
                    }
                }
            }
            "enum" => {
                let name = c.word()?;
                let t = out.entry(name.to_string()).or_default();
                (t.kind, t.line) = (kind.to_string(), line);
                directives(&mut c);
                if c.eat('{') {
                    while !c.eat('}') {
                        text(&mut c);
                        t.members.insert(c.word()?.to_string());
                        directives(&mut c);
                    }
                }
            }
            "union" => {
                let name = c.word()?;
                let t = out.entry(name.to_string()).or_default();
                (t.kind, t.line) = (kind.to_string(), line);
                directives(&mut c);
                if c.eat('=') {
                    c.eat('|');
                    while let Some(m) = c.word() {
                        t.members.insert(m.to_string());
                        if !c.eat('|') {
                            break;
                        }
                    }
                }
            }
            "scalar" => {
                let name = c.word()?;
                let t = out.entry(name.to_string()).or_default();
                (t.kind, t.line) = (kind.to_string(), line);
                directives(&mut c);
            }
            "schema" => {
                directives(&mut c);
                if c.is('{') {
                    c.skip_group();
                }
            }
            "directive" => {
                c.eat('@');
                c.word()?;
                if c.is('(') {
                    c.skip_group();
                }
                c.eat_word("repeatable");
                if !c.eat_word("on") {
                    return None;
                }
                c.eat('|');
                while c.word().is_some() {
                    if !c.eat('|') {
                        break;
                    }
                }
            }
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Whether what was sent as `a` can now be sent as `b`: a list or a `!` may be added.
fn output_ok(a: &str, b: &str) -> bool {
    match (a.strip_suffix('!'), b.strip_suffix('!')) {
        (Some(x), Some(y)) => output_ok(x, y),
        (Some(_), None) => false,
        (None, Some(y)) => output_ok(a, y),
        (None, None) => match (inner(a), inner(b)) {
            (Some(x), Some(y)) => output_ok(x, y),
            (None, None) => a == b,
            _ => false,
        },
    }
}

/// Whether what callers send as `a` is still accepted as `b`: a `!` may go.
fn input_ok(a: &str, b: &str) -> bool {
    match (a.strip_suffix('!'), b.strip_suffix('!')) {
        (Some(x), Some(y)) => input_ok(x, y),
        (Some(x), None) => input_ok(x, b),
        (None, Some(_)) => false,
        (None, None) => match (inner(a), inner(b)) {
            (Some(x), Some(y)) => input_ok(x, y),
            // One value is read as a list of one.
            (None, Some(y)) => input_ok(a, y) || input_ok(&format!("{a}!"), y),
            (None, None) => a == b,
            _ => false,
        },
    }
}

/// [`input_ok`] for an argument or an input field: a default makes a required one optional.
fn takes(a: &str, b: &str, default: bool) -> bool {
    input_ok(a, b) || default && input_ok(a, b.trim_end_matches('!'))
}

fn inner(t: &str) -> Option<&str> {
    t.strip_prefix('[')?.strip_suffix(']')
}

/// One file of the change, before and after.
pub struct File<'a> {
    pub path: &'a str,
    pub old: Option<Schema>,
    pub new: Option<Schema>,
}

/// `name`'s definition after the change: in the same file, else in a file that didn't have it.
fn after<'a, T>(files: &'a [File], i: usize, pick: impl Fn(&'a Schema) -> Option<&'a T>) -> Option<(&'a str, &'a T)> {
    let own = files[i].new.as_ref().and_then(&pick).map(|t| (files[i].path, t));
    own.or_else(|| {
        files.iter().enumerate().filter(|(j, _)| *j != i).find_map(|(_, f)| {
            let had = f.old.as_ref().and_then(&pick).is_some();
            f.new.as_ref().and_then(&pick).filter(|_| !had).map(|t| (f.path, t))
        })
    })
}

/// Whether values of `name` are only ever sent, never accepted, by a schema that shows it all.
fn only_sent(s: &Schema, name: &str) -> bool {
    let takes = |t: &Type| {
        t.kind == "input" && t.fields.values().any(|f| bare(&f.ty) == name)
            || t.fields.values().flat_map(|f| f.args.values()).any(|a| bare(&a.ty) == name)
    };
    s.contains_key("Query") && !s.values().any(takes)
}

pub fn compare(files: &[File]) -> Vec<Change> {
    let mut out = Vec::new();
    for (i, f) in files.iter().enumerate() {
        for (name, t) in f.old.iter().flatten() {
            let mut say = |at: &str, line: usize, what: String, level: Level, side: Side, fix: &str, find: Find| {
                let mut c = Change::new(f.path, Format::Graphql, at.to_string(), what, side, fix);
                (c.level, c.line, c.find) = (level, Some(line).filter(|l| *l > 0), find);
                out.push(c);
            };
            let whole = || Find::Type(name.clone());
            // Its line now, else none: the old line means nothing in the new file.
            let now = after(files, i, |s| s.get(name));
            let here = |line: usize| if now.is_some_and(|(p, _)| p == f.path) { line } else { 0 };
            let input = t.kind == "input";
            let Some((_, u)) = now.filter(|(_, u)| u.kind == t.kind) else {
                // `extend type Query` in a file that is gone: its fields are what matters.
                let elsewhere = files.iter().any(|g| g.new.as_ref().is_some_and(|s| s.contains_key(name)));
                if !(t.fields.is_empty() || now.is_none() && elsewhere) || !elsewhere {
                    let what = match now {
                        Some((_, u)) => format!("was {} and is now {}", a(&t.kind), a(&u.kind)),
                        None => "removed".into(),
                    };
                    let side = if input { Side::Writers } else { Side::Readers };
                    let fix = "keep the type until no query names it";
                    say(name, here(now.map_or(0, |n| n.1.line)), what, Level::Breaking, side, fix, whole());
                    if !matches!(name.as_str(), "Query" | "Mutation" | "Subscription") {
                        continue;
                    }
                }
                for n in t.fields.keys() {
                    if after(files, i, |s| s.get(name)?.fields.get(n)).is_none() {
                        let find = Find::Field { ty: name.clone(), field: n.clone() };
                        let fix = "keep the field, marked `@deprecated`, until no query selects it";
                        say(&format!("{name}.{n}"), 0, "removed".into(), Level::Breaking, Side::Readers, fix, find);
                    }
                }
                continue;
            };
            for m in t.members.difference(&u.members) {
                let at = format!("{name}.{m}");
                if t.kind == "enum" {
                    let sent = f.old.as_ref().is_some_and(|s| only_sent(s, name));
                    let level = if sent { Level::Unclear } else { Level::Breaking };
                    let fix = "keep the value, marked `@deprecated`, and map it to the new one";
                    let find = Find::Words { owner: name.clone(), name: m.clone() };
                    say(&at, here(u.line), "enum value removed".into(), level, Side::Writers, fix, find);
                } else {
                    let fix = "keep it in the union until no query has a fragment on it";
                    let what = format!("`{m}` removed from the union");
                    say(name, here(u.line), what, Level::Breaking, Side::Readers, fix, whole());
                }
            }
            for i in t.interfaces.difference(&u.interfaces) {
                let what = format!("no longer implements `{i}`");
                let fix = "keep the interface until no query has a fragment that needs it";
                say(name, here(u.line), what, Level::Breaking, Side::Readers, fix, whole());
            }
            for (n, x) in &t.fields {
                let at = format!("{name}.{n}");
                let find = || Find::Field { ty: name.clone(), field: n.clone() };
                let Some((_, y)) = after(files, i, |s| s.get(name)?.fields.get(n)) else {
                    let what = if x.deprecated { "removed (it was deprecated)" } else { "removed" };
                    let (side, fix) = if input {
                        (Side::Writers, "keep accepting the field, marked `@deprecated`, until no query sends it")
                    } else {
                        (Side::Readers, "keep the field, marked `@deprecated`, until no query selects it")
                    };
                    say(&at, here(u.line), what.into(), Level::Breaking, side, fix, find());
                    continue;
                };
                let line = here(y.line);
                let fine = if input { takes(&x.ty, &y.ty, y.default) } else { output_ok(&x.ty, &y.ty) };
                if !fine {
                    let what = format!("type changed from `{}` to `{}`", x.ty, y.ty);
                    let side = if input { Side::Writers } else { Side::Readers };
                    let fix = "keep the type, and add a new field for the new one";
                    // `ID` and `String` are the same on the wire.
                    let same = |a: &str| a.replace("ID", "String");
                    let level = if same(&x.ty) == same(&y.ty) { Level::Unclear } else { Level::Breaking };
                    say(&at, line, what, level, side, fix, find());
                }
                if input && fine && x.default && !y.default && y.ty.ends_with('!') {
                    let what = "lost its default and is now required".to_string();
                    say(
                        &at,
                        line,
                        what,
                        Level::Breaking,
                        Side::Writers,
                        "keep the default, or make it optional",
                        find(),
                    );
                }
                for (arg, p) in &x.args {
                    let at = format!("{at}({arg}:)");
                    match y.args.get(arg) {
                        None => {
                            let fix = "keep accepting the argument, marked `@deprecated`";
                            let what = "argument removed".to_string();
                            say(&at, line, what, Level::Breaking, Side::Writers, fix, find());
                        }
                        Some(q) if !takes(&p.ty, &q.ty, q.default) => {
                            let what = format!("type changed from `{}` to `{}`", p.ty, q.ty);
                            let fix = "keep the type, and add a new argument for the new one";
                            say(&at, line, what, Level::Breaking, Side::Writers, fix, find());
                        }
                        Some(q) if p.default && !q.default && q.ty.ends_with('!') => {
                            let what = "lost its default and is now required".to_string();
                            let fix = "keep the default, or make it optional";
                            say(&at, line, what, Level::Breaking, Side::Writers, fix, find());
                        }
                        Some(_) => {}
                    }
                }
                for (arg, q) in &y.args {
                    if !x.args.contains_key(arg) && q.ty.ends_with('!') && !q.default {
                        let what = format!("new required argument `{arg}`");
                        let fix = "make it optional, or give it a default";
                        say(&at, line, what, Level::Breaking, Side::Writers, fix, find());
                    }
                }
            }
            if input {
                for (n, y) in &u.fields {
                    if !t.fields.contains_key(n) && y.ty.ends_with('!') && !y.default {
                        let fix = "make it optional, or give it a default";
                        let what = "new required field".to_string();
                        say(&format!("{name}.{n}"), here(y.line), what, Level::Breaking, Side::Writers, fix, whole());
                    }
                }
            }
        }
    }
    out
}

fn a(kind: &str) -> String {
    format!("{} {kind}", if kind.starts_with(['a', 'e', 'i', 'o']) { "an" } else { "a" })
}

/// Which of `wanted` (type, field) the queries in `source` select, with the line of the first.
/// `types`: field types of the schema before the change.
pub fn selects(source: &str, types: &Schema, wanted: &BTreeSet<(String, String)>) -> Vec<((String, String), usize)> {
    let mut c = Cursor::new(source, Lang::Graphql);
    let mut out = Vec::new();
    while let Some(t) = c.peek().cloned() {
        let on = match t {
            Tok::Word("query") => "Query",
            Tok::Word("mutation") => "Mutation",
            Tok::Word("subscription") => "Subscription",
            Tok::Mark('{') => "Query",
            Tok::Word("fragment") => {
                c.i += 2;
                if !c.eat_word("on") {
                    continue;
                }
                c.word().unwrap_or("")
            }
            _ => {
                c.i += 1;
                continue;
            }
        };
        while !c.is('{') && c.peek().is_some() {
            if c.is('(') { c.skip_group() } else { c.i += 1 }
        }
        selection(&mut c, on, types, wanted, &mut out, 0);
    }
    out
}

fn selection(
    c: &mut Cursor,
    on: &str,
    types: &Schema,
    wanted: &BTreeSet<(String, String)>,
    out: &mut Vec<((String, String), usize)>,
    depth: usize,
) {
    if !c.eat('{') || depth > 64 {
        return;
    }
    while !c.eat('}') && c.peek().is_some() {
        if c.eat('.') {
            c.eat('.');
            c.eat('.');
            let on = if c.eat_word("on") { c.word().unwrap_or(on) } else { on };
            if c.peek().is_some_and(|t| matches!(t, Tok::Word(_))) {
                c.i += 1;
            }
            directives(c);
            if c.is('{') {
                selection(c, on, types, wanted, out, depth + 1);
            }
            continue;
        }
        let line = c.line();
        let Some(mut name) = c.word() else {
            c.i += 1;
            continue;
        };
        if c.eat(':') {
            name = c.word().unwrap_or(name);
        }
        let key = (on.to_string(), name.to_string());
        if wanted.contains(&key) && !out.iter().any(|(k, _)| *k == key) {
            out.push((key, line));
        }
        if c.is('(') {
            c.skip_group();
        }
        directives(c);
        if c.is('{') {
            let next = types.get(on).and_then(|t| t.fields.get(name)).map_or("", |f| bare(&f.ty));
            selection(c, next, types, wanted, out, depth + 1);
        }
    }
}
