//! Small edits to a JSON settings file as text, so its comments, order and layout stay. Comments
//! and trailing commas are allowed, as Claude Code and editors allow them.

use anyhow::{Result, bail};
use serde_json::Value;

/// Where a value is in the text, with its key when it is an object's.
struct Part {
    key: Option<String>,
    start: usize,
    value: usize,
    end: usize,
}

/// The values directly in the object or array at `open`, where it closes, and whether a comma
/// follows the last one.
struct Inside {
    parts: Vec<Part>,
    close: usize,
    comma: Option<usize>,
}

/// The settings a text with comments holds.
pub(super) fn parse(text: &str) -> Result<Value> {
    if text.trim().is_empty() {
        return Ok(serde_json::json!({}));
    }
    let b = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let next = blank(b, i);
        if next > i {
            out.push(b' ');
            i = next;
        } else if b[i] == b'"' {
            let end = string(b, i)?;
            out.extend(&b[i..end]);
            i = end;
        } else {
            // A comma with nothing after it but the end of the list.
            let last = b[i] == b',' && matches!(b.get(blank(b, i + 1)), Some(b'}' | b']'));
            out.push(if last { b' ' } else { b[i] });
            i += 1;
        }
    }
    Ok(serde_json::from_slice(&out)?)
}

/// Past whitespace and comments.
fn blank(b: &[u8], mut i: usize) -> usize {
    loop {
        match b.get(i) {
            Some(c) if c.is_ascii_whitespace() => i += 1,
            Some(b'/') if b.get(i + 1) == Some(&b'/') => {
                i += b[i..].iter().position(|c| *c == b'\n').unwrap_or(b.len() - i);
            }
            Some(b'/') if b.get(i + 1) == Some(&b'*') => {
                i = b[i + 2..].windows(2).position(|w| w == b"*/").map_or(b.len(), |n| i + n + 4);
            }
            _ => return i,
        }
    }
}

/// Past the string that starts at `i`.
fn string(b: &[u8], i: usize) -> Result<usize> {
    let mut j = i + 1;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'"' => return Ok(j + 1),
            _ => j += 1,
        }
    }
    bail!("a string doesn't end")
}

/// Past the value that starts at `i`.
fn value(b: &[u8], i: usize) -> Result<usize> {
    match b.get(i) {
        Some(b'"') => string(b, i),
        Some(b'{' | b'[') => Ok(inside(b, i)?.close + 1),
        Some(_) => {
            Ok(i + b[i..].iter().position(|c| c.is_ascii_whitespace() || b",]}/".contains(c)).unwrap_or(b.len() - i))
        }
        None => bail!("it ends too early"),
    }
}

fn inside(b: &[u8], open: usize) -> Result<Inside> {
    let object = b[open] == b'{';
    let mut out = Inside { parts: Vec::new(), close: 0, comma: None };
    let mut i = open + 1;
    loop {
        i = blank(b, i);
        match b.get(i) {
            Some(b'}' | b']') => {
                out.close = i;
                return Ok(out);
            }
            Some(b',') => {
                out.comma = Some(i);
                i += 1;
                continue;
            }
            None => bail!("it ends too early"),
            _ => {}
        }
        let start = i;
        let mut key = None;
        if object {
            let end = string(b, i)?;
            key = Some(serde_json::from_slice(&b[i..end])?);
            i = blank(b, end);
            if b.get(i) != Some(&b':') {
                bail!("a key has no value");
            }
            i = blank(b, i + 1);
        }
        let end = value(b, i)?;
        if end == i {
            bail!("unexpected `{}`", b[i] as char);
        }
        out.parts.push(Part { key, start, value: i, end });
        out.comma = None;
        i = end;
    }
}

/// The indentation of the line `at` is on, when only whitespace is before it.
fn indent(text: &str, at: usize) -> Option<&str> {
    let line = &text[text[..at].rfind('\n').map_or(0, |n| n + 1)..at];
    line.chars().all(|c| c == ' ' || c == '\t').then_some(line)
}

/// Add `items`, each a piece of JSON, at the end of the object or array at `open`.
fn append(text: &str, open: usize, items: &[String]) -> Result<String> {
    let all = inside(text.as_bytes(), open)?;
    let (at, glue, tail) = match all.parts.last() {
        Some(last) => {
            let comma = if all.comma.is_some() { "" } else { "," };
            let at = all.comma.map_or(last.end, |c| c + 1);
            match indent(text, last.start) {
                Some(i) => (at, format!("{comma}\n{i}"), String::new()),
                None => (at, format!("{comma} "), String::new()),
            }
        }
        None => {
            let line = text[..open].rfind('\n').map_or(0, |n| n + 1);
            let outer: String = text[line..open].chars().take_while(|c| *c == ' ' || *c == '\t').collect();
            let step = if outer.starts_with('\t') { "\t" } else { "  " };
            // What is in it already (a comment) stays where it is.
            let at = text[..all.close].trim_end().len();
            (at, format!("\n{outer}{step}"), format!("\n{outer}"))
        }
    };
    let list = items.join(&format!(",{}", glue.trim_start_matches(',')));
    let rest = if tail.is_empty() { &text[at..] } else { &text[all.close..] };
    Ok(format!("{}{glue}{list}{tail}{rest}", &text[..at]))
}

