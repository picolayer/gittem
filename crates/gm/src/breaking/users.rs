//! Who relies on what a change broke: files of this checkout, and what other worktrees add. A
//! path in a literal, a query that selects the field and a call of the method are sure; a file
//! that only names both the type and the field is a guess, and said as one.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::{Change, Find, graphql, is_graphql, on_disk, spec};
use crate::contracts::{prose_ranges, providers_in};
use crate::git;

/// Files read to look for users, breaks looked up, users listed for one, and other worktrees.
const MAX_READ: usize = 3000;
const MAX_BREAKS: usize = 60;
const MAX_USERS: usize = 25;
const MAX_WORKTREES: usize = 30;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct User {
    pub path: String,
    pub line: usize,
    /// It uses what broke; otherwise it only names it.
    pub sure: bool,
    /// The other worktree whose unmerged work it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
}

/// One file's text, or the lines another worktree adds to it.
struct Text {
    path: String,
    text: String,
    /// The file's line of each line of `text`, when it isn't the whole file.
    lines: Option<Vec<usize>>,
}

impl Text {
    fn line(&self, at: usize) -> usize {
        let n = self.text[..at].matches('\n').count();
        self.lines.as_ref().and_then(|l| l.get(n).copied()).unwrap_or(n + 1)
    }
}

/// The parts of a path between its parameters.
fn chunks(path: &str) -> Vec<String> {
    spec::blank(path).split("{}").map(String::from).collect()
}

fn anchor(path: &str) -> Option<String> {
    chunks(path)
        .into_iter()
        .max_by_key(|c| c.len())
        .map(|c| c.trim_end_matches('/').to_string())
        .filter(|c| c.len() >= 4)
}

