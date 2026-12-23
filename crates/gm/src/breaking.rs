//! Changes that break a contract: something other code reads or writes by agreement, in an
//! OpenAPI, AsyncAPI, JSON Schema, GraphQL or protobuf file, or a route served from code. Each
//! contract file of a change is compared with its base by its format's own rules (`spec`,
//! `schema`, `graphql`, `proto`, `routes`), then the files that rely on what broke are looked up
//! in this checkout and in the other worktrees (`users`).
//!
//! A difference nobody can call from the files alone is `Unclear`, and never counted as a break:
//! a wrong alarm costs more than a missed one. Nothing here runs unless a contract file changed.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::Stdio;

use serde::Serialize;

use crate::git;

mod accepted;
pub mod check;
mod graphql;
mod proto;
mod routes;
mod schema;
mod spec;
#[cfg(test)]
mod tests;
mod tokens;
mod users;

pub use accepted::record;
pub use users::User;

/// Contract files, and source files that may serve routes, read for one change.
const MAX_FILES: usize = 400;
/// Larger files are data, or take longer to compare than a check may.
const MAX_BYTES: usize = 6_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    OpenApi,
    AsyncApi,
    JsonSchema,
    Graphql,
    Protobuf,
    Route,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Breaking,
    /// It may break someone: the files don't say.
    Unclear,
}

/// Who breaks: those who read what the contract's owner sends, or those who send it something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Readers,
    Writers,
    Both,
}

/// How a user of what changed is recognized in code.
#[derive(Debug, Clone, PartialEq)]
enum Find {
    Nobody,
    /// A path in a literal. `shared`: the path still answers other methods. `id`: the operation's.
    Route {
        method: String,
        path: String,
        shared: bool,
        id: Option<String>,
    },
    /// A field of what the operations send or take: a file that has one's path, or names the
    /// schema, and names the field. `demanded`: calls that don't name it yet.
    Sent {
        owner: Option<String>,
        name: Option<String>,
        routes: Vec<(String, String)>,
        demanded: bool,
    },
    /// A file that names both.
    Words {
        owner: String,
        name: String,
    },
    /// Queries that select it.
    Field {
        ty: String,
        field: String,
    },
    /// Queries that name the type.
    Type(String),
    Rpc {
        service: String,
        rpc: Option<String>,
    },
    Literal(String),
}

#[derive(Debug, Clone, Serialize)]
pub struct Change {
    pub path: String,
    /// In the file as it is now, when what's around the change is still there.
    pub line: Option<usize>,
    pub format: Format,
    /// `Order.total`, `GET /orders/{id}`, `OrderService.Get`.
    pub name: String,
    /// What happened to it: `removed`, `type changed from string to integer`.
    pub what: String,
    pub level: Level,
    pub breaks: Side,
    /// How to make the change without breaking anyone.
    pub fix: String,
    /// The operations it reaches.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reach: Vec<String>,
    /// Other files that say the same: a copy of the contract, the code that serves the route.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub also: Vec<String>,
    pub users: Vec<User>,
    /// Why it's meant, when it is: the commit that says so, or the file that records it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accepted: Option<String>,
    #[serde(skip)]
    find: Find,
}

impl Change {
    fn new(path: &str, format: Format, name: String, what: String, breaks: Side, fix: &str) -> Change {
        Change {
            path: path.to_string(),
            line: None,
            format,
            name,
            what,
            level: Level::Breaking,
            breaks,
            fix: fix.to_string(),
            reach: vec![],
            also: vec![],
            users: vec![],
            accepted: None,
            find: Find::Nobody,
        }
    }

    /// What it is called where a break that is meant is recorded.
    pub fn id(&self) -> String {
        format!("{}: {}: {}", self.path, self.name, self.what)
    }

    /// The change in a sentence, without who uses it.
    pub fn say(&self) -> String {
        let reach = match self.reach.as_slice() {
            [] => String::new(),
            [one] => format!(" (in {one})"),
            [one, rest @ ..] => format!(" (in {one} and {} more)", rest.len()),
        };
        format!("`{}` {}{reach}", self.name, self.what)
    }

