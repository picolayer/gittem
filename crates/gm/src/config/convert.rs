//! From the old YAML files to `gittem.toml`, with their comments.

use std::collections::BTreeMap;

use serde_yaml_ng::{Mapping, Value};

/// Where something is in a file: keys, and the numbers of list entries.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Step {
    Key(String),
    Nth(usize),
}

pub(super) type At = Vec<Step>;

pub(super) fn key(k: &str) -> Step {
    Step::Key(k.into())
}

/// Marks a comment that was after a value, on its line.
const AFTER: char = '\t';

/// Settings and their comments.
#[derive(Default)]
pub(super) struct Doc {
    pub root: Mapping,
    pub comments: BTreeMap<At, Vec<String>>,
}

impl Doc {
    /// Adds an old file. `place` says where a key of it goes now; None: it has no place any more,
    /// and comments on it go to `head`.
    pub fn add(&mut self, text: &str, head: &At, place: impl Fn(&[Step]) -> Option<At>) -> Result<(), String> {
        let v: Value = serde_yaml_ng::from_str(text).map_err(|e| e.to_string())?;
        let m = match v {
            Value::Mapping(m) => m,
            Value::Null => Mapping::new(),
            _ => return Err("it isn't a set of keys".into()),
        };
        for (k, v) in m {
            let k = k.as_str().ok_or("a key isn't text")?.to_string();
            if let Some(at) = place(&[key(&k)]).filter(|_| !v.is_null()) {
                put(&mut self.root, &at, v)?;
            }
        }
        for (at, lines) in comments(text) {
            let at = place(&at).filter(|p| !p.is_empty()).unwrap_or_else(|| head.clone());
            self.comments.entry(at).or_default().extend(lines);
        }
        Ok(())
    }

    /// As TOML: the keys of `order` first, in that order.
    pub fn toml(&self, order: &[&str]) -> Result<String, String> {
        let mut w = Writer { doc: self, out: String::new(), said: Default::default(), glue: false };
        let rank = |k: &str| order.iter().position(|o| *o == k).unwrap_or(order.len());
        let mut m: Vec<(&Value, &Value)> = self.root.iter().collect();
        m.sort_by_key(|(k, _)| rank(k.as_str().unwrap_or("")));
        w.table(&vec![], &m, false)?;
        // On something that isn't there any more.
        let left: Vec<&String> =
            self.comments.iter().filter(|(at, _)| !w.said.contains(*at)).flat_map(|(_, l)| l).collect();
        for (i, l) in left.into_iter().enumerate() {
            w.out.push_str(if i == 0 { "\n" } else { "" });
            w.out.push_str(&format!("{}\n", l.trim_start_matches(AFTER)));
        }
        Ok(w.out.trim_start().to_string())
    }
}

/// Sets what is at `at`, adding to a table or a list that is there.
fn put(m: &mut Mapping, at: &[Step], v: Value) -> Result<(), String> {
    let [Step::Key(k), rest @ ..] = at else { return Err("no place for it".into()) };
    if rest.is_empty() {
        match (m.get_mut(k.as_str()), v) {
            (Some(Value::Mapping(old)), Value::Mapping(new)) => old.extend(new),
            (_, v) => {
                m.insert(k.as_str().into(), v);
            }
        }
        return Ok(());
    }
    let inner = m.entry(k.as_str().into()).or_insert_with(|| Value::Mapping(Mapping::new()));
    match inner {
        Value::Mapping(inner) => put(inner, rest, v),
        _ => Err(format!("`{k}` isn't a table")),
    }
}

