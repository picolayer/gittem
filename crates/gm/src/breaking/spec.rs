//! OpenAPI (2, 3.0, 3.1), AsyncAPI and JSON Schema files: read, and compared operation by
//! operation. A renamed component, a renamed path parameter or a prefix that moved from the path
//! to the server changes nothing for a caller, so none is reported.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::schema::{Compare, Doc};
use super::{Change, Find, Format, Level, Side, line_of, unstable};

const METHODS: [&str; 8] = ["get", "put", "post", "delete", "patch", "head", "options", "trace"];

/// YAML as JSON, with merge keys applied and number keys (`200:`) as text.
fn yaml(text: &str) -> Option<Value> {
    use serde_yaml_ng::Value as Y;
    fn to_json(y: Y) -> Value {
        match y {
            Y::Null => Value::Null,
            Y::Bool(b) => Value::Bool(b),
            Y::Number(n) => n.as_i64().map(Value::from).or_else(|| n.as_f64().map(Value::from)).unwrap_or(Value::Null),
            Y::String(s) => Value::String(s),
            Y::Sequence(s) => Value::Array(s.into_iter().map(to_json).collect()),
            Y::Tagged(t) => to_json(t.value),
            Y::Mapping(m) => Value::Object(
                m.into_iter()
                    .filter_map(|(k, v)| {
                        let k = match to_json(k) {
                            Value::String(s) => s,
                            k @ (Value::Number(_) | Value::Bool(_)) => k.to_string(),
                            _ => return None,
                        };
                        Some((k, to_json(v)))
                    })
                    .collect::<Map<_, _>>(),
            ),
        }
    }
    let mut y: Y = serde_yaml_ng::from_str(text).ok()?;
    y.apply_merge().ok()?;
    Some(to_json(y))
}

/// Which contract a JSON or YAML file holds, told from its text before it's parsed.
pub fn format(path: &str, text: &str) -> Option<Format> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    let key = |k: &str| match ext.as_str() {
        "json" => text.contains(&format!("\"{k}\"")),
        _ => text.lines().any(|l| {
            l.strip_prefix(k).or_else(|| l.strip_prefix(&format!("\"{k}\""))).is_some_and(|r| r.starts_with(':'))
        }),
    };
    match ext.as_str() {
        "json" | "yaml" | "yml" => {}
        _ => return None,
    }
    if (key("openapi") || key("swagger")) && key("paths") {
        Some(Format::OpenApi)
    } else if key("asyncapi") && key("channels") {
        Some(Format::AsyncApi)
    } else if text.contains("json-schema.org/") && key("$schema") {
        Some(Format::JsonSchema)
    } else {
        None
    }
}

/// The document, when it is what its text looked like: a `$schema` that only names the schema a
/// file follows, or an `openapi` that is some tool's setting, is no contract.
pub fn parse(path: &str, text: &str, format: Format) -> Option<Doc> {
    let root = if path.ends_with(".json") { serde_json::from_str(text).ok()? } else { yaml(text)? };
    let ok = match format {
        Format::OpenApi => (root["openapi"].is_string() || root["swagger"].is_string()) && root["paths"].is_object(),
        Format::AsyncApi => root["asyncapi"].is_string() && root["channels"].is_object(),
        _ => root["$schema"].as_str().is_some_and(|s| s.contains("json-schema.org/")),
    };
    ok.then_some(Doc { root })
}

/// How many operations, messages or fields the document describes.
pub fn size(doc: &Doc, format: Format) -> usize {
    match format {
        Format::OpenApi => operations(doc).len(),
        Format::AsyncApi => messages(doc).len(),
        _ => doc.root["properties"].as_object().map_or(0, Map::len),
    }
}

struct Param<'a> {
    required: bool,
    default: bool,
    schema: &'a Value,
}