    /// A break nobody has accepted.
    pub fn open(&self) -> bool {
        self.level == Level::Breaking && self.accepted.is_none()
    }
}

/// The first line that has `word` whole.
fn line_of(text: &str, word: &str) -> Option<usize> {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    let whole = |l: &str| {
        l.match_indices(word).any(|(i, _)| {
            !l[..i].ends_with(part) && !l[i + word.len()..].starts_with(part) && !l[i + word.len()..].starts_with('/')
        })
    };
    (!word.is_empty()).then(|| text.lines().position(whole)).flatten().map(|i| i + 1)
}

/// Whether a path or package says it may change at any time: `v1alpha1`, `/beta/`, `internal`.
fn unstable(path: &str) -> bool {
    path.to_ascii_lowercase().split(['/', '.']).any(|s| {
        let version = s.strip_prefix('v').is_some_and(|r| {
            r.starts_with(|c: char| c.is_ascii_digit())
                && ["alpha", "beta", "test", "dev", "experimental"].iter().any(|w| r.contains(w))
        });
        version || matches!(s, "alpha" | "beta" | "experimental" | "unstable" | "preview" | "internal" | "_internal")
    })
}

/// Whether a file is someone else's contract, or one for tests and examples.
fn skipped(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let (dirs, file) = lower.rsplit_once('/').unwrap_or(("", &lower));
    let stem = file.split('.').next().unwrap_or(file);
    dirs.split('/').any(|d| {
        crate::index::skip_dir(d)
            || matches!(
                d,
                "test"
                    | "tests"
                    | "__tests__"
                    | "e2e"
                    | "testing"
                    | "fixtures"
                    | "__fixtures__"
                    | "testdata"
                    | "test-data"
                    | "test_data"
                    | "mocks"
                    | "__mocks__"
                    | "example"
                    | "examples"
                    | "sample"
                    | "samples"
                    | "benches"
                    | "benchmarks"
                    | "third_party"
                    | "third-party"
                    | "external"
                    | "node_modules"
                    | ".gittem"
            )
            || d.ends_with("-tests")
            || d.ends_with("_tests")
            || d.ends_with("-test")
            || d.ends_with(".tests")
    }) || stem.starts_with("test_")
        || stem.ends_with("_test")
        || stem.ends_with("_tests")
        || stem == "test"
        || file.contains(".test.")
        || file.contains(".spec.ts")
        || file.contains(".spec.js")
}

fn extension(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path).rsplit_once('.').map_or("", |(_, e)| e)
}

fn is_graphql(path: &str) -> bool {
    matches!(extension(path), "graphql" | "gql" | "graphqls")
}

/// Whether a file of this name can be a contract, before it's read.
fn could_be(path: &str) -> bool {
    !skipped(path) && (is_graphql(path) || matches!(extension(path), "proto" | "json" | "yaml" | "yml"))
}

fn serves(path: &str) -> bool {
    !skipped(path)
        && matches!(
            extension(path),
            "py" | "cs"
                | "rs"
                | "go"
                | "js"
                | "jsx"
                | "mjs"
                | "cjs"
                | "ts"
                | "tsx"
                | "mts"
                | "cts"
                | "java"
                | "kt"
                | "kts"
                | "rb"
                | "php"
        )
}

/// Whether a file of this name may hold a contract, before it's read.
pub fn may_hold(path: &str) -> bool {
    could_be(path) || serves(path)
}

/// Whether it does: a contract file, or code that serves routes or GraphQL fields.
pub fn holds(path: &str, text: &str) -> bool {
    match extension(path) {
        _ if !could_be(path) => routes::any(path, text),
        "json" | "yaml" | "yml" => spec::format(path, text).is_some(),
        _ => true,
    }
}

/// The two versions compared: a commit, and a later one or the checkout as it is.
pub struct Sides<'a> {
    pub root: &'a Path,
    pub from: &'a str,
    pub to: Option<&'a str>,
}

type Texts = HashMap<String, String>;

impl Sides<'_> {
    fn before(&self, paths: &[String]) -> Texts {
        at_commit(self.root, self.from, paths).unwrap_or_default()
    }

    fn after(&self, paths: &[String]) -> Texts {
        match self.to {
            Some(rev) => at_commit(self.root, rev, paths).unwrap_or_default(),
            None => paths.iter().filter_map(|p| Some((p.clone(), on_disk(self.root, p)?))).collect(),
        }
    }
}