/// The comments of a YAML file, by what they stand above or, marked, after.
fn comments(text: &str) -> Vec<(At, Vec<String>)> {
    let mut out: Vec<(At, Vec<String>)> = Vec::new();
    let mut waiting: Vec<String> = Vec::new();
    // What is open here: its indentation, and its step.
    let mut open: Vec<(usize, Step)> = Vec::new();
    let mut block: Option<usize> = None;
    // Where the comment after the last value starts: one right below it goes on with it.
    let mut after: Option<usize> = None;
    for line in text.lines() {
        let t = line.trim_start();
        let mut indent = line.len() - t.len();
        if let Some(b) = block {
            if t.is_empty() || indent > b {
                continue;
            }
            block = None;
        }
        if t.is_empty() || t == "---" {
            continue;
        }
        if t.starts_with('#') {
            if after == Some(indent)
                && let Some((_, lines)) = out.last_mut()
            {
                lines.push(format!("{AFTER}{}", t.trim_end()));
                continue;
            }
            after = None;
            waiting.push(t.trim_end().to_string());
            continue;
        }
        let (code, comment) = split_comment(t);
        let mut rest = code;
        while let Some(r) = rest.strip_prefix("- ").or((rest == "-").then_some("")) {
            open.retain(|(i, _)| *i <= indent);
            // A list may start as far left as its key.
            let n = match open.last() {
                Some((i, Step::Nth(n))) if *i == indent => n + 1,
                _ => 0,
            };
            if n > 0 {
                open.pop();
            }
            open.push((indent, Step::Nth(n)));
            let r = r.trim_start();
            indent += rest.len() - r.len();
            rest = r;
        }
        if let Some(k) = key_of(rest) {
            open.retain(|(i, _)| *i < indent);
            open.push((indent, key(&k)));
        } else if rest.len() == code.len() {
            // The rest of a value that goes over several lines.
            open.retain(|(i, _)| *i < indent);
        }
        if code.ends_with(['|', '>']) || ["|-", ">-", "|+", ">+"].iter().any(|e| code.ends_with(e)) {
            block = Some(line.len() - t.len());
        }
        after = comment.and_then(|c| line.rfind(c));
        waiting.extend(comment.map(|c| format!("{AFTER}{c}")));
        if !waiting.is_empty() {
            // Above the entry of a list, not above its first key.
            let mut at: At = open.iter().map(|(_, s)| s.clone()).collect();
            if t.starts_with("- ") && matches!(at.last(), Some(Step::Key(_))) && at.len() > 1 {
                at.pop();
            }
            out.push((at, std::mem::take(&mut waiting)));
        }
    }
    if !waiting.is_empty() {
        out.push((vec![], waiting));
    }
    out
}

/// A line's code, and its comment.
fn split_comment(t: &str) -> (&str, Option<&str>) {
    let mut quote = None;
    let mut before = ' ';
    for (i, c) in t.char_indices() {
        match quote {
            Some(q) if c == q && !(q == '"' && before == '\\') => quote = None,
            Some(_) => {}
            None if matches!(c, '\'' | '"') && matches!(before, ' ' | '[' | '{' | ',' | '(') => quote = Some(c),
            None if c == '#' && before.is_whitespace() && i > 0 => return (t[..i].trim_end(), Some(t[i..].trim_end())),
            None => {}
        }
        before = c;
    }
    (t.trim_end(), None)
}

fn key_of(code: &str) -> Option<String> {
    if let Some(q) = code.chars().next().filter(|c| matches!(c, '\'' | '"')) {
        let end = code[1..].find(q)? + 1;
        return code[end + 1..].trim_start().starts_with(':').then(|| code[1..end].to_string());
    }
    if code.starts_with(['{', '[']) {
        return None;
    }
    let (k, rest) = code.split_once(':')?;
    (rest.is_empty() || rest.starts_with(' ')).then(|| k.trim_end().to_string())
}

/// The longest line a list or a small table is kept on.
const WIDTH: usize = 100;

struct Writer<'a> {
    doc: &'a Doc,
    out: String,
    said: std::collections::BTreeSet<At>,
    /// A comment for the next table was just written.
    glue: bool,
}