/// A path in a literal: after a quote, a host or `${base}`, and up to where the literal or its
/// path ends.
fn path_re(path: &str) -> String {
    let body: Vec<String> = chunks(path).iter().map(|c| regex::escape(c)).collect();
    let fixed = path.split('/').filter(|s| s.len() >= 2 && !s.starts_with('{')).count();
    // One word can be any page or folder: only as a whole literal.
    let before = if fixed >= 2 { r#"(?:["'`]|["'`}\w]/?|\w\.\w+(?::\d+)?)"# } else { r#"["'`]"# };
    format!(r#"(?i:{before}{}/?(?:["'`?#]|\$\{{\w*(?:query|params|search)))"#, body.join(r#"[^/"'`\s?#]+"#))
}

/// `total_price`, `totalPrice` and `TotalPrice` for any of them.
fn spellings(name: &str) -> BTreeSet<String> {
    let mut snake = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !snake.is_empty() && !snake.ends_with('_') {
            snake.push('_');
        }
        snake.extend(c.to_lowercase());
    }
    let pascal: String = snake
        .split('_')
        .filter_map(|w| {
            let mut it = w.chars();
            it.next().map(|f| f.to_uppercase().chain(it).collect::<String>())
        })
        .collect();
    let mut it = pascal.chars();
    let camel = it.next().map(|f| f.to_lowercase().chain(it).collect::<String>()).unwrap_or_default();
    BTreeSet::from([name.to_string(), snake, camel, pascal])
}

fn any_word(words: &BTreeSet<String>) -> String {
    words.iter().filter(|w| !w.is_empty()).map(|w| regex::escape(w)).collect::<Vec<_>>().join("|")
}

/// How to recognize a user of one break.
enum Matcher {
    Path {
        re: Regex,
        method: String,
        shared: bool,
        id: Option<Regex>,
        blank: String,
    },
    Both(Regex, Regex),
    /// The paths and methods of the operations, the schema and the field.
    Sent {
        routes: Option<Regex>,
        methods: Vec<String>,
        blanks: Vec<String>,
        owner: Option<Regex>,
        name: Option<Regex>,
        demanded: bool,
    },
    /// Calls of a method of a file that names the service, or uses of its client.
    Call {
        service: String,
        call: Regex,
    },
    Quoted(Regex),
    /// Only queries can tell.
    Query,
}

fn matcher(c: &Change) -> Option<(Matcher, Vec<String>)> {
    let word = |w: &str| Regex::new(&format!(r"\b(?:{w})\b")).ok();
    Some(match &c.find {
        Find::Nobody => return None,
        Find::Route { method, path, shared, id } => {
            let id = id.clone().filter(|i| i.len() >= 8 && i.chars().all(|c| c.is_alphanumeric() || c == '_'));
            let mut anchors: Vec<String> = anchor(path).into_iter().collect();
            let id_re = id.as_ref().and_then(|i| Regex::new(&format!(r"\b(?:{})\(", any_word(&spellings(i)))).ok());
            anchors.extend(id.iter().flat_map(|i| spellings(i)));
            let m = Matcher::Path {
                re: Regex::new(&path_re(path)).ok()?,
                method: method.clone(),
                shared: *shared,
                id: id_re,
                blank: spec::blank(path).to_lowercase(),
            };
            (m, anchors)
        }
        Find::Sent { owner, name, routes, demanded } => {
            // A path of one short word is anywhere.
            let paths: Vec<&String> = routes.iter().map(|r| &r.1).filter(|p| anchor(p).is_some()).collect();
            let owner = owner.as_ref().filter(|o| o.len() >= 3);
            let name = name.as_ref().filter(|n| n.len() >= 3);
            if name.is_none() && !demanded {
                return None;
            }
            let mut anchors: Vec<String> = paths.iter().filter_map(|p| anchor(p)).collect();
            anchors.extend(owner.cloned());
            let any = paths.iter().map(|p| path_re(p)).collect::<Vec<_>>().join("|");
            let m = Matcher::Sent {
                routes: Regex::new(&any).ok().filter(|_| !paths.is_empty()),
                methods: routes.iter().map(|r| r.0.to_ascii_lowercase()).collect(),
                blanks: paths.iter().map(|p| spec::blank(p).to_lowercase()).collect(),
                owner: owner.and_then(|o| word(&regex::escape(o))),
                name: name.and_then(|n| word(&any_word(&spellings(n)))),
                demanded: *demanded,
            };
            (m, anchors)
        }
        Find::Words { owner, name } if owner.len() >= 3 && name.len() >= 3 => {
            let names = any_word(&spellings(name));
            (Matcher::Both(word(&regex::escape(owner))?, word(&names)?), vec![owner.clone()])
        }
        Find::Words { .. } => return None,
        Find::Rpc { service, rpc } => {
            let call = match rpc {
                Some(r) => format!(r"\.(?:{})\(", any_word(&spellings(r))),
                None => format!(r"\b(?:New)?{}(?:Client|Stub|BlockingStub|AsyncClient)\b", regex::escape(service)),
            };
            (Matcher::Call { service: service.clone(), call: Regex::new(&call).ok()? }, vec![service.clone()])
        }
        Find::Literal(l) => {
            (Matcher::Quoted(Regex::new(&format!(r#"["'`]{}["'`]"#, regex::escape(l))).ok()?), vec![l.clone()])
        }
        Find::Field { .. } | Find::Type(_) => (Matcher::Query, vec![]),
    })
}

/// Whether a file answers this path itself.
fn serves(t: &Text, blank: &str) -> bool {
    providers_in(&t.path, &t.text)
        .iter()
        .any(|p| p.key.split_once(' ').is_some_and(|(_, r)| r.len() > 1 && (blank.ends_with(r) || r.ends_with(blank))))
}

/// The text next to a match, in lower case: where a call says its method.
fn around(t: &Text, from: usize, to: usize) -> String {
    let (mut a, mut z) = (from.saturating_sub(30), (to + 120).min(t.text.len()));
    while !t.text.is_char_boundary(a) {
        a -= 1;
    }
    while !t.text.is_char_boundary(z) {
        z += 1;
    }
    t.text[a..z].to_ascii_lowercase()
}

/// Where `t` uses what `m` looks for, and whether that's sure.
fn hit(m: &Matcher, t: &Text) -> Option<(usize, bool)> {
    let prose = prose_ranges(&t.text, t.path.ends_with(".py"));
    let code = |at: usize| !prose.iter().any(|&(a, z)| at >= a && at < z);
    let first = |re: &Regex| re.find_iter(&t.text).map(|m| m.start()).find(|at| code(*at));
    match m {
        Matcher::Path { re, method, shared, id, blank } => {
            if let Some(f) = re.find_iter(&t.text).find(|f| code(f.start())) {
                if serves(t, blank) {
                    return None;
                }
                // The path still answers other methods: only a call that says this one breaks.
                let sure = !shared || around(t, f.start(), f.end()).contains(&method.to_ascii_lowercase());
                return Some((t.line(f.start()), sure));
            }
            let at = first(id.as_ref()?)?;
            (!serves(t, blank)).then(|| (t.line(at), false))
        }
        Matcher::Both(a, b) => {
            first(a)?;
            first(b).map(|at| (t.line(at), false))
        }
        Matcher::Sent { routes, methods, blanks, owner, name, demanded } => {
            let named = name.as_ref().and_then(first);
            let call = |f: &regex::Match| {
                // A plain `fetch` is a GET.
                let near = || around(t, f.start(), f.end());
                code(f.start()) && (!demanded || methods.iter().any(|m| near().contains(m.as_str())))
            };
            let at = routes.as_ref().and_then(|re| re.find_iter(&t.text).find(call)).map(|f| f.start());
            let at = at.filter(|_| !blanks.iter().any(|b| serves(t, b)));
            if *demanded {
                return at.filter(|_| named.is_none()).map(|at| (t.line(at), false));
            }
            (at.is_some() || owner.as_ref().and_then(first).is_some()).then_some((t.line(named?), false))
        }
        Matcher::Call { service, call } => {
            if !t.text.contains(service.as_str()) {
                return None;
            }
            first(call).map(|at| (t.line(at), true))
        }
        Matcher::Quoted(re) => first(re).map(|at| (t.line(at), true)),
        Matcher::Query => None,
    }
}

/// The queries a source file has in its strings: ``gql`…` ``, `graphql(`…`)`, `gql("""…""")`. The
/// text around them is blanked, so lines stay right.
fn embedded(text: &str) -> Option<String> {
    static OPEN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\b(?:gql|graphql)\b\s*(?:<[^>`]*>)?\s*\(?\s*(?:/\*.*?\*/\s*)?(`|""")"#).expect("query regex")
    });
    let mut out: Option<String> = None;
    let mut from = 0;
    let blank = |s: &str| s.chars().filter(|c| *c == '\n').collect::<String>();
    while let Some(m) = OPEN.captures_at(text, from) {
        let (all, mark) = (m.get(0)?, m.get(1)?.as_str());
        let Some(len) = text[all.end()..].find(mark) else { break };
        let body = &text[all.end()..all.end() + len];
        let o = out.get_or_insert_with(String::new);
        o.push_str(&blank(&text[from..all.end()]));
        // `${Fragment}` is another document's text.
        let mut rest = body;
        while let Some(i) = rest.find("${") {
            o.push_str(&rest[..i]);
            let end = rest[i..].find('}').map_or(rest.len(), |e| i + e + 1);
            o.push_str(&blank(&rest[i..end]));
            rest = &rest[end..];
        }
        o.push_str(rest);
        from = all.end() + len + mark.len();
    }
    out
}

fn is_code(path: &str) -> bool {
    crate::index::Lang::from_path(Path::new(path)).is_some()
        || matches!(
            super::extension(path),
            "vue" | "svelte" | "astro" | "sh" | "http" | "swift" | "dart" | "scala" | "ex"
        )
}

/// Look `text`s through for users of `breaks`.
struct Search {
    matchers: Vec<(usize, Matcher)>,
    fields: BTreeMap<(String, String), Vec<usize>>,
    types: Vec<(usize, Regex)>,
    schema: graphql::Schema,
}

impl Search {
    /// (which break, line, sure) for each break this text uses.
    fn look(&self, t: &Text) -> Vec<(usize, usize, bool)> {
        let mut out = Vec::new();
        if !is_graphql(&t.path) {
            out.extend(self.matchers.iter().filter_map(|(i, m)| hit(m, t).map(|(l, s)| (*i, l, s))));
        }
        if self.fields.is_empty() && self.types.is_empty() {
            return out;
        }
        let queries = if is_graphql(&t.path) { Some(t.text.clone()) } else { embedded(&t.text) };
        let Some(q) = queries.filter(|q| graphql::schema(q).is_none()) else { return out };
        let line = |n: usize| t.lines.as_ref().and_then(|l| l.get(n.saturating_sub(1)).copied()).unwrap_or(n);
        let wanted = self.fields.keys().cloned().collect();
        for (key, l) in graphql::selects(&q, &self.schema, &wanted) {
            out.extend(self.fields[&key].iter().map(|i| (*i, line(l), true)));
        }
        for (i, re) in &self.types {
            if let Some(m) = re.find(&q) {
                out.push((*i, line(q[..m.start()].matches('\n').count() + 1), true));
            }
        }
        out
    }
}

fn listed(root: &Path, args: &[&str]) -> Vec<String> {
    git::read(root, args).unwrap_or_default().split('\0').filter(|p| !p.is_empty()).map(String::from).collect()
}

/// Fill in the users of each open break.
pub fn find(root: &Path, base_sha: &str, changes: &mut [Change], others: bool) {
    let breaks: Vec<usize> =
        changes.iter().enumerate().filter(|(_, c)| c.open()).map(|(i, _)| i).take(MAX_BREAKS).collect();
    let mut s = Search { matchers: vec![], fields: BTreeMap::new(), types: vec![], schema: BTreeMap::new() };
    let mut anchors: BTreeSet<String> = BTreeSet::new();
    for i in breaks {
        let c = &changes[i];
        match &c.find {
            Find::Field { ty, field } => {
                let on = if ty.is_empty() { vec!["Query", "Mutation", "Subscription"] } else { vec![ty.as_str()] };
                for t in on {
                    s.fields.entry((t.to_string(), field.clone())).or_default().push(i);
                }
            }
            Find::Type(t) => {
                let t = regex::escape(t);
                s.types.extend(Regex::new(&format!(r"\bon\s+{t}\b|\$\w+\s*:\s*\[?{t}\b")).ok().map(|r| (i, r)));
            }
            _ => {
                let Some((m, a)) = matcher(c) else { continue };
                if !a.is_empty() {
                    s.matchers.push((i, m));
                    anchors.extend(a);
                }
            }
        }
    }
    let queries = !s.fields.is_empty() || !s.types.is_empty();
    if s.matchers.is_empty() && !queries {
        return;
    }
    let contract: BTreeSet<&String> = changes.iter().flat_map(|c| std::iter::once(&c.path).chain(&c.also)).collect();
    let contract: BTreeSet<String> = contract.into_iter().cloned().collect();
    let mut files: BTreeSet<String> = BTreeSet::new();
    if !anchors.is_empty() {
        let mut args = vec!["grep", "-l", "-z", "-i", "-I", "-F", "--untracked"];
        anchors.iter().for_each(|a| args.extend(["-e", a.as_str()]));
        files.extend(listed(root, &args));
    }
    if queries {
        let marks = ["grep", "-l", "-z", "-I", "-E", "--untracked", "-e", r#"(gql|graphql)[^`"]*(`|""")"#];
        files.extend(listed(root, &marks));
        let docs = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "*.graphql", "*.gql", "*.graphqls"];
        let docs = listed(root, &docs);
        // Field types from the schema as it was: what the queries were written against.
        let old = super::at_commit(root, base_sha, &docs).unwrap_or_default();
        for t in old.values().filter_map(|t| graphql::schema(t)) {
            for (name, ty) in t {
                s.schema.entry(name).or_default().fields.extend(ty.fields);
            }
        }
        files.extend(docs);
    }
    let own =
        |p: &str| !contract.contains(p) && (is_code(p) || is_graphql(p)) && !p.split('/').any(crate::index::skip_dir);
    for path in files.into_iter().filter(|p| own(p)).take(MAX_READ) {
        let Some(text) = on_disk(root, &path).filter(|t| t.len() < 1_000_000) else { continue };
        if crate::index::is_generated(&path, &text) {
            continue;
        }
        let t = Text { path, text, lines: None };
        for (i, line, sure) in s.look(&t) {
            changes[i].users.push(User { path: t.path.clone(), line, sure, worktree: None });
        }
    }
    if others {
        for (label, dir) in worktrees(root) {
            for t in added(&dir, base_sha).into_iter().filter(|t| own(&t.path)) {
                for (i, line, sure) in s.look(&t) {
                    let u = User { path: t.path.clone(), line, sure, worktree: Some(label.clone()) };
                    changes[i].users.push(u);
                }
            }
        }
    }
    for c in changes.iter_mut() {
        let tests = |u: &User| super::skipped(&u.path) || crate::index::is_test_path(&u.path);
        c.users.sort_by_key(|u| (!u.sure, u.worktree.is_some(), tests(u)));
        // A guess says nothing next to a list of files that are sure.
        if c.users.iter().any(|u| u.sure) {
            c.users.retain(|u| u.sure);
        }
        c.users.truncate(MAX_USERS);
    }
}

/// The repository's other worktrees: label and the folder that stands for `root` there.
fn worktrees(root: &Path) -> Vec<(String, PathBuf)> {
    let Some(top) = git::read_trimmed(root, &["rev-parse", "--show-toplevel"]).map(PathBuf::from) else {
        return vec![];
    };
    let inside = root.strip_prefix(&top).map(Path::to_path_buf).unwrap_or_default();
    let others = crate::hub::worktrees::list(root).into_iter().filter(|w| w.path != top && !w.prunable);
    others
        .filter_map(|w| {
            let label = w.branch.or_else(|| Some(w.path.file_name()?.to_string_lossy().into_owned()))?;
            let dir = w.path.join(&inside);
            dir.is_dir().then_some((label, dir))
        })
        .take(MAX_WORKTREES)
        .collect()
}

/// The lines a worktree adds since it left the base, file by file.
fn added(dir: &Path, base_sha: &str) -> Vec<Text> {
    let Some(from) = git::read_trimmed(dir, &["merge-base", "HEAD", base_sha]) else { return vec![] };
    let args = ["diff", "-U0", "--no-color", "--no-ext-diff", "--no-renames", "--relative", from.as_str()];
    let diff = git::read(dir, &args).unwrap_or_default();
    let mut out: HashMap<String, (String, Vec<usize>)> = HashMap::new();
    let (mut file, mut line) = (None, 0usize);
    for l in diff.lines() {
        if let Some(p) = l.strip_prefix("+++ ") {
            file = git::diff_path(p, "b/");
        } else if let Some(rest) = l.strip_prefix("@@ -") {
            let plus = rest.split_whitespace().nth(1).unwrap_or("");
            line = plus.trim_start_matches('+').split(',').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        } else if let (Some(code), Some(f)) = (l.strip_prefix('+'), &file) {
            let (text, lines) = out.entry(f.clone()).or_default();
            text.push_str(code);
            text.push('\n');
            lines.push(line);
            line += 1;
        }
    }
    let mut all: Vec<Text> =
        out.into_iter().map(|(path, (text, lines))| Text { path, text, lines: Some(lines) }).collect();
    let new = listed(dir, &["ls-files", "-z", "--others", "--exclude-standard"]);
    all.extend(new.into_iter().filter(|p| is_code(p) || is_graphql(p)).take(200).filter_map(|path| {
        let text = on_disk(dir, &path).filter(|t| t.len() < 1_000_000)?;
        Some(Text { path, text, lines: None })
    }));
    all.sort_by(|a, b| a.path.cmp(&b.path));
    all
}
