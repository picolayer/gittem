//! Reading one migration: what it's called, and what it comes after.

use std::sync::LazyLock;

use regex::Regex;

use super::{Around, Migration, Sql, Tool};

/// `revision = "…"` and its like at the top level, with or without a type.
static ASSIGNED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(revision|down_revision|branch_labels)\s*(?::[^=\n]+)?=\s*").unwrap());
static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[uUrR]?(?:"([^"\n]*)"|'([^'\n]*)')"#).unwrap());
static DJANGO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^class\s+Migration\s*\(").unwrap());
/// `dependencies = [` and `replaces = [` in the class body.
static DJANGO_LIST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s+(dependencies|replaces)\s*(?::[^=\n]+)?=\s*").unwrap());
static PAIR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[\(\[]\s*["']([^"'\n]+)["']\s*,\s*["']([^"'\n]+)["']\s*,?\s*[\)\]]"#).unwrap());
static FLYWAY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^V(\d+(?:[._]\d+)*)__(.*)\.sql$").unwrap());
static NUMBERED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\d+)[_\-.](.*)\.(?:sql|go)$").unwrap());
/// A date with separators, perhaps with a time: `2026-12-20-isbn.sql`, `2026_12_20_093000_isbn.sql`.
static DATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d{4}[-_.](?:0[1-9]|1[0-2])[-_.](?:0[1-9]|[12]\d|3[01]))([-_.T ](?:[01]\d|2[0-3])[-_.:]?[0-5]\d(?:[-_.:]?[0-5]\d)?Z?)?[-_.](.*)\.sql$").unwrap()
});
/// What isn't part of a SQL migration's title: its direction.
static DIRECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:^|[._\-])(?:up|down|do|undo|rollback|revert)$").unwrap());

pub fn parse(path: &str, text: &str, around: &Around) -> Option<Migration> {
    if !path.ends_with(".py") {
        return sql(path, sql_tool(path, text, around)?);
    }
    if text.contains("down_revision") {
        // The environment is the folder with env.py; without one in sight, the file's own.
        let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
        let mut up = Some(dir);
        let mut envs = Vec::new();
        while let Some(d) = up {
            envs.push(if d.is_empty() { "env.py".to_string() } else { format!("{d}/env.py") });
            up = if d.is_empty() { None } else { Some(d.rsplit_once('/').map_or("", |(p, _)| p)) };
        }
        let env = around.first(&envs);
        let history = env.as_deref().map_or(dir, |e| e.rsplit_once('/').map_or("", |(d, _)| d));
        return alembic(path, text, history);
    }
    django(path, text)
}

/// The strings of the Python value `text` starts with: a string, `None`, or a bracketed list of
/// strings. None when it's anything else (a name, a call), which can't be known from here.
fn strings(text: &str) -> Option<Vec<String>> {
    let all = |t: &str| -> Vec<String> {
        QUOTED
            .captures_iter(t)
            .map(|c| c.get(1).or(c.get(2)).map_or(String::new(), |m| m.as_str().to_string()))
            .collect()
    };
    match text.as_bytes().first()? {
        b'(' | b'[' | b'{' => {
            let inner = bracketed(text)?;
            let plain = QUOTED.replace_all(&inner, "");
            plain.chars().all(|c| c.is_whitespace() || "()[]{},".contains(c)).then(|| all(&inner))
        }
        b'"' | b'\'' | b'u' | b'U' | b'r' | b'R' => {
            let m = QUOTED.find(text).filter(|m| m.start() == 0)?;
            Some(all(m.as_str()))
        }
        _ => text.starts_with("None").then(Vec::new),
    }
}

/// From an opening bracket to the one that closes it, without comments.
fn bracketed(text: &str) -> Option<String> {
    let (mut depth, mut quote, mut comment) = (0usize, None, false);
    let mut out = String::new();
    for c in text.chars() {
        if comment {
            comment = c != '\n';
            continue;
        }
        match (quote, c) {
            (Some(q), _) if c == q || c == '\n' => quote = None,
            (Some(_), _) => {}
            (None, '#') => {
                comment = true;
                continue;
            }
            (None, '"' | '\'') => quote = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth = depth.checked_sub(1)?,
            _ => {}
        }
        out.push(c);
        if depth == 0 {
            return Some(out);
        }
    }
    None
}

pub fn alembic(path: &str, text: &str, history: &str) -> Option<Migration> {
    let (mut id, mut after, mut labelled) = (None, None, false);
    for c in ASSIGNED.captures_iter(text) {
        let value = strings(&text[c.get(0)?.end()..]);
        match &c[1] {
            "revision" => id = value?.into_iter().next(),
            "down_revision" => after = Some(value?),
            // A label computed somewhere is still a label.
            _ => labelled = value.is_none_or(|v| !v.is_empty()),
        }
    }
    Some(Migration {
        tool: Tool::Alembic,
        history: history.to_string(),
        path: path.to_string(),
        id: id?,
        number: None,
        title: String::new(),
        after: after?.into_iter().map(|r| (String::new(), r)).collect(),
        labelled,
        replaces: false,
    })
}