struct Op<'a> {
    method: &'a str,
    /// As written, with the server's prefix.
    path: String,
    /// (where, name): the name of a path parameter is its position.
    params: BTreeMap<(String, String), Param<'a>>,
    /// The request's content by media type, and whether it's required.
    body: Option<(bool, BTreeMap<String, &'a Value>)>,
    responses: BTreeMap<String, BTreeMap<String, &'a Value>>,
    id: Option<&'a str>,
    deprecated: bool,
    unstable: bool,
}

/// The path with its parameters blanked, whatever they are called.
pub fn blank(path: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in path.chars() {
        match c {
            '{' => {
                depth += 1;
                out.push_str("{}");
            }
            '}' => depth -= 1,
            c if depth <= 0 => out.push(c),
            _ => {}
        }
    }
    let t = out.trim_end_matches('/');
    if t.is_empty() { "/".into() } else { t.into() }
}

fn prefix(root: &Value) -> String {
    let url = match root["basePath"].as_str() {
        Some(b) => b,
        None => root["servers"][0]["url"].as_str().unwrap_or(""),
    };
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.find('/').map_or("", |i| &rest[i..]),
        None => url,
    };
    // A server given by a variable says nothing about the path.
    let path = path.trim_end_matches('/');
    if path.starts_with('/') && !path.contains('{') { path.to_string() } else { String::new() }
}

fn media(content: &Value) -> BTreeMap<String, &Value> {
    let of = |t: &String| t.split(';').next().unwrap_or(t).trim().to_ascii_lowercase();
    content.as_object().into_iter().flatten().map(|(t, m)| (of(t), &m["schema"])).collect()
}

fn operations(doc: &Doc) -> Vec<Op<'_>> {
    let root = &doc.root;
    let two = root["swagger"].is_string();
    let prefix = prefix(root);
    let mut out = Vec::new();
    for (path, item) in root["paths"].as_object().into_iter().flatten() {
        let Some((item, _)) = doc.follow(item) else { continue };
        for method in METHODS {
            let Some(op) = item.get(method).filter(|o| o.is_object()) else { continue };
            let mut params = BTreeMap::new();
            let mut body = None;
            let shared = item["parameters"].as_array().into_iter().flatten();
            for p in shared.chain(op["parameters"].as_array().into_iter().flatten()) {
                let Some((p, _)) = doc.follow(p) else { continue };
                let (Some(name), Some(place)) = (p["name"].as_str(), p["in"].as_str()) else { continue };
                let required = p["required"] == true;
                if place == "body" {
                    body = Some((required, BTreeMap::from([("*/*".to_string(), &p["schema"])])));
                    continue;
                }
                // OpenAPI 2 writes the type on the parameter itself.
                let schema = if two { p } else { p.get("schema").unwrap_or(&Value::Null) };
                let default = p.get("default").is_some() || schema.get("default").is_some_and(|d| !d.is_null());
                let key = match place {
                    "path" => {
                        let at = path.find(&format!("{{{name}}}")).map_or(0, |i| path[..i].matches('{').count());
                        ("path".to_string(), at.to_string())
                    }
                    "header" => ("header".to_string(), name.to_ascii_lowercase()),
                    _ => (place.to_string(), name.to_string()),
                };
                params.insert(key, Param { required, default, schema });
            }
            if let Some((b, _)) = op.get("requestBody").and_then(|b| doc.follow(b)) {
                body = Some((b["required"] == true, media(&b["content"])));
            }
            let mut responses = BTreeMap::new();
            for (code, r) in op["responses"].as_object().into_iter().flatten() {
                let Some((r, _)) = doc.follow(r) else { continue };
                let content = match r.get("schema").filter(|_| two) {
                    Some(s) => BTreeMap::from([("*/*".to_string(), s)]),
                    None => media(&r["content"]),
                };
                responses.insert(code.clone(), content);
            }
            out.push(Op {
                method,
                path: format!("{prefix}{path}"),
                params,
                body,
                responses,
                id: op["operationId"].as_str(),
                deprecated: op["deprecated"] == true,
                unstable: may_change(op) || may_change(item) || unstable(path),
            });
        }
    }
    out
}