impl Writer<'_> {
    /// The comments on `at`, and with `below` on what is in it.
    fn comment(&mut self, at: &At, below: bool) {
        for (a, lines) in &self.doc.comments {
            if (a == at || (below && a.starts_with(at))) && self.said.insert(a.clone()) {
                for l in lines {
                    self.out.push_str(&format!("{}\n", l.trim_start_matches(AFTER)));
                }
            }
        }
    }

    /// A table's own values, then the tables in it.
    fn table(&mut self, at: &At, m: &[(&Value, &Value)], in_list: bool) -> Result<(), String> {
        let mut tables = Vec::new();
        for (k, v) in m {
            let name = k.as_str().ok_or("a key isn't text")?;
            let mut here = at.clone();
            here.push(key(name));
            if v.is_null() {
                continue;
            }
            if self.is_table(&here, v, in_list) {
                tables.push((here, *v));
                continue;
            }
            let one = inline(v)?;
            // What was after the value stays there, where it fits.
            let after = match self.doc.comments.get(&here).map(Vec::as_slice) {
                Some([above @ .., last]) if last.starts_with(AFTER) && !above.iter().any(|a| a.starts_with(AFTER)) => {
                    let room = !one.contains('\n') && name.len() + one.len() + last.len() < WIDTH + 10;
                    room.then_some((above, last.trim_start_matches(AFTER)))
                }
                _ => None,
            };
            if let Some((above, _)) = after {
                above.iter().for_each(|l| self.out.push_str(&format!("{l}\n")));
                self.said.insert(here.clone());
            }
            self.comment(&here, true);
            let one = match v {
                Value::Sequence(s) if one.len() + name.len() > WIDTH => {
                    let each =
                        s.iter().map(|v| Ok(format!("  {},\n", inline(v)?))).collect::<Result<String, String>>()?;
                    format!("[\n{each}]")
                }
                _ => one,
            };
            let after = after.map_or(String::new(), |(_, c)| format!(" {c}"));
            self.out.push_str(&format!("{} = {one}{after}\n", bare(name)));
        }
        for (at, v) in tables {
            let name = at.iter().filter_map(|s| if let Step::Key(k) = s { Some(bare(k)) } else { None });
            let name = name.collect::<Vec<_>>().join(".");
            match v {
                Value::Mapping(m) => {
                    let rows: Vec<_> = m.iter().collect();
                    // A table of tables needs no line of its own.
                    let only_tables = !rows.is_empty()
                        && rows.iter().all(|(k, v)| {
                            let mut at = at.clone();
                            at.push(key(k.as_str().unwrap_or("")));
                            self.is_table(&at, v, in_list)
                        });
                    if !only_tables || self.doc.comments.contains_key(&at) {
                        self.gap();
                        self.comment(&at, false);
                        self.glue = only_tables;
                    }
                    if !only_tables {
                        self.out.push_str(&format!("[{name}]\n"));
                    }
                    self.table(&at, &rows, in_list)?;
                }
                Value::Sequence(s) => {
                    for (i, v) in s.iter().enumerate() {
                        let mut here = at.clone();
                        self.gap();
                        self.comment(&here, false);
                        here.push(Step::Nth(i));
                        self.comment(&here, false);
                        self.out.push_str(&format!("[[{name}]]\n"));
                        let Value::Mapping(m) = v else { return Err(format!("`{name}` isn't a list of tables")) };
                        self.table(&here, &m.iter().collect::<Vec<_>>(), true)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// The empty line above a table.
    fn gap(&mut self) {
        if !std::mem::take(&mut self.glue) {
            self.out.push('\n');
        }
    }

    /// Whether it gets a header of its own rather than a line in the table it is in.
    fn is_table(&self, at: &At, v: &Value, in_list: bool) -> bool {
        let deep = at.len() > 2 || in_list;
        let short = |v: &Value| inline(v).is_ok_and(|s| s.len() < WIDTH && !s.contains('\n'));
        match v {
            Value::Mapping(m) => !deep || !m.values().all(|v| !v.is_mapping()) || !short(v),
            Value::Sequence(s) => !s.is_empty() && s.iter().all(Value::is_mapping) && !(deep && s.iter().all(short)),
            _ => false,
        }
    }
}

/// A key as TOML writes it.
fn bare(k: &str) -> String {
    let plain = !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
    if plain { k.into() } else { quoted(k) }
}

/// A string as TOML writes it: one with quotes or backslashes in it (a pattern) as it is.
pub fn quoted(s: &str) -> String {
    let control = s.chars().any(|c| c.is_control() && c != '\n');
    if s.contains('\n') && !control && !s.contains("'''") && !s.ends_with('\'') {
        return format!("'''\n{s}'''");
    }
    if s.contains(['"', '\\']) && !s.contains(['\'', '\n']) && !control {
        return format!("'{s}'");
    }
    if s.contains(['"', '\\']) || s.contains('\n') || control {
        return toml::Value::String(s.into()).to_string();
    }
    format!("\"{s}\"")
}

fn inline(v: &Value) -> Result<String, String> {
    Ok(match v {
        Value::Null => return Err("a list has an empty entry".into()),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => quoted(s),
        Value::Sequence(s) => format!("[{}]", s.iter().map(inline).collect::<Result<Vec<_>, _>>()?.join(", ")),
        Value::Mapping(m) => {
            let each = m
                .iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| Ok(format!("{} = {}", bare(k.as_str().ok_or("a key isn't text")?), inline(v)?)));
            let each = each.collect::<Result<Vec<String>, String>>()?;
            if each.is_empty() { "{}".into() } else { format!("{{ {} }}", each.join(", ")) }
        }
        Value::Tagged(_) => return Err("it has a YAML tag".into()),
    })
}
