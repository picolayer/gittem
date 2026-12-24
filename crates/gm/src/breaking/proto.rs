//! Protocol buffers: read, and compared by the wire format's rules, over every `.proto` file of
//! the change, so a message that moved to another file of its package is still there. The number
//! is the field; its name matters to JSON and to generated code.

use std::collections::{BTreeMap, BTreeSet};

use super::tokens::{Cursor, Lang, Tok};
use super::{Change, Find, Format, Level, Side, unstable};

#[derive(Debug, Clone, Default)]
struct Field {
    name: String,
    ty: String,
    /// `repeated`, `required`, `optional` or nothing.
    label: String,
    oneof: Option<String>,
    line: usize,
}

#[derive(Debug, Clone, Default)]
struct Kept {
    numbers: Vec<(i64, i64)>,
    names: BTreeSet<String>,
}

impl Kept {
    fn has(&self, n: i64) -> bool {
        self.numbers.iter().any(|(a, b)| (*a..=*b).contains(&n))
    }
}

#[derive(Debug, Clone, Default)]
struct Message {
    fields: BTreeMap<i64, Field>,
    kept: Kept,
    line: usize,
}

#[derive(Debug, Clone, Default)]
struct Enum {
    values: Vec<(String, i64)>,
    kept: Kept,
    line: usize,
}

#[derive(Debug, Clone, Default)]
struct Rpc {
    asks: String,
    answers: String,
    streams: (bool, bool),
    line: usize,
}

#[derive(Debug, Clone, Default)]
struct Service {
    rpcs: BTreeMap<String, Rpc>,
    line: usize,
}

/// What a file declares, by name with its package.
#[derive(Debug, Clone, Default)]
pub struct Proto {
    package: String,
    messages: BTreeMap<String, Message>,
    enums: BTreeMap<String, Enum>,
    services: BTreeMap<String, Service>,
}

impl Proto {
    pub fn size(&self) -> usize {
        self.messages.len() + self.enums.len() + self.services.values().map(|s| s.rpcs.len()).sum::<usize>()
    }
}

fn number(c: &mut Cursor) -> Option<i64> {
    let minus = c.eat('-');
    let w = c.word()?;
    let n = match w.strip_prefix("0x").or_else(|| w.strip_prefix("0X")) {
        Some(h) => i64::from_str_radix(h, 16).ok()?,
        None if w == "max" => i64::MAX,
        None => w.parse().ok()?,
    };
    Some(if minus { -n } else { n })
}

/// `2, 5 to 8, "name";` after `reserved`.
fn reserved(c: &mut Cursor, kept: &mut Kept) {
    while let Some(t) = c.peek().cloned() {
        match t {
            Tok::Text(n) => {
                kept.names.insert(n.to_string());
                c.i += 1;
            }
            Tok::Mark(',') => c.i += 1,
            Tok::Mark(';' | '}') => break,
            _ => {
                let at = c.i;
                match number(c) {
                    Some(a) => {
                        let b = if c.eat_word("to") { number(c).unwrap_or(a) } else { a };
                        kept.numbers.push((a, b));
                    }
                    // Editions write names without quotes.
                    None => {
                        c.i = at;
                        if let Some(w) = c.word() {
                            kept.names.insert(w.to_string());
                        } else {
                            c.i += 1;
                        }
                    }
                }
            }
        }
    }
    c.eat(';');
}

fn message(c: &mut Cursor, name: &str, line: usize, out: &mut Proto) -> Option<()> {
    let mut m = Message { line, ..Default::default() };
    if !c.eat('{') {
        return None;
    }
    body(c, name, &mut m, None, out)?;
    out.messages.insert(name.to_string(), m);
    Some(())
}