/// Whether an operation says it can still change: `x-stability-level: beta`, `x-acme-state: Internal`.
fn may_change(op: &Value) -> bool {
    op.as_object().into_iter().flatten().filter(|(k, _)| k.starts_with("x-")).any(|(_, v)| {
        let v = v.as_str().unwrap_or("").to_ascii_lowercase();
        matches!(v.as_str(), "alpha" | "beta" | "experimental" | "internal" | "draft" | "development" | "unstable")
    })
}

fn show(op: &Op) -> String {
    format!("{} {}", op.method.to_ascii_uppercase(), op.path)
}

/// The media type of `b` that stands for `t` in the other version.
fn matching<'a, 'b>(t: &str, b: &'b BTreeMap<String, &'a Value>) -> Option<&'b &'a Value> {
    b.get(t).or_else(|| b.get("*/*")).or_else(|| if t == "*/*" { b.values().next() } else { None })
}

struct Out<'a> {
    file: &'a str,
    text: &'a str,
    found: Vec<Change>,
}

impl Out<'_> {
    fn op(&mut self, op: &Op, what: String, level: Level, side: Side, fix: &str) -> &mut Change {
        let mut c = Change::new(self.file, Format::OpenApi, show(op), what, side, fix);
        c.level = if op.unstable { Level::Unclear } else { level };
        c.line = line_of(self.text, op.path.trim_start_matches('/')).or_else(|| self.near(&op.path));
        c.find = Find::Route {
            method: op.method.to_ascii_uppercase(),
            path: op.path.clone(),
            shared: true,
            id: op.id.map(String::from),
        };
        self.found.push(c);
        self.found.last_mut().expect("just pushed")
    }

    /// The line of a path written without its prefix.
    fn near(&self, path: &str) -> Option<usize> {
        let mut rest = path;
        while let Some(i) = rest[1..].find('/') {
            rest = &rest[i + 1..];
            if let Some(l) = line_of(self.text, rest) {
                return Some(l);
            }
        }
        None
    }
}

pub fn openapi(file: &str, old: &Doc, new: &Doc, text: &str) -> Vec<Change> {
    let (before, after) = (operations(old), operations(new));
    // A changed server prefix alone is a setting of the environment, not of the API.
    let bare = |op: &Op, doc: &Doc| blank(op.path.strip_prefix(&prefix(&doc.root)).unwrap_or(&op.path));
    let mut cmp = Compare::new(old, new);
    let mut out = Out { file, text, found: vec![] };
    let mut unstable_ops = BTreeSet::new();
    let kept: Vec<Option<usize>> = before
        .iter()
        .map(|a| {
            let want = blank(&a.path);
            after.iter().position(|b| b.method == a.method && blank(&b.path) == want).or_else(|| {
                let want = bare(a, old);
                after.iter().position(|b| b.method == a.method && bare(b, new) == want)
            })
        })
        .collect();
    let fresh: Vec<usize> = (0..after.len()).filter(|i| !kept.contains(&Some(*i))).collect();
    for (a, b) in before.iter().zip(&kept) {
        let Some(b) = b.map(|i| &after[i]) else {
            let here =
                fresh.iter().map(|i| &after[*i]).filter(|b| blank(&b.path) == blank(&a.path)).collect::<Vec<_>>();
            let moved = a.id.and_then(|id| fresh.iter().map(|i| &after[*i]).find(|b| b.id == Some(id)));
            let what = match (here.as_slice(), moved) {
                ([b], _) => format!("method changed to {}", b.method.to_ascii_uppercase()),
                (_, Some(b)) => format!("moved to `{}`", show(b)),
                _ if a.deprecated => "removed (it was deprecated)".into(),
                _ => "removed".into(),
            };
            let left = after.iter().any(|b| blank(&b.path) == blank(&a.path));
            let fix =
                "keep the old operation answering next to the new one, marked `deprecated`, until callers have moved";
            let c = out.op(a, what, Level::Breaking, Side::Both, fix);
            if let Find::Route { shared, .. } = &mut c.find {
                *shared = left;
            }
            continue;
        };
        if a.unstable {
            unstable_ops.insert(show(a));
        }
        operation(&mut out, &mut cmp, a, b, old.root["swagger"].is_string() == new.root["swagger"].is_string());
    }
    // A webhook is sent by the API: its readers are the ones who break.
    for (name, hook) in old.root["webhooks"].as_object().into_iter().flatten() {
        for m in METHODS {
            let (a, b) = (&hook[m]["requestBody"]["content"], &new.root["webhooks"][name][m]["requestBody"]["content"]);
            for (t, s) in media(a) {
                if let Some(z) = matching(&t, &media(b)) {
                    cmp.add(&format!("webhook {name}"), &format!("webhook {name}"), s, z, Side::Readers);
                }
            }
        }
    }
    schemas(&mut out.found, cmp, Format::OpenApi, file, text, &unstable_ops);
    out.found
}