fn on_disk(root: &Path, path: &str) -> Option<String> {
    let p = root.join(path);
    let m = std::fs::symlink_metadata(&p).ok()?;
    (m.is_file() && m.len() <= MAX_BYTES as u64).then(|| std::fs::read_to_string(p).ok()).flatten()
}

/// The text of files at a commit, in one git process; those it doesn't have are left out.
fn at_commit(root: &Path, rev: &str, paths: &[String]) -> Option<Texts> {
    let mut out = Texts::new();
    let paths: Vec<&String> = paths.iter().filter(|p| !p.contains('\n')).collect();
    if paths.is_empty() {
        return Some(out);
    }
    let mut child = git::read_command(root)
        .args(["cat-file", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut ask = child.stdin.take()?;
    let list: String = paths.iter().map(|p| format!("{rev}:./{p}\n")).collect();
    // Written from another thread: git answers before it has read every name.
    let writer = std::thread::spawn(move || ask.write_all(list.as_bytes()).is_ok());
    let mut from = BufReader::new(child.stdout.take()?);
    for p in paths {
        let mut head = String::new();
        if from.read_line(&mut head).ok()? == 0 {
            break;
        }
        let Some(size) = head.trim_end().rsplit_once(" blob ").and_then(|(_, n)| n.parse::<usize>().ok()) else {
            // `… missing`; a folder or a submodule has a body to step over.
            if let Some(n) = head.trim_end().rsplit(' ').next().and_then(|n| n.parse::<usize>().ok()) {
                std::io::copy(&mut (&mut from).take(n as u64 + 1), &mut std::io::sink()).ok()?;
            }
            continue;
        };
        let mut body = vec![0; size + 1];
        from.read_exact(&mut body).ok()?;
        body.pop();
        if size <= MAX_BYTES
            && let Ok(t) = String::from_utf8(body)
        {
            out.insert(p.clone(), t);
        }
    }
    let _ = writer.join();
    let _ = child.wait();
    Some(out)
}

#[derive(Debug, Default)]
pub struct Found {
    pub changes: Vec<Change>,
    /// Contract files that were compared.
    pub files: usize,
    /// What wasn't compared, and why.
    pub notes: Vec<String>,
}

/// What a change does to the contracts among the files it touches.
pub fn compare(sides: &Sides, changed: &[String], with_routes: bool) -> Found {
    let mut out = Found::default();
    let mut files: Vec<String> = changed.iter().filter(|p| could_be(p)).cloned().collect();
    let mut code: Vec<String> = changed.iter().filter(|p| with_routes && serves(p)).cloned().collect();
    // The formats whose name says it first: JSON and YAML can be anything.
    files.sort_by_key(|p| matches!(extension(p), "json" | "yaml" | "yml"));
    if files.len() > MAX_FILES {
        out.notes.push(format!(
            "{} of {} changed contract files weren't compared",
            files.len() - MAX_FILES,
            files.len()
        ));
        files.truncate(MAX_FILES);
    }
    if code.len() > MAX_FILES {
        out.notes.push(format!("routes weren't compared: {} changed source files", code.len()));
        code.clear();
    }
    let all: Vec<String> = files.iter().chain(&code).cloned().collect();
    let before = sides.before(&all);
    // A file that is new breaks nothing, but what moved may be in it.
    let after = sides.after(&all);
    documents(&files, &before, &after, &mut out);
    graphs(&files, &before, &after, &mut out);
    protos(&files, &before, &after, &mut out);
    out.changes.extend(routes::compare(sides, &code, &before, &after));
    for c in out.changes.iter_mut().filter(|c| private(&c.path)) {
        c.level = Level::Unclear;
    }
    out.changes = merged(std::mem::take(&mut out.changes));
    out
}

/// Whether a contract file is named as the project's own: `openapi/_private_ui.yaml`.
fn private(path: &str) -> bool {
    path.split('/').any(|s| ["_private", "private_", "private-", "private."].iter().any(|p| s.starts_with(p)))
}

/// OpenAPI, AsyncAPI and JSON Schema files, each a whole of its own.
fn documents(files: &[String], before: &Texts, after: &Texts, out: &mut Found) {
    let is = |p: &String| matches!(extension(p), "json" | "yaml" | "yml");
    let read = |texts: &Texts, p: &str| {
        let t = texts.get(p)?;
        let f = spec::format(p, t)?;
        Some((f, spec::parse(p, t, f)))
    };
    for p in files.iter().filter(|p| is(p)) {
        let Some((format, Some(old))) = read(before, p) else { continue };
        let mut to = p.clone();
        if !after.contains_key(p) {
            // Moved: the one new file of its format with its title, or its name.
            let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
            let new = files.iter().filter(|q| is(q) && !before.contains_key(*q));
            let same = new.filter(|q| {
                read(after, q).is_some_and(|(f, d)| {
                    f == format && d.is_some_and(|d| name(q) == name(p) || spec::title(&d) == spec::title(&old))
                })
            });
            match same.collect::<Vec<_>>().as_slice() {
                [q] => to = q.to_string(),
                _ => {
                    let what = format!("file removed, with {} operations or fields", spec::size(&old, format));
                    let name = name(p);
                    let mut c = Change::new(
                        p,
                        format,
                        name,
                        what,
                        Side::Both,
                        "check that nothing reads it or is built from it",
                    );
                    c.level = Level::Unclear;
                    out.changes.push(c);
                    continue;
                }
            }
        }
        let text = &after[&to];
        if before[p] == *text {
            continue;
        }
        out.files += 1;
        let Some(new) = spec::parse(&to, text, format) else {
            out.notes.push(format!("{to} can't be read as {}, so it wasn't compared", format.name()));
            continue;
        };
        if old.root == new.root {
            continue;
        }
        out.changes.extend(match format {
            Format::AsyncApi => spec::asyncapi(&to, &old, &new, text),
            Format::JsonSchema => spec::json_schema(&to, &old, &new, text),
            _ => spec::openapi(&to, &old, &new, text),
        });
    }
}

fn graphs(files: &[String], before: &Texts, after: &Texts, out: &mut Found) {
    let mut all = Vec::new();
    for p in files.iter().filter(|p| is_graphql(p)) {
        let old = before.get(p).and_then(|t| graphql::schema(t));
        let new = after.get(p).and_then(|t| graphql::schema(t));
        if old.is_some() && new.is_none() && after.get(p).is_some_and(|t| !t.trim().is_empty()) {
            out.notes.push(format!("{p} can't be read as a GraphQL schema, so it wasn't compared"));
            continue;
        }
        if old.is_some() || new.is_some() {
            all.push(graphql::File { path: p, old, new });
        }
    }
    out.files += all.iter().filter(|f| f.old.is_some()).count();
    out.changes.extend(graphql::compare(&all));
}

fn protos(files: &[String], before: &Texts, after: &Texts, out: &mut Found) {
    let mut all = Vec::new();
    for p in files.iter().filter(|p| extension(p) == "proto") {
        let old = before.get(p).and_then(|t| proto::parse(t));
        let new = after.get(p).and_then(|t| proto::parse(t));
        if before.contains_key(p) && old.is_none() || after.contains_key(p) && new.is_none() {
            out.notes.push(format!("{p} can't be read as protobuf, so it wasn't compared"));
            continue;
        }
        all.push(proto::File { path: p, old, new });
    }
    out.files += all.iter().filter(|f| f.old.is_some()).count();
    out.changes.extend(proto::compare(&all));
}

/// One change said by several files, or for readers and for writers, once.
fn merged(changes: Vec<Change>) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    let mut at: BTreeMap<(String, String), usize> = BTreeMap::new();
    for c in changes {
        // A route the code no longer serves, and its operation in the OpenAPI file.
        let twin = (c.format == Format::Route).then(|| {
            out.iter().position(|o| match (&o.find, &c.find) {
                (Find::Route { method: m, path: p, .. }, Find::Route { method: n, path: q, .. }) => {
                    let (p, q) = (spec::blank(p).to_lowercase(), spec::blank(q).to_lowercase());
                    m == n && o.format == Format::OpenApi && q.len() > 1 && (p.ends_with(&q) || q.ends_with(&p))
                }
                (Find::Field { ty, field: f }, Find::Field { field: g, .. }) => {
                    f == g && matches!(ty.as_str(), "Query" | "Mutation" | "Subscription")
                }
                _ => false,
            })
        });
        let key = (c.name.clone(), c.what.clone());
        if let Some(i) = twin.flatten().or_else(|| at.get(&key).copied()) {
            let o = &mut out[i];
            let mut c = c;
            // The file where it's surely a break is the one to name.
            if c.level == Level::Breaking && o.level != Level::Breaking && c.format == o.format {
                std::mem::swap(&mut o.path, &mut c.path);
                std::mem::swap(&mut o.line, &mut c.line);
            }
            if o.path != c.path && !o.also.contains(&c.path) {
                o.also.push(c.path);
            } else if o.breaks != c.breaks {
                o.breaks = Side::Both;
            }
            if c.level == Level::Breaking {
                o.level = Level::Breaking;
            }
            for r in c.reach {
                if !o.reach.contains(&r) {
                    o.reach.push(r);
                }
            }
            continue;
        }
        at.insert(key, out.len());
        out.push(c);
    }
    out
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::OpenApi => "OpenAPI",
            Format::AsyncApi => "AsyncAPI",
            Format::JsonSchema => "JSON Schema",
            Format::Graphql => "GraphQL",
            Format::Protobuf => "protobuf",
            Format::Route => "route",
        }
    }
}