/// What is between the braces of a message or a oneof.
fn body(c: &mut Cursor, name: &str, m: &mut Message, oneof: Option<&str>, out: &mut Proto) -> Option<()> {
    while !c.eat('}') {
        c.peek()?;
        if c.eat(';') {
            continue;
        }
        let line = c.line();
        // A field can be called `message` or `option`: what follows tells.
        let second = c.toks.get(c.i + 1).map(|t| t.0.clone());
        let opens = matches!(c.toks.get(c.i + 2), Some((Tok::Mark('{'), _)));
        match (c.peek()?.clone(), second) {
            (Tok::Word("message"), Some(Tok::Word(n))) if opens => {
                c.i += 2;
                message(c, &format!("{name}.{n}"), line, out)?;
            }
            (Tok::Word("enum"), Some(Tok::Word(n))) if opens => {
                c.i += 2;
                enumeration(c, &format!("{name}.{n}"), line, out)?;
            }
            (Tok::Word("oneof"), Some(Tok::Word(n))) if opens => {
                c.i += 3;
                body(c, name, m, Some(n), out)?;
            }
            (Tok::Word("extend"), Some(Tok::Word(_))) if opens => {
                c.i += 2;
                c.skip_group();
            }
            (Tok::Word("reserved"), Some(Tok::Text(_))) => {
                c.i += 1;
                reserved(c, &mut m.kept);
            }
            (Tok::Word("reserved"), Some(Tok::Word(w)))
                if w.starts_with(|c: char| c.is_ascii_digit())
                    || !matches!(c.toks.get(c.i + 2), Some((Tok::Mark('='), _))) =>
            {
                c.i += 1;
                reserved(c, &mut m.kept);
            }
            (Tok::Word("option"), Some(Tok::Word(_) | Tok::Mark('(')))
            | (Tok::Word("extensions"), Some(Tok::Word(_))) => {
                c.skip_statement();
            }
            _ => {
                let mut f = Field { line, oneof: oneof.map(String::from), ..Default::default() };
                if let Some(Tok::Word(l @ ("repeated" | "required" | "optional"))) = c.peek()
                    && matches!(c.toks.get(c.i + 2), Some((Tok::Word(_) | Tok::Mark('<'), _)))
                {
                    f.label = l.to_string();
                    c.i += 1;
                }
                f.ty = c.word()?.trim_start_matches('.').to_string();
                if f.ty == "map" && c.eat('<') {
                    let k = c.word()?;
                    c.eat(',');
                    f.ty = format!("map<{k}, {}>", c.word()?.trim_start_matches('.'));
                    c.eat('>');
                }
                f.name = c.word()?.to_string();
                if !c.eat('=') {
                    return None;
                }
                let n = number(c)?;
                if c.is('[') {
                    c.skip_group();
                }
                if c.is('{') {
                    // A group, proto2's nested message and field in one.
                    message(c, &format!("{name}.{}", f.name), line, out)?;
                } else {
                    c.eat(';');
                }
                m.fields.insert(n, f);
            }
        }
    }
    Some(())
}

fn enumeration(c: &mut Cursor, name: &str, line: usize, out: &mut Proto) -> Option<()> {
    let mut e = Enum { line, ..Default::default() };
    if !c.eat('{') {
        return None;
    }
    while !c.eat('}') {
        if c.eat(';') {
            continue;
        }
        let w = c.word()?;
        if w == "option" && !c.is('=') {
            c.skip_statement();
        } else if w == "reserved" && !c.is('=') {
            reserved(c, &mut e.kept);
        } else {
            if !c.eat('=') {
                return None;
            }
            e.values.push((w.to_string(), number(c)?));
            c.skip_statement();
        }
    }
    out.enums.insert(name.to_string(), e);
    Some(())
}

/// What a `.proto` file declares; `None` when it can't be read.
pub fn parse(text: &str) -> Option<Proto> {
    let mut c = Cursor::new(text, Lang::Proto);
    let mut out = Proto::default();
    let full = |package: &str, n: &str| if package.is_empty() { n.to_string() } else { format!("{package}.{n}") };
    while c.peek().is_some() {
        if c.eat(';') {
            continue;
        }
        let line = c.line();
        match c.word()? {
            "package" => {
                out.package = c.word()?.to_string();
                c.eat(';');
            }
            "message" => {
                let n = full(&out.package, c.word()?);
                message(&mut c, &n, line, &mut out)?;
            }
            "enum" => {
                let n = full(&out.package, c.word()?);
                enumeration(&mut c, &n, line, &mut out)?;
            }
            "extend" => {
                c.word()?;
                c.skip_group();
            }
            "service" => {
                let n = full(&out.package, c.word()?);
                let mut s = Service { line, ..Default::default() };
                if !c.eat('{') {
                    return None;
                }
                while !c.eat('}') {
                    if c.eat(';') {
                        continue;
                    }
                    let line = c.line();
                    if c.word()? != "rpc" {
                        c.skip_statement();
                        continue;
                    }
                    let name = c.word()?.to_string();
                    let side = |c: &mut Cursor| {
                        if !c.eat('(') {
                            return None;
                        }
                        // `stream` can also be a message's name.
                        let one = matches!(c.toks.get(c.i + 1), Some((Tok::Mark(')'), _)));
                        let stream = !one && c.eat_word("stream");
                        let t = c.word()?.trim_start_matches('.').to_string();
                        c.eat(')').then_some((t, stream))
                    };
                    let (asks, a) = side(&mut c)?;
                    if !c.eat_word("returns") {
                        return None;
                    }
                    let (answers, b) = side(&mut c)?;
                    if c.is('{') {
                        c.skip_group();
                    }
                    s.rpcs.insert(name, Rpc { asks, answers, streams: (a, b), line });
                }
                out.services.insert(n, s);
            }
            // `syntax`, `edition`, `import`, `option`.
            _ => c.skip_statement(),
        }
    }
    Some(out)
}

