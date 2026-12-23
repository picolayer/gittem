//! A script as text gm can match on: comments blanked, and every way of putting a variable into a
//! string (`${STAGE}`, `{stage.upper()}`, `stage + "_X"`) written as `{stage}`. Line numbers stay.

use regex::{Captures, Regex};

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Lang {
    Shell,
    Python,
    Js,
}

/// A regex written in this module: a wrong one fails its tests.
pub(super) fn rx(s: &str) -> Regex {
    Regex::new(s).unwrap()
}

/// `text` without comments and docstrings, blanked so that lines stay where they are.
pub(super) fn uncomment(lang: Lang, text: &str) -> String {
    let c: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut quote) = (0, None::<char>);
    let at = |i: usize, s: &str| s.chars().enumerate().all(|(k, x)| c.get(i + k) == Some(&x));
    while i < c.len() {
        let ch = c[i];
        if let Some(q) = quote {
            out.push(ch);
            if ch == '\\' && i + 1 < c.len() && c[i + 1] != '\n' {
                i += 1;
                out.push(c[i]);
            } else if ch == q || (ch == '\n' && q != '`') {
                quote = None;
            }
            i += 1;
            continue;
        }
        let end = match lang {
            Lang::Python if at(i, "\"\"\"") || at(i, "'''") => {
                let start = out.trim_end_matches([' ', '\t']);
                let doc = start.is_empty() || start.ends_with('\n');
                let close = (i + 3..c.len()).find(|k| at(*k, &c[i..i + 3].iter().collect::<String>()));
                let end = close.map_or(c.len(), |k| k + 3);
                if !doc {
                    out.extend(&c[i..end]);
                    i = end;
                    continue;
                }
                Some(end)
            }
            Lang::Js if at(i, "/*") => Some((i + 2..c.len()).find(|k| at(*k, "*/")).map_or(c.len(), |k| k + 2)),
            Lang::Js if at(i, "//") => Some((i..c.len()).find(|k| c[*k] == '\n').unwrap_or(c.len())),
            Lang::Shell | Lang::Python
                if ch == '#' && (lang == Lang::Python || i == 0 || c[i - 1].is_whitespace() || c[i - 1] == ';') =>
            {
                Some((i..c.len()).find(|k| c[*k] == '\n').unwrap_or(c.len()))
            }
            _ => None,
        };
        if let Some(end) = end {
            out.extend(c[i..end].iter().filter(|x| **x == '\n'));
            i = end;
            continue;
        }
        if ch == '"' || ch == '\'' || (ch == '`' && lang == Lang::Js) {
            quote = Some(ch);
        }
        out.push(ch);
        i += 1;
    }
    out
}