fn operation<'a>(out: &mut Out, cmp: &mut Compare<'a>, a: &Op<'a>, b: &Op<'a>, same_version: bool) {
    let name = show(a);
    for (key, p) in &a.params {
        match b.params.get(key) {
            Some(q) => {
                if !p.required && q.required && !q.default && key.0 != "path" {
                    let what = format!("{} parameter `{}` is now required", key.0, key.1);
                    out.op(a, what, Level::Breaking, Side::Writers, "keep it optional");
                }
                let label = if key.0 == "path" {
                    format!("{name} path parameter {}", key.1)
                } else {
                    format!("{name} parameter {}", key.1)
                };
                cmp.add(&name, &label, p.schema, q.schema, Side::Writers);
            }
            None if key.0 != "path" && same_version => {
                let what = format!("{} parameter `{}` removed: what is sent in it may be ignored", key.0, key.1);
                out.op(a, what, Level::Unclear, Side::Writers, "check that nobody relies on it");
            }
            None => {}
        }
    }
    for (key, q) in b.params.iter().filter(|(k, _)| !a.params.contains_key(*k) && k.0 != "path") {
        if q.required && !q.default && same_version {
            // The same name asked for elsewhere: a header that became a query parameter.
            let what = format!("new required {} parameter `{}`", key.0, key.1);
            out.op(a, what, Level::Breaking, Side::Writers, "make it optional, or give it a default");
        }
    }
    match (&a.body, &b.body) {
        (Some((was, x)), Some((is, y))) => {
            if !was && *is && same_version {
                out.op(
                    a,
                    "the request body is now required".into(),
                    Level::Breaking,
                    Side::Writers,
                    "keep it optional",
                );
            }
            contents(out, cmp, a, "request", x, y, Side::Writers, same_version);
        }
        (None, Some((true, _))) if same_version => {
            let what = "a request body is now required".to_string();
            out.op(a, what, Level::Breaking, Side::Writers, "make the body optional");
        }
        (Some(_), None) if same_version => {
            let what = "the request body is gone: what is sent in it may be ignored".to_string();
            out.op(a, what, Level::Unclear, Side::Writers, "check that nobody relies on it");
        }
        _ => {}
    }
    let good = |op: &Op| op.responses.keys().filter(|c| c.starts_with('2')).cloned().collect::<Vec<_>>();
    let (x, y) = (good(a), good(b));
    for code in &x {
        let other = match y.as_slice() {
            _ if y.contains(code) => code,
            // The one success that isn't in the old version.
            [one] if x.len() == 1 => one,
            _ => continue,
        };
        if other != code {
            let what = format!("answers {other} instead of {code}");
            out.op(a, what, Level::Unclear, Side::Readers, "check that callers accept any 2xx");
        }
        contents(out, cmp, a, "response", &a.responses[code], &b.responses[other], Side::Readers, same_version);
    }
    if x.is_empty()
        && let (Some(p), Some(q)) = (a.responses.get("default"), b.responses.get("default"))
    {
        contents(out, cmp, a, "response", p, q, Side::Readers, same_version);
    }
}