/// The changes of a checkout against `base_sha`, with who uses what broke and which breaks are
/// meant. `others`: also look in the other worktrees.
pub fn changes(root: &Path, base_sha: &str, changed: &[String], others: bool) -> Found {
    let mut found = compare(&Sides { root, from: base_sha, to: None }, changed, true);
    finish(root, base_sha, &mut found, others);
    found
}

fn finish(root: &Path, base_sha: &str, found: &mut Found, others: bool) {
    if !found.changes.iter().any(Change::open) {
        return;
    }
    accepted::mark(root, base_sha, &mut found.changes);
    if found.changes.iter().any(Change::open) {
        users::find(root, base_sha, &mut found.changes, others);
    }
    // Breaks first, those with users before those without.
    found.changes.sort_by_key(|c| (c.level == Level::Unclear, c.accepted.is_some(), c.users.iter().all(|u| !u.sure)));
}

/// A contract file of the repository, for the list of them.
#[derive(Debug, Serialize)]
pub struct Contract {
    pub path: String,
    pub format: Format,
    /// Operations, types, messages or fields in it.
    pub size: usize,
}

/// The contract files a checkout has.
pub fn inventory(root: &Path) -> Vec<Contract> {
    let named = ["*.proto", "*.graphql", "*.gql", "*.graphqls"];
    let named = [&["ls-files", "-z", "--cached", "--others", "--exclude-standard"], &named[..]].concat();
    // JSON and YAML that has a word every contract has: a repository can hold thousands of others.
    let marks = r#"^\s*"?(openapi|swagger|asyncapi)"?\s*:|json-schema\.org/"#;
    let marked = ["grep", "-l", "-z", "-I", "-E", "--untracked", marks, "--", "*.json", "*.yaml", "*.yml"];
    let list = [named.as_slice(), &marked].map(|a| git::read(root, a).unwrap_or_default());
    let mut out = Vec::new();
    for p in list.iter().flat_map(|l| l.split('\0')).filter(|p| could_be(p)) {
        let Some(t) = on_disk(root, p) else { continue };
        let (format, size) = match extension(p) {
            "proto" => (Format::Protobuf, proto::parse(&t).map(|p| p.size())),
            "json" | "yaml" | "yml" => {
                let Some(f) = spec::format(p, &t) else { continue };
                (f, spec::parse(p, &t, f).map(|d| spec::size(&d, f)))
            }
            _ => (Format::Graphql, graphql::schema(&t).map(|s| s.len())),
        };
        if let Some(size) = size {
            out.push(Contract { path: p.to_string(), format, size });
        }
        if out.len() >= 2000 {
            break;
        }
    }
    out
}