pub struct File<'a> {
    pub path: &'a str,
    pub old: Option<Proto>,
    pub new: Option<Proto>,
}

/// Types that read each other's bytes.
fn wire(ty: &str) -> &str {
    match ty {
        "int32" | "uint32" | "int64" | "uint64" | "bool" => "varint",
        "sint32" | "sint64" => "zigzag",
        "fixed32" | "sfixed32" => "fixed32",
        "fixed64" | "sfixed64" => "fixed64",
        "string" | "bytes" => "bytes",
        t => t,
    }
}

const SCALARS: [&str; 15] = [
    "int32", "uint32", "int64", "uint64", "bool", "sint32", "sint64", "fixed32", "sfixed32", "fixed64", "sfixed64",
    "string", "bytes", "float", "double",
];

fn last(name: &str) -> &str {
    name.rsplit('.').next().unwrap_or(name)
}

/// The same type, written with more or less of its package.
fn same_type(a: &str, b: &str) -> bool {
    let short =
        |t: &str| match t.strip_prefix("map<").and_then(|t| t.strip_suffix('>')).and_then(|t| t.split_once(", ")) {
            Some((k, v)) => format!("map<{k}, {}>", last(v)),
            None => last(t).to_string(),
        };
    a == b || short(a) == short(b)
}

struct All<'a, 'b> {
    files: &'b [File<'a>],
}

impl<'b> All<'_, 'b> {
    /// `name` after the change: in the same file, else in one that didn't have it.
    fn after<T>(&self, i: usize, pick: impl Fn(&'b Proto) -> Option<&'b T>) -> Option<(usize, &'b T)> {
        let own = self.files[i].new.as_ref().and_then(&pick).map(|t| (i, t));
        own.or_else(|| {
            self.files.iter().enumerate().filter(|(j, _)| *j != i).find_map(|(j, f)| {
                let had = f.old.as_ref().and_then(&pick).is_some();
                f.new.as_ref().and_then(&pick).filter(|_| !had).map(|t| (j, t))
            })
        })
    }

    /// Whether readers of the message `a` can read `b`: every field of `a` is in it, under its
    /// number, with a type that reads the same. The names may differ: they aren't in the bytes.
    fn alike(&self, a: &str, b: &str, seen: &mut Vec<(String, String)>) -> Option<bool> {
        let pair = (a.to_string(), b.to_string());
        if seen.contains(&pair) {
            return Some(true);
        }
        seen.push(pair);
        let get = |new: bool, n: &str| {
            self.files
                .iter()
                .filter_map(|f| if new { f.new.as_ref() } else { f.old.as_ref() })
                .find_map(|p| p.messages.iter().find(|(k, _)| *k == n || last(k) == last(n)).map(|(_, m)| m))
        };
        let (x, y) = (get(false, a)?, get(true, b)?);
        let mut same = |f: &Field, g: &Field| {
            let scalar = SCALARS.contains(&f.ty.as_str()) || SCALARS.contains(&g.ty.as_str());
            (f.label == "repeated") == (g.label == "repeated")
                && (same_type(&f.ty, &g.ty)
                    || !scalar && !f.ty.starts_with("map<") && self.alike(&f.ty, &g.ty, seen) == Some(true))
        };
        Some(x.fields.iter().all(|(n, f)| y.fields.get(n).is_some_and(|g| same(f, g))))
    }

    /// How a type became another: `None` when nothing changes for the wire or the code.
    fn types(&self, a: &str, b: &str) -> Option<Level> {
        if same_type(a, b) {
            return None;
        }
        if SCALARS.contains(&a) || SCALARS.contains(&b) || a.starts_with("map<") || b.starts_with("map<") {
            // An enum travels as an int32, and a message as bytes, but which this is isn't known.
            let known = SCALARS.contains(&a) && SCALARS.contains(&b);
            let unknown = |t: &str| !SCALARS.contains(&t) && !t.starts_with("map<");
            let maybe = unknown(a) && matches!(wire(b), "varint" | "bytes")
                || unknown(b) && matches!(wire(a), "varint" | "bytes");
            return Some(if known && wire(a) == wire(b) || maybe { Level::Unclear } else { Level::Breaking });
        }
        Some(match self.alike(a, b, &mut Vec::new()) {
            Some(true) | None => Level::Unclear,
            Some(false) => Level::Breaking,
        })
    }
}