#[expect(clippy::too_many_arguments, reason = "both versions of one message, and where it is")]
fn contents<'a>(
    out: &mut Out,
    cmp: &mut Compare<'a>,
    op: &Op<'a>,
    part: &str,
    a: &BTreeMap<String, &'a Value>,
    b: &BTreeMap<String, &'a Value>,
    side: Side,
    same_version: bool,
) {
    let name = show(op);
    // The same schema under two media types says everything twice.
    let mut seen: Vec<&Value> = Vec::new();
    for (t, x) in a {
        match matching(t, b) {
            Some(y) if !seen.contains(x) => {
                seen.push(x);
                cmp.add(&name, &format!("{name} {part}"), x, y, side);
            }
            Some(_) => {}
            None if same_version && !b.is_empty() => {
                let now = b.keys().cloned().collect::<Vec<_>>().join(", ");
                let what = format!("the {part} is no longer `{t}` but `{now}`");
                // `application/json` written as `application/hal+json` and the like still parses.
                let json = |t: &str| t.ends_with("json");
                let level = if json(t) && b.keys().any(|k| json(k)) { Level::Unclear } else { Level::Breaking };
                out.op(op, what, level, side, "keep the old media type too");
            }
            None => {}
        }
    }
    if same_version && b.is_empty() && !a.is_empty() {
        let (what, level, fix) = if side == Side::Writers {
            let what = format!("the {part} no longer says what it holds: what is sent in it may be ignored");
            (what, Level::Unclear, "check that nobody relies on it")
        } else if a.values().all(|x| x.as_object().is_none_or(serde_json::Map::is_empty)) {
            // Its content was never described, so nobody can say what a reader loses.
            (format!("the {part} no longer has a body"), Level::Unclear, "check that nobody reads it")
        } else {
            (
                format!("the {part} no longer has a body"),
                Level::Breaking,
                "keep sending it until its readers have moved",
            )
        };
        out.op(op, what, level, side, fix);
    }
}

/// Fields of one file that got their first limit, past which they're said in one line.
const MANY_FIRST: usize = 8;

/// The differences inside schemas, as changes of the file.
fn schemas(
    out: &mut Vec<Change>,
    cmp: Compare,
    format: Format,
    file: &str,
    text: &str,
    unstable_ops: &BTreeSet<String>,
) {
    let mut found = cmp.finish();
    // A file that starts to write its limits down does it for every field at once: said once.
    let first = found.iter().filter(|(f, _)| f.first).count();
    if first > MANY_FIRST {
        let one = found.iter().position(|(f, _)| f.first).expect("counted");
        let f = &mut found[one].0;
        f.first = false;
        f.what = format!(
            "and {} more request fields got a limit or a list of values they didn't have, so values accepted before may be refused",
            first - 1
        );
        f.fix = "keep accepting what was valid; if the API always had these limits, accept this once".into();
        found.retain(|(f, _)| !f.first);
    }
    for (f, reach) in found {
        let mut c = Change::new(file, format, f.name.clone(), f.what, f.side, &f.fix);
        c.level = f.level;
        if !reach.is_empty() && reach.iter().all(|r| unstable_ops.contains(r)) {
            c.level = Level::Unclear;
        }
        let route = |r: &String| {
            r.split_once(' ')
                .filter(|(m, _)| METHODS.contains(&m.to_ascii_lowercase().as_str()))
                .map(|(m, p)| (m.to_string(), p.to_string()))
        };
        // A few of the operations stand for all: a schema can be in hundreds.
        c.find = Find::Sent {
            owner: f.owner.clone(),
            name: f.field.clone(),
            routes: reach.iter().filter_map(route).take(20).collect(),
            demanded: f.demanded,
        };
        c.line = match &f.owner {
            Some(o) => line_of(text, o),
            None => reach
                .first()
                .and_then(|r| line_of(text, r.split_once(' ').map_or(r.as_str(), |x| x.1).trim_start_matches('/'))),
        };
        // A label that starts with the operation says it already.
        c.reach = reach.into_iter().filter(|r| !f.name.starts_with(r.as_str())).collect();
        out.push(c);
    }
}