/// Variables in strings as `{name}`, whatever the language writes.
pub(super) fn normalize(lang: Lang, text: &str) -> String {
    let all = |t: String, from: &str, to: &str| rx(from).replace_all(&t, to).into_owned();
    // A line continued with a backslash is one line; what follows moves up, so the count is kept.
    let mut t = rx(r"\\\r?\n").replace_all(text, " \u{1}").into_owned();
    match lang {
        Lang::Shell => {
            t = all(t, r"\$\{(\w+)\[[@*]\]\}", "{$1}");
            // One side of `NAME:SECRET`.
            t = all(t, r"\$\{(\w+)%%?[:=]\*\}", "{$1.0}");
            t = all(t, r"\$\{(\w+)##?\*[:=]\}", "{$1.1}");
            t = all(t, r"\$\{(\w+)(?:\^\^?|,,?|:?[-=?][^}]*)?\}", "{$1}");
            t = all(t, r"\$(\w+)", "{$1}");
            // `printf '%s=%s\n' "$name" …` and `printf 'NAME=%s\n' …`
            t = all(t, r#"\bprintf\s+["']%s=%s(?:\\n)?["']\s+["']?([\w{}.]+)["']?\s+"#, "echo $1=");
            t = all(t, r#"\bprintf\s+["'](\w+)=%s(?:\\n)?["']\s+"#, "echo $1=");
        }
        Lang::Python | Lang::Js => {
            let case = r"(?:\.(?:upper|lower|strip|toUpperCase|toLowerCase|trim)\(\))*";
            if lang == Lang::Js {
                t = all(t, &format!(r"\$\{{\s*([\w.]+?){case}\s*\}}"), "{$1}");
            }
            t = all(t, &format!(r"\{{\s*([\w.]+?){case}(?:![rs])?\s*\}}"), "{$1}");
            t = all(t, r#"\{(\w+)\[["'](\w+)["']\]\}"#, "{$1.$2}");
            t = all(t, r#""([^"\n%]*)%s([^"\n%]*)"\s*%\s*\(?([a-z_]\w*)(?:\.\w+\(\))?\)?"#, "\"$1{$3}$2\"");
            t = all(
                t,
                r#"["']([^"'\n{}]*)\{\}([^"'\n{}]*)["']\.format\(\s*([\w.]+?)(?:\.(?:upper|lower)\(\))?\s*\)"#,
                "\"$1{$3}$2\"",
            );
            let join = rx(r"\b(?:os\.path|path)\.(?:join|resolve)\(([^()\n]*)\)");
            t = join
                .replace_all(&t, |c: &Captures| {
                    let parts: Vec<String> = c[1]
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(|p| match p.trim_matches(['"', '\'', '`']) {
                            s if s != p => s.to_string(),
                            s => format!("{{{s}}}"),
                        })
                        .collect();
                    format!("\"{}\"", parts.join("/"))
                })
                .into_owned();
            t = all(t, r#"\bPath\(\s*["']([^"'\n]*)["']\s*\)"#, "\"$1\"");
            for _ in 0..4 {
                if lang == Lang::Python {
                    t = all(t, r#"["']([^"'\n]*)["']\s*/\s*f?["']([^"'\n]*)["']"#, "\"$1/$2\"");
                    t = all(t, r#"\b([A-Za-z_]\w*)\s*/\s*f?["']([^"'\n]*)["']"#, "\"{$1}/$2\"");
                }
                t = all(t, &format!(r#"\b([A-Za-z_][\w.]*?){case}\s*\+\s*f?["'`]([^"'`\n]*)["'`]"#), "\"{$1}$2\"");
                t = all(
                    t,
                    &format!(r#"["'`]([^"'`\n]*)["'`]\s*\+\s*([A-Za-z_][\w.]*?){case}([\s,;)\]}}])"#),
                    "\"$1{$2}\"$3",
                );
                t = all(t, r#""([^"\n]*)"\s*\+\s*"([^"\n]*)""#, "\"$1$2\"");
            }
        }
    }
    // The lines taken out above, given back at the end of the line they joined.
    let mut out = String::with_capacity(t.len());
    let mut owed = 0;
    for ch in t.chars() {
        match ch {
            '\u{1}' => owed += 1,
            '\n' => {
                out.extend(std::iter::repeat_n('\n', owed + 1));
                owed = 0;
            }
            c => out.push(c),
        }
    }
    out
}

/// Where the bracket opened at `open` closes, quotes respected.
pub(super) fn close(t: &str, open: usize) -> Option<usize> {
    let (mut depth, mut quote, mut skip) = (0usize, None::<u8>, false);
    for (i, b) in t.bytes().enumerate().skip(open) {
        if skip {
            skip = false;
            continue;
        }
        match (quote, b) {
            (_, b'\\') => skip = true,
            (Some(q), b) if b == q || (b == b'\n' && q != b'`') => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'' | b'`') => quote = Some(b),
            (None, b'(' | b'[' | b'{') => depth += 1,
            (None, b')' | b']' | b'}') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// The pieces of `t` between commas that aren't inside brackets or quotes.
pub(super) fn split(t: &str) -> Vec<&str> {
    let (mut out, mut start, mut depth, mut quote) = (Vec::new(), 0, 0i32, None::<u8>);
    for (i, b) in t.bytes().enumerate() {
        match (quote, b) {
            (Some(q), b) if b == q => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'' | b'`') => quote = Some(b),
            (None, b'(' | b'[' | b'{') => depth += 1,
            (None, b')' | b']' | b'}') => depth -= 1,
            (None, b',') if depth == 0 => {
                out.push(&t[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&t[start..]);
    out.into_iter().map(str::trim).filter(|s| !s.is_empty()).collect()
}

/// A list or mapping of names written out in a script.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Lit {
    Str(String),
    List(Vec<Lit>),
    Map(Vec<(String, Lit)>),
}

impl Lit {
    /// `t` when it is only strings, lists and mappings (a trailing call or name makes it none).
    pub fn parse(t: &str) -> Option<Lit> {
        let t = t.trim();
        let first = t.chars().next()?;
        if matches!(first, '"' | '\'' | '`') {
            let inner = t.strip_prefix(first)?.strip_suffix(first)?;
            return (!inner.contains(first)).then(|| Lit::Str(inner.into()));
        }
        if !matches!(first, '[' | '(' | '{') || close(t, 0)? + 1 != t.len() {
            return None;
        }
        let items = split(&t[1..t.len() - 1]);
        if first != '{' {
            return items.into_iter().map(Lit::parse).collect::<Option<_>>().map(Lit::List);
        }
        let pair = |i: &str| {
            let c = rx(r#"^["'`]?([^"'`:]+?)["'`]?\s*:\s*"#).captures(i)?;
            Some((c[1].to_string(), Lit::parse(&i[c[0].len()..])?))
        };
        if items.iter().all(|i| Lit::parse(i).is_some()) {
            return items.into_iter().map(Lit::parse).collect::<Option<_>>().map(Lit::List);
        }
        items.into_iter().map(pair).collect::<Option<_>>().map(Lit::Map)
    }

    /// What a loop over it binds, one row per turn. `pairs`: over its entries.
    pub fn rows(&self, pairs: bool) -> Vec<Vec<Lit>> {
        match self {
            Lit::List(l) => l
                .iter()
                .map(|i| match i {
                    Lit::List(parts) if pairs => parts.clone(),
                    i => vec![i.clone()],
                })
                .collect(),
            Lit::Map(m) if pairs => m.iter().map(|(k, v)| vec![Lit::Str(k.clone()), v.clone()]).collect(),
            Lit::Map(m) => m.iter().map(|(k, _)| vec![Lit::Str(k.clone())]).collect(),
            Lit::Str(_) => Vec::new(),
        }
    }

    /// `path` inside it: a field, or `0` / `1` for the sides of `NAME:SECRET`.
    pub fn field(&self, path: &str) -> Option<String> {
        match (self, path) {
            (Lit::Str(s), "") => Some(s.clone()),
            (Lit::Str(s), "0" | "1") => {
                let (a, b) = s.split_once([':', '='])?;
                Some(if path == "0" { a } else { b }.to_string())
            }
            (Lit::Map(m), f) => m.iter().find(|(k, _)| k == f).and_then(|(_, v)| v.field("")),
            (Lit::List(l), f) => l.get(f.parse::<usize>().ok()?)?.field(""),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_look_the_same_in_every_language() {
        let sh = |s: &str| normalize(Lang::Shell, s);
        assert_eq!(sh(r#""${STAGE^^}_KEY" $n ${1:-dev} "${NAMES[@]}""#), r#""{STAGE}_KEY" {n} {1} "{NAMES}""#);
        assert_eq!(sh("a \\\n  b\nc"), "a    b\n\nc");
        let py = |s: &str| normalize(Lang::Python, s);
        assert_eq!(py(r#"f"{stage.upper()}_KEY""#), r#"f"{stage}_KEY""#);
        assert_eq!(py(r#"stage.upper() + "_" + name)"#), r#""{stage}_{name}")"#);
        assert_eq!(py(r#""%s_KEY" % stage"#), r#""{stage}_KEY""#);
        assert_eq!(py(r#""{}_KEY".format(stage)"#), r#""{stage}_KEY""#);
        assert_eq!(py(r#"ROOT / "web" / ".env""#), r#""{ROOT}/web/.env""#);
        let js = |s: &str| normalize(Lang::Js, s);
        assert_eq!(js("`${stage.toUpperCase()}_${name}`"), "`{stage}_{name}`");
        assert_eq!(js(r#"path.join(__dirname, "web", ".env")"#), r#""{__dirname}/web/.env""#);
    }

    #[test]
    fn comments_go_and_lines_stay() {
        assert_eq!(uncomment(Lang::Shell, "a # b\nc=\"#1\"\n"), "a \nc=\"#1\"\n");
        assert_eq!(uncomment(Lang::Python, "\"\"\"doc\nmore\"\"\"\nx = '#'\n"), "\n\nx = '#'\n");
        assert_eq!(uncomment(Lang::Js, "u = 'http://x' // y\n/* a\nb */z"), "u = 'http://x' \n\nz");
    }

    #[test]
    fn literals() {
        let l = Lit::parse(r#"{ "web/.env": ["A", "B"], api: { X: "Y" } }"#).unwrap();
        assert_eq!(l.rows(true).len(), 2);
        assert!(Lit::parse(r#"["A", get("B")]"#).is_none());
        assert_eq!(Lit::parse(r#"("A", "B",)"#), Some(Lit::List(vec![Lit::Str("A".into()), Lit::Str("B".into())])));
        assert_eq!(Lit::Str("A:B".into()).field("1").as_deref(), Some("B"));
    }
}