pub fn compare(files: &[File]) -> Vec<Change> {
    let all = All { files };
    let mut out = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let Some(old) = &f.old else { continue };
        let shaky = unstable(&old.package.replace('.', "/")) || unstable(f.path);
        let shown = |name: &str| name.strip_prefix(&format!("{}.", old.package)).unwrap_or(name).to_string();
        let mut say =
            |at: String, line: Option<usize>, what: String, level: Level, side: Side, fix: &str, find: Find| {
                let mut c = Change::new(f.path, Format::Protobuf, at, what, side, fix);
                c.level = if shaky { Level::Unclear } else { level };
                (c.line, c.find) = (line, find);
                out.push(c);
            };
        for (name, m) in &old.messages {
            let at = shown(name);
            let Some((j, now)) = all.after(i, |p| p.messages.get(name)) else {
                // What used it says so itself; on its own, only code that names it breaks.
                let what = "message removed".to_string();
                let find = Find::Nobody;
                say(at, None, what, Level::Unclear, Side::Both, "check that nothing stored or queued has it", find);
                continue;
            };
            let line = |l: usize| (i == j).then_some(l);
            for (n, x) in &m.fields {
                let at = format!("{at}.{}", x.name);
                let find = || Find::Words { owner: last(name).to_string(), name: x.name.clone() };
                let at_name =
                    |f: &BTreeMap<i64, Field>, name: &str| f.iter().find(|(_, y)| y.name == name).map(|(k, _)| *k);
                let moved = at_name(&now.fields, &x.name).filter(|k| k != n);
                let Some(y) = now.fields.get(n) else {
                    let (what, level, fix) = if let Some(k) = moved {
                        (format!("number changed from {n} to {k}"), Level::Breaking, format!("keep number {n}"))
                    } else if now.kept.has(*n) {
                        let what =
                            format!("removed, with its number {n} reserved: readers get the default from now on");
                        (what, Level::Unclear, "check that nobody reads it".to_string())
                    } else {
                        let what = format!("removed, and its number {n} isn't reserved");
                        let fix = format!(
                            "keep the field marked `[deprecated = true]`; when nobody reads it, remove it and add `reserved {n}; reserved \"{}\";`",
                            x.name
                        );
                        (what, Level::Breaking, fix)
                    };
                    say(at, line(now.line), what, level, Side::Both, &fix, find());
                    continue;
                };
                // Its number taken by another field is no rename: readers built before the change
                // get that field's value under this name.
                if let Some(k) = moved {
                    let what = format!("number changed from {n} to {k}, and {n} is now `{}`", y.name);
                    let fix = format!("keep number {n}, and give `{}` one that was never used", y.name);
                    say(at, line(y.line), what, Level::Breaking, Side::Both, &fix, find());
                    continue;
                }
                if let Some(k) = at_name(&m.fields, &y.name).filter(|k| k != n) {
                    let what = format!("removed, and its number {n} is now `{}`, which was {k}", y.name);
                    let fix = format!("keep `{}` at {k}, and reserve {n}", y.name);
                    say(at, line(y.line), what, Level::Breaking, Side::Both, &fix, find());
                    continue;
                }
                let kind = all.types(&x.ty, &y.ty);
                if x.name != y.name && kind == Some(Level::Breaking) {
                    let what = format!("number {n} is now `{}`, of type {} instead of {}", y.name, y.ty, x.ty);
                    let fix = format!("give `{}` a new number, and reserve {n}", y.name);
                    say(at, line(y.line), what, Level::Breaking, Side::Both, &fix, find());
                    continue;
                }
                if x.name != y.name {
                    let what = format!("renamed to `{}`: the same bytes, but another name in JSON and in code", y.name);
                    say(
                        at.clone(),
                        line(y.line),
                        what,
                        Level::Unclear,
                        Side::Both,
                        "keep the name, or check that nobody uses its JSON",
                        find(),
                    );
                }
                if let Some(level) = kind {
                    let what = format!("type changed from {} to {}", x.ty, y.ty);
                    let fix = "keep the type, and add a field with a new number";
                    say(at.clone(), line(y.line), what, level, Side::Both, fix, find());
                }
                let many = |f: &Field| f.label == "repeated";
                if many(x) != many(y) {
                    let what = if many(y) { "is now repeated" } else { "is no longer repeated" };
                    let fix = "keep it, and add a field with a new number";
                    say(at.clone(), line(y.line), what.into(), Level::Breaking, Side::Both, fix, find());
                } else if (x.label == "required") != (y.label == "required") {
                    let (what, side) = if y.label == "required" {
                        ("is now required: messages without it are refused", Side::Writers)
                    } else {
                        ("is no longer required: readers built before refuse messages without it", Side::Readers)
                    };
                    say(at.clone(), line(y.line), what.into(), Level::Breaking, side, "leave it as it was", find());
                }
                if x.oneof.is_some() != y.oneof.is_some() {
                    let what = if y.oneof.is_some() { "moved into a oneof" } else { "moved out of its oneof" };
                    let fix = "check that no message has it together with the others";
                    say(at, line(y.line), what.into(), Level::Unclear, Side::Both, fix, find());
                }
            }
        }
        for (name, e) in &old.enums {
            let at = shown(name);
            let Some((j, now)) = all.after(i, |p| p.enums.get(name)) else {
                let fix = "check that nothing stored or queued has it";
                say(at, None, "enum removed".into(), Level::Unclear, Side::Both, fix, Find::Nobody);
                continue;
            };
            let line = (i == j).then_some(now.line);
            for (v, n) in &e.values {
                let at = format!("{at}.{v}");
                let find = Find::Words { owner: v.clone(), name: v.clone() };
                let by_name = now.values.iter().find(|(w, _)| w == v);
                let by_number = now.values.iter().find(|(_, k)| k == n);
                let (what, level, fix) = match (by_name, by_number) {
                    (Some((_, k)), _) if k == n => continue,
                    (Some((_, k)), _) => {
                        (format!("number changed from {n} to {k}"), Level::Breaking, format!("keep number {n}"))
                    }
                    (None, Some((w, _))) => {
                        let what = format!("renamed to `{w}`: the same bytes, but another name in JSON and in code");
                        (what, Level::Unclear, "keep the old name as an alias (`allow_alias`)".into())
                    }
                    (None, None) if now.kept.has(*n) => {
                        let what = format!("value removed, with its number {n} reserved");
                        (what, Level::Unclear, "check that nobody sends it".into())
                    }
                    (None, None) => {
                        let fix = format!(
                            "keep the value marked `[deprecated = true]`; when nobody sends it, remove it and add `reserved {n};`"
                        );
                        (format!("value removed, and its number {n} isn't reserved"), Level::Breaking, fix)
                    }
                };
                say(at, line, what, level, Side::Both, &fix, find);
            }
        }
        for (name, s) in &old.services {
            let at = shown(name);
            let service = last(name).to_string();
            let Some((j, now)) = all.after(i, |p| p.services.get(name)) else {
                // The same service under another package: every path changes.
                let twin = files.iter().filter_map(|f| f.new.as_ref()).find_map(|p| {
                    p.services.keys().find(|k| {
                        last(k) == last(name)
                            && !files.iter().any(|f| f.old.as_ref().is_some_and(|o| o.services.contains_key(*k)))
                    })
                });
                let what = match twin {
                    Some(k) => format!("is now `{k}`: every path a client calls changes"),
                    None => "service removed".into(),
                };
                let fix = "keep serving the old one next to the new one until clients have moved";
                say(at, None, what, Level::Breaking, Side::Both, fix, Find::Rpc { service, rpc: None });
                continue;
            };
            for (r, x) in &s.rpcs {
                let at = format!("{at}.{r}");
                let find = || Find::Rpc { service: service.clone(), rpc: Some(r.clone()) };
                let Some(y) = now.rpcs.get(r) else {
                    let fix = "keep the old call answering, marked `deprecated`, until clients have moved";
                    let line = (i == j).then_some(now.line);
                    say(at, line, "call removed".into(), Level::Breaking, Side::Both, fix, find());
                    continue;
                };
                let line = (i == j).then_some(y.line);
                for (part, a, b, side) in
                    [("asks", &x.asks, &y.asks, Side::Writers), ("answers", &x.answers, &y.answers, Side::Readers)]
                {
                    if let Some(level) = all.types(a, b) {
                        let what = format!("{part} with {b} instead of {a}");
                        let fix = "keep the message, and add a new call for the new one";
                        say(at.clone(), line, what, level, side, fix, find());
                    }
                }
                if x.streams != y.streams {
                    let what = "streams differently".to_string();
                    let fix = "keep the call, and add a new one that streams the new way";
                    say(at, line, what, Level::Breaking, Side::Both, fix, find());
                }
            }
        }
    }
    out
}