/// Channel → the payloads of its messages, by name, in either version of AsyncAPI.
fn messages(doc: &Doc) -> BTreeMap<String, Vec<(String, &Value)>> {
    let mut out: BTreeMap<String, Vec<(String, &Value)>> = BTreeMap::new();
    for (channel, c) in doc.root["channels"].as_object().into_iter().flatten() {
        let all = out.entry(channel.clone()).or_default();
        let mut add = |name: &str, m| {
            let Some((m, at)) = doc.follow(m) else { return };
            let named = at.and_then(|r| r.rsplit('/').next()).or(m["name"].as_str()).unwrap_or(name);
            if let Some(p) = m.get("payload") {
                all.push((named.to_string(), p));
            }
        };
        for (n, m) in c["messages"].as_object().into_iter().flatten() {
            add(n, m);
        }
        for way in ["publish", "subscribe"] {
            let m = &c[way]["message"];
            match m["oneOf"].as_array() {
                Some(many) => many.iter().for_each(|m| add("message", m)),
                None if m.is_object() => add("message", m),
                None => {}
            }
        }
    }
    out
}

pub fn asyncapi(file: &str, old: &Doc, new: &Doc, text: &str) -> Vec<Change> {
    let (before, after) = (messages(old), messages(new));
    let mut cmp = Compare::new(old, new);
    let mut out = Vec::new();
    for (channel, was) in &before {
        let Some(now) = after.get(channel) else {
            let fix = "keep publishing on the old channel too until its readers have moved";
            let mut c =
                Change::new(file, Format::AsyncApi, format!("channel {channel}"), "removed".into(), Side::Both, fix);
            c.find = Find::Literal(channel.clone());
            out.push(c);
            continue;
        };
        for (name, p) in was {
            match now.iter().find(|(n, _)| n == name) {
                Some((_, q)) => cmp.add(&format!("channel {channel}"), name, p, q, Side::Readers),
                None => {
                    let fix = "keep sending it until its readers have moved";
                    let what = format!("no longer on channel `{channel}`");
                    let mut c = Change::new(file, Format::AsyncApi, name.clone(), what, Side::Readers, fix);
                    c.line = line_of(text, channel);
                    c.find = Find::Literal(channel.clone());
                    out.push(c);
                }
            }
        }
    }
    schemas(&mut out, cmp, Format::AsyncApi, file, text, &BTreeSet::new());
    out
}

/// A schema file of its own. What it describes is written by someone (a configuration, a
/// request), who breaks when it accepts less; one of events is also read.
pub fn json_schema(file: &str, old: &Doc, new: &Doc, text: &str) -> Vec<Change> {
    let events = file.to_ascii_lowercase().split(['/', '.', '-', '_']).any(|s| {
        matches!(s, "event" | "events" | "topic" | "topics" | "message" | "messages" | "webhook" | "webhooks")
    });
    let mut out = Vec::new();
    for side in if events { vec![Side::Writers, Side::Readers] } else { vec![Side::Writers] } {
        let mut cmp = Compare::new(old, new);
        cmp.add("", "", &old.root, &new.root, side);
        schemas(&mut out, cmp, Format::JsonSchema, file, text, &BTreeSet::new());
    }
    for c in &mut out {
        if c.name.is_empty() {
            c.name = file.rsplit('/').next().unwrap_or(file).to_string();
        }
    }
    out
}

/// What pairs a file with the one it was moved to.
pub fn title(doc: &Doc) -> Value {
    json!([doc.root["info"]["title"], doc.root["$id"], doc.root["title"]])
}