/// The object's or array's place for `path`, as far as it exists, and how many keys that is.
fn find(text: &str, path: &[&str]) -> Result<(usize, usize)> {
    let b = text.as_bytes();
    let mut at = blank(b, 0);
    for (n, key) in path.iter().enumerate() {
        if b.get(at) != Some(&b'{') {
            bail!("`{}` isn't an object", path[..n].join("."));
        }
        match inside(b, at)?.parts.into_iter().rev().find(|p| p.key.as_deref() == Some(*key)) {
            Some(p) => at = p.value,
            None => return Ok((at, n)),
        }
    }
    Ok((at, path.len()))
}

/// `text` with `items` added to the list at `path`, which is made when it is missing, and how
/// many of the path's keys were there before.
pub(super) fn add(text: &str, path: &[&str], items: &[String]) -> Result<(String, usize)> {
    let text = if text.trim().is_empty() { "{}\n" } else { text };
    let quoted: Vec<String> = items.iter().map(|i| Value::from(i.as_str()).to_string()).collect();
    let (_, had) = find(text, path)?;
    let mut out = text.to_string();
    for (n, key) in path.iter().enumerate().skip(had) {
        let (at, _) = find(&out, &path[..n])?;
        let empty = if n + 1 == path.len() { "[]" } else { "{}" };
        out = append(&out, at, &[format!("{}: {empty}", Value::from(*key))])?;
    }
    let (at, _) = find(&out, path)?;
    if out.as_bytes().get(at) != Some(&b'[') {
        bail!("`{}` isn't a list", path.join("."));
    }
    Ok((append(&out, at, &quoted)?, had))
}

/// `text` without the parts of the object or array at `open` that `gone` picks.
fn cut(text: &str, open: usize, gone: impl Fn(&str, Option<&str>) -> bool) -> Result<String> {
    let mut out = text.to_string();
    loop {
        let all = inside(out.as_bytes(), open)?;
        let is = |p: &Part| gone(&out[p.value..p.end], p.key.as_deref());
        let Some(n) = all.parts.iter().position(is) else { return Ok(out) };
        let (from, to) = match (n.checked_sub(1), all.parts.get(n + 1)) {
            // From the end of the one before, whose comma goes too, to the end of this one.
            (Some(before), _) => (all.parts[before].end, all.parts[n].end),
            (None, Some(next)) => (all.parts[n].start, next.start),
            (None, None) => (open + 1, all.close),
        };
        // A comment between them is the user's.
        let kept = if n > 0 { comments(&out[from..all.parts[n].start]) } else { String::new() };
        out = format!("{}{kept}{}", &out[..from], &out[to..]);
    }
}

/// What is between two values without its comma, when a comment is in it.
fn comments(between: &str) -> String {
    let b = between.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_whitespace() {
        i += 1;
    }
    let rest = if b.get(i) == Some(&b',') { format!("{}{}", &between[..i], &between[i + 1..]) } else { between.into() };
    if rest.contains('/') { rest.trim_end().to_string() } else { String::new() }
}

/// `text` without `items` in the list at `path`, and without the keys of the path past the
/// first `had` when nothing else is in them.
pub(super) fn remove(text: &str, path: &[&str], items: &[String], had: usize) -> Result<String> {
    let (at, n) = find(text, path)?;
    if n < path.len() || text.as_bytes().get(at) != Some(&b'[') {
        return Ok(text.to_string());
    }
    let ours = |v: &str| serde_json::from_str::<String>(v).is_ok_and(|v| items.contains(&v));
    let mut out = cut(text, at, |v, _| ours(v))?;
    for n in (had..path.len()).rev() {
        let (at, _) = find(&out, &path[..=n])?;
        let all = inside(out.as_bytes(), at)?;
        if !all.parts.is_empty() || blank(out.as_bytes(), at + 1) != all.close || out[at..all.close].contains('/') {
            break;
        }
        let (parent, _) = find(&out, &path[..n])?;
        out = cut(&out, parent, |_, k| k == Some(path[n]))?;
    }
    Ok(out)
}