pub fn django(path: &str, text: &str) -> Option<Migration> {
    let class = DJANGO.find(text)?;
    let (dir, file) = path.rsplit_once('/')?;
    let body = &text[class.end()..];
    let (mut after, mut replaces) = (Vec::new(), false);
    for c in DJANGO_LIST.captures_iter(body) {
        let Some(list) = bracketed(&body[c.get(0)?.end()..]) else { continue };
        let pairs = PAIR.captures_iter(&list[1..]).map(|p| (p[1].to_string(), p[2].to_string()));
        match &c[1] {
            "replaces" => replaces = pairs.count() > 0,
            _ => after.extend(pairs),
        }
    }
    let name = file.strip_suffix(".py")?;
    let number = name.split('_').next().filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    Some(Migration {
        tool: Tool::Django,
        history: dir.to_string(),
        path: path.to_string(),
        id: name.to_string(),
        number: number.map(String::from),
        title: String::new(),
        after,
        labelled: false,
        replaces,
    })
}

/// The number in a SQL migration's file name, and the rest of it.
pub fn number(file: &str) -> Option<(String, String)> {
    let c = FLYWAY.captures(file).or_else(|| NUMBERED.captures(file))?;
    Some((c[1].to_string(), titled(&c[2])))
}

/// A SQL migration's title, without its direction.
fn titled(rest: &str) -> String {
    rest[..DIRECTION.find(rest).map_or(rest.len(), |d| d.start())].to_string()
}

/// The date and time in a SQL migration's file name as written, what it is in the order, and the
/// title. A day may have several migrations, so without a time the title is part of what it is.
fn dated(file: &str) -> Option<(String, String, String)> {
    let c = DATED.captures(file)?;
    let title = titled(&c[3]);
    let time = c.get(2).map_or("", |t| t.as_str());
    let digits: String = c[1].chars().chain(time.chars()).filter(char::is_ascii_digit).collect();
    let id = if time.is_empty() { format!("{digits}.{title}") } else { digits };
    Some((format!("{}{time}", &c[1]), id, title))
}

pub fn sql(path: &str, tool: Sql) -> Option<Migration> {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    // goose, golang-migrate and Supabase read digits up to the first `_`: a date in parts is a
    // number to them.
    let date = if tool == Sql::Plain { dated(file) } else { None };
    let (number, id, title) = match date {
        Some(d) => d,
        None => {
            let (number, title) = number(file)?;
            (number.clone(), place(&number), title)
        }
    };
    Some(Migration {
        tool: Tool::Sql(tool),
        history: dir.to_string(),
        path: path.to_string(),
        id,
        number: Some(number),
        title,
        after: vec![],
        labelled: false,
        replaces: false,
    })
}

/// A number without what doesn't change its place in the order.
fn place(number: &str) -> String {
    // 007 and 7 are the same place in the order, and so are 1_2 and 1.2.
    let part = |p: &str| match p.trim_start_matches('0') {
        "" => "0".to_string(),
        n => n.to_string(),
    };
    number.split(['.', '_']).map(part).collect::<Vec<_>>().join(".")
}

/// Whether numbered SQL files in this folder are migrations, and what runs them. The tools that
/// mind the order are told apart by what only they write.
fn sql_tool(path: &str, text: &str, around: &Around) -> Option<Sql> {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let late_is_fine = |pattern| {
        around.says(
            pattern,
            &["*.conf", "*.toml", "*.yml", "*.yaml", "*.properties", "*.gradle*", "*.xml", "*.go", "*Makefile", "*.sh"],
        )
    };
    if FLYWAY.is_match(file) {
        return Some(if late_is_fine(r"out-?of-?order\W+true") { Sql::Plain } else { Sql::Flyway });
    }
    if around.first(&[format!("{dir}/meta/_journal.json")]).is_some() {
        return Some(Sql::Drizzle);
    }
    if !dir.to_ascii_lowercase().split('/').any(|d| d.contains("migrat")) {
        return None;
    }
    if text.contains("-- +goose") || text.contains("pressly/goose") {
        return Some(if late_is_fine("allow-?missing") { Sql::Plain } else { Sql::Goose });
    }
    if file.ends_with(".go") {
        // A Go file with a number isn't a migration unless goose says so.
        return None;
    }
    if dir.ends_with("supabase/migrations") {
        return Some(Sql::Supabase);
    }
    if (file.ends_with(".up.sql") || file.ends_with(".down.sql"))
        && around.says("golang-migrate/migrate", &["go.mod", "*/go.mod"])
    {
        return Some(Sql::GolangMigrate);
    }
    Some(Sql::Plain)
}
